//! Test harness for the buddy functions that build records and texts on their stack.
//!
//! The generated body runs with the real string and record functions (the stand-ins below), while
//! the typed one holds their results as Rust values, so those calls are not compared. Every other
//! callee is faked on both sides: a fake journals `v0`, its whole argument registers and the
//! memory it is lent, may change memory, clobbers the scratch registers and answers. A stand-in
//! called on an object outside the stack is such a fake too.
//!
//! [`check`] runs a [`Row`] as it is; with callees that leave `v0` alone and an event due at every
//! loop head; and with every call unwinding in turn.

use crate::difftest::fakes::{self, fall_back, hook, mix, prev_cell, Map};
use crate::difftest::{self, Rng, DATA, GAME_GP};
use crate::ssx3_ee;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;

/// Fixture memory: `BASE .. BASE + SPAN`.
const BASE: u32 = DATA + 0x6e_0000;
const SPAN: u32 = 0x1_0000;

/// Objects for the rows to use, filled with noise.
pub(crate) const OBJECT: u32 = BASE + 0x1000;
pub(crate) const OTHER: u32 = BASE + 0x2000;
pub(crate) const LOBBY: u32 = BASE + 0x3000;
const OWN_NAME: u32 = LOBBY + 0x400;
const EVENTS: u32 = LOBBY + 0x500;
const EVENT_NODE: u32 = LOBBY + 0x600;
const TEXTS: u32 = BASE + 0x4000;
const TEXT_SIZE: u32 = 0x1200;

/// Targets for virtual calls: addresses without a function, which need a whole word.
pub(crate) const HOOK: u32 = 0x0100_0000 + fakes::FAKE;
pub(crate) const CALLBACK: u32 = HOOK + 0x10;

/// The frames of both sides are in the first range; the strings that the generated bodies keep on
/// the heap are in the second.
const STACK: Range<u32> = difftest::SP - 0x4000..difftest::SP;
const HEAP: Range<u32> = difftest::SP - 0x1_0000..difftest::SP - 0x4000;

const MAX_CALLS: usize = 200;
const UNWOUND_PC: u32 = 0xdead_0000;

/// Memory that a callee reads.
#[derive(Clone, Copy)]
enum Look {
    /// The text that this argument points to.
    Text(usize),
    /// This many bytes at the argument.
    Bytes(usize, u32),
    /// The text that the word at this offset from the argument points to.
    TextAt(usize, u32),
    /// The text in this argument, which the two sides keep at different addresses.
    MovedText(usize),
}
use Look::*;

/// One faked call: `v0` and `f0` before it, the argument registers that the function reads
/// (`a0..a3`, `t0..t3`; the rest 0) and the memory it is lent.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Call {
    pub target: u32,
    pub v0: u64,
    f0: u32,
    pub words: [u64; 8],
    pub lent: Vec<Vec<u8>>,
}

type Effect = Box<dyn Fn(&mut Cpu, u32)>;

/// The script of one run: what the fakes answer and do, and what they saw.
#[derive(Default)]
pub(crate) struct Script {
    salt: u64,
    answers: BTreeMap<(u32, u32), u64>,
    always: BTreeMap<u32, u64>,
    effects: BTreeMap<u32, Effect>,
    keep_v0: bool,
    unwind_at: Option<usize>,
    times: BTreeMap<u32, u32>,
    calls: Vec<Call>,
    /// The loop heads where an event was delivered, each with the number of calls before it.
    events: Vec<(usize, u32)>,
    /// The memory as the unwinding call left it.
    at_unwind: Option<Vec<u32>>,
    heap_used: u32,
}

impl Script {
    /// `target` answers `v0`s in order; calls past the end get the default answer.
    pub(crate) fn answers(&mut self, target: u32, v0: &[u64]) {
        for (n, v) in (0..).zip(v0) {
            self.answers.insert((target, n), *v);
        }
    }

    /// `target` answers `v0` on every call.
    pub(crate) fn always(&mut self, target: u32, v0: u64) {
        self.always.insert(target, v0);
    }

    /// `target` also runs `effect`, which gets how often it was called before.
    pub(crate) fn effect(&mut self, target: u32, effect: impl Fn(&mut Cpu, u32) + 'static) {
        self.effects.insert(target, Box::new(effect));
    }
}

