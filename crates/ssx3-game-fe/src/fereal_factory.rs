//! Front-end state construction. The descriptor and shared flags retain their
//! guest layouts; dispatch, constructor arguments and results are Rust values.
//! Guest frames, saved registers and cycle accounting are not reproduced.

use crate::abi;
use crate::call::{Flow, JOB_RA, Unwound, call_ptr};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::{A0, GP, RA, T0, V0};
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;

const OWNER: u32 = 0;
const STATE_ID: u32 = 0x0c;
const BACKGROUND: u32 = 0x10;
const PLAYER: u32 = 0x44;
const STATE_VTABLE: u32 = 0x08;
const INTERFACE_VTABLE: u32 = 0x0c;
const BACKGROUND_FADE: u32 = 0xc0;
const RACE_COMMIT: u32 = 0x08;
const APP_PENDING_EXIT: u32 = 0x60;

const APP: i32 = -0x0848;
const ONLINE: i32 = -0x1680;
const MULTIPLAYER: i32 = -0x171c;
const REWARD_MODE: i32 = -0x1718;
const RACE_STARTED: i32 = -0x1714;
const USE_PREFERRED_EVENT: i32 = -0x1f38;
const SELECT_EVENT: i32 = -0x0b4c;
const SELECT_EVENT_PLAYER: i32 = -0x0b5c;
const SELECT_EVENT_FILTER: i32 = -0x0b58;
const MENU_SELECTION: i32 = 0x1d90;
const RACE_SETTINGS: u32 = 0x0053_5bc8;
const RACE_EVENT: u32 = RACE_SETTINGS + 0x40;
const GAME_MODE: u32 = RACE_SETTINGS + 0x49;
const LODGE_PREFERRED_EVENT: u32 = 0x0053_5c08;

const ALLOC: u32 = 0x0031_7d70;
const SET_MENU_SELECTION: u32 = 0x001a_0708;
const SET_ONLINE: u32 = 0x001a_86e8;
const GET_LIBRARY: u32 = 0x0014_dc80;
const GET_INTERFACE: u32 = 0x0014_dd58;
const SET_GAME_MODE: u32 = 0x0014_4df0;
const SET_GAME_EVENT: u32 = 0x0014_51e8;
const HAS_SPECIAL_EVENT: u32 = 0x0014_5c38;
const GET_PREFERRED_EVENT: u32 = 0x0014_6d98;
const GAME_MODULE_CTOR: u32 = 0x0023_2720;
const EXIT_MODULE_CTOR: u32 = 0x0023_2738;
const SET_NEXT_MODULE: u32 = 0x0031_6ef8;
const GAME_MODULE_LABEL: u32 = 0x0045_ce60;
const EXIT_MODULE_LABEL: u32 = 0x0045_ce48;

#[derive(Clone, Copy)]
struct StateClass {
    size: u32,
    label: u32,
    constructor: u32,
}

macro_rules! state_classes {
    ($($name:ident = ($size:literal, $label:literal, $constructor:literal);)*) => {$(
        const $name: StateClass = StateClass {
            size: $size,
            label: $label,
            constructor: $constructor,
        };
    )*};
}

state_classes! {
    MAIN_MENU = (0x58, 0x0046_0ba8, 0x0019_4a60);
    CHAR_SELECT = (0x90, 0x0046_0bc0, 0x0018_1090);
    BONUS_MATERIAL = (0x48, 0x0046_0bd8, 0x0019_5498);
    NET_CONFIG = (0x91c, 0x0046_0bf0, 0x001b_3f78);
    CHAR_SETUP = (0x50, 0x0046_0c08, 0x0018_28c0);
    ONLINE_MAIN_MENU = (0x6d0, 0x0045_ff28, 0x001b_fbb8);
    MP_CIRCUIT = (0x48, 0x0046_0c20, 0x001a_3218);
    EVENT_SELECT = (0x33c, 0x0046_0c38, 0x0018_6610);
    CHAR_EQUIP = (0xaf0, 0x0046_0c50, 0x0019_8db8);
    RIDER_DETAIL = (0x54, 0x0046_0c68, 0x0018_3238);
    AUDIO_OPTIONS = (0x80, 0x0046_0650, 0x0019_5ff0);
    REWARDS_ROOM = (0x50, 0x0046_0c80, 0x001d_4bc8);
    UBER_TRICK = (0x60, 0x0046_0c98, 0x0018_3a98);
    RIDER_BIO = (0x50, 0x0046_0cb0, 0x0019_0858);
    REQUEST_LINE = (0x210, 0x0046_0470, 0x0019_6b90);
    BRAGGING_RIGHTS = (0x73c, 0x0046_0cc8, 0x0019_2d00);
    RULE_SELECT = (0x9c, 0x0046_0ce0, 0x0019_1360);
    OPTIONS_GAME = (0x4c, 0x0046_0cf8, 0x0018_8ee8);
    OPTIONS_SOUND = (0x48, 0x0046_0d10, 0x0018_a258);
    OPTIONS_HUD = (0x48, 0x0046_0d28, 0x0018_c0e8);
    OPTIONS_CONTROLLER = (0x54, 0x0046_0d40, 0x0018_c658);
    OPTIONS_SAVE_LOAD = (0x4c, 0x0046_0d60, 0x0018_d240);
    OPTIONS_CREDITS = (0x68, 0x0046_0d78, 0x0018_5a18);
    DEVICE_SELECT = (0x23c, 0x0046_0d90, 0x0018_d7f0);
    PROFILE_LOAD = (0x280, 0x0045_d6a8, 0x0018_eca0);
    BUY_ATTRIB = (0xb0, 0x0046_0dc0, 0x001f_4728);
    LODGE_RIDER_DETAIL = (0x4c, 0x0046_0dd8, 0x001f_3ff8);
    TITLE = (0x4c, 0x0045_e290, 0x0019_4738);
    MOUNTAIN_ROOM = (0xc8, 0x0046_0df8, 0x001d_2678);
    CAREER_STATS = (0x78, 0x0046_0e10, 0x001f_54b0);
    PEAK_ROOM = (0xe4, 0x0046_0e28, 0x001d_3780);
    TROPHY_ROOM = (0xa0, 0x0046_0e40, 0x001d_4268);
    GALLERY_POSTERS = (0xad4, 0x0046_0e58, 0x001d_1128);
    GALLERY_CARDS = (0xbf8, 0x0046_0e78, 0x001d_12c8);
    GALLERY_ART = (0xbb8, 0x0046_0ea0, 0x001d_1460);
    GALLERY_TOYS = (0xa98, 0x0046_0ec8, 0x001d_1790);
    GALLERY_VIDEOS = (0xa30, 0x0046_0ee8, 0x001d_15f8);
    GALLERY_CHARACTERS = (0xa98, 0x0046_0f08, 0x001d_1928);
}

