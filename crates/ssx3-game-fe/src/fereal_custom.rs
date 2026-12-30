//! FE custom UI construction and actions.

use crate::abi;
use crate::call::{JOB_RA, Unwound, call_ptr};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::{A0, GP, RA, V0};
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;

mod custom {
    pub const OWNER: u32 = 0;
    pub const VTABLE: u32 = 4;
    pub const PREVIOUS_CODE: u32 = 0x0c;
    pub const STATE: u32 = 0x10;
}

mod state {
    pub const VTABLE: u32 = 8;
    pub const CODE: u32 = 0x0c;
    pub const USER: u32 = 0x44;
    pub const SCREEN: u32 = 0x48;
    pub const BACK_SCREEN: u32 = 0x4c;
}

const CUSTOM_VTABLE: u32 = 0x0046_d810;
const TRANSITION_VTABLE: u32 = 0x0046_bb88;
const INIT_SLOT: u32 = 0x20;
const OWNER_STATE_STACK: u32 = 0x18;
const ALLOCATE: u32 = 0x0031_7d70;
const TRANSITION_NAME: u32 = 0x0046_0b90;
const UI_CTOR: u32 = 0x0039_e2a0;
const PUSH_EXPLICIT: u32 = 0x0039_f238;
const GET_BACKEND: u32 = 0x0014_dc80;
const GET_INTERFACE: u32 = 0x0014_dd58;
const GAME_PATH: u32 = 0x0053_5c11;
const ONLINE_MODE: u32 = 0x1680;
const IN_LODGE: u32 = 0x1718;
const EVENT_SELECT_ACTIVE: u32 = 0x0b58;
const EVENT_SELECT_MODE: u32 = 0x0b5c;
const APP: u32 = 0x0848;
const MODULE_CTOR: u32 = 0x0023_2720;
const SET_NEXT_MODULE: u32 = 0x0031_6ef8;
const MODULE_NAME: u32 = 0x0045_ce60;