pub(crate) type Table = &'static [(u32, GuestFn, &'static str)];
pub(crate) type Fixture = fn(&mut Cpu, &mut Rng, &mut Script, u32);

/// Exits of a function: the calls made before one, and `v0` where the exit fixes it.
pub(crate) type Exits = &'static [(&'static [u32], Option<u64>)];

/// A function under test.
#[derive(Clone, Copy)]
pub(crate) struct Row {
    pub entry: u32,
    pub old: GuestFn,
    /// The table that holds the typed adapter.
    pub table: Table,
    pub seeds: u32,
    pub fixture: Fixture,
    /// Some seed must take each of these.
    pub exits: Exits,
}

pub(crate) struct Outcome {
    pub calls: Vec<Call>,
    events: Vec<(usize, u32)>,
    pub v0: u64,
    f0: u32,
    pub pc: u32,
    pub sp: u64,
    ra: u64,
}

thread_local! {
    static SCRIPT: RefCell<Option<Script>> = const { RefCell::new(None) };
    static ROW: Cell<Option<Row>> = const { Cell::new(None) };
    static OLD: RefCell<Option<Outcome>> = const { RefCell::new(None) };
    static EXITS: RefCell<BTreeSet<(Vec<u32>, u64)>> = const { RefCell::new(BTreeSet::new()) };
    /// Inside a stand-in: real code only. The flag says whether it stores a field; the event
    /// checks of such a stand-in are not compared (see [`SETTERS`]).
    static INSIDE: Cell<Option<bool>> = const { Cell::new(None) };
}

fn with_script<T>(f: impl FnOnce(&mut Script) -> T) -> T {
    SCRIPT.with(|s| f(s.borrow_mut().as_mut().expect("a script")))
}

fn active() -> bool {
    SCRIPT.with(|s| s.borrow().is_some()) && INSIDE.get().is_none()
}

fn row() -> Row {
    ROW.get().expect("a row")
}

fn typed(row: &Row) -> GuestFn {
    let found = row.table.iter().find(|(at, ..)| *at == row.entry);
    found.expect("the function is installed").1
}

fn snapshot(c: &mut Cpu) -> Vec<u32> {
    let words = (BASE..BASE + SPAN).step_by(4);
    words.map(|at| c.bus.read32(at)).collect()
}

fn text_at(c: &mut Cpu, at: u32) -> Vec<u8> {
    let bytes = (at..at + 0x4000).map(|at| c.bus.read8(at));
    bytes.take_while(|&byte| byte != 0).collect()
}

fn answer(c: &mut Cpu, target: u32, lanes: usize, looks: &[Look]) {
    // Every address inside a function leads to its slot.
    assert_eq!(c.pc, target, "a call into {target:#x}");
    let mut words = [0; 8];
    for (word, r) in words.iter_mut().zip(A0..=T3).take(lanes) {
        *word = c.g[r][0];
    }
    let mut lent = Vec::new();
    for &look in looks {
        lent.push(match look {
            Text(i) if words[i] == 0 => Vec::new(),
            Text(i) => text_at(c, words[i] as u32),
            MovedText(i) => text_at(c, std::mem::take(&mut words[i]) as u32),
            Bytes(i, size) => {
                let at = words[i] as u32;
                (at..at + size).map(|at| c.bus.read8(at)).collect()
            }
            TextAt(i, offset) => {
                let at = c.bus.read32(words[i] as u32 + offset);
                text_at(c, at)
            }
        });
    }
    let v0 = c.g[V0][0];
    let (n, time, effect) = with_script(|s| {
        let n = s.calls.len();
        assert!(n < MAX_CALLS, "{n} calls");
        s.calls.push(Call {
            target,
            v0,
            f0: c.f[0],
            words,
            lent,
        });
        let time = s.times.entry(target).or_default();
        *time += 1;
        (n, *time - 1, s.effects.remove(&target))
    });
    if let Some(effect) = effect {
        effect(c, time);
        with_script(|s| s.effects.insert(target, effect));
    }
    let unwinds = with_script(|s| s.unwind_at) == Some(n);
    if unwinds {
        let memory = snapshot(c);
        with_script(|s| s.at_unwind = Some(memory));
    }
    let noise = with_script(|s| {
        let noise = mix(s.salt ^ (n as u64 + 1) << 40);
        match s.answers.get(&(target, time)).or(s.always.get(&target)) {
            Some(v) => c.g[V0][0] = *v,
            None if s.keep_v0 => {}
            None => c.g[V0][0] = noise,
        }
        noise
    });
    for r in [AT, V1, A0, A1, A2, A3, T0, T1, T2, T3] {
        c.g[r][0] = mix(noise + r as u64);
    }
    c.pc = if unwinds {
        UNWOUND_PC | (n as u32) << 4
    } else {
        c.g[RA][0] as u32
    };
}

