//! Backend state factories and their concrete interface-query implementations.
//!
//! The state tables are post = 0x45abb8, race = 0x45abe8 and pre = 0x45ac18.
//! Their slot +8 contains respectively 0x156390, 0x1530e0 and 0x1565c8,
//! with zero this-adjustments. BELibrary_GetInterface loads the state from
//! 0x5308a8[current], passes it in a2, and leaves a3 alone. Its continuation
//! at 0x14dd8c only restores ra/sp and returns the whole v0.
//!
//! None of these queries reads incoming a2/a3 itself. That is NOT an
//! all-return kill: every cached interface getter returns without replacing
//! either lane, as does an out-of-range query. On a cold path the getters
//! explicitly replace both lanes with zero before EA_MemAllocNamed, including
//! its a3 delay slot. Calls below replace only the actual prepared prefix;
//! they neither snapshot opaque lanes nor infer kills from prototypes.
//! Descendant constructor/init calls on cold paths occur after those kills.
//! BAGT's concrete slot +0x10 is 0x45acd8 -> 0x14fad0. Its apparent a2 read
//! follows the real three-operand `mult a2,a0,t4` kill at 0x14fb00; neither
//! that reset nor the character reset at 0x148098 consumes entry arguments.
//!
//! These candidates do not certify an upstream BELibrary caller's omitted a3:
//! on cached/default paths it still survives the complete query/library
//! continuation. Their external callers must supply that separate proof.

use crate::abi;
use crate::call::{JOB_RA, Unwound, call_ptr};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::{A0, GP, RA, V0};
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::race::BERace;

const ALLOCATE: u32 = 0x0031_7d70;
const STATE_CONTEXT: u32 = 0;
const STATE_VTABLE: u32 = 4;
const INTERFACE_ACTIVE: u32 = 8;
const INTERFACE_VTABLE: u32 = 0x0c;
const POST_STATE_GP: u32 = 0x1e9c;
const PRE_STATE_GP: u32 = 0x1e98;
const RACE_STATE_GP: u32 = 0x1ec4;
const NEW_RACE_GP: u32 = 0x1f3c;
const POST_STATE_TABLE: u32 = 0x0045_abb8;
const PRE_STATE_TABLE: u32 = 0x0045_ac18;
const RACE_STATE_TABLE: u32 = 0x0045_abe8;
const NEW_RACE_TABLE: u32 = 0x0045_ae58;
const PRE_POST_ALLOCATION_NAME: u32 = 0x0045_a8a8;
const RACE_ALLOCATION_NAME: u32 = 0x004a_1230;
const NEW_RACE_ALLOCATION_NAME: u32 = 0x0045_a0f0;

const INTERFACE_GETTERS: [u32; 14] = [
    0x0014_48d8,
    0x0014_5970,
    0x0014_edd8,
    0x0014_7f78,
    0x0014_f250,
    0x0015_2638,
    0x0014_f900,
    0x0014_e0e0,
    0x0015_4948,
    0x0014_abe0,
    0x0015_32a0,
    0x0015_08d8,
    0x0015_5a50,
    0x0015_69c0,
];

#[derive(Clone, Copy)]
enum Phase {
    Post,
    Pre,
    Race,
}

impl Phase {
    fn global_offset(self) -> u32 {
        match self {
            Self::Post => POST_STATE_GP,
            Self::Pre => PRE_STATE_GP,
            Self::Race => RACE_STATE_GP,
        }
    }

    fn table(self) -> u32 {
        match self {
            Self::Post => POST_STATE_TABLE,
            Self::Pre => PRE_STATE_TABLE,
            Self::Race => RACE_STATE_TABLE,
        }
    }

    fn allocation_name(self) -> u32 {
        match self {
            Self::Post | Self::Pre => PRE_POST_ALLOCATION_NAME,
            Self::Race => RACE_ALLOCATION_NAME,
        }
    }