// Only replace arguments the caller actually assigns. In particular, constructor calls
// inherit the preceding callee's volatile arguments, and handles/results retain all 64 bits.
fn call(c: &mut Cpu, target: u32, args: &[u64]) -> Result<u64, Unwound> {
    assert!(args.len() <= 4);
    for (i, &value) in args.iter().enumerate() {
        c.g[A0 + i][0] = value;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

pub fn feui_custom_ctor(c: &mut Cpu, this: u64, owner: u64) -> Result<u64, Unwound> {
    let object = this as u32;
    c.sw(object.wrapping_add(custom::OWNER), owner);
    c.sw(object.wrapping_add(custom::STATE), 0);
    c.sw(object.wrapping_add(custom::VTABLE), CUSTOM_VTABLE as u64);
    let transition = call(c, ALLOCATE, &[0x50, TRANSITION_NAME as u64, 0, 0])?;
    let owner = c.lw(object.wrapping_add(custom::OWNER));
    call(c, UI_CTOR, &[transition, owner])?;
    let transition_address = transition as u32;
    c.sw(transition_address.wrapping_add(state::SCREEN), 0);
    c.sw(transition_address.wrapping_add(state::BACK_SCREEN), 0);
    c.sw(
        transition_address.wrapping_add(state::VTABLE),
        TRANSITION_VTABLE as u64,
    );
    c.sw(object.wrapping_add(custom::STATE), transition);
    if transition != 0 {
        let delta = c.lh(TRANSITION_VTABLE + INIT_SLOT) as u32;
        let init = c.lw(TRANSITION_VTABLE + INIT_SLOT + 4) as u32;
        call(c, init, &[sx(transition_address.wrapping_add(delta))])?;
        let owner = c.lw(object.wrapping_add(custom::OWNER)) as u32;
        let current = c.lw(object.wrapping_add(custom::STATE));
        call(
            c,
            PUSH_EXPLICIT,
            &[sx(owner.wrapping_add(OWNER_STATE_STACK)), current],
        )?;
    }
    Ok(this)
}

#[derive(Clone, Copy)]
struct StateConstructor {
    size: u32,
    name: u32,
    target: u32,
}

const ONLINE_MENU: StateConstructor = StateConstructor {
    size: 0x6d0,
    name: 0x0045_ff28,
    target: 0x001b_fbb8,
};
const MAIN_MENU: StateConstructor = StateConstructor {
    size: 0x58,
    name: 0x0046_0ba8,
    target: 0x0019_4a60,
};
const CHAR_SETUP: StateConstructor = StateConstructor {
    size: 0x50,
    name: 0x0046_0c08,
    target: 0x0018_28c0,
};
const MODE_SELECT: StateConstructor = StateConstructor {
    size: 0x90,
    name: 0x0046_0bc0,
    target: 0x0018_1090,
};
const LODGE_MENU: StateConstructor = StateConstructor {
    size: 0x58,
    name: 0x0046_1188,
    target: 0x001f_3700,
};
const LODGE_EQUIPMENT: StateConstructor = StateConstructor {
    size: 0x4c,
    name: 0x0046_0dd8,
    target: 0x001f_3ff8,
};
const CHAR_EQUIPMENT: StateConstructor = StateConstructor {
    size: 0x54,
    name: 0x0046_0c68,
    target: 0x0018_3238,
};
const AUDIO_OPTIONS: StateConstructor = StateConstructor {
    size: 0x80,
    name: 0x0046_0650,
    target: 0x0019_5ff0,
};
const EVENT_SELECT: StateConstructor = StateConstructor {
    size: 0x33c,
    name: 0x0046_0c38,
    target: 0x0018_6610,
};
const OPTIONS: StateConstructor = StateConstructor {
    size: 0x4c,
    name: 0x0046_0d60,
    target: 0x0018_d240,
};
const TRANSITION: StateConstructor = StateConstructor {
    size: 0x54,
    name: 0x0046_1198,
    target: 0x0018_87a0,
};
const ONLINE_WORLD: StateConstructor = StateConstructor {
    size: 0x6d0,
    name: 0x0046_11a8,
    target: 0x001c_1c50,
};
const TITLE: StateConstructor = StateConstructor {
    size: 0x4c,
    name: 0x0045_e290,
    target: 0x0019_4738,
};
const MOUNTAIN_ROOM: StateConstructor = StateConstructor {
    size: 0xc8,
    name: 0x0046_0df8,
    target: 0x001d_2678,
};
const PEAK_ROOM: StateConstructor = StateConstructor {
    size: 0xe4,
    name: 0x0046_0e28,
    target: 0x001d_3780,
};
const SELECT_MULTIPLAYER: StateConstructor = StateConstructor {
    size: 0x50,
    name: 0x0046_0c80,
    target: 0x001d_4bc8,
};

enum ConstructorArguments {
    Owner,
    User,
    FixedUser(u64),
    UserAndLodge,
    UserAndChoice(u64),
}

fn construct(
    c: &mut Cpu,
    this: u32,
    descriptor: u32,
    globals: u32,
    constructor: StateConstructor,
    arguments: ConstructorArguments,
) -> Result<u64, Unwound> {
    let allocation = call(
        c,
        ALLOCATE,
        &[constructor.size as u64, constructor.name as u64, 0, 0],
    )?;
    let owner = c.lw(this.wrapping_add(custom::OWNER));
    match arguments {
        ConstructorArguments::Owner => call(c, constructor.target, &[allocation, owner]),
        ConstructorArguments::FixedUser(user) => {
            call(c, constructor.target, &[allocation, owner, user])
        }
        ConstructorArguments::User => {
            let user = c.lb(descriptor.wrapping_add(state::USER));
            call(c, constructor.target, &[allocation, owner, user])
        }
        ConstructorArguments::UserAndLodge => {
            let user = c.lb(descriptor.wrapping_add(state::USER));
            let lodge = c.lw(globals.wrapping_sub(IN_LODGE));
            call(c, constructor.target, &[allocation, owner, user, lodge])
        }
        ConstructorArguments::UserAndChoice(choice) => {
            let user = c.lb(descriptor.wrapping_add(state::USER));
            call(c, constructor.target, &[allocation, owner, user, choice])
        }
    }
}

enum PathQuery {
    MainMenu,
    PreviousMenu,
    CharacterSetup,
}

fn game_path(c: &mut Cpu, query: PathQuery) -> Result<i8, Unwound> {
    // The legacy boundary exposes the jump-table word in a0, even though GetInstance
    // ignores it. Case 9 also sets a1 before its mode branch; 8/19 preserve a1.
    // Keep that setup in the call bridge, not as native dispatcher control flow.
    let backend = match query {
        PathQuery::MainMenu => call(c, GET_BACKEND, &[0x001a_1948])?,
        PathQuery::PreviousMenu => call(c, GET_BACKEND, &[0x001a_170c, 0x0046_0000])?,
        PathQuery::CharacterSetup => call(c, GET_BACKEND, &[0x001a_182c])?,
    };
    // GetInterface's id-zero targets reach 001448d8: its cached path leaves a3
    // untouched; its allocation path replaces a3 with zero before the allocator.
    // Neither consumes incoming a3, but either can return it or a callee clobber.
    call(c, GET_INTERFACE, &[backend, 0])?;
    Ok(c.lb(GAME_PATH) as i8)
}

fn previous_state(c: &mut Cpu, this: u32, descriptor: u32, globals: u32) -> Result<u64, Unwound> {
    use ConstructorArguments::{Owner, User};
    match c.lw(this.wrapping_add(custom::PREVIOUS_CODE)) as u32 {
        24 => construct(c, this, descriptor, globals, OPTIONS, Owner),
        9 => construct(c, this, descriptor, globals, MODE_SELECT, User),
        39 => construct(c, this, descriptor, globals, LODGE_MENU, Owner),
        _ => Ok(0),
    }
}

/// Chooses the previous front-end state. The action value is a whole register: the
/// case-33 comparisons, case-45 forwarding and case-47 boolean all use its upper word.
pub fn feui_custom_v05(
    c: &mut Cpu,
    this: u32,
    descriptor: u32,
    action: u64,
    globals: u32,
) -> Result<u64, Unwound> {
    use ConstructorArguments::{FixedUser, Owner, User, UserAndChoice, UserAndLodge};
    match c.lw(descriptor.wrapping_add(state::CODE)) as u32 {
        9 => {
            if c.lw(globals.wrapping_sub(ONLINE_MODE)) == 1 {
                return construct(c, this, descriptor, globals, ONLINE_MENU, Owner);
            }
            match game_path(c, PathQuery::PreviousMenu)? {
                0 | 1 => construct(c, this, descriptor, globals, MAIN_MENU, Owner),
                2 if c.lb(descriptor.wrapping_add(state::USER)) == 1 => {
                    construct(c, this, descriptor, globals, CHAR_SETUP, FixedUser(0))
                }
                2 => construct(c, this, descriptor, globals, MAIN_MENU, Owner),
                _ => Ok(0),
            }
        }
        23 => construct(c, this, descriptor, globals, MODE_SELECT, FixedUser(1)),
        13 | 14 | 16 => {
            if c.lw(globals.wrapping_sub(IN_LODGE)) != 0 {
                construct(c, this, descriptor, globals, LODGE_MENU, Owner)
            } else {
                construct(c, this, descriptor, globals, CHAR_SETUP, User)
            }
        }
        15 | 18 | 46 => {
            if c.lw(globals.wrapping_sub(IN_LODGE)) != 0 {
                construct(c, this, descriptor, globals, LODGE_EQUIPMENT, Owner)
            } else {
                construct(c, this, descriptor, globals, CHAR_EQUIPMENT, User)
            }
        }
        17 => construct(c, this, descriptor, globals, AUDIO_OPTIONS, UserAndLodge),
        19 => match game_path(c, PathQuery::CharacterSetup)? {
            0 | 1 => construct(c, this, descriptor, globals, CHAR_SETUP, FixedUser(0)),
            2 => construct(c, this, descriptor, globals, CHAR_SETUP, FixedUser(1)),
            _ => Ok(0),
        },
        code @ (20 | 21) => {
            c.sw(globals.wrapping_sub(EVENT_SELECT_ACTIVE), 1);
            c.sw(globals.wrapping_sub(EVENT_SELECT_MODE), 0);
            let result = construct(c, this, descriptor, globals, EVENT_SELECT, FixedUser(0))?;
            if code == 20 {
                c.sb((result as u32).wrapping_add(state::USER), 0);
            }
            Ok(result)
        }
        12 => construct(c, this, descriptor, globals, MODE_SELECT, User),
        8 => {
            if (0..3).contains(&game_path(c, PathQuery::MainMenu)?) {
                construct(c, this, descriptor, globals, MAIN_MENU, Owner)
            } else {
                previous_state(c, this, descriptor, globals)
            }
        }
        5 | 11 | 22 => construct(c, this, descriptor, globals, MAIN_MENU, Owner),
        35 => previous_state(c, this, descriptor, globals),
        28..=32 | 36..=38 => construct(c, this, descriptor, globals, TRANSITION, FixedUser(0)),
        33 => match action {
            0 => {
                if c.lw(this.wrapping_add(custom::PREVIOUS_CODE)) == 34 {
                    construct(c, this, descriptor, globals, TRANSITION, FixedUser(0))
                } else {
                    construct(c, this, descriptor, globals, OPTIONS, Owner)
                }
            }
            1 => {
                let allocation = call(c, ALLOCATE, &[8, MODULE_NAME as u64, 0x100, 0])?;
                let module = call(c, MODULE_CTOR, &[allocation])?;
                let app = c.lw(globals.wrapping_sub(APP));
                call(c, SET_NEXT_MODULE, &[app, module])?;
                Ok(0)
            }
            2 if c.lw(globals.wrapping_sub(ONLINE_MODE)) == 1 => {
                construct(c, this, descriptor, globals, ONLINE_WORLD, Owner)
            }
            _ => Ok(0),
        },
        2 | 39 => construct(c, this, descriptor, globals, TITLE, Owner),
        40 | 41 => construct(c, this, descriptor, globals, LODGE_MENU, Owner),
        43 => {
            if c.lw(globals.wrapping_sub(IN_LODGE)) != 0 {
                construct(c, this, descriptor, globals, LODGE_EQUIPMENT, Owner)
            } else {
                construct(c, this, descriptor, globals, CHAR_SETUP, User)
            }
        }
        42 => construct(c, this, descriptor, globals, LODGE_EQUIPMENT, Owner),
        44 => construct(c, this, descriptor, globals, MOUNTAIN_ROOM, User),
        45 => construct(
            c,
            this,
            descriptor,
            globals,
            PEAK_ROOM,
            UserAndChoice(action),
        ),
        47 => construct(
            c,
            this,
            descriptor,
            globals,
            SELECT_MULTIPLAYER,
            UserAndChoice((action != 0) as u64),
        ),
        _ => Ok(0),
    }
}

fn feui_custom_ctor_a(c: &mut Cpu) {
    let this = abi::arg64(c, 0);
    let owner = abi::arg64(c, 1);
    let ra = c.g[RA][0];
    if let Ok(result) = feui_custom_ctor(c, this, owner) {
        c.g[V0][0] = result;
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

fn feui_custom_v05_a(c: &mut Cpu) {
    let this = abi::arg(c, 0);
    let descriptor = abi::arg(c, 1);
    let action = abi::arg64(c, 2);
    let globals = abi::r32(c, GP);
    let ra = c.g[RA][0];
    if let Ok(result) = feui_custom_v05(c, this, descriptor, action, globals) {
        c.g[V0][0] = result;
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

/// FEUICustom_ctor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_feui_custom_ctor_a(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x001a0720;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(feui_custom_ctor_a)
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
        let this = ssx3_ee_rt::cpu::sx(x0);
        let owner = ssx3_ee_rt::cpu::sx(x1);
        let ra = c.g[RA][0];
        if let Ok(result) = feui_custom_ctor(c, this, owner) {
            c.g[V0][0] = result;
            c.g[RA][0] = ra;
            abi::ret(c);
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x001a_0720, feui_custom_ctor_a, "FEUICustom_ctor"),
    (0x001a_16c0, feui_custom_v05_a, "FEUICustom_v05"),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng};
    use ssx3_ee_rt::cpu::reg::{A1, A2, A3, T0, T1, T2, T3};

    const GATE: u32 = DATA + 0x3f024;
    const MAGIC: u32 = 0x6e11_000a;
    const OBJECT: u32 = DATA + 0x50000;
    const TRANSITION: u32 = DATA + 0x50400;
    const REPOINTED_STATE: u32 = DATA + 0x50800;
    const FIRST_OWNER: u32 = DATA + 0x50c00;
    const ALLOCATOR_OWNER: u32 = DATA + 0x51000;
    const BASE_OWNER: u32 = DATA + 0x51400;
    const INIT_OWNER: u32 = DATA + 0x51800;
    const DESCRIPTOR: u32 = DATA + 0x51c00;
    const CONTROL: u32 = DATA + 0x52000;
    const ALLOCATION_RESULT: u32 = CONTROL;
    const MUTATE: u32 = CONTROL + 8;
    const INIT_TARGET: u32 = CONTROL + 12;
    const INIT_DELTA: u32 = CONTROL + 16;
    const UNWIND_INDEX: u32 = CONTROL + 20;
    const CALL_COUNT: u32 = CONTROL + 24;
    const ACTION_TEST: u32 = CONTROL + 28;
    const CONSTRUCTOR_RESULT: u32 = CONTROL + 32;
    const BACKEND_RESULT: u32 = CONTROL + 40;
    const PATH_AFTER_INTERFACE: u32 = CONTROL + 48;
    const USER_AFTER_ALLOCATION: u32 = CONTROL + 52;
    const LODGE_AFTER_ALLOCATION: u32 = CONTROL + 56;
    const PREVIOUS_AFTER_INTERFACE: u32 = CONTROL + 60;
    const USER_AFTER_INTERFACE: u32 = CONTROL + 64;
    const PRESERVE_BACKEND_A3: u32 = CONTROL + 68;
    const JOURNAL: u32 = DATA + 0x53000;
    const RESULT: u32 = DATA + 0x55000;
    const TRANSITION_INIT: u32 = 0x0019_4588;
    const BACKGROUND_INIT: u32 = 0x0019_4528;

    fn fake(c: &mut Cpu, target: u32, arguments: usize) {
        let index = c.bus.read32(CALL_COUNT);
        c.bus.write32(CALL_COUNT, index + 1);
        let record = JOURNAL + index * 0x80;
        c.bus.write32(record, target);
        let args = [A0, A1, A2, A3].map(|reg| c.g[reg][0]);
        for (i, &value) in args.iter().take(arguments).enumerate() {
            c.bus.write64(record + 8 + 8 * i as u32, value);
        }
        for (i, offset) in [custom::OWNER, custom::VTABLE, custom::STATE]
            .into_iter()
            .enumerate()
        {
            let value = c.bus.read32(OBJECT + offset);
            c.bus.write32(record + 0x28 + 4 * i as u32, value);
        }
        let allocation = c.bus.read64(ALLOCATION_RESULT) as u32;
        for (i, offset) in [state::VTABLE, state::SCREEN, state::BACK_SCREEN]
            .into_iter()
            .enumerate()
        {
            let value = c.bus.read32(allocation.wrapping_add(offset));
            c.bus.write32(record + 0x34 + 4 * i as u32, value);
        }
        for (i, address) in [
            GAME_GP - EVENT_SELECT_ACTIVE,
            GAME_GP - EVENT_SELECT_MODE,
            GAME_GP - IN_LODGE,
            GAME_GP - APP,
            OBJECT + custom::PREVIOUS_CODE,
        ]
        .into_iter()
        .enumerate()
        {
            let value = c.bus.read32(address);
            c.bus.write32(record + 0x40 + 4 * i as u32, value);
        }
        let user = c.bus.read8(DESCRIPTOR + state::USER);
        c.bus.write8(record + 0x54, user);
        // These arities come from the generated entries: allocation takes four words,
        // UI construction and push take two, and both actual Init implementations take one.
        // Preserve the supplied-argument RAM journal; mask only unconsumed log registers.
        for reg in A0 + arguments..=A3 {
            c.g[reg][0] = 0;
        }
        fakes::fake_call(c, target);
        for (i, &value) in args.iter().enumerate() {
            c.g[A0 + i][0] = value;
        }
        let mutate = c.bus.read32(MUTATE) != 0;
        let action_test = c.bus.read32(ACTION_TEST) != 0;
        if target == ALLOCATE {
            c.g[V0][0] = c.bus.read64(ALLOCATION_RESULT);
            if mutate {
                c.bus.write32(OBJECT + custom::OWNER, ALLOCATOR_OWNER);
                if action_test {
                    let user = c.bus.read32(USER_AFTER_ALLOCATION);
                    let lodge = c.bus.read32(LODGE_AFTER_ALLOCATION);
                    c.bus.write8(DESCRIPTOR + state::USER, user as u8);
                    c.bus.write32(GAME_GP - IN_LODGE, lodge);
                    c.bus.write32(OBJECT + custom::PREVIOUS_CODE, 0x1234);
                    c.bus.write32(DESCRIPTOR + state::CODE, 0xffff_ffff);
                }
            }
        } else if target == GET_BACKEND {
            c.g[V0][0] = c.bus.read64(BACKEND_RESULT);
        } else if target == GET_INTERFACE {
            let path = c.bus.read32(PATH_AFTER_INTERFACE);
            c.bus.write8(GAME_PATH, path as u8);
            if mutate {
                let previous = c.bus.read32(PREVIOUS_AFTER_INTERFACE);
                let user = c.bus.read32(USER_AFTER_INTERFACE);
                c.bus.write32(OBJECT + custom::PREVIOUS_CODE, previous);
                c.bus.write32(OBJECT + custom::OWNER, BASE_OWNER);
                c.bus.write8(DESCRIPTOR + state::USER, user as u8);
            }
        } else if target == UI_CTOR && mutate {
            c.bus.write32(OBJECT + custom::OWNER, BASE_OWNER);
            c.bus
                .write32(allocation.wrapping_add(state::VTABLE), 0xdead_beef);
            c.bus
                .write32(allocation.wrapping_add(state::SCREEN), 0x1234_5678);
            c.bus
                .write32(allocation.wrapping_add(state::BACK_SCREEN), 0x8765_4321);
            let init = c.bus.read32(INIT_TARGET);
            let delta = c.bus.read32(INIT_DELTA);
            c.bus.write16(TRANSITION_VTABLE + INIT_SLOT, delta as u16);
            c.bus.write32(TRANSITION_VTABLE + INIT_SLOT + 4, init);
        } else if matches!(target, TRANSITION_INIT | BACKGROUND_INIT) && mutate {
            c.bus.write32(OBJECT + custom::OWNER, INIT_OWNER);
            c.bus.write32(OBJECT + custom::STATE, REPOINTED_STATE);
        } else if action_test {
            c.g[V0][0] = c.bus.read64(CONSTRUCTOR_RESULT);
            if target == MODULE_CTOR && mutate {
                c.bus.write32(GAME_GP - APP, INIT_OWNER);
            }
        }
        for (i, reg) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().enumerate() {
            c.g[reg][0] = fakes::mix((target as u64) << 16 ^ index as u64 ^ i as u64);
        }
        for reg in 12..16 {
            c.f[reg] = fakes::mix(target as u64 ^ index as u64 ^ reg as u64) as u32;
        }
        if matches!(target, GET_BACKEND | GET_INTERFACE) && c.bus.read32(PRESERVE_BACKEND_A3) != 0 {
            c.g[A3][0] = args[3];
        }
        if index == c.bus.read32(UNWIND_INDEX) {
            c.pc = 0xdead_110a;
        }
    }

    macro_rules! fakes {
        ($(($name:ident, $previous:ident, $shard:ident, $slot:ident, $old:ident,
            $target:expr, $arguments:expr)),* $(,)?) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fall_back(c);
                    }
                    fake(c, $target, $arguments);
                }
            )*
            fn arm(c: &mut Cpu) {
                $(hook(ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)), $name);)*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    fakes!(
        (
            allocate,
            PREV_ALLOCATE,
            s10,
            OVERRIDE_00317D70,
            f_00317d70__generated,
            ALLOCATE,
            4
        ),
        (
            ui_ctor,
            PREV_UI_CTOR,
            s13,
            OVERRIDE_0039E2A0,
            f_0039e2a0__generated,
            UI_CTOR,
            2
        ),
        (
            push,
            PREV_PUSH,
            s13,
            OVERRIDE_0039F238,
            f_0039f238__generated,
            PUSH_EXPLICIT,
            2
        ),
        (
            transition_init,
            PREV_TRANSITION_INIT,
            s02,
            OVERRIDE_00194588,
            f_00194588__generated,
            TRANSITION_INIT,
            1
        ),
        (
            background_init,
            PREV_BACKGROUND_INIT,
            s02,
            OVERRIDE_00194528,
            f_00194528__generated,
            BACKGROUND_INIT,
            1
        ),
        (
            get_backend,
            PREV_GET_BACKEND,
            s01,
            OVERRIDE_0014DC80,
            f_0014dc80__generated,
            GET_BACKEND,
            0
        ),
        (
            get_interface,
            PREV_GET_INTERFACE,
            s01,
            OVERRIDE_0014DD58,
            f_0014dd58__generated,
            GET_INTERFACE,
            2
        ),
        (
            online_menu,
            PREV_ONLINE_MENU,
            s03,
            OVERRIDE_001BFBB8,
            f_001bfbb8__generated,
            ONLINE_MENU.target,
            2
        ),
        (
            main_menu,
            PREV_MAIN_MENU,
            s02,
            OVERRIDE_00194A60,
            f_00194a60__generated,
            MAIN_MENU.target,
            2
        ),
        (
            char_setup,
            PREV_CHAR_SETUP,
            s02,
            OVERRIDE_001828C0,
            f_001828c0__generated,
            CHAR_SETUP.target,
            3
        ),
        (
            mode_select,
            PREV_MODE_SELECT,
            s02,
            OVERRIDE_00181090,
            f_00181090__generated,
            MODE_SELECT.target,
            3
        ),
        (
            lodge_menu,
            PREV_LODGE_MENU,
            s04,
            OVERRIDE_001F3700,
            f_001f3700__generated,
            LODGE_MENU.target,
            2
        ),
        (
            lodge_equipment,
            PREV_LODGE_EQUIPMENT,
            s04,
            OVERRIDE_001F3FF8,
            f_001f3ff8__generated,
            LODGE_EQUIPMENT.target,
            2
        ),
        (
            char_equipment,
            PREV_CHAR_EQUIPMENT,
            s02,
            OVERRIDE_00183238,
            f_00183238__generated,
            CHAR_EQUIPMENT.target,
            3
        ),
        (
            audio_options,
            PREV_AUDIO_OPTIONS,
            s02,
            OVERRIDE_00195FF0,
            f_00195ff0__generated,
            AUDIO_OPTIONS.target,
            4
        ),
        (
            event_select,
            PREV_EVENT_SELECT,
            s02,
            OVERRIDE_00186610,
            f_00186610__generated,
            EVENT_SELECT.target,
            3
        ),
        (
            options,
            PREV_OPTIONS,
            s02,
            OVERRIDE_0018D240,
            f_0018d240__generated,
            OPTIONS.target,
            2
        ),
        (
            transition,
            PREV_TRANSITION,
            s02,
            OVERRIDE_001887A0,
            f_001887a0__generated,
            super::TRANSITION.target,
            3
        ),
        (
            online_world,
            PREV_ONLINE_WORLD,
            s03,
            OVERRIDE_001C1C50,
            f_001c1c50__generated,
            ONLINE_WORLD.target,
            2
        ),
        (
            title,
            PREV_TITLE,
            s02,
            OVERRIDE_00194738,
            f_00194738__generated,
            TITLE.target,
            2
        ),
        (
            mountain_room,
            PREV_MOUNTAIN_ROOM,
            s04,
            OVERRIDE_001D2678,
            f_001d2678__generated,
            MOUNTAIN_ROOM.target,
            3
        ),
        (
            peak_room,
            PREV_PEAK_ROOM,
            s04,
            OVERRIDE_001D3780,
            f_001d3780__generated,
            PEAK_ROOM.target,
            4
        ),
        (
            select_multiplayer,
            PREV_SELECT_MULTIPLAYER,
            s04,
            OVERRIDE_001D4BC8,
            f_001d4bc8__generated,
            SELECT_MULTIPLAYER.target,
            4
        ),
        (
            module_ctor,
            PREV_MODULE_CTOR,
            s06,
            OVERRIDE_00232720,
            f_00232720__generated,
            MODULE_CTOR,
            1
        ),
        (
            set_next_module,
            PREV_SET_NEXT_MODULE,
            s10,
            OVERRIDE_00316EF8,
            f_00316ef8__generated,
            SET_NEXT_MODULE,
            2
        ),
    );

    fn setup(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        crate::difftest::elf_image(c);
        let mut r = fakes::machine(c, seed, 0x6e11_000a_0000_0000 ^ entry as u64, 0);
        arm(c);
        c.pc = entry;
        for address in [OBJECT, TRANSITION, REPOINTED_STATE, DESCRIPTOR] {
            for offset in 0..0x100 {
                c.bus.write8(address + offset, r.next_u32() as u8);
            }
        }
        c.bus.write32(CALL_COUNT, 0);
        c.bus.write32(ACTION_TEST, 0);
        c.bus.write32(PRESERVE_BACKEND_A3, 0);
        c.bus.write32(MUTATE, seed / 4 % 2);
        c.bus.write32(
            INIT_TARGET,
            if seed / 8 % 2 == 0 {
                TRANSITION_INIT
            } else {
                BACKGROUND_INIT
            },
        );
        c.bus
            .write32(INIT_DELTA, [0, 0x10, (-0x10i32) as u32][seed as usize % 3]);
        c.bus.write32(
            UNWIND_INDEX,
            [u32::MAX, 0, 1, 2, 3][(seed / 16 % 5) as usize],
        );
        c.g[A0][0] = (r.next_u32() as u64) << 32 | OBJECT as u64;
        c.g[A1][0] = (r.next_u32() as u64) << 32 | FIRST_OWNER as u64;
        c.bus.write64(
            ALLOCATION_RESULT,
            match seed % 4 {
                0 => 0,
                1 => TRANSITION as u64,
                2 => 0xdead_beef_0000_0000 | TRANSITION as u64,
                _ => 0x1234_5678_0000_0000,
            },
        );
        r
    }

    fn capture(c: &mut Cpu) {
        c.bus.write64(RESULT, c.g[V0][0]);
        // Continuation-only ABI state is checked without pretending these are callee inputs.
        for (i, reg) in [A3, T0, T1, T2, T3].into_iter().enumerate() {
            c.bus.write64(RESULT + 8 + 8 * i as u32, c.g[reg][0]);
        }
        for reg in 12..16 {
            c.bus
                .write32(RESULT + 0x30 + 4 * (reg - 12) as u32, c.f[reg]);
        }
    }

    fn new_ctor(c: &mut Cpu) {
        feui_custom_ctor_a(c);
        capture(c);
    }

    // Null, ordinary, wide and high-only allocation results; live owner and state reads;
    // both real Init targets and signed this adjustments; every call's unwind continuation.
    // Mutating fakes overwrite the vtable/screens before the constructor's required stores
    // and repoint both push arguments. The return and continuation ABI retain full words.
    #[test]
    fn feui_custom_ctor_boundary() {
        fakes::boundary(new_ctor, 80, &|c, seed| {
            setup(c, seed, 0x001a_0720);
            // The real transition vtable's Init slot (delta 0, `TRANSITION_INIT`), written here:
            // the synthetic image has hash words there.
            c.bus.write16(TRANSITION_VTABLE + INIT_SLOT, 0);
            c.bus
                .write32(TRANSITION_VTABLE + INIT_SLOT + 4, TRANSITION_INIT);
        });
    }

    #[derive(Clone, Copy)]
    struct ActionCase {
        code: u32,
        previous: u32,
        path: i8,
        mode: u32,
        lodge: u32,
        user: i8,
        action: u64,
        mutate: bool,
        preserve_backend_a3: bool,
        unwind: u32,
    }

    impl ActionCase {
        fn new(code: u32) -> Self {
            Self {
                code,
                previous: 0,
                path: 0,
                mode: 0,
                lodge: 0,
                user: 0,
                action: 0,
                mutate: true,
                preserve_backend_a3: false,
                unwind: u32::MAX,
            }
        }
    }

    fn action_cases() -> Vec<ActionCase> {
        let mut cases: Vec<_> = (0..=49).map(ActionCase::new).collect();
        cases.extend([u32::MAX, 0x8000_0002].map(ActionCase::new));
        for mode in [0, 1, 2, u32::MAX] {
            for path in [i8::MIN, -1, 0, 1, 2, 3, i8::MAX] {
                cases.push(ActionCase {
                    mode,
                    path,
                    user: 1,
                    ..ActionCase::new(9)
                });
            }
        }
        for user in [i8::MIN, -1, 0, 1, 2, i8::MAX] {
            cases.push(ActionCase {
                path: 2,
                user,
                ..ActionCase::new(9)
            });
        }
        for path in [i8::MIN, -1, 0, 1, 2, 3, i8::MAX] {
            cases.push(ActionCase {
                path,
                ..ActionCase::new(19)
            });
            for previous in [0, 9, 24, 39] {
                cases.push(ActionCase {
                    path,
                    previous,
                    ..ActionCase::new(8)
                });
            }
        }
        for previous in [0, 9, 24, 39] {
            cases.push(ActionCase {
                previous,
                ..ActionCase::new(35)
            });
        }
        for code in [13, 14, 15, 16, 17, 18, 43, 46] {
            for lodge in [0, 1, u32::MAX] {
                cases.push(ActionCase {
                    lodge,
                    ..ActionCase::new(code)
                });
            }
        }
        for action in [
            0,
            1,
            2,
            3,
            u32::MAX as u64,
            u64::MAX,
            0x1234_5678_0000_0000,
            0x1234_5678_0000_0001,
            0x1234_5678_0000_0002,
        ] {
            for code in [33, 45, 47] {
                cases.push(ActionCase {
                    action,
                    previous: 34,
                    mode: 1,
                    ..ActionCase::new(code)
                });
            }
        }
        for mode in [0, 2, u32::MAX] {
            cases.push(ActionCase {
                action: 2,
                mode,
                ..ActionCase::new(33)
            });
        }
        for user in [i8::MIN, -1, 0, 1, i8::MAX] {
            for code in [12, 17, 44, 45, 47] {
                cases.push(ActionCase {
                    user,
                    ..ActionCase::new(code)
                });
            }
        }
        // Every ordinary path also runs without mutations; its signed user input and
        // upper ABI words are independent of the controls used by mutating fakes.
        let stable: Vec<_> = cases
            .iter()
            .map(|case| ActionCase {
                mutate: false,
                ..*case
            })
            .collect();
        cases.extend(stable);
        for unwind in 0..4 {
            cases.push(ActionCase {
                unwind,
                ..ActionCase::new(9)
            });
        }
        for unwind in 0..3 {
            cases.push(ActionCase {
                action: 1,
                unwind,
                ..ActionCase::new(33)
            });
        }
        for unwind in 0..2 {
            cases.push(ActionCase {
                unwind,
                ..ActionCase::new(20)
            });
        }
        // Model the real singleton's cached path as well as the clobbering callees
        // above. Negative-path returns must preserve the caller's original whole a3.
        for code in [8, 9, 19] {
            for path in [-1, 0] {
                cases.push(ActionCase {
                    path,
                    preserve_backend_a3: true,
                    ..ActionCase::new(code)
                });
            }
        }
        cases
    }

    fn action_setup(c: &mut Cpu, seed: u32, case: ActionCase) {
        let mut r = setup(c, seed, 0x001a_16c0);
        c.bus.write32(ACTION_TEST, 1);
        c.bus.write32(MUTATE, case.mutate as u32);
        c.bus.write32(UNWIND_INDEX, case.unwind);
        c.bus
            .write32(PRESERVE_BACKEND_A3, case.preserve_backend_a3 as u32);
        c.g[A1][0] = (r.next_u32() as u64) << 32 | DESCRIPTOR as u64;
        c.g[A2][0] = case.action;
        c.g[A3][0] = (r.next_u32() as u64) << 32 | r.next_u32() as u64;
        c.bus.write32(OBJECT + custom::OWNER, FIRST_OWNER);
        c.bus.write32(
            OBJECT + custom::PREVIOUS_CODE,
            if case.mutate && case.code == 8 {
                u32::MAX
            } else {
                case.previous
            },
        );
        c.bus.write32(DESCRIPTOR + state::CODE, case.code);
        c.bus.write8(
            DESCRIPTOR + state::USER,
            if case.mutate && matches!(case.code, 8 | 9 | 19) {
                case.user.wrapping_add(1) as u8
            } else {
                case.user as u8
            },
        );
        c.bus.write32(GAME_GP - ONLINE_MODE, case.mode);
        c.bus.write32(GAME_GP - IN_LODGE, case.lodge);
        c.bus.write32(GAME_GP - APP, FIRST_OWNER);
        c.bus.write32(GAME_GP - EVENT_SELECT_ACTIVE, 0x1234_5678);
        c.bus.write32(GAME_GP - EVENT_SELECT_MODE, 0x8765_4321);
        c.bus.write8(GAME_PATH, case.path.wrapping_add(1) as u8);
        c.bus.write32(PATH_AFTER_INTERFACE, case.path as u8 as u32);
        c.bus.write32(PREVIOUS_AFTER_INTERFACE, case.previous);
        c.bus.write32(USER_AFTER_INTERFACE, case.user as u8 as u32);
        c.bus.write32(
            USER_AFTER_ALLOCATION,
            [0x80, 0xff, 0, 1, 2, 0x7f][seed as usize % 6],
        );
        c.bus
            .write32(LODGE_AFTER_ALLOCATION, [u32::MAX, 0, 1][seed as usize % 3]);
        c.bus.write64(
            CONSTRUCTOR_RESULT,
            match seed % 4 {
                0 => 0,
                1 => REPOINTED_STATE as u64,
                2 => 0xface_feed_0000_0000 | REPOINTED_STATE as u64,
                _ => 0x2468_abcd_0000_0000,
            },
        );
        c.bus
            .write64(BACKEND_RESULT, 0xfeed_face_0000_0000 | FIRST_OWNER as u64);
    }

    fn new_action(c: &mut Cpu) {
        feui_custom_v05_a(c);
        capture(c);
    }

    // Every jump-table case/default and all mode, signed-path, previous-code, lodge,
    // user and whole-register action subcases, including formerly-unfaked 17/44/45.
    // Allocation/backend results and the final result are wide; calls mutate live owner,
    // user, lodge, previous-code and app fields and clobber volatile/extended/FPU state.
    // The genuine Init vtable targets above cover the only indirect call in this unit.
    //
    // Input a3 is not a fourth semantic parameter: the generated dispatcher never reads
    // it. GetInterface (0014dd58) forwards a3 through vtable+0xc; the actual tables are
    // 0045abe8 -> 001530e0, 0045abb8 -> 00156390, 0045ac18 -> 001565c8. Their real
    // id-zero jump-table words (0045a810/0045a8c0/0045a900) select
    // 0015310c/001563bc/001565f4, all calling 001448d8 without reading/writing a3.
    // That getter returns a3 untouched when cached, or sets it to zero before allocation
    // and leaves the allocator's output live. No GetInterface continuation overwrites it.
    // Our three query continuations can return zero with that a3 still live, or replace it
    // with zero before allocation; constructors inherit allocator-produced a3 except
    // 17/45/47, which explicitly replace it. Randomized a3, cached/clobbering getter
    // fakes and capture() check both outcomes, without clearing a real pass-through.
    #[test]
    fn feui_custom_v05_boundary() {
        let cases = action_cases();
        fakes::boundary(new_action, cases.len() as u32, &|c, seed| {
            action_setup(c, seed, cases[seed as usize % cases.len()])
        });
    }
}