/// The virtual calls: the debug hook's text, and the message callback's record.
fn virtual_call(c: &mut Cpu, target: u32) {
    match target {
        HOOK => answer(c, target, 2, &[Text(1)]),
        CALLBACK => answer(c, target, 3, &[TextAt(1, 0xc)]),
        _ => panic!("a call to {target:#x}"),
    }
}

/// The real function, with its whole call tree left out of the comparison.
fn stand_in(c: &mut Cpu, body: GuestFn, stores: bool) {
    INSIDE.set(Some(stores));
    fakes::fold(c, body);
    INSIDE.set(None);
}

fn on_stack(at: u64) -> bool {
    STACK.contains(&(at as u32))
}

/// Memory for the strings of the generated bodies, for `operator new` inside a stand-in.
fn heap(c: &mut Cpu) -> bool {
    if INSIDE.get().is_none() {
        return false;
    }
    let size = (c.g[A0][0] as u32).next_multiple_of(16);
    let at = with_script(|s| {
        s.heap_used += size;
        HEAP.start + s.heap_used - size
    });
    assert!(at + size <= HEAP.end, "the strings are too long");
    c.g[V0][0] = sx(at);
    c.pc = c.g[RA][0] as u32;
    true
}

/// The event hook: the loops of the function under test and of the readers it shares with others.
/// Event checks inside field writers and C string calls are not compared.
fn loop_event(c: &mut Cpu) -> bool {
    const LIBC: u32 = 0x0041_0000;
    if INSIDE.get() != Some(true) && c.pc < LIBC && !SETTERS.contains(&c.pc) {
        let at = c.pc;
        with_script(|s| {
            s.events.push((s.calls.len(), at));
            assert!(s.events.len() < 20_000, "a loop without an end");
        });
    }
    false
}

/// The loops of the string, token and number writers, which the typed side also runs. It does not
/// run those of the raw store below them, so it makes no event checks there.
const SETTERS: Range<u32> = 0x003e_be40..0x003e_c920;