    fn case_address(self, kind: usize) -> u32 {
        // The immutable shipped switch tables, in interface-kind order.
        const PRE: [u32; 14] = [
            0x0015_65f4,
            0x0015_6604,
            0x0015_6614,
            0x0015_6624,
            0x0015_6634,
            0x0015_6644,
            0x0015_6684,
            0x0015_6654,
            0x0015_6664,
            0x0015_6674,
            0x0015_66a4,
            0x0015_6694,
            0x0015_66b4,
            0x0015_66c4,
        ];
        const POST: [u32; 14] = [
            0x0015_63bc,
            0x0015_63cc,
            0x0015_63dc,
            0x0015_63ec,
            0x0015_63fc,
            0x0015_640c,
            0x0015_644c,
            0x0015_641c,
            0x0015_642c,
            0x0015_643c,
            0x0015_646c,
            0x0015_645c,
            0x0015_647c,
            0x0015_648c,
        ];
        const RACE: [u32; 14] = [
            0x0015_310c,
            0x0015_311c,
            0x0015_312c,
            0x0015_313c,
            0x0015_314c,
            0x0015_31dc,
            0x0015_315c,
            0x0015_316c,
            0x0015_317c,
            0x0015_318c,
            0x0015_319c,
            0x0015_31ac,
            0x0015_31bc,
            0x0015_31cc,
        ];
        match self {
            Self::Post => POST[kind],
            Self::Pre => PRE[kind],
            Self::Race => RACE[kind],
        }
    }
}

fn global(c: &Cpu, offset: u32) -> u32 {
    (c.g[GP][0] as u32).wrapping_sub(offset)
}

fn field(object: u64, offset: u32) -> u32 {
    (object as u32).wrapping_add(offset)
}