fn at(object: u64, field: u32) -> u32 {
    (object as u32).wrapping_add(field)
}

fn global(c: &Cpu, offset: i32) -> u32 {
    abi::r32(c, GP).wrapping_add(offset as u32)
}

fn flag(c: &mut Cpu, offset: i32) -> u64 {
    c.lw(global(c, offset))
}

fn set_flag(c: &mut Cpu, offset: i32, value: u64) {
    c.sw(global(c, offset), value);
}

fn call(c: &mut Cpu, target: u32, args: &[u64]) -> Result<u64, Unwound> {
    assert!(args.len() <= 5);
    for i in 0..4 {
        c.g[A0 + i][0] = args.get(i).copied().unwrap_or(0);
    }
    if let Some(extra) = args.get(4) {
        c.g[T0][0] = *extra;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

#[derive(Clone, Copy)]
enum ConstructorArg {
    Value(u64),
    Player,
    RewardMode,
}

use ConstructorArg::{Player, RewardMode, Value};

fn construct(
    c: &mut Cpu,
    this: u64,
    descriptor: u64,
    class: StateClass,
    extra: &[ConstructorArg],
) -> Result<u64, Unwound> {
    assert!(extra.len() <= 3);
    let allocation = call(c, ALLOC, &[class.size as u64, class.label as u64, 0, 0])?;
    let owner = c.lw(at(this, OWNER));
    let mut args = [allocation, owner, 0, 0, 0];
    // Both the owner and these fields are live after allocation: allocator
    // hooks can change them. A zero allocation is still passed to the ctor.
    for (i, argument) in extra.iter().enumerate() {
        args[i + 2] = match *argument {
            Value(value) => value,
            Player => c.lb(at(descriptor, PLAYER)),
            RewardMode => flag(c, REWARD_MODE),
        };
    }
    call(c, class.constructor, &args[..2 + extra.len()])
}

fn virtual_call(c: &mut Cpu, object: u64, vtable_field: u32, slot: u32, arguments: &[u64]) -> Flow {
    let vtable = c.lw(at(object, vtable_field)) as u32;
    let delta = c.lh(vtable.wrapping_add(slot));
    let target = c.lw(vtable.wrapping_add(slot + 4)) as u32;
    let adjusted = sx((object as u32).wrapping_add(delta as u32));
    let mut args = [adjusted, 0, 0];
    args[1..1 + arguments.len()].copy_from_slice(arguments);
    call(c, target, &args[..1 + arguments.len()])?;
    Ok(())
}

fn interface(c: &mut Cpu, index: u64) -> Result<u64, Unwound> {
    let library = call(c, GET_LIBRARY, &[])?;
    call(c, GET_INTERFACE, &[library, index])
}

fn start_module(c: &mut Cpu, exit: bool) -> Result<u64, Unwound> {
    if exit {
        let app = flag(c, APP);
        c.sw(at(app, APP_PENDING_EXIT), 0);
    }
    let (label, constructor) = if exit {
        (EXIT_MODULE_LABEL, EXIT_MODULE_CTOR)
    } else {
        (GAME_MODULE_LABEL, GAME_MODULE_CTOR)
    };
    let allocation = call(c, ALLOC, &[8, label as u64, 0x100, 0])?;
    let module = call(c, constructor, &[allocation])?;
    let app = flag(c, APP);
    call(c, SET_NEXT_MODULE, &[app, module])?;
    Ok(0)
}

fn start_race(c: &mut Cpu, race: u64, player: u64, from_lodge: bool) -> Result<u64, Unwound> {
    call(c, SET_GAME_MODE, &[race, 4])?;
    call(c, SET_GAME_EVENT, &[race, 12])?;
    if from_lodge {
        let preferred = call(c, GET_PREFERRED_EVENT, &[player, 0])?;
        c.sw(LODGE_PREFERRED_EVENT, preferred);
        set_flag(c, USE_PREFERRED_EVENT, 1);
    } else if call(c, HAS_SPECIAL_EVENT, &[player, 0])? != 0 {
        set_flag(c, USE_PREFERRED_EVENT, 1);
        c.sw(RACE_EVENT, 14);
    } else {
        let preferred = call(c, GET_PREFERRED_EVENT, &[player, 0])?;
        c.sw(RACE_EVENT, preferred);
        set_flag(c, USE_PREFERRED_EVENT, 1);
    }
    virtual_call(c, race, INTERFACE_VTABLE, RACE_COMMIT, &[])?;
    if !from_lodge {
        set_flag(c, RACE_STARTED, 1);
    }
    start_module(c, false)
}

fn main_menu(c: &mut Cpu, this: u64, descriptor: u64) -> Result<u64, Unwound> {
    let selection = sx(global(c, MENU_SELECTION));
    call(c, SET_MENU_SELECTION, &[selection, 2, 0])?;
    construct(c, this, descriptor, MAIN_MENU, &[])
}

fn event_select(
    c: &mut Cpu,
    this: u64,
    descriptor: u64,
    clear_player: bool,
) -> Result<u64, Unwound> {
    set_flag(c, SELECT_EVENT, 1);
    set_flag(c, SELECT_EVENT_PLAYER, 0);
    set_flag(c, SELECT_EVENT_FILTER, 0);
    let state = construct(c, this, descriptor, EVENT_SELECT, &[Value(0)])?;
    if clear_player {
        c.sb(at(state, PLAYER), 0);
    }
    Ok(state)
}

fn rewards_or_request(
    c: &mut Cpu,
    this: u64,
    descriptor: u64,
    action: u64,
) -> Result<u64, Unwound> {
    match action {
        5 => construct(c, this, descriptor, REWARDS_ROOM, &[Player, Value(1)]),
        7 => construct(c, this, descriptor, UBER_TRICK, &[Player]),
        9 => construct(c, this, descriptor, RIDER_BIO, &[Player]),
        _ => construct(c, this, descriptor, REQUEST_LINE, &[Player, RewardMode]),
    }
}

/// `FEUICustom_CreateState` (0x1a0830). Whole action values are significant
/// except for the four jump tables indexed by a 32-bit subtract/shift.
///
/// There is no fourth argument. Incoming a3 is never read by this dispatcher.
/// Every allocation call replaces a3 with zero; constructors that take a3/t0
/// get explicit values below. The first-call prefixes that can see
/// incoming a3 are SetMenuSelection (a0-a2), SetOnlineMode (a0), GetLibrary (no
/// arguments) and GetInterface (interface id in a1). The latter's pre/race/post
/// families (0x1565c8/0x1530e0/0x156390), indices 0/1/4, reach no-argument
/// getters (0x1448d8/0x145970/0x14f250), not an incoming-a3 consumer.
/// State 0 replaces a3 with its background pointer before the fade call.
/// SetOnlineMode's helpers either take only `this` (0x261460/0x25b800)
/// or replace a3 before using/passing it (0x260f80/0x2613c8/0x261408).
/// The race setters (0x144df0/0x1451e8) also overwrite a3 before use.
pub fn feui_custom_create_state(
    c: &mut Cpu,
    this: u64,
    descriptor: u64,
    action: u64,
) -> Result<u64, Unwound> {
    let state = c.lw(at(descriptor, STATE_ID)) as u32;
    match state {
        0 => {
            if action == 1 {
                return start_module(c, true);
            }
            if action == 0 {
                let background = c.lw(at(this, BACKGROUND));
                if background != 0 {
                    virtual_call(c, background, STATE_VTABLE, BACKGROUND_FADE, &[0, 0])?;
                }
            }
            main_menu(c, this, descriptor)
        }
        1 => main_menu(c, this, descriptor),
        59 => {
            call(c, SET_ONLINE, &[1])?;
            construct(c, this, descriptor, CHAR_SELECT, &[Player])
        }
        2 => match action as u32 {
            9 | 11 | 22 => {
                call(c, SET_ONLINE, &[0])?;
                construct(c, this, descriptor, CHAR_SELECT, &[Value(0)])
            }
            5 => construct(c, this, descriptor, BONUS_MATERIAL, &[]),
            49 => {
                call(c, SET_ONLINE, &[1])?;
                construct(c, this, descriptor, NET_CONFIG, &[])
            }
            _ => {
                set_flag(c, MULTIPLAYER, u64::from(action != 0));
                construct(c, this, descriptor, CHAR_SELECT, &[Value(0)])
            }
        },
        22 => {
            set_flag(c, MULTIPLAYER, u64::from(action != 0));
            construct(c, this, descriptor, CHAR_SELECT, &[Value(0)])
        }
        20 | 21 | 23 => start_module(c, false),
        9 | 11 => {
            if flag(c, ONLINE) == 1 {
                return construct(c, this, descriptor, CHAR_SETUP, &[Value(0)]);
            }
            let race = interface(c, 0)?;
            let player = interface(c, 1)?;
            match c.lb(GAME_MODE) as i64 {
                0 => start_race(c, race, player, false),
                1 => construct(c, this, descriptor, CHAR_SETUP, &[Value(0)]),
                2 => construct(c, this, descriptor, CHAR_SETUP, &[Player]),
                _ => Ok(0),
            }
        }
        12 => match action {
            0 => {
                if flag(c, ONLINE) == 1 {
                    return construct(c, this, descriptor, ONLINE_MAIN_MENU, &[]);
                }
                if flag(c, MULTIPLAYER) != 0 && c.lb(at(descriptor, PLAYER)) == 1 {
                    return construct(c, this, descriptor, MP_CIRCUIT, &[]);
                }
                interface(c, 0)?;
                match c.lb(GAME_MODE) as i64 {
                    0 | 1 => event_select(c, this, descriptor, true),
                    2 => {
                        if c.lb(at(descriptor, PLAYER)) == 0 {
                            construct(c, this, descriptor, CHAR_SELECT, &[Value(1)])
                        } else if flag(c, MULTIPLAYER) != 0 {
                            construct(c, this, descriptor, MP_CIRCUIT, &[])
                        } else {
                            event_select(c, this, descriptor, false)
                        }
                    }
                    _ => rewards_or_request(c, this, descriptor, action),
                }
            }
            1 => construct(
                c,
                this,
                descriptor,
                CHAR_EQUIP,
                &[Player, Value(0), Value(0)],
            ),
            2 => construct(c, this, descriptor, RIDER_DETAIL, &[Player]),
            3 => construct(c, this, descriptor, AUDIO_OPTIONS, &[Player, Value(0)]),
            _ => rewards_or_request(c, this, descriptor, action),
        },
        13 => rewards_or_request(c, this, descriptor, action),
        16 => construct(c, this, descriptor, REQUEST_LINE, &[Player, RewardMode]),
        19 => {
            interface(c, 0)?;
            let class = if c.lb(GAME_MODE) == 2 {
                BRAGGING_RIGHTS
            } else {
                RULE_SELECT
            };
            construct(c, this, descriptor, class, &[])
        }
        24 => {
            let class = match action as u32 {
                28 => OPTIONS_GAME,
                29 => OPTIONS_SOUND,
                30 => OPTIONS_HUD,
                31 => OPTIONS_CONTROLLER,
                32 => {
                    c.sw(at(this, STATE_ID), 24);
                    OPTIONS_SAVE_LOAD
                }
                36 => OPTIONS_CREDITS,
                34 => {
                    c.sw(at(this, STATE_ID), 34);
                    return construct(
                        c,
                        this,
                        descriptor,
                        DEVICE_SELECT,
                        &[Value(2), Value(1), Value(0)],
                    );
                }
                _ => return Ok(0),
            };
            construct(c, this, descriptor, class, &[])
        }
        32 | 37 | 38 => match action {
            0 => construct(
                c,
                this,
                descriptor,
                DEVICE_SELECT,
                &[Value(2), Value(1), Value(0)],
            ),
            1 => construct(
                c,
                this,
                descriptor,
                DEVICE_SELECT,
                &[Value(1), Value(0), Value(0)],
            ),
            2 => construct(
                c,
                this,
                descriptor,
                DEVICE_SELECT,
                &[Value(2), Value(0), Value(0)],
            ),
            _ => {
                let profile = sx(((action as u32 as i32) >> 8) as u32);
                let flags = action & 0xff;
                construct(
                    c,
                    this,
                    descriptor,
                    PROFILE_LOAD,
                    &[Value(profile), Value(flags)],
                )
            }
        },
        8 => {
            interface(c, 0)?;
            match c.lb(GAME_MODE) as i64 {
                0..=2 => construct(c, this, descriptor, CHAR_SELECT, &[Value(0)]),
                _ => Ok(0),
            }
        }
        39 => match action {
            0 => {
                interface(c, 4)?;
                let race = interface(c, 0)?;
                let player = interface(c, 1)?;
                start_race(c, race, player, true)
            }
            1 => construct(
                c,
                this,
                descriptor,
                CHAR_EQUIP,
                &[Value(0), Value(0), Value(1)],
            ),
            2 => construct(
                c,
                this,
                descriptor,
                CHAR_EQUIP,
                &[Value(0), Value(1), Value(1)],
            ),
            3 => construct(c, this, descriptor, BUY_ATTRIB, &[]),
            4 => construct(c, this, descriptor, LODGE_RIDER_DETAIL, &[]),
            5 => construct(c, this, descriptor, AUDIO_OPTIONS, &[Value(0), Value(1)]),
            6 => {
                set_flag(c, REWARD_MODE, 0);
                interface(c, 4)?;
                construct(c, this, descriptor, TITLE, &[])
            }
            _ => Ok(0),
        },
        40 => match action as u32 {
            9 => construct(c, this, descriptor, REWARDS_ROOM, &[Player, Value(1)]),
            10 => construct(c, this, descriptor, MOUNTAIN_ROOM, &[Player]),
            12 => construct(c, this, descriptor, UBER_TRICK, &[Player]),
            13 => construct(c, this, descriptor, CAREER_STATS, &[]),
            15 => construct(c, this, descriptor, RIDER_BIO, &[Player]),
            _ => Ok(0),
        },
        43 => construct(c, this, descriptor, PEAK_ROOM, &[Player, Value(action)]),
        44 => {
            let peak = sx(((action as u32 as i32) >> 16) as u32);
            let room = action & 0xffff;
            construct(
                c,
                this,
                descriptor,
                TROPHY_ROOM,
                &[Player, Value(peak), Value(room)],
            )
        }
        46 => {
            let class = match action as u32 {
                3 => GALLERY_POSTERS,
                4 => GALLERY_CARDS,
                5 => GALLERY_ART,
                6 => GALLERY_VIDEOS,
                7 => GALLERY_TOYS,
                8 => GALLERY_CHARACTERS,
                _ => return Ok(0),
            };
            construct(c, this, descriptor, class, &[Player, RewardMode])
        }
        _ => Ok(0),
    }
}

fn feui_custom_create_state_a(c: &mut Cpu) {
    let (this, descriptor, action) = (abi::arg64(c, 0), abi::arg64(c, 1), abi::arg64(c, 2));
    let ra = c.g[RA][0];
    if let Ok(result) = feui_custom_create_state(c, this, descriptor, action) {
        c.g[V0][0] = result;
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[(
    0x001a_0830,
    feui_custom_create_state_a,
    "FEUICustom_CreateState",
)];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, Rng};
    use ssx3_ee_rt::cpu::reg::{A1, A2, A3, T1, T2, T3};
    use std::cell::RefCell;
    use std::collections::BTreeSet;
    use std::ptr::addr_of_mut;
    use std::sync::atomic::AtomicUsize;

    const ENTRY: u32 = 0x001a_0830;
    const GATE: u32 = DATA + 0x3f020;
    const MAGIC: u32 = 0x6e11_0009;
    const RESULT: u32 = DATA + 0x40000;
    const CALL_COUNT: u32 = DATA + 0x40008;
    const UNWIND_AT: u32 = DATA + 0x4000c;
    const ALLOCATION_RESULT: u32 = DATA + 0x40010;
    const CONSTRUCTOR_RESULT: u32 = DATA + 0x40018;
    const SPECIAL_EVENT_RESULT: u32 = DATA + 0x40020;
    const PREFERRED_EVENT_RESULT: u32 = DATA + 0x40028;
    const OWNER_AFTER_ALLOC: u32 = DATA + 0x40030;
    const PLAYER_AFTER_ALLOC: u32 = DATA + 0x40034;
    const MODE_AFTER_INTERFACE: u32 = DATA + 0x40038;
    const PLAYER_AFTER_INTERFACE: u32 = DATA + 0x4003c;
    const MULTIPLAYER_AFTER_INTERFACE: u32 = DATA + 0x40040;
    const REWARD_MODE_AFTER_ALLOC: u32 = DATA + 0x40044;
    const LIBRARY_HANDLE: u32 = DATA + 0x40048;
    const RACE_HANDLE: u32 = DATA + 0x40050;
    const PLAYER_HANDLE: u32 = DATA + 0x40058;
    const OPTION_HANDLE: u32 = DATA + 0x40060;
    const JOURNAL: u32 = DATA + 0x40400;
    const RECORD_SIZE: u32 = 0x40;
    const THIS: u32 = DATA + 0x42000;
    const DESCRIPTOR: u32 = DATA + 0x43000;
    const BACKGROUND_STATE: u32 = DATA + 0x44000;
    const RACE: u32 = DATA + 0x45000;
    const PLAYER_INTERFACE: u32 = DATA + 0x45100;
    const OPTION_INTERFACE: u32 = DATA + 0x45200;
    const LIBRARY: u32 = DATA + 0x45300;
    const APP_INITIAL: u32 = DATA + 0x46000;
    const APP_ALLOCATED: u32 = DATA + 0x46200;
    const APP_CONSTRUCTED: u32 = DATA + 0x46400;
    const ALLOCATION: u32 = DATA + 0x47000;
    const CONSTRUCTED: u32 = DATA + 0x48000;

    const TRANSITION_VTABLE: u32 = 0x0046_bb88;
    const NEW_RACE_VTABLE: u32 = 0x0045_ae58;
    const START_FADE: u32 = 0x0019_46a8;
    const COMMIT_RACE: u32 = 0x0014_4928;

    thread_local! {
        static SEEN_RETURNS: RefCell<BTreeSet<u32>> = const { RefCell::new(BTreeSet::new()) };
    }

    fn finish_call(c: &mut Cpu, target: u32, arguments: usize) {
        let regs = [A0, A1, A2, A3, T0];
        let values = regs.map(|reg| c.g[reg][0]);
        let n = c.bus.read32(CALL_COUNT);
        assert!(n < 32, "unbounded factory fixture");
        c.bus.write32(CALL_COUNT, n + 1);
        let record = JOURNAL + n * RECORD_SIZE;
        c.bus.write32(record, target);
        c.bus.write32(record + 4, arguments as u32);
        for (i, value) in values[..arguments].iter().enumerate() {
            c.bus.write64(record + 8 + 8 * i as u32, *value);
        }
        let ret = c.g[RA][0] as u32;
        if (ENTRY..0x001a_16bc).contains(&ret) {
            SEEN_RETURNS.with(|seen| {
                seen.borrow_mut().insert(ret);
            });
        }
        // Keep the entire supplied-argument journal. In particular no stale
        // a0-a3/f12/f13 words are masked or changed before fake_call.
        fakes::fake_call(c, target);
        let result = match target {
            ALLOC => {
                let owner = c.bus.read32(OWNER_AFTER_ALLOC);
                let player = c.bus.read8(PLAYER_AFTER_ALLOC);
                let mode = c.bus.read32(REWARD_MODE_AFTER_ALLOC);
                c.bus.write32(THIS + OWNER, owner);
                c.bus.write8(DESCRIPTOR + PLAYER, player);
                c.bus.write32(global(c, REWARD_MODE), mode);
                c.bus.write32(global(c, APP), APP_ALLOCATED);
                c.bus.read64(ALLOCATION_RESULT)
            }
            GET_LIBRARY => c.bus.read64(LIBRARY_HANDLE),
            GET_INTERFACE => {
                let mode = c.bus.read8(MODE_AFTER_INTERFACE);
                let player = c.bus.read8(PLAYER_AFTER_INTERFACE);
                let multiplayer = c.bus.read32(MULTIPLAYER_AFTER_INTERFACE);
                c.bus.write8(GAME_MODE, mode);
                c.bus.write8(DESCRIPTOR + PLAYER, player);
                c.bus.write32(global(c, MULTIPLAYER), multiplayer);
                match values[1] {
                    0 => c.bus.read64(RACE_HANDLE),
                    1 => c.bus.read64(PLAYER_HANDLE),
                    4 => c.bus.read64(OPTION_HANDLE),
                    index => panic!("unexpected interface index {index}"),
                }
            }
            HAS_SPECIAL_EVENT => c.bus.read64(SPECIAL_EVENT_RESULT),
            GET_PREFERRED_EVENT => c.bus.read64(PREFERRED_EVENT_RESULT),
            GAME_MODULE_CTOR | EXIT_MODULE_CTOR => {
                c.bus.write32(global(c, APP), APP_CONSTRUCTED);
                c.bus.read64(CONSTRUCTOR_RESULT)
            }
            COMMIT_RACE => {
                c.bus.write32(global(c, APP), APP_ALLOCATED);
                fakes::mix(target as u64 ^ (n as u64) << 32)
            }
            SET_ONLINE => {
                c.bus.write32(global(c, ONLINE), values[0] as u32);
                fakes::mix(target as u64 ^ (n as u64) << 32)
            }
            SET_MENU_SELECTION | SET_GAME_MODE | SET_GAME_EVENT | SET_NEXT_MODULE | START_FADE => {
                fakes::mix(target as u64 ^ (n as u64) << 32)
            }
            _ => c.bus.read64(CONSTRUCTOR_RESULT),
        };
        c.g[V0][0] = result;
        // None of these methods consumes incoming f12-f15 or t1-t3. The
        // fifth arguments of CharEquip, DeviceSelect and TrophyRoom are
        // recorded above, including the zero/one values the general oracle
        // cannot see. Clobbers exercise saved actions and live field loads.
        for (i, reg) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().enumerate() {
            c.g[reg][0] = fakes::mix((n as u64) << 32 ^ target as u64 ^ i as u64);
        }
        for i in 12..16 {
            c.f[i] = fakes::mix((n as u64) << 32 ^ target as u64 ^ i as u64) as u32;
        }
        if n == c.bus.read32(UNWIND_AT) {
            c.pc = 0xdead_1109 + 0x10 * n;
        }
    }

    macro_rules! fake_callees {
        ($($fake:ident $previous:ident $shard:ident $slot:ident $old:ident $target:expr, $argc:literal;)*) => {
            $(
                static $previous: AtomicUsize = AtomicUsize::new(0);

                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fall_back(c, &$previous, ssx3_ee::$shard::$old);
                    }
                    finish_call(c, $target, $argc);
                }
            )*

            fn install_fakes() {
                $(
                    hook(
                        addr_of_mut!(ssx3_ee::$shard::$slot),
                        $fake,
                        &$previous,
                    );
                )*
            }
        };
    }

    fake_callees! {
        fake_alloc PREV_ALLOC s10 OVERRIDE_00317D70 f_00317d70__generated ALLOC, 4;
        fake_menu PREV_MENU s03 OVERRIDE_001A0708 f_001a0708__generated SET_MENU_SELECTION, 3;
        fake_online PREV_ONLINE s03 OVERRIDE_001A86E8 f_001a86e8__generated SET_ONLINE, 1;
        fake_library PREV_LIBRARY s01 OVERRIDE_0014DC80 f_0014dc80__generated GET_LIBRARY, 0;
        fake_interface PREV_INTERFACE s01 OVERRIDE_0014DD58 f_0014dd58__generated GET_INTERFACE, 2;
        fake_mode PREV_MODE s01 OVERRIDE_00144DF0 f_00144df0__generated SET_GAME_MODE, 2;
        fake_event PREV_EVENT s01 OVERRIDE_001451E8 f_001451e8__generated SET_GAME_EVENT, 2;
        fake_special PREV_SPECIAL s01 OVERRIDE_00145C38 f_00145c38__generated HAS_SPECIAL_EVENT, 2;
        fake_preferred PREV_PREFERRED s01 OVERRIDE_00146D98 f_00146d98__generated GET_PREFERRED_EVENT, 2;
        fake_game_module PREV_GAME_MODULE s06 OVERRIDE_00232720 f_00232720__generated GAME_MODULE_CTOR, 1;
        fake_exit_module PREV_EXIT_MODULE s06 OVERRIDE_00232738 f_00232738__generated EXIT_MODULE_CTOR, 1;
        fake_next_module PREV_NEXT_MODULE s10 OVERRIDE_00316EF8 f_00316ef8__generated SET_NEXT_MODULE, 2;
        fake_fade PREV_FADE s02 OVERRIDE_001946A8 f_001946a8__generated START_FADE, 3;
        fake_commit PREV_COMMIT s01 OVERRIDE_00144928 f_00144928__generated COMMIT_RACE, 1;
        fake_main_menu PREV_MAIN_MENU s02 OVERRIDE_00194A60 f_00194a60__generated MAIN_MENU.constructor, 2;
        fake_char_select PREV_CHAR_SELECT s02 OVERRIDE_00181090 f_00181090__generated CHAR_SELECT.constructor, 3;
        fake_bonus PREV_BONUS s02 OVERRIDE_00195498 f_00195498__generated BONUS_MATERIAL.constructor, 2;
        fake_net_config PREV_NET_CONFIG s03 OVERRIDE_001B3F78 f_001b3f78__generated NET_CONFIG.constructor, 2;
        fake_char_setup PREV_CHAR_SETUP s02 OVERRIDE_001828C0 f_001828c0__generated CHAR_SETUP.constructor, 3;
        fake_online_main PREV_ONLINE_MAIN s03 OVERRIDE_001BFBB8 f_001bfbb8__generated ONLINE_MAIN_MENU.constructor, 2;
        fake_circuit PREV_CIRCUIT s03 OVERRIDE_001A3218 f_001a3218__generated MP_CIRCUIT.constructor, 2;
        fake_event_select PREV_EVENT_SELECT s02 OVERRIDE_00186610 f_00186610__generated EVENT_SELECT.constructor, 3;
        fake_char_equip PREV_CHAR_EQUIP s03 OVERRIDE_00198DB8 f_00198db8__generated CHAR_EQUIP.constructor, 5;
        fake_rider_detail PREV_RIDER_DETAIL s02 OVERRIDE_00183238 f_00183238__generated RIDER_DETAIL.constructor, 3;
        fake_audio_options PREV_AUDIO_OPTIONS s02 OVERRIDE_00195FF0 f_00195ff0__generated AUDIO_OPTIONS.constructor, 4;
        fake_rewards PREV_REWARDS s04 OVERRIDE_001D4BC8 f_001d4bc8__generated REWARDS_ROOM.constructor, 4;
        fake_uber PREV_UBER s02 OVERRIDE_00183A98 f_00183a98__generated UBER_TRICK.constructor, 3;
        fake_bio PREV_BIO s02 OVERRIDE_00190858 f_00190858__generated RIDER_BIO.constructor, 3;
        fake_request PREV_REQUEST s02 OVERRIDE_00196B90 f_00196b90__generated REQUEST_LINE.constructor, 4;
        fake_bragging PREV_BRAGGING s02 OVERRIDE_00192D00 f_00192d00__generated BRAGGING_RIGHTS.constructor, 2;
        fake_rules PREV_RULES s02 OVERRIDE_00191360 f_00191360__generated RULE_SELECT.constructor, 2;
        fake_options_game PREV_OPTIONS_GAME s02 OVERRIDE_00188EE8 f_00188ee8__generated OPTIONS_GAME.constructor, 2;
        fake_options_sound PREV_OPTIONS_SOUND s02 OVERRIDE_0018A258 f_0018a258__generated OPTIONS_SOUND.constructor, 2;
        fake_options_hud PREV_OPTIONS_HUD s02 OVERRIDE_0018C0E8 f_0018c0e8__generated OPTIONS_HUD.constructor, 2;
        fake_options_controller PREV_OPTIONS_CONTROLLER s02 OVERRIDE_0018C658 f_0018c658__generated OPTIONS_CONTROLLER.constructor, 2;
        fake_options_save PREV_OPTIONS_SAVE s02 OVERRIDE_0018D240 f_0018d240__generated OPTIONS_SAVE_LOAD.constructor, 2;
        fake_credits PREV_CREDITS s02 OVERRIDE_00185A18 f_00185a18__generated OPTIONS_CREDITS.constructor, 2;
        fake_device PREV_DEVICE s02 OVERRIDE_0018D7F0 f_0018d7f0__generated DEVICE_SELECT.constructor, 5;
        fake_profile PREV_PROFILE s02 OVERRIDE_0018ECA0 f_0018eca0__generated PROFILE_LOAD.constructor, 4;
        fake_buy_attrib PREV_BUY_ATTRIB s04 OVERRIDE_001F4728 f_001f4728__generated BUY_ATTRIB.constructor, 2;
        fake_lodge_detail PREV_LODGE_DETAIL s04 OVERRIDE_001F3FF8 f_001f3ff8__generated LODGE_RIDER_DETAIL.constructor, 2;
        fake_title PREV_TITLE s02 OVERRIDE_00194738 f_00194738__generated TITLE.constructor, 2;
        fake_mountain PREV_MOUNTAIN s04 OVERRIDE_001D2678 f_001d2678__generated MOUNTAIN_ROOM.constructor, 3;
        fake_career PREV_CAREER s04 OVERRIDE_001F54B0 f_001f54b0__generated CAREER_STATS.constructor, 2;
        fake_peak PREV_PEAK s04 OVERRIDE_001D3780 f_001d3780__generated PEAK_ROOM.constructor, 4;
        fake_trophy PREV_TROPHY s04 OVERRIDE_001D4268 f_001d4268__generated TROPHY_ROOM.constructor, 5;
        fake_posters PREV_POSTERS s04 OVERRIDE_001D1128 f_001d1128__generated GALLERY_POSTERS.constructor, 4;
        fake_cards PREV_CARDS s04 OVERRIDE_001D12C8 f_001d12c8__generated GALLERY_CARDS.constructor, 4;
        fake_art PREV_ART s04 OVERRIDE_001D1460 f_001d1460__generated GALLERY_ART.constructor, 4;
        fake_toys PREV_TOYS s04 OVERRIDE_001D1790 f_001d1790__generated GALLERY_TOYS.constructor, 4;
        fake_videos PREV_VIDEOS s04 OVERRIDE_001D15F8 f_001d15f8__generated GALLERY_VIDEOS.constructor, 4;
        fake_characters PREV_CHARACTERS s04 OVERRIDE_001D1928 f_001d1928__generated GALLERY_CHARACTERS.constructor, 4;
    }

    #[derive(Clone, Copy)]
    struct Case {
        state: u32,
        action: u64,
        online: u32,
        mode: i8,
        player: i8,
        multiplayer: u32,
        special: u64,
        unwind: u32,
    }

    impl Case {
        fn new(state: u32, action: u64) -> Self {
            Self {
                state,
                action,
                online: 0,
                mode: 0,
                player: 0,
                multiplayer: 0,
                special: 0,
                unwind: u32::MAX,
            }
        }
    }

    fn cases() -> Vec<Case> {
        let mut cases: Vec<_> = (0..=60).map(|state| Case::new(state, 0)).collect();
        cases.push(Case::new(u32::MAX, 0));
        for (state, actions) in [
            (0, &[1, 2, 0x1_0000_0000, 0x1_0000_0001][..]),
            (
                2,
                &[
                    5,
                    6,
                    9,
                    11,
                    22,
                    49,
                    50,
                    u64::MAX,
                    0x1_0000_0005,
                    0x1_0000_0000,
                ],
            ),
            (12, &[1, 2, 3, 4, 5, 7, 9, 10, u64::MAX, 0x1_0000_0001]),
            (13, &[5, 7, 9, 8, u64::MAX, 0x1_0000_0005]),
            (22, &[1, 0x1_0000_0000, u64::MAX]),
            (
                24,
                &[27, 28, 29, 30, 31, 32, 33, 34, 35, 36, 37, 0x1_0000_0022],
            ),
            (39, &[1, 2, 3, 4, 5, 6, 7, 8, 0x1_0000_0001]),
            (40, &[8, 9, 10, 11, 12, 13, 14, 15, 16, 0x1_0000_000a]),
            (43, &[0x1234_5678_89ab_cdef, u64::MAX]),
            (44, &[0x1234_5678_8000_ffff, 0xffff_ffff, 0x0001_0002]),
            (46, &[2, 3, 4, 5, 6, 7, 8, 9, 0x1_0000_0003]),
        ] {
            cases.extend(actions.iter().map(|&action| Case::new(state, action)));
        }
        for state in [32, 37, 38] {
            for action in [1, 2, 3, 0x1234_56ab, sx(0x8000_00fe), 0x1_0000_0000] {
                cases.push(Case::new(state, action));
            }
        }
        for state in [8, 9, 11, 19] {
            for mode in [-128, -1, 0, 1, 2, 3, 127] {
                let mut case = Case::new(state, 0);
                case.mode = mode;
                cases.push(case);
            }
        }
        for state in [9, 11] {
            let mut case = Case::new(state, 0);
            case.online = 1;
            cases.push(case);
            case.online = u32::MAX;
            cases.push(case);
            case.online = 0;
            for special in [1, 0x1_0000_0000] {
                case.special = special;
                cases.push(case);
            }
        }
        let mut online_menu = Case::new(12, 0);
        online_menu.online = 1;
        cases.push(online_menu);
        // Every early multiplayer check, post-interface mode switch, signed
        // player byte and second (live) multiplayer check in state 12.
        for (mode, player, multiplayer) in [
            (0, 1, 1),
            (0, -128, 0),
            (1, 127, 0),
            (2, 0, 0),
            (2, 0, 1),
            (2, 1, 0),
            (2, -1, 1),
            (2, 127, 0),
            (-128, 0, 0),
            (-1, 0, 0),
            (3, 0, 0),
            (127, 0, 0),
        ] {
            let mut case = Case::new(12, 0);
            case.mode = mode;
            case.player = player;
            case.multiplayer = multiplayer;
            cases.push(case);
        }
        // The longest paths can unwind at every call, not just allocation
        // and construction. Indices beyond a shorter path simply return.
        for state in [9, 39] {
            for unwind in 0..15 {
                let mut case = Case::new(state, 0);
                case.unwind = unwind;
                cases.push(case);
            }
        }
        for (state, action, calls) in [
            (0, 0, 4),
            (0, 1, 3),
            (2, 49, 3),
            (12, 0, 4),
            (24, 32, 2),
            (24, 34, 2),
            (39, 6, 4),
            (59, 0, 3),
        ] {
            for unwind in 0..calls {
                let mut case = Case::new(state, action);
                case.unwind = unwind;
                cases.push(case);
            }
        }
        cases
    }

    fn wide(r: &mut Rng, low: u32) -> u64 {
        ((r.next_u32() | 0x4000_0000) as u64) << 32 | low as u64
    }

    fn setup(c: &mut Cpu, seed: u32, case: Case) {
        difftest::elf_image(c);
        let mut r = fakes::machine(c, seed, (MAGIC as u64) << 32 ^ ENTRY as u64, 0);
        c.pc = ENTRY;
        for offset in (0x40000..0x50000).step_by(4) {
            c.bus.write32(DATA + offset, r.next_u32());
        }
        c.bus.write32(GATE, MAGIC);
        c.bus.write64(RESULT, 0xfeed_face_dead_beef);
        c.bus.write32(CALL_COUNT, 0);
        c.bus.write32(UNWIND_AT, case.unwind);
        let variant = seed % 4;
        let allocation = if variant == 1 {
            0
        } else {
            wide(&mut r, ALLOCATION)
        };
        let constructed = if variant == 2 {
            0
        } else {
            wide(&mut r, CONSTRUCTED)
        };
        c.bus.write64(ALLOCATION_RESULT, allocation);
        c.bus.write64(CONSTRUCTOR_RESULT, constructed);
        c.bus.write64(SPECIAL_EVENT_RESULT, case.special);
        let preferred = r.next_u32();
        c.bus
            .write64(PREFERRED_EVENT_RESULT, wide(&mut r, preferred));
        c.bus.write32(OWNER_AFTER_ALLOC, r.next_u32());
        c.bus.write8(
            PLAYER_AFTER_ALLOC,
            [0x80, 0xff, 0, 1, 0x7f][(seed / 4) as usize % 5],
        );
        c.bus.write8(MODE_AFTER_INTERFACE, case.mode as u8);
        c.bus.write8(PLAYER_AFTER_INTERFACE, case.player as u8);
        c.bus.write32(MULTIPLAYER_AFTER_INTERFACE, case.multiplayer);
        c.bus.write32(REWARD_MODE_AFTER_ALLOC, r.next_u32());
        c.bus.write64(LIBRARY_HANDLE, wide(&mut r, LIBRARY));
        c.bus.write64(RACE_HANDLE, wide(&mut r, RACE));
        c.bus.write64(PLAYER_HANDLE, wide(&mut r, PLAYER_INTERFACE));
        c.bus.write64(OPTION_HANDLE, wide(&mut r, OPTION_INTERFACE));
        c.bus.write32(THIS + OWNER, r.next_u32());
        c.bus.write32(
            THIS + BACKGROUND,
            if variant == 1 { 0 } else { BACKGROUND_STATE },
        );
        c.bus.write32(DESCRIPTOR + STATE_ID, case.state);
        c.bus.write8(DESCRIPTOR + PLAYER, case.player as u8);
        c.bus
            .write32(BACKGROUND_STATE + STATE_VTABLE, TRANSITION_VTABLE);
        c.bus.write32(RACE + INTERFACE_VTABLE, NEW_RACE_VTABLE);
        // These are actual class vtables and implementations of these slots,
        // not arbitrary function addresses with a convenient fake signature. The synthetic
        // image has hash words there, so the slots (delta 0 and the real target) are written.
        c.bus.write16(TRANSITION_VTABLE + BACKGROUND_FADE, 0);
        c.bus
            .write32(TRANSITION_VTABLE + BACKGROUND_FADE + 4, START_FADE);
        c.bus.write16(NEW_RACE_VTABLE + RACE_COMMIT, 0);
        c.bus
            .write32(NEW_RACE_VTABLE + RACE_COMMIT + 4, COMMIT_RACE);
        c.bus.write32(global(c, APP), APP_INITIAL);
        c.bus.write32(global(c, ONLINE), case.online);
        c.bus.write32(global(c, MULTIPLAYER), case.multiplayer);
        c.bus.write32(global(c, REWARD_MODE), r.next_u32());
        c.bus.write32(global(c, RACE_STARTED), r.next_u32());
        c.bus.write32(global(c, USE_PREFERRED_EVENT), r.next_u32());
        c.bus.write32(global(c, SELECT_EVENT), r.next_u32());
        c.bus.write32(global(c, SELECT_EVENT_PLAYER), r.next_u32());
        c.bus.write32(global(c, SELECT_EVENT_FILTER), r.next_u32());
        c.bus.write32(RACE_EVENT, r.next_u32());
        c.bus.write32(LODGE_PREFERRED_EVENT, r.next_u32());
        // Interface calls supply the actual mode, so hoisting its load fails.
        c.bus.write8(GAME_MODE, 0x7e);
        c.g[A0][0] = wide(&mut r, THIS);
        c.g[A1][0] = wide(&mut r, DESCRIPTOR);
        c.g[A2][0] = case.action;
        // Deliberately nonzero and noncanonical on every fixture. No incoming
        // fourth parameter may leak into CharEquip/DeviceSelect/room options.
        let incoming_a3 = r.next_u32();
        let incoming_t0 = r.next_u32();
        c.g[A3][0] = wide(&mut r, incoming_a3);
        c.g[T0][0] = wide(&mut r, incoming_t0);
    }

    fn result(c: &mut Cpu, body: GuestFn) {
        body(c);
        if c.pc == difftest::RA {
            c.bus.write64(RESULT, c.g[V0][0]);
        }
    }

    fn old(c: &mut Cpu) {
        result(c, ssx3_ee::s03::f_001a0830__generated);
    }

    fn native(c: &mut Cpu) {
        result(c, feui_custom_create_state_a);
    }

    // Every top-level state (including unsupported ids), every nested arm and
    // fall-through, signed mode/player bytes, online and multiplayer branches,
    // null/present background, zero allocations and constructor answers, wide
    // pointer/action/results, extended arguments, mutable live fields and all
    // longest-path unwind positions. Require every one of the generated
    // dispatcher's 131 call instructions, including its distinct equal arms.
    #[test]
    fn feui_custom_create_state_boundary() {
        install_fakes();
        SEEN_RETURNS.with(|seen| seen.borrow_mut().clear());
        let cases = cases();
        fakes::boundary(old, native, cases.len() as u32 * 4, &|c, seed| {
            setup(c, seed, cases[(seed / 4) as usize]);
        });
        let expected = [
            0x001a08c0, 0x001a08e8, 0x001a08f0, 0x001a0908, 0x001a0920, 0x001a092c, 0x001a093c,
            0x001a0954, 0x001a0964, 0x001a099c, 0x001a09ac, 0x001a09bc, 0x001a09dc, 0x001a09e8,
            0x001a09f8, 0x001a0a10, 0x001a0a1c, 0x001a0a70, 0x001a0a7c, 0x001a0a84, 0x001a0a90,
            0x001a0ae8, 0x001a0af8, 0x001a0b0c, 0x001a0b18, 0x001a0b24, 0x001a0b44, 0x001a0b60,
            0x001a0b98, 0x001a0ba8, 0x001a0bfc, 0x001a0c08, 0x001a0c2c, 0x001a0c38, 0x001a0c88,
            0x001a0c98, 0x001a0cc8, 0x001a0cd8, 0x001a0cfc, 0x001a0d08, 0x001a0d38, 0x001a0d48,
            0x001a0d68, 0x001a0d80, 0x001a0da0, 0x001a0db0, 0x001a0dd0, 0x001a0de4, 0x001a0e34,
            0x001a0e48, 0x001a0e58, 0x001a0e64, 0x001a0ea0, 0x001a0eac, 0x001a0ecc, 0x001a0ed8,
            0x001a0f20, 0x001a0f2c, 0x001a0f4c, 0x001a0f58, 0x001a0f78, 0x001a0f84, 0x001a0fa4,
            0x001a0fb0, 0x001a0fd8, 0x001a0fe4, 0x001a1004, 0x001a1010, 0x001a1038, 0x001a1098,
            0x001a10c4, 0x001a10ec, 0x001a1104, 0x001a1120, 0x001a1134, 0x001a1144, 0x001a1150,
            0x001a1184, 0x001a1194, 0x001a11c8, 0x001a11d4, 0x001a11dc, 0x001a11e8, 0x001a11f0,
            0x001a11fc, 0x001a120c, 0x001a1218, 0x001a1224, 0x001a1248, 0x001a1264, 0x001a126c,
            0x001a1278, 0x001a1298, 0x001a12c4, 0x001a12dc, 0x001a12fc, 0x001a1308, 0x001a1328,
            0x001a1334, 0x001a1354, 0x001a1368, 0x001a1378, 0x001a1384, 0x001a139c, 0x001a13a8,
            0x001a13f0, 0x001a1404, 0x001a1424, 0x001a1434, 0x001a1454, 0x001a1464, 0x001a1484,
            0x001a1490, 0x001a14b0, 0x001a14c0, 0x001a14e0, 0x001a14f4, 0x001a1514, 0x001a152c,
            0x001a1574, 0x001a1588, 0x001a15a8, 0x001a15bc, 0x001a15dc, 0x001a15f0, 0x001a1610,
            0x001a1624, 0x001a1644, 0x001a1658, 0x001a1678, 0x001a168c,
        ];
        // Only the old side makes the dispatcher's calls: record and replay run the typed side
        // alone.
        if !crate::difftest::vectors::replay() {
            SEEN_RETURNS.with(|seen| {
                let seen = seen.borrow();
                let missing: Vec<_> = expected
                    .into_iter()
                    .filter(|ret| !seen.contains(ret))
                    .collect();
                assert!(missing.is_empty(), "uncovered factory calls: {missing:x?}");
            });
        }
    }
}