macro_rules! callees {
    (
        fakes { $($fake:ident $shard:ident $generated:ident $slot:ident $target:literal $lanes:literal [$($look:expr),*];)* }
        stand_ins { $($name:ident $sshard:ident $sgenerated:ident $sslot:ident $starget:literal $stores:literal;)* }
        frees { $($free:ident $fshard:ident $fgenerated:ident $fslot:ident $ftarget:literal;)* }
        either { $($either:ident $eshard:ident $egenerated:ident $eslot:ident $etarget:literal $elanes:literal [$($elook:expr),*];)* }
        producers { $($producer:ident $pshard:ident $pgenerated:ident $pslot:ident $ptarget:literal;)* }
    ) => {
        $(fn $fake(c: &mut Cpu) {
            if $target == ALLOC && heap(c) {
                return;
            }
            if !active() {
                return fall_back(c, prev_cell($fake), ssx3_ee::$shard::$generated);
            }
            answer(c, $target, $lanes, &[$($look),*]);
        })*
        $(fn $name(c: &mut Cpu) {
            fn body(c: &mut Cpu) {
                fall_back(c, prev_cell($name), ssx3_ee::$sshard::$sgenerated);
            }
            if active() {
                stand_in(c, body, $stores);
            } else {
                body(c);
            }
        })*
        $(fn $free(c: &mut Cpu) {
            if INSIDE.get().is_none() {
                return fall_back(c, prev_cell($free), ssx3_ee::$fshard::$fgenerated);
            }
            c.pc = c.g[RA][0] as u32;
        })*
        $(fn $either(c: &mut Cpu) {
            fn body(c: &mut Cpu) {
                fall_back(c, prev_cell($either), ssx3_ee::$eshard::$egenerated);
            }
            if !active() {
                body(c);
            } else if on_stack(c.g[A0][0]) {
                stand_in(c, body, true);
            } else {
                answer(c, $etarget, $elanes, &[$($elook),*]);
            }
        })*
        /// The value forms' functions: the typed side makes their calls but not the call to them.
        const PRODUCERS: &[u32] = &[$($ptarget),*];
        fn arm() {
            static ONCE: std::sync::Once = std::sync::Once::new();
            ONCE.call_once(|| {
                use std::ptr::addr_of_mut;
                $(hook(addr_of_mut!(ssx3_ee::$shard::$slot), $fake, prev_cell($fake));)*
                $(hook(addr_of_mut!(ssx3_ee::$sshard::$sslot), $name, prev_cell($name));)*
                $(hook(addr_of_mut!(ssx3_ee::$fshard::$fslot), $free, prev_cell($free));)*
                $(hook(addr_of_mut!(ssx3_ee::$eshard::$eslot), $either, prev_cell($either));)*
            });
        }
    };
}

const ALLOC: u32 = 0x0031_7d70;
const CONNECT: u32 = 0x003f_08e8;