fn legacy_call(c: &mut Cpu, target: u32, arguments: &[u64]) -> Result<u64, Unwound> {
    assert!(arguments.len() <= 8);
    for (index, &argument) in arguments.iter().enumerate() {
        c.g[A0 + index][0] = argument;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

fn get_state(c: &mut Cpu, context: u64, phase: Phase) -> Result<u64, Unwound> {
    if c.lw(global(c, phase.global_offset())) == 0 {
        let block = legacy_call(c, ALLOCATE, &[8, sx(phase.allocation_name()), 0, 0])?;
        // Publication is last, even if the allocator returns an aliased word. The race
        // state's context is typed state; its vtable word stays in RAM, as the pre/post
        // states keep both words in RAM.
        if matches!(phase, Phase::Race) {
            c.object::<BERace>(block as u32).context = context as u32;
        } else {
            c.sw(field(block, STATE_CONTEXT), context);
        }
        c.sw(field(block, STATE_VTABLE), sx(phase.table()));
        c.sw(global(c, phase.global_offset()), block);
    }
    // The global is a word, unlike the allocator's whole-register answer.
    Ok(c.lw(global(c, phase.global_offset())))
}

/// `cBEPostRaceState::getState(void*)` (legacy name: GetInstance).
pub fn post_race_get_state(c: &mut Cpu, context: u64) -> Result<u64, Unwound> {
    get_state(c, context, Phase::Post)
}

pub fn post_race_get_state_adapter(c: &mut Cpu) {
    let (context, return_address) = (abi::arg64(c, 0), c.g[RA][0]);
    if let Ok(state) = post_race_get_state(c, context) {
        c.g[V0][0] = state;
        c.g[RA][0] = return_address;
        abi::ret(c);
    }
}

/// `cBEPreRaceState::getState(void*)` (legacy name: GetInstance).
pub fn pre_race_get_state(c: &mut Cpu, context: u64) -> Result<u64, Unwound> {
    get_state(c, context, Phase::Pre)
}

pub fn pre_race_get_state_adapter(c: &mut Cpu) {
    let (context, return_address) = (abi::arg64(c, 0), c.g[RA][0]);
    if let Ok(state) = pre_race_get_state(c, context) {
        c.g[V0][0] = state;
        c.g[RA][0] = return_address;
        abi::ret(c);
    }
}

fn get_interface(c: &mut Cpu, kind: u64, phase: Phase) -> Result<u64, Unwound> {
    if kind >= INTERFACE_GETTERS.len() as u64 {
        return Ok(0);
    }
    let index = kind as usize;
    // The original jump left the case address in a0, not the state object.
    // Higher lanes remain live through the real getter and its continuation.
    legacy_call(
        c,
        INTERFACE_GETTERS[index],
        &[sx(phase.case_address(index)), kind],
    )
}

pub fn pre_race_get_interface(c: &mut Cpu, kind: u64) -> Result<u64, Unwound> {
    get_interface(c, kind, Phase::Pre)
}

pub fn pre_race_get_interface_adapter(c: &mut Cpu) {
    let (kind, return_address) = (abi::arg64(c, 1), c.g[RA][0]);
    if let Ok(interface) = pre_race_get_interface(c, kind) {
        c.g[V0][0] = interface;
        c.g[RA][0] = return_address;
        abi::ret(c);
    }
}

pub fn post_race_get_interface(c: &mut Cpu, kind: u64) -> Result<u64, Unwound> {
    get_interface(c, kind, Phase::Post)
}

pub fn post_race_get_interface_adapter(c: &mut Cpu) {
    let (kind, return_address) = (abi::arg64(c, 1), c.g[RA][0]);
    if let Ok(interface) = post_race_get_interface(c, kind) {
        c.g[V0][0] = interface;
        c.g[RA][0] = return_address;
        abi::ret(c);
    }
}

/// `cBERaceState::getState(void*)` (legacy name: GetInstance).
pub fn race_get_state(c: &mut Cpu, context: u64) -> Result<u64, Unwound> {
    get_state(c, context, Phase::Race)
}

pub fn race_get_state_adapter(c: &mut Cpu) {
    let (context, return_address) = (abi::arg64(c, 0), c.g[RA][0]);
    if let Ok(state) = race_get_state(c, context) {
        c.g[V0][0] = state;
        c.g[RA][0] = return_address;
        abi::ret(c);
    }
}

pub fn race_get_interface(c: &mut Cpu, kind: u64) -> Result<u64, Unwound> {
    get_interface(c, kind, Phase::Race)
}

pub fn race_get_interface_adapter(c: &mut Cpu) {
    let (kind, return_address) = (abi::arg64(c, 1), c.g[RA][0]);
    if let Ok(interface) = race_get_interface(c, kind) {
        c.g[V0][0] = interface;
        c.g[RA][0] = return_address;
        abi::ret(c);
    }
}

pub fn new_race_get_interface(c: &mut Cpu) -> Result<u64, Unwound> {
    if c.lw(global(c, NEW_RACE_GP)) == 0 {
        let block = legacy_call(c, ALLOCATE, &[0x10, sx(NEW_RACE_ALLOCATION_NAME), 0, 0])?;
        c.sw(field(block, INTERFACE_ACTIVE), 0);
        c.sw(field(block, INTERFACE_VTABLE), sx(NEW_RACE_TABLE));
        c.sw(global(c, NEW_RACE_GP), block);
    }
    Ok(c.lw(global(c, NEW_RACE_GP)))
}

pub fn new_race_get_interface_adapter(c: &mut Cpu) {
    let return_address = c.g[RA][0];
    if let Ok(interface) = new_race_get_interface(c) {
        c.g[V0][0] = interface;
        c.g[RA][0] = return_address;
        abi::ret(c);
    }
}

// Qualification and installation belong to the orchestrator.
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0015_6338,
        post_race_get_state_adapter,
        "BEPostRace_GetInstance",
    ),
    (
        0x0015_6570,
        pre_race_get_state_adapter,
        "BEPreRace_GetInstance",
    ),
    (
        0x0015_65c8,
        pre_race_get_interface_adapter,
        "BEPreRace_GetInterface",
    ),
    (
        0x0015_6390,
        post_race_get_interface_adapter,
        "BEPostRace_GetInterface",
    ),
    (0x0015_3088, race_get_state_adapter, "BERace_GetInstance"),
    (
        0x0015_30e0,
        race_get_interface_adapter,
        "BERace_GetInterface",
    ),
    (
        0x0014_48d8,
        new_race_get_interface_adapter,
        "BENewRaceInt_GetInstance",
    ),
];

