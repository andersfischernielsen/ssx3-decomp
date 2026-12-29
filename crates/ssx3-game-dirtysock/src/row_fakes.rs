//! Test harness for functions that fill a record on their stack, shared by the suites that name
//! the callees ([`Suite`]).
//!
//! The generated body runs with the real string and record functions (the stand-ins of a suite),
//! while the typed one holds their results as Rust values, so those calls are not compared. Every
//! other callee is faked on both sides: a fake journals `v0`, its whole argument registers and the
//! memory it is lent, may change memory, clobbers the scratch registers and answers. A stand-in
//! called on an object outside the stack can be such a fake too.
//!
//! [`check`] runs a [`Row`] as it is; with callees that leave `v0` alone and an event due at every
//! loop head; and with every call unwinding in turn.
//!
//! As in [`fakes::boundary`], the frames below the fixture's `sp` are each side's own: their RAM is
//! not compared, a pointer into them (in a call's arguments, a stack argument, `v0`) counts as one
//! token, and `sp` is not compared after an unwinding call (the old body leaves its frame open,
//! the typed side puts back what it lent with `scratch::lend`).

use crate::difftest::fakes::{self, Map, mix};
use crate::difftest::{self, DATA, Rng};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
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
const TEXTS: u32 = BASE + 0x4000;
const TEXT_SIZE: u32 = 0x1200;

/// The frames of both sides are in the first range; the strings that the generated bodies keep on
/// the heap are in the second.
const STACK: Range<u32> = difftest::SP - 0x4000..difftest::SP;
const HEAP: Range<u32> = difftest::SP - 0x1_0000..difftest::SP - 0x4000;

const MAX_CALLS: usize = 6000;
const UNWOUND_PC: u32 = 0xdead_0000;

/// Memory that a callee reads.
#[derive(Clone, Copy)]
pub(crate) enum Look {
    /// The text that this argument points to.
    Text(usize),
    /// This many bytes at the argument.
    Bytes(usize, u32),
    /// The text that the word at this offset from the argument points to.
    TextAt(usize, u32),
    /// The text in this argument, which the two sides keep at different addresses.
    MovedText(usize),
    /// The word at this offset from `sp`, where the callee's stack arguments are.
    Stack(u32),
    /// Nothing: this callee always answers, so `v0` before it is not compared.
    Answers,
    /// Nothing: the caller drops the answer of this callee, so `v0` before it is not compared.
    Dropped,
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
type Reply = fn(&mut Cpu) -> u64;

/// The script of one run: what the fakes answer and do, and what they saw.
#[derive(Default)]
pub(crate) struct Script {
    salt: u64,
    answers: BTreeMap<(u32, u32), u64>,
    always: BTreeMap<u32, u64>,
    effects: BTreeMap<u32, Effect>,
    replies: BTreeMap<u32, Reply>,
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