// Each fake with the number of argument registers that the real function reads and the memory it
// reads through them. Each stand-in with whether it stores a field. What the strings free stays: a
// run never fills their memory.
callees! {
    fakes {
        fake_get_language s06 f_00259198__generated OVERRIDE_00259198 0x0025_9198 0 [];
        fake_mem_alloc s06 f_002591e8__generated OVERRIDE_002591E8 0x0025_91e8 1 [];
        fake_mem_free s06 f_00259210__generated OVERRIDE_00259210 0x0025_9210 1 [];
        fake_create_api s06 f_002614e8__generated OVERRIDE_002614E8 0x0026_14e8 2 [Text(1)];
        fake_add_message s06 f_00261cd0__generated OVERRIDE_00261CD0 0x0026_1cd0 4 [Text(1), Text(2), Text(3)];
        fake_count_permanent s07 f_00262280__generated OVERRIDE_00262280 0x0026_2280 1 [];
        fake_count_temporary s07 f_002622f0__generated OVERRIDE_002622F0 0x0026_22f0 1 [];
        fake_is_buddy s07 f_00262360__generated OVERRIDE_00262360 0x0026_2360 2 [Text(1)];
        fake_is_blocked s07 f_002623b0__generated OVERRIDE_002623B0 0x0026_23b0 2 [Text(1)];
        fake_is_blocked_at s07 f_002623e0__generated OVERRIDE_002623E0 0x0026_23e0 2 [];
        fake_is_temp_at s07 f_00262400__generated OVERRIDE_00262400 0x0026_2400 2 [];
        fake_is_temp s07 f_00262438__generated OVERRIDE_00262438 0x0026_2438 2 [Text(1)];
        fake_find_entry s07 f_00262468__generated OVERRIDE_00262468 0x0026_2468 2 [Text(1)];
        fake_roster_count s07 f_00262598__generated OVERRIDE_00262598 0x0026_2598 1 [];
        fake_roster_entry s07 f_002625c8__generated OVERRIDE_002625C8 0x0026_25c8 2 [];
        fake_map_state s07 f_002628c0__generated OVERRIDE_002628C0 0x0026_28c0 2 [];
        fake_count_messages s07 f_00262a08__generated OVERRIDE_00262A08 0x0026_2a08 2 [Text(1)];
        fake_remove_temp s07 f_00262ec0__generated OVERRIDE_00262EC0 0x0026_2ec0 2 [];
        fake_remove_challenger s07 f_00263018__generated OVERRIDE_00263018 0x0026_3018 2 [Text(1)];
        fake_has_challenger s07 f_00263128__generated OVERRIDE_00263128 0x0026_3128 2 [Text(1)];
        fake_delete_message s07 f_002635a8__generated OVERRIDE_002635A8 0x0026_35a8 2 [];
        fake_get_message s07 f_00263630__generated OVERRIDE_00263630 0x0026_3630 2 [];
        fake_insert_message s07 f_00267128__generated OVERRIDE_00267128 0x0026_7128 3 [Bytes(2, 4)];
        fake_insert_challenger s07 f_002672c8__generated OVERRIDE_002672C8 0x0026_72c8 3 [Bytes(2, 4)];
        fake_alloc s10 f_00317d70__generated OVERRIDE_00317D70 0x0031_7d70 4 [];
        fake_list_create s14 f_003ee1e8__generated OVERRIDE_003EE1E8 0x003e_e1e8 3 [];
        fake_list_add s14 f_003ee320__generated OVERRIDE_003EE320 0x003e_e320 2 [];
        fake_list_data s14 f_003ee468__generated OVERRIDE_003EE468 0x003e_e468 2 [];
        fake_list_remove s14 f_003ee480__generated OVERRIDE_003EE480 0x003e_e480 2 [];
        fake_list_dirty s14 f_003ee600__generated OVERRIDE_003EE600 0x003e_e600 2 [];
        fake_hash_create s14 f_003ee778__generated OVERRIDE_003EE778 0x003e_e778 2 [];
        fake_hash_add s14 f_003eeb30__generated OVERRIDE_003EEB30 0x003e_eb30 3 [Text(1)];
        fake_hash_find s14 f_003eec88__generated OVERRIDE_003EEC88 0x003e_ec88 2 [Text(1)];
        fake_hash_delete s14 f_003eed08__generated OVERRIDE_003EED08 0x003e_ed08 2 [Text(1)];
        fake_lookup_product s14 f_003efe20__generated OVERRIDE_003EFE20 0x003e_fe20 6 [Bytes(2, 2)];
        fake_get_date s14 f_003edb08__generated OVERRIDE_003EDB08 0x003e_db08 2 [];
        fake_send_packet s14 f_003f00d8__generated OVERRIDE_003F00D8 0x003f_00d8 3 [Text(2)];
        fake_set_state s14 f_003f0610__generated OVERRIDE_003F0610 0x003f_0610 2 [];
        fake_set_pending s14 f_003f0658__generated OVERRIDE_003F0658 0x003f_0658 5 [];
        fake_config s14 f_003f0818__generated OVERRIDE_003F0818 0x003f_0818 5 [Text(1)];
        fake_connect s14 f_003f08e8__generated OVERRIDE_003F08E8 0x003f_08e8 8 [Text(1), MovedText(4), MovedText(5)];
        fake_disconnect s14 f_003f0b50__generated OVERRIDE_003F0B50 0x003f_0b50 1 [];
        fake_add s14 f_003f0e38__generated OVERRIDE_003F0E38 0x003f_0e38 5 [Bytes(1, 0xb8)];
        fake_clear_presence s14 f_003f1538__generated OVERRIDE_003F1538 0x003f_1538 1 [];
        fake_presence_text s14 f_003f1548__generated OVERRIDE_003F1548 0x003f_1548 2 [Text(1)];
        fake_presence_field s14 f_003f1578__generated OVERRIDE_003F1578 0x003f_1578 3 [];
        fake_set_presence s14 f_003f15c8__generated OVERRIDE_003F15C8 0x003f_15c8 4 [Text(1)];
        fake_send s14 f_003f16d8__generated OVERRIDE_003F16D8 0x003f_16d8 5 [Text(1)];
        fake_socket_lookup s14 f_003f3a98__generated OVERRIDE_003F3A98 0x003f_3a98 2 [Text(0)];
        fake_tick s14 f_003f5d88__generated OVERRIDE_003F5D88 0x003f_5d88 1 [];
        fake_compare_names s15 f_0041aa88__generated OVERRIDE_0041AA88 0x0041_aa88 2 [Text(0), Text(1)];
    }
    stand_ins {
        real_find s14 f_003eb6d8__generated OVERRIDE_003EB6D8 0x003e_b6d8 false;
        real_delete s14 f_003eb918__generated OVERRIDE_003EB918 0x003e_b918 false;
        real_copy_field s14 f_003ebb60__generated OVERRIDE_003EBB60 0x003e_bb60 false;
        real_set_number s14 f_003ebe40__generated OVERRIDE_003EBE40 0x003e_be40 true;
        real_get_token s14 f_003ed070__generated OVERRIDE_003ED070 0x003e_d070 false;
        real_get_string s14 f_003ed378__generated OVERRIDE_003ED378 0x003e_d378 false;
        real_set_escaped s06 f_00259288__generated OVERRIDE_00259288 0x0025_9288 true;
        real_get_unescaped s06 f_00259310__generated OVERRIDE_00259310 0x0025_9310 false;
        real_calendar s14 f_003eaeb8__generated OVERRIDE_003EAEB8 0x003e_aeb8 false;
        real_string_append s10 f_00318910__generated OVERRIDE_00318910 0x0031_8910 false;
        real_string_drop s10 f_00318260__generated OVERRIDE_00318260 0x0031_8260 false;
        real_strcat s15 f_004162d0__generated OVERRIDE_004162D0 0x0041_62d0 false;
        real_strchr s15 f_00416404__generated OVERRIDE_00416404 0x0041_6404 false;
        real_strcmp s15 f_004165a8__generated OVERRIDE_004165A8 0x0041_65a8 false;
        real_strcpy s15 f_004166f4__generated OVERRIDE_004166F4 0x0041_66f4 false;
        real_strlen s15 f_00416810__generated OVERRIDE_00416810 0x0041_6810 false;
        real_strncpy s15 f_00416ce0__generated OVERRIDE_00416CE0 0x0041_6ce0 false;
        real_sprintf s15 f_00417828__generated OVERRIDE_00417828 0x0041_7828 false;
        real_vsprintf s15 f_004186c8__generated OVERRIDE_004186C8 0x0041_86c8 false;
    }
    frees {
        free_delete s10 f_00317e50__generated OVERRIDE_00317E50 0x0031_7e50;
        free_memory s10 f_00317e98__generated OVERRIDE_00317E98 0x0031_7e98;
    }
    either {
        either_set_token s14 f_003ec0f8__generated OVERRIDE_003EC0F8 0x003e_c0f8 4 [Text(2)];
        either_set_string s14 f_003ec180__generated OVERRIDE_003EC180 0x003e_c180 4 [Text(2), Text(3)];
        either_string_new s10 f_003182d8__generated OVERRIDE_003182D8 0x0031_82d8 2 [Text(1)];
        either_string_assign s10 f_003184e8__generated OVERRIDE_003184E8 0x0031_84e8 2 [Text(1)];
    }
    producers {
        value_add_entry s07 f_002620d8__generated OVERRIDE_002620D8 0x0026_20d8;
        value_get_date_fields s14 f_003edd70__generated OVERRIDE_003EDD70 0x003e_dd70;
    }
}