#[cfg(test)]
pub const CANDIDATES: &[(u32, GuestFn, &'static str)] = TYPED;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::{self, fakes};
    use fakes::{Map, fall_back, hook, prev_cell};
    use ssx3_ee as ee;
    use ssx3_ee_rt::cpu::reg::{A1, A2, A3, T0, T3};
    use std::ptr::addr_of_mut;

    const DATA: u32 = 0x00f0_0000;
    const GATE: u32 = 0x00f0_f000;
    const MAGIC: u32 = 0x4e31_3401;
    const BASE: u32 = DATA + 0x10000;
    const RESULT: u32 = BASE;
    const EXIT_PC: u32 = BASE + 8;
    const ENTRY: u32 = BASE + 12;
    const SEED: u32 = BASE + 16;
    const CALL_COUNT: u32 = BASE + 20;
    const ALLOCATION_RESULT: u32 = BASE + 24;
    const UNWIND_AT: u32 = BASE + 32;
    const SINGLETON_GLOBAL: u32 = BASE + 36;
    const QUERY_NATIVE: u32 = BASE + 40;
    const QUERY_MODE: u32 = BASE + 44;
    const QUERY_KIND: u32 = BASE + 48;
    const OBJECT: u32 = BASE + 0x1000;
    const OBJECT_TWO: u32 = BASE + 0x2000;
    const STATES: u32 = BASE + 0x3000;
    const JOURNAL: u32 = BASE + 0x10000;
    const RECORD_BYTES: u32 = 0x60;
    const RETURN_PC: u32 = 0x0010_0000;
    const LIBRARY_QUERY: u32 = 0x0014_dd58;
    const BE_STATES: u32 = 0x0053_08a8;
    const BE_CURRENT_GP: u32 = 0x1efc;
    const CHARACTER_TABLE: u32 = 0x0045_ad68;
    const BAGT_TABLE: u32 = 0x0045_acd8;
    const CHARACTER_INIT: u32 = 0x0014_8098;
    const BAGT_INIT: u32 = 0x0014_fad0;
    const PLAYER_CTOR: u32 = 0x0014_5930;
    const OPTION_CTOR: u32 = 0x0014_f418;
    const SCORE_CTOR: u32 = 0x0015_49a8;

    const INTERFACE_GLOBALS: [u32; 14] = [
        NEW_RACE_GP,
        0x1f30,
        0x1ee8,
        0x1f2c,
        0x1ee4,
        0x1ed4,
        0x1ee0,
        0x1eec,
        0x1ea8,
        0x1f28,
        0x1eb8,
        0x1edc,
        0x1ea4,
        0x1e8c,
    ];

    fn wide(low: u32, seed: u32) -> u64 {
        let high = [0, 0x8123_4567, u32::MAX][seed as usize % 3];
        u64::from(low) | (u64::from(high) << 32)
    }

    fn record(c: &mut Cpu, target: u32, consumed: &[usize]) -> u32 {
        let index = c.bus.read32(CALL_COUNT);
        assert!(index < 8, "bounded backend interface fixture");
        c.bus.write32(CALL_COUNT, index + 1);
        let at = JOURNAL + index * RECORD_BYTES;
        c.bus.write32(at, target);
        for &argument in consumed {
            c.bus
                .write64(at + 8 + argument as u32 * 8, c.g[A0 + argument][0]);
        }
        let singleton = c.bus.read32(SINGLETON_GLOBAL);
        let value = c.bus.read32(singleton);
        c.bus.write32(at + 0x48, value);
        for (index, offset) in [0, 4, 8, 12].into_iter().enumerate() {
            let value = c.bus.read32(OBJECT + offset);
            c.bus.write32(at + 0x4c + index as u32 * 4, value);
        }
        at
    }

    fn finish_fake(c: &mut Cpu, target: u32, result: u64) {
        let index = c.bus.read32(CALL_COUNT) - 1;
        // Keep the original argument journal. Additional RAM records above
        // contain only actual consumed integer lanes, never opaque leftovers.
        fakes::fake_call(c, target);
        for register in A0..=T3 {
            c.g[register][0] = 0xa123_b456_0000_0000 | u64::from(target + register as u32 + index);
        }
        for register in 12..16 {
            c.f[register] = 0x3f00_0000 ^ target ^ register as u32;
        }
        c.g[V0][0] = result;
        if index == c.bus.read32(UNWIND_AT) {
            c.pc = 0xdead_0000 | index << 4;
        }
    }

    fn fake_allocate(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(fake_allocate), ee::s10::f_00317d70__generated);
        }
        // The registered native owner consumes size, flags and extra, not name.
        record(c, ALLOCATE, &[0, 2, 3]);
        let result = c.bus.read64(ALLOCATION_RESULT);
        let singleton = c.bus.read32(SINGLETON_GLOBAL);
        c.bus.write32(singleton, OBJECT_TWO);
        finish_fake(c, ALLOCATE, result);
    }

    fn fake_initializer(c: &mut Cpu, target: u32) {
        // Constructors consume their object. Both resets replace their
        // incoming arguments, including BAGT's three-operand multiply to a2.
        let consumed: &[usize] = match target {
            CHARACTER_INIT | BAGT_INIT => &[],
            _ => &[0],
        };
        record(c, target, consumed);
        let kind = c.bus.read32(QUERY_KIND) as usize;
        let singleton = global(c, INTERFACE_GLOBALS[kind]);
        c.bus.write32(singleton, OBJECT_TWO);
        c.bus.write32(OBJECT_TWO + INTERFACE_ACTIVE, 0x1234_5678);
        let result = wide(OBJECT_TWO, c.bus.read32(SEED));
        finish_fake(c, target, result);
    }

    macro_rules! initializer_fakes {
        ($($fake:ident $slot:ident $generated:ident $target:ident;)*) => {
            $(
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fall_back(c, prev_cell($fake), ee::s01::$generated);
                    }
                    fake_initializer(c, $target);
                }
            )*

            fn arm_initializers() {
                $(hook(addr_of_mut!(ee::s01::$slot), $fake, prev_cell($fake));)*
            }
        };
    }

    initializer_fakes! {
        fake_player_ctor OVERRIDE_00145930 f_00145930__generated PLAYER_CTOR;
        fake_option_ctor OVERRIDE_0014F418 f_0014f418__generated OPTION_CTOR;
        fake_score_ctor OVERRIDE_001549A8 f_001549a8__generated SCORE_CTOR;
        fake_character_init OVERRIDE_00148098 f_00148098__generated CHARACTER_INIT;
        fake_bagt_init OVERRIDE_0014FAD0 f_0014fad0__generated BAGT_INIT;
    }

    fn fake_getter(c: &mut Cpu, target: u32, port: &dyn Fn(&mut Cpu)) {
        if c.bus.read32(QUERY_MODE) == 0 {
            record(c, target, &[]);
            let kind = c.bus.read32(QUERY_KIND);
            let result = if kind % 5 == 0 {
                0
            } else {
                wide(OBJECT, kind + 1)
            };
            finish_fake(c, target, result);
        } else {
            // Exercise the real complete cached/cold continuations, rather
            // than deriving an input contract from a fake's declared arity:
            // the getter's port (the slot's body before the hook), on both sides.
            port(c);
        }
    }

    macro_rules! getter_fakes {
        ($($fake:ident $slot:ident $generated:ident $target:literal;)*) => {
            $(
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fall_back(c, prev_cell($fake), ee::s01::$generated);
                    }
                    fake_getter(c, $target, &|c| {
                        fall_back(c, prev_cell($fake), ee::s01::$generated)
                    });
                }
            )*

            fn arm_getters() {
                $(hook(addr_of_mut!(ee::s01::$slot), $fake, prev_cell($fake));)*
            }
        };
    }

    getter_fakes! {
        getter_new_race OVERRIDE_001448D8 f_001448d8__generated 0x0014_48d8;
        getter_player OVERRIDE_00145970 f_00145970__generated 0x0014_5970;
        getter_database OVERRIDE_0014EDD8 f_0014edd8__generated 0x0014_edd8;
        getter_character OVERRIDE_00147F78 f_00147f78__generated 0x0014_7f78;
        getter_option OVERRIDE_0014F250 f_0014f250__generated 0x0014_f250;
        getter_save OVERRIDE_00152638 f_00152638__generated 0x0015_2638;
        getter_bagt OVERRIDE_0014F900 f_0014f900__generated 0x0014_f900;
        getter_network OVERRIDE_0014E0E0 f_0014e0e0__generated 0x0014_e0e0;
        getter_score OVERRIDE_00154948 f_00154948__generated 0x0015_4948;
        getter_bolt OVERRIDE_0014ABE0 f_0014abe0__generated 0x0014_abe0;
        getter_mission OVERRIDE_001532A0 f_001532a0__generated 0x0015_32a0;
        getter_economy OVERRIDE_001508D8 f_001508d8__generated 0x0015_08d8;
        getter_aggression OVERRIDE_00155A50 f_00155a50__generated 0x0015_5a50;
        getter_reward OVERRIDE_001569C0 f_001569c0__generated 0x0015_69c0;
    }

    macro_rules! query_fakes {
        ($($fake:ident $slot:ident $generated:ident $adapter:ident;)*) => {
            $(
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fall_back(c, prev_cell($fake), ee::s01::$generated);
                    }
                    if c.bus.read32(QUERY_NATIVE) == 0 {
                        ee::s01::$generated(c);
                    } else {
                        $adapter(c);
                    }
                }
            )*

            fn arm_queries() {
                $(hook(addr_of_mut!(ee::s01::$slot), $fake, prev_cell($fake));)*
            }
        };
    }

    query_fakes! {
        query_pre OVERRIDE_001565C8 f_001565c8__generated pre_race_get_interface_adapter;
        query_post OVERRIDE_00156390 f_00156390__generated post_race_get_interface_adapter;
        query_race OVERRIDE_001530E0 f_001530e0__generated race_get_interface_adapter;
    }

    fn arm(c: &mut Cpu) {
        hook(
            addr_of_mut!(ee::s10::OVERRIDE_00317D70),
            fake_allocate,
            prev_cell(fake_allocate),
        );
        arm_initializers();
        arm_getters();
        arm_queries();
        c.bus.write32(GATE, MAGIC);
    }

    fn setup(c: &mut Cpu, entry: u32, seed: u32) {
        difftest::elf_image(c);
        fakes::machine(c, seed, u64::from(entry), 0);
        c.bus.write32(ENTRY, entry);
        c.bus.write32(SEED, seed);
        c.bus.write32(UNWIND_AT, u32::MAX);
        c.bus.write32(SINGLETON_GLOBAL, global(c, NEW_RACE_GP));
        c.bus.write64(ALLOCATION_RESULT, wide(OBJECT, seed));
        c.g[A0][0] = wide(0x8765_4321, seed);
        c.g[A1][0] = wide(0x7654_3210, seed + 1);
        c.g[A2][0] = wide(0x6543_2109, seed + 2);
        c.g[A3][0] = wide(0x5432_1098, seed + 3);
        for register in T0..=T3 {
            c.g[register][0] = wide(0x4321_0000 | register as u32, seed + register as u32);
        }
        for register in 12..16 {
            c.f[register] = 0x3f20_0000 | register as u32;
        }
        for (index, offset) in [0, 4, 8, 12].into_iter().enumerate() {
            c.bus.write32(OBJECT + offset, 0x8000_1234 + index as u32);
        }
        c.g[RA][0] = u64::from(RETURN_PC);
        c.pc = entry;
        arm(c);
    }

    fn setup_singleton(c: &mut Cpu, entry: u32, offset: u32, seed: u32) {
        setup(c, entry, seed);
        let singleton = global(c, offset);
        c.bus.write32(SINGLETON_GLOBAL, singleton);
        c.bus.write32(singleton, 0);
        let allocation = match seed % 8 {
            0 => {
                c.bus.write32(singleton, OBJECT);
                OBJECT
            }
            1 => {
                c.bus.write32(singleton, 0x8000_1234);
                OBJECT
            }
            2 => OBJECT,
            3 | 4 => 0,
            5 => singleton.wrapping_add(8),
            6 => singleton.wrapping_sub(if entry == 0x0014_48d8 { 12 } else { 4 }),
            _ => {
                c.bus.write32(UNWIND_AT, 0);
                OBJECT
            }
        };
        let result = if seed % 8 == 3 {
            0
        } else if seed % 8 == 4 {
            0x8123_4567_0000_0000
        } else {
            wide(allocation, seed)
        };
        c.bus.write64(ALLOCATION_RESULT, result);
    }

    fn phase_for(entry: u32) -> (Phase, u32, u32) {
        match entry {
            0x0015_65c8 => (Phase::Pre, 0, 0x0045_a900),
            0x0015_30e0 => (Phase::Race, 1, 0x0045_a810),
            0x0015_6390 => (Phase::Post, 2, 0x0045_a8c0),
            _ => unreachable!(),
        }
    }

    fn query_kind(seed: u32) -> u64 {
        match seed % 20 {
            kind @ 0..=15 => u64::from(kind),
            16 => u64::MAX,
            17 => 0x0000_0001_0000_0000,
            18 => 0xffff_ffff_0000_0001,
            _ => 0x8000_0000_0000_000d,
        }
    }

    fn setup_query(c: &mut Cpu, entry: u32, seed: u32) {
        setup(c, entry, seed);
        let (phase, current, switch) = phase_for(entry);
        let mode = seed / 20;
        let kind = query_kind(seed);
        c.bus.write32(QUERY_MODE, mode);
        c.bus.write32(QUERY_KIND, kind as u32);
        c.bus.write32(global(c, BE_CURRENT_GP), current);
        for (index, (table, target)) in [
            (PRE_STATE_TABLE, 0x0015_65c8),
            (RACE_STATE_TABLE, 0x0015_30e0),
            (POST_STATE_TABLE, 0x0015_6390),
        ]
        .into_iter()
        .enumerate()
        {
            // The state class's table: slot 1 (+8) is the phase's GetInterface, with no
            // receiver adjustment, as the shipped tables have it.
            crate::slot(c, table, 8, target, 0);
            let state = STATES + index as u32 * 0x20;
            c.bus.write32(state + STATE_CONTEXT, index as u32);
            c.bus.write32(state + STATE_VTABLE, table);
            c.bus.write32(BE_STATES + index as u32 * 4, state);
        }
        for index in 0..14 {
            // The old body's switch table (the oracle lays the same words over the image).
            c.bus
                .write32(switch + index as u32 * 4, phase.case_address(index));
            let singleton = global(c, INTERFACE_GLOBALS[index]);
            c.bus.write32(
                singleton,
                if mode == 1 {
                    if index % 2 == 0 { OBJECT } else { 0x8000_1234 }
                } else {
                    0
                },
            );
        }
        // The character and BAGT tables' init slots (+0x10), which the cold getters call.
        crate::slot(c, CHARACTER_TABLE, 0x10, CHARACTER_INIT, 0);
        crate::slot(c, BAGT_TABLE, 0x10, BAGT_INIT, 0);
        if kind < 14 {
            let singleton = global(c, INTERFACE_GLOBALS[kind as usize]);
            c.bus.write32(SINGLETON_GLOBAL, singleton);
            if matches!(mode, 0 | 2) && kind % 4 == 0 {
                c.bus.write32(UNWIND_AT, 0);
            } else if mode == 2 && matches!(kind, 1 | 3 | 8) {
                c.bus.write32(UNWIND_AT, 1);
            }
        }
        c.g[A1][0] = kind;
        c.pc = LIBRARY_QUERY;
    }

    fn observe(c: &mut Cpu) {
        c.bus.write32(QUERY_NATIVE, 0);
        c.bus.write32(EXIT_PC, c.pc);
        if c.pc == RETURN_PC {
            c.bus.write64(RESULT, c.g[V0][0]);
        }
    }

    fn old_query(c: &mut Cpu) {
        ee::s01::f_0014dd58__generated(c);
        observe_query(c);
    }

    fn new_query(c: &mut Cpu) {
        c.bus.write32(QUERY_NATIVE, 1);
        // The library's port (its slot, without the wrapper's call record): the typed
        // side runs no generated code, so it replays without the oracle.
        ee::get_override(LIBRARY_QUERY).expect("BELibrary_GetInterface has a slot")(c);
        observe_query(c);
    }

    fn observe_query(c: &mut Cpu) {
        let seed = c.bus.read32(SEED);
        let kind = query_kind(seed);
        if c.pc == RETURN_PC && (seed / 20 == 1 || kind >= 14) {
            // A real cached/default path is a concrete counterexample to an
            // all-return a3-kill certificate, through the whole library return.
            assert_eq!(c.g[A3][0], wide(0x5432_1098, seed + 3));
            let (_, current, _) = phase_for(c.bus.read32(ENTRY));
            assert_eq!(c.g[A2][0], u64::from(STATES + current * 0x20));
        }
        observe(c);
    }

    macro_rules! singleton_pair {
        ($old:ident $new:ident $generated:ident $adapter:ident) => {
            fn $old(c: &mut Cpu) {
                ee::s01::$generated(c);
                observe(c);
            }
            fn $new(c: &mut Cpu) {
                $adapter(c);
                observe(c);
            }
        };
    }

    singleton_pair! {
        old_post_state new_post_state f_00156338__generated post_race_get_state_adapter
    }
    singleton_pair! {
        old_pre_state new_pre_state f_00156570__generated pre_race_get_state_adapter
    }
    singleton_pair! {
        old_race_state new_race_state f_00153088__generated race_get_state_adapter
    }
    singleton_pair! {
        old_new_race new_new_race f_001448d8__generated new_race_get_interface_adapter
    }

    fn keep(_c: &mut Cpu, _call: &[u64; 7]) -> Map {
        Map::Keep
    }

    // Each factory covers cached positive/signed pointers, cold allocation,
    // null and high-word-only answers, allocation/global aliases, and unwind.
    #[test]
    fn post_race_get_state_boundary() {
        fakes::boundary_mapped(
            old_post_state,
            new_post_state,
            24,
            &|c, seed| setup_singleton(c, 0x0015_6338, POST_STATE_GP, seed),
            keep,
            &[],
        );
    }

    #[test]
    fn pre_race_get_state_boundary() {
        fakes::boundary_mapped(
            old_pre_state,
            new_pre_state,
            24,
            &|c, seed| setup_singleton(c, 0x0015_6570, PRE_STATE_GP, seed),
            keep,
            &[],
        );
    }

    // Each query covers all fourteen actual switch branches, whole-width
    // default/sign/high-word cases, whole-width/null replies and unwind.
    // The real BELibrary caller selects the real state table's +8 slot.
    // Modes also run every real cached getter and each complete cold getter
    // up to its named allocator/constructor/concrete init boundary, both with
    // returning callbacks and with allocation/initialization unwinds.
    #[test]
    fn pre_race_get_interface_boundary() {
        fakes::boundary_mapped(
            old_query,
            new_query,
            80,
            &|c, seed| setup_query(c, 0x0015_65c8, seed),
            keep,
            &[],
        );
    }

    #[test]
    fn post_race_get_interface_boundary() {
        fakes::boundary_mapped(
            old_query,
            new_query,
            80,
            &|c, seed| setup_query(c, 0x0015_6390, seed),
            keep,
            &[],
        );
    }

    #[test]
    fn race_get_state_boundary() {
        fakes::boundary_mapped(
            old_race_state,
            new_race_state,
            24,
            &|c, seed| setup_singleton(c, 0x0015_3088, RACE_STATE_GP, seed),
            keep,
            &[],
        );
    }

    #[test]
    fn race_get_interface_boundary() {
        fakes::boundary_mapped(
            old_query,
            new_query,
            80,
            &|c, seed| setup_query(c, 0x0015_30e0, seed),
            keep,
            &[],
        );
    }

    #[test]
    fn new_race_get_interface_boundary() {
        fakes::boundary_mapped(
            old_new_race,
            new_new_race,
            24,
            &|c, seed| setup_singleton(c, 0x0014_48d8, NEW_RACE_GP, seed),
            keep,
            &[],
        );
    }
}