    /// `target` answers what `reply` makes of its arguments.
    pub(crate) fn reply(&mut self, target: u32, reply: Reply) {
        self.replies.insert(target, reply);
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
    static SUITE: Cell<Option<&'static Suite>> = const { Cell::new(None) };
    static ROW: Cell<Option<Row>> = const { Cell::new(None) };
    static OLD: RefCell<Option<Outcome>> = const { RefCell::new(None) };
    static EXITS: RefCell<BTreeSet<(Vec<u32>, u64)>> = const { RefCell::new(BTreeSet::new()) };
    /// Inside a stand-in: real code only. The flag says whether it stores a field; the event
    /// checks of such a stand-in are not compared.
    pub(crate) static INSIDE: Cell<Option<bool>> = const { Cell::new(None) };
}

fn with_script<T>(f: impl FnOnce(&mut Script) -> T) -> T {
    SCRIPT.with(|s| f(s.borrow_mut().as_mut().expect("a script")))
}

/// Whether the suite of this name runs, outside a stand-in.
pub(crate) fn active(name: &str) -> bool {
    SCRIPT.with(|s| s.borrow().is_some()) && INSIDE.get().is_none() && suite().name == name
}

fn suite() -> &'static Suite {
    SUITE.get().expect("a suite")
}

pub(crate) fn row() -> Row {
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

pub(crate) fn answer(c: &mut Cpu, target: u32, lanes: usize, looks: &[Look]) {
    // Every address inside a function leads to its slot.
    assert_eq!(c.pc, target, "a call into {target:#x}");
    let mut words = [0; 8];
    for (word, r) in words.iter_mut().zip(A0..=T3).take(lanes) {
        *word = c.g[r][0];
    }
    let mut lent = Vec::new();
    for &look in looks {
        lent.push(match look {
            Dropped | Answers => continue,
            Stack(offset) => {
                let at = c.g[SP][0] as u32 + offset;
                let word = on_stack_token(c.bus.read32(at).into()) as u32;
                word.to_le_bytes().to_vec()
            }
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
    // Pointers into the frames count as one token: the two sides lay them out differently.
    let words = words.map(on_stack_token);
    let pointer = suite().virtuals.iter().any(|(at, ..)| *at == target);
    let dropped = looks.iter().any(|look| matches!(look, Dropped | Answers));
    let answers = dropped || suite().always_answer && !pointer;
    let v0 = if answers {
        0
    } else {
        on_stack_token(c.g[V0][0])
    };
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
    if let Some(reply) = with_script(|s| s.replies.get(&target).copied()) {
        let v0 = reply(c);
        with_script(|s| s.always.insert(target, v0));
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
            None if s.keep_v0 && !answers => {}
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

/// A call through a function pointer.
fn virtual_call(c: &mut Cpu, target: u32) {
    let found = suite().virtuals.iter().find(|(at, ..)| *at == target);
    let (_, lanes, looks) = found.unwrap_or_else(|| panic!("a call to {target:#x}"));
    answer(c, target, *lanes, looks);
}

/// The real function, with its whole call tree left out of the comparison.
pub(crate) fn stand_in(c: &mut Cpu, body: GuestFn, stores: bool) {
    INSIDE.set(Some(stores));
    fakes::fold(c, body);
    INSIDE.set(None);
}

pub(crate) fn on_stack(at: u64) -> bool {
    STACK.contains(&(at as u32))
}

/// A register value, or one token for a pointer into the frames below the fixture's `sp`
/// ([`difftest::vectors::value_or_stack`], as [`fakes::boundary`] counts them).
fn on_stack_token(v: u64) -> u64 {
    difftest::vectors::value_or_stack(v, &STACK)
}

/// Memory for the strings of the generated bodies, for `operator new` inside a stand-in.
pub(crate) fn heap(c: &mut Cpu) -> bool {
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
    if INSIDE.get() != Some(true)
        && c.pc < LIBC
        && !suite().silent.iter().any(|loops| loops.contains(&c.pc))
    {
        let at = c.pc;
        with_script(|s| {
            s.events.push((s.calls.len(), at));
            assert!(s.events.len() < 20_000, "a loop without an end");
        });
    }
    false
}

/// `operator new`, whose fake also serves the strings of the generated bodies.
pub(crate) const ALLOC: u32 = 0x0031_7d70;

/// The callees of a suite: defines its `PRODUCERS` and `arm`.
macro_rules! callees {
    (
        suite $suite:literal;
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
            if !active($suite) {
                return fall_back(c, prev_cell($fake), ssx3_ee::$shard::$generated);
            }
            answer(c, $target, $lanes, &[$($look),*]);
        })*
        $(fn $name(c: &mut Cpu) {
            fn body(c: &mut Cpu) {
                fall_back(c, prev_cell($name), ssx3_ee::$sshard::$sgenerated);
            }
            if active($suite) {
                // BuddyMan_Connect returns the second destructor's v0.
                // Run its original body, the installed destructor is void.
                if $starget == 0x0031_8260 && $crate::row_fakes::row().entry == 0x0026_1248 {
                    stand_in(c, ssx3_ee::$sshard::$sgenerated, $stores);
                } else {
                    stand_in(c, body, $stores);
                }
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
            if !active($suite) {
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
                $(hook(ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)), $fake, prev_cell($fake));)*
                $(hook(ssx3_game_base::ports::named(stringify!(ssx3_ee::$sshard::$sslot)), $name, prev_cell($name));)*
                $(hook(ssx3_game_base::ports::named(stringify!(ssx3_ee::$fshard::$fslot)), $free, prev_cell($free));)*
                $(hook(ssx3_game_base::ports::named(stringify!(ssx3_ee::$eshard::$eslot)), $either, prev_cell($either));)*
            });
        }
    };
}
pub(crate) use callees;

/// The callees and the shared objects of a group of rows.
pub(crate) struct Suite {
    /// As in its `callees!`.
    pub name: &'static str,
    /// Puts the fakes and stand-ins in the slots.
    pub arm: fn(),
    /// Targets of function pointers, each with what [`answer`] takes.
    pub virtuals: &'static [(u32, usize, &'static [Look])],
    /// Whether each function that is called by its address sets `v0` on every path. What was there
    /// before the call is not compared then.
    pub always_answer: bool,
    /// Whether the typed side makes the calls of this one (`(target, a0..a3, ..)`), but not it.
    pub produces: fn(&[u64; 7]) -> bool,
    /// Loop heads that are not compared.
    pub silent: &'static [Range<u32>],
    /// Sets up the shared objects.
    pub prepare: fn(&mut Cpu, &mut Script),
}

fn map(_: &mut Cpu, call: &[u64; 7]) -> Map {
    if (suite().produces)(call) {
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
    c.hooks.miss = virtual_call;
    if mode.events {
        c.next_event = 0;
        c.hooks.event = loop_event;
    }
    c.pc = row.entry;
    (suite().arm)();
    let mut script = Script {
        salt: u64::from(seed) << 8 ^ u64::from(row.entry),
        keep_v0: mode.keep_v0,
        unwind_at: mode.unwind_at,
        ..Script::default()
    };
    (suite().prepare)(c, &mut script);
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
        v0: on_stack_token(c.g[V0][0]),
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
    // The recorded outcome covers what this compares beyond the harness (the replay has no old
    // side to compare with).
    let o = &typed;
    difftest::vectors::note_debug(&(&o.calls, &o.events, o.v0, o.f0, o.pc, o.sp, o.ra));
    if difftest::vectors::replay() {
        return;
    }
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

/// On each seed, every call unwinds in turn. Both bodies stop there with the same calls, memory
/// and `pc`, and store nothing after it. `sp` is not compared: the old body leaves its frame
/// below it, while the typed side puts back what it lent (`scratch::lend`).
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
        let replay = difftest::vectors::replay();
        let total = end(None, if replay { typed(&row) } else { row.old })
            .0
            .calls
            .len();
        for n in 0..total {
            let at = format!("seed {seed}, call {n} of {total} unwinds");
            let typed = end(Some(n), typed(&row));
            let mut d = difftest::vectors::Digest::default();
            d.u64(typed.0.sp);
            d.u64(typed.0.v0);
            difftest::vectors::check_outcome(seed * MAX_CALLS as u32 + n as u32, &d);
            if replay {
                assert_eq!(typed.0.calls.len(), n + 1, "{at}");
                assert_eq!(typed.0.pc, UNWOUND_PC | (n as u32) << 4, "{at}");
                assert!(
                    typed.1.at_unwind.as_ref() == Some(&typed.2),
                    "{at}: stored after unwind"
                );
                unwound.extend(typed.0.calls.last().map(|c| c.target));
                continue;
            }
            let old = end(Some(n), row.old);
            for (side, (outcome, script, memory)) in [("old", &old), ("typed", &typed)] {
                assert_eq!(outcome.calls.len(), n + 1, "{at}: {side} went on");
                assert_eq!(outcome.pc, UNWOUND_PC | (n as u32) << 4, "{at}: {side} pc");
                let then = script.at_unwind.as_ref().expect("the unwinding call");
                assert!(then == memory, "{at}: {side} stored after it");
            }
            assert_same(&old.0.calls, &typed.0.calls, &at);
            assert_eq!(old.0.v0, typed.0.v0, "{at}: v0");
            assert!(old.2 == typed.2, "{at}: memory differs");
            unwound.extend(old.0.calls.last().map(|call| call.target));
        }
    }
    let all_seeds = difftest::seed_count(seeds) == seeds;
    let exits = row.exits.iter().filter(|_| all_seeds);
    for target in exits.flat_map(|(calls, _)| *calls) {
        assert!(unwound.contains(target), "{target:#x} never unwound");
    }
}

/// Runs `row` in every way the module documentation lists.
pub(crate) fn check(suite: &'static Suite, row: Row) {
    check_answers(suite, row);
    unwinds(row.seeds);
}

/// [`check`] without unwinding calls, for a function that makes thousands of them.
pub(crate) fn check_answers(suite: &'static Suite, row: Row) {
    SUITE.set(Some(suite));
    ROW.set(Some(row));
    EXITS.with(|e| e.borrow_mut().clear());
    compare(Mode::default());
    let seen = EXITS.take();
    // Fewer seeds than the row wants (`SSX3_DIFF_SEEDS`) need not reach every exit, and a replay
    // has no old side to see them (they were checked when the outcomes were recorded).
    let all_seeds = difftest::seed_count(row.seeds) == row.seeds && !difftest::vectors::replay();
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
}

/// Runs the installed form of `row` alone, for inputs on which it differs from the original.
/// Returns what it did, and the machine.
pub(crate) fn alone(suite: &'static Suite, row: Row, seed: u32) -> (Outcome, Box<Cpu>) {
    SUITE.set(Some(suite));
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