fn map(_: &mut Cpu, call: &[u64; 7]) -> Map {
    if PRODUCERS.contains(&(call[0] as u32)) {
        return Map::Drop(0);
    }
    Map::Keep
}

#[derive(Clone, Copy, Default)]
struct Mode {
    /// Callees without a scripted answer leave `v0` as they find it.
    keep_v0: bool,
    /// An event is due at every loop head.
    events: bool,
    unwind_at: Option<usize>,
}

fn setup(c: &mut Cpu, seed: u32, mode: Mode) {
    let row = row();
    let mut r = fakes::machine(c, seed, 0x6e5d_0000 ^ u64::from(row.entry), 0);
    difftest::elf_image(c);
    difftest::fill(c, &mut r, BASE, SPAN / 4);
    c.bus.write32(GAME_GP - 0xc8, LOBBY);
    c.bus.write32(LOBBY + 0x80, OWN_NAME);
    put_text(c, OWN_NAME, b"me");
    // An event list with one event.
    c.bus.write32(LOBBY + 0xf0, EVENTS);
    c.bus.write32(EVENTS + 4, EVENTS + 0x10);
    c.hooks.miss = virtual_call;
    if mode.events {
        c.next_event = 0;
        c.hooks.event = loop_event;
    }
    c.pc = row.entry;
    arm();
    let mut script = Script {
        salt: u64::from(seed) << 8 ^ u64::from(row.entry),
        keep_v0: mode.keep_v0,
        unwind_at: mode.unwind_at,
        ..Script::default()
    };
    script.always(ALLOC, sx(EVENT_NODE));
    (row.fixture)(c, &mut r, &mut script, seed);
    SCRIPT.with(|s| *s.borrow_mut() = Some(script));
}

/// Runs one side and takes its script down.
fn run(c: &mut Cpu, body: GuestFn) -> (Outcome, Script) {
    body(c);
    let mut script = SCRIPT.take().expect("a script");
    let outcome = Outcome {
        calls: std::mem::take(&mut script.calls),
        events: std::mem::take(&mut script.events),
        v0: c.g[V0][0],
        f0: c.f[0],
        pc: c.pc,
        sp: c.g[SP][0],
        ra: c.g[RA][0],
    };
    (outcome, script)
}

fn old_side(c: &mut Cpu) {
    let (outcome, _) = run(c, row().old);
    let targets = outcome.calls.iter().map(|call| call.target).collect();
    EXITS.with(|e| e.borrow_mut().insert((targets, outcome.v0)));
    OLD.with(|o| *o.borrow_mut() = Some(outcome));
}

fn typed_side(c: &mut Cpu) {
    let row = row();
    let (typed, script) = run(c, typed(&row));
    let old = OLD.take().expect("the old side ran first");
    let at = format!("seed {}", (script.salt ^ u64::from(row.entry)) >> 8);
    assert_same(&old.calls, &typed.calls, &format!("{at}: call"));
    assert_same(&old.events, &typed.events, &format!("{at}: event"));
    assert_eq!(old.v0, typed.v0, "{at}: v0");
    assert_eq!(old.f0, typed.f0, "{at}: f0");
    assert_eq!(old.pc, typed.pc, "{at}: pc");
    assert_eq!(old.sp, typed.sp, "{at}: sp");
    assert_eq!(old.ra, typed.ra, "{at}: ra");
}

fn assert_same<T: PartialEq + std::fmt::Debug>(old: &[T], typed: &[T], at: &str) {
    let count = old.len().max(typed.len());
    if let Some(n) = (0..count).find(|&n| old.get(n) != typed.get(n)) {
        let (old, typed) = (old.get(n), typed.get(n));
        panic!("{at} {n} differs\nold:   {old:x?}\ntyped: {typed:x?}");
    }
}

fn compare(mode: Mode) {
    fakes::boundary_mapped(
        old_side,
        typed_side,
        row().seeds,
        &|c, seed| setup(c, seed, mode),
        map,
        &[STACK, HEAP],
    );
}

/// On each seed, every call unwinds in turn. Both bodies stop there with the same calls, memory,
/// `pc` and `sp`, and store nothing after it.
fn unwinds(seeds: u32) {
    let row = row();
    let mut unwound = BTreeSet::new();
    for seed in 0..difftest::seed_count(seeds) {
        let end = |unwind_at: Option<usize>, body: GuestFn| {
            let mut c = difftest::fresh();
            let mode = Mode {
                unwind_at,
                ..Mode::default()
            };
            setup(&mut c, seed, mode);
            let (outcome, script) = run(&mut c, body);
            let memory = snapshot(&mut c);
            (outcome, script, memory)
        };
        let total = end(None, row.old).0.calls.len();
        for n in 0..total {
            let at = format!("seed {seed}, call {n} of {total} unwinds");
            let old = end(Some(n), row.old);
            let typed = end(Some(n), typed(&row));
            for (side, (outcome, script, memory)) in [("old", &old), ("typed", &typed)] {
                assert_eq!(outcome.calls.len(), n + 1, "{at}: {side} went on");
                assert_eq!(outcome.pc, UNWOUND_PC | (n as u32) << 4, "{at}: {side} pc");
                let then = script.at_unwind.as_ref().expect("the unwinding call");
                assert!(then == memory, "{at}: {side} stored after it");
            }
            assert_same(&old.0.calls, &typed.0.calls, &at);
            assert!(old.2 == typed.2, "{at}: memory differs");
            let target = old.0.calls.last().map(|call| call.target);
            if target == Some(CONNECT) {
                // Its texts were on the heap. Now they are under the frame.
                assert!(typed.0.sp < old.0.sp, "{at}: sp");
            } else {
                assert_eq!(old.0.sp, typed.0.sp, "{at}: sp");
            }
            unwound.extend(target);
        }
    }
    let all_seeds = difftest::seed_count(seeds) == seeds;
    let exits = row.exits.iter().filter(|_| all_seeds);
    for target in exits.flat_map(|(calls, _)| *calls) {
        assert!(unwound.contains(target), "{target:#x} never unwound");
    }
}

/// Runs `row` in every way the module documentation lists.
pub(crate) fn check(row: Row) {
    ROW.set(Some(row));
    EXITS.with(|e| e.borrow_mut().clear());
    compare(Mode::default());
    let seen = EXITS.take();
    // Fewer seeds than the row wants (`SSX3_DIFF_SEEDS`) need not reach every exit.
    let all_seeds = difftest::seed_count(row.seeds) == row.seeds;
    for (calls, v0) in row.exits.iter().filter(|_| all_seeds) {
        let taken = |(s, v): &(Vec<u32>, u64)| s == calls && v0.is_none_or(|want| want == *v);
        assert!(
            seen.iter().any(taken),
            "no seed took the exit with calls {calls:x?} and v0 {v0:x?}; seen: {seen:x?}"
        );
    }
    compare(Mode {
        keep_v0: true,
        events: true,
        unwind_at: None,
    });
    unwinds(row.seeds);
}

/// Runs the installed form of `row` alone, for inputs on which it differs from the original.
/// Returns what it did, and the machine.
pub(crate) fn alone(row: Row, seed: u32) -> (Outcome, Box<Cpu>) {
    ROW.set(Some(row));
    let mut c = difftest::fresh();
    setup(&mut c, seed, Mode::default());
    let (outcome, _) = run(&mut c, typed(&row));
    (outcome, c)
}

// --- Fixtures. ---------------------------------------------------------------------------------

pub(crate) fn rand64(r: &mut Rng) -> u64 {
    u64::from(r.next_u32()) << 32 | u64::from(r.next_u32())
}

pub(crate) fn pick<T: Copy>(r: &mut Rng, of: &[T]) -> T {
    of[r.next_u32() as usize % of.len()]
}

/// `a` as a compiled `lw` leaves it, or one time in four under a random upper half: a pointer
/// whose user may only look at the low word.
pub(crate) fn pointer(r: &mut Rng, a: u32) -> u64 {
    if r.next_u32() % 4 == 0 {
        u64::from(r.next_u32()) << 32 | u64::from(a)
    } else {
        sx(a)
    }
}

pub(crate) fn put_text(c: &mut Cpu, at: u32, text: &[u8]) {
    for (at, &byte) in (at..).zip(text.iter().chain(&[0])) {
        c.bus.write8(at, byte);
    }
}

/// The text number `slot`: where it is.
pub(crate) fn text(c: &mut Cpu, slot: u32, text: &[u8]) -> u32 {
    assert!((text.len() as u32) < TEXT_SIZE);
    let at = TEXTS + slot * TEXT_SIZE;
    assert!(at + TEXT_SIZE <= BASE + SPAN);
    put_text(c, at, text);
    at
}

/// Zeros where the function's frames will be.
pub(crate) fn clear_stack(c: &mut Cpu) {
    for at in STACK.step_by(4) {
        c.bus.write32(at, 0);
    }
}

/// The opposite of [`clear_stack`].
pub(crate) fn dirty_stack(c: &mut Cpu) {
    for at in STACK.step_by(4) {
        c.bus.write32(at, 0xffff_ffff);
    }
}

/// The arguments of the call.
pub(crate) fn args(c: &mut Cpu, words: &[u64]) {
    for (r, &word) in (A0..=T3).zip(words) {
        c.g[r][0] = word;
    }
}

pub(crate) fn letters(count: usize) -> Vec<u8> {
    (b'a'..=b'z').cycle().take(count).collect()
}
