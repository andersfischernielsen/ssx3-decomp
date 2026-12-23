//! Test harness for the functions that ask another one to fill a record on their stack.
//!
//! The generated body runs against the real record writers (the producers below); the typed one
//! holds their answers as Rust values. So the calls to a producer itself exist on one side only
//! and are not compared, while every call a producer makes is. What the producers and the
//! functions under test call beyond that is faked on both sides: a fake journals its whole
//! argument registers, may change memory, clobbers the scratch registers and answers.
//!
//! [`check`] runs a [`Row`] four ways: as it is, with last calls that leave `v0` alone and an event
//! due at every loop head, with the installed producers in place of the generated ones, and with
//! every call unwinding in turn.

use crate::difftest::fakes::{self, fall_back, hook, mix, prev_cell, Map};
use crate::difftest::{Rng, DATA};
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;
use std::sync::atomic::AtomicUsize;

/// Fixture memory: `BASE .. BASE + SPAN`. The harness owns the first `0x1000` bytes.
pub(crate) const BASE: u32 = DATA + 0x6e_0000;
const SPAN: u32 = 0x1_0000;

/// Objects for the rows to use.
pub(crate) const OBJECT: u32 = BASE + 0x1000;
pub(crate) const OTHER: u32 = BASE + 0x4000;
/// A driver stream and two of its requests ([`driver_stream`]).
const STREAM: u32 = BASE + 0x200;
const REQUEST: u32 = BASE + 0x400;
const OTHER_REQUEST: u32 = BASE + 0x480;

const MAX_CALLS: u32 = 64;
const UNWOUND_PC: u32 = 0xdead_0000;

/// One faked call: the function, the argument registers it reads (`a0..a3`, `t0..t3`; the rest
/// 0), and `f12`, `f13` for a function that takes floats.
#[derive(Clone, Debug, PartialEq)]
struct Call {
    target: u32,
    words: [u64; 8],
    floats: [u32; 2],
}

type Effect = Box<dyn Fn(&mut Cpu, u32)>;

/// The script of one run: what the fakes answer and do, and what they saw.
#[derive(Default)]
pub(crate) struct Script {
    salt: u64,
    /// `v0` and `f0` by callee and how often it was called before; without one, `always`, and
    /// without that a hash of the call's number.
    words: BTreeMap<(u32, u32), u64>,
    always: BTreeMap<u32, u64>,
    floats: BTreeMap<(u32, u32), u32>,
    /// What a callee does to memory, given how often it was called before.
    effects: BTreeMap<u32, Effect>,
    /// The call that also stores a word: its number, the address and the word.
    store: Option<(u32, u32, u32)>,
    unwind_at: Option<u32>,
    /// Callees that leave `v0` as they find it.
    keep_v0: BTreeSet<u32>,
    installed: bool,
    /// How many argument registers the target of a virtual call gets.
    lanes: BTreeMap<u32, usize>,
    times: BTreeMap<u32, u32>,
    calls: Vec<Call>,
    /// The loop heads where the function under test delivered an event, each with the number of
    /// calls before it.
    events: Vec<(usize, u32)>,
    /// How far the producers now running are below the stack of the typed side.
    hidden: i32,
    /// The memory and `hidden` as the unwinding call left them.
    at_unwind: Option<(Vec<u32>, i32)>,
}

impl Script {
    /// `target` answers `v0`s in order; calls past the end get the default answer.
    pub(crate) fn answers(&mut self, target: u32, v0: &[u64]) {
        for (n, v) in (0..).zip(v0) {
            self.words.insert((target, n), *v);
        }
    }

    /// `target` also runs `effect`, which gets how often it was called before.
    pub(crate) fn effect(&mut self, target: u32, effect: impl Fn(&mut Cpu, u32) + 'static) {
        self.effects.insert(target, Box::new(effect));
    }

    /// Call number `call` also stores `value` at `addr`: a callee that changes the caller's
    /// objects.
    pub(crate) fn store_at(&mut self, call: u32, addr: u32, value: u32) {
        self.store = Some((call, addr, value));
    }
}

/// What a function returns.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Returns {
    /// Its own answer in `v0`.
    Word,
    /// What the last call left in `v0`, on some path.
    LastCall,
    Float,
    Nothing,
}

type Fixture = fn(&mut Cpu, &mut Rng, &mut Script, u32);

/// A function under test.
#[derive(Clone, Copy)]
pub(crate) struct Row {
    pub entry: u32,
    pub old: fn(&mut Cpu),
    /// The table that holds the typed adapter.
    pub table: &'static [(u32, GuestFn, &'static str)],
    pub returns: Returns,
    pub seeds: u32,
    /// Seeds whose calls all unwind in turn.
    pub unwind_seeds: u32,
    pub fixture: Fixture,
    /// Exits that some seed must take: the calls made, without the ones inside the driver's
    /// queries, and `v0` where the exit fixes it.
    pub exits: &'static [(&'static [u32], Option<u64>)],
    /// Producers the typed side calls by address too, so that these calls are compared.
    pub kept: &'static [u32],
    /// Memory outside the fixture range that must be as the unwinding call left it.
    pub watch: &'static [Range<u32>],
}

struct Outcome {
    calls: Vec<Call>,
    events: Vec<(usize, u32)>,
    v0: u64,
    f0: u32,
    pc: u32,
    sp: u64,
}

thread_local! {
    static SCRIPT: RefCell<Option<Script>> = const { RefCell::new(None) };
    static ROW: Cell<Option<Row>> = const { Cell::new(None) };
    static OLD: RefCell<Option<Outcome>> = const { RefCell::new(None) };
    static EXITS: RefCell<BTreeSet<(Vec<u32>, u64)>> = const { RefCell::new(BTreeSet::new()) };
}

fn with_script<T>(f: impl FnOnce(&mut Script) -> T) -> T {
    SCRIPT.with(|s| f(s.borrow_mut().as_mut().expect("a script")))
}

fn active() -> bool {
    SCRIPT.with(|s| s.borrow().is_some())
}

fn row() -> Row {
    ROW.with(|r| r.get()).expect("a row")
}

fn typed_entry(table: &[(u32, GuestFn, &str)], entry: u32) -> GuestFn {
    table
        .iter()
        .find(|(at, ..)| *at == entry)
        .unwrap_or_else(|| panic!("{entry:#x} is not installed"))
        .1
}

fn snapshot(c: &mut Cpu) -> Vec<u32> {
    let mut words = Vec::new();
    for range in std::iter::once(&(BASE..BASE + SPAN)).chain(row().watch) {
        words.extend(range.clone().step_by(4).map(|a| c.bus.read32(a)));
    }
    words
}

/// A fake for `target`, which reads `lanes` argument registers and, with `floats`, `f12` and
/// `f13`.
fn answer(c: &mut Cpu, target: u32, lanes: usize, floats: bool) {
    let mut call = Call {
        target,
        words: [0; 8],
        floats: [0; 2],
    };
    for (word, r) in call.words.iter_mut().zip(A0..=T3).take(lanes) {
        *word = c.g[r][0];
    }
    if floats {
        call.floats = [c.f[12], c.f[13]];
    }
    let (n, time, effect) = with_script(|s| {
        let n = s.calls.len() as u32;
        assert!(n < MAX_CALLS, "{n} calls");
        s.calls.push(call);
        let time = s.times.entry(target).or_default();
        *time += 1;
        (n, *time - 1, s.effects.remove(&target))
    });
    if let Some(effect) = effect {
        effect(c, time);
        with_script(|s| s.effects.insert(target, effect));
    }
    if let Some((at, addr, value)) = with_script(|s| s.store) {
        if at == n {
            c.bus.write32(addr, value);
        }
    }
    let unwinds = with_script(|s| s.unwind_at) == Some(n);
    if unwinds {
        let memory = snapshot(c);
        with_script(|s| s.at_unwind = Some((memory, s.hidden)));
    }
    let noise = with_script(|s| {
        let scripted = s.words.get(&(target, time)).or(s.always.get(&target));
        let noise = mix(s.salt ^ u64::from(n + 1) << 40);
        match scripted {
            Some(v) => c.g[V0][0] = *v,
            None if s.keep_v0.contains(&target) => {}
            None => c.g[V0][0] = noise,
        }
        c.f[0] = *s.floats.get(&(target, time)).unwrap_or(&(0x3f80_0001 + n));
        noise
    });
    for r in [AT, V1, A0, A1, A2, A3, T0, T1, T2, T3] {
        c.g[r][0] = mix(noise + r as u64);
    }
    c.f[1] = 0x3fc0_0001 + n;
    c.f[12] = 0x4000_0001 + n;
    c.f[13] = 0x4040_0001 + n;
    c.pc = if unwinds {
        UNWOUND_PC | n << 4
    } else {
        c.g[RA][0] as u32
    };
}

/// The event hook of [`Mode::events`]. The loops of other functions are for their own rows.
fn loop_event(c: &mut Cpu) -> bool {
    let function = |pc| ssx3_ee_rt::funcs::lookup(pc).map(|f| f as usize);
    if active() && function(c.pc) == function(row().entry) {
        with_script(|s| {
            s.events.push((s.calls.len(), c.pc));
            assert!(s.events.len() < 10_000, "a loop without an end");
        });
    }
    false
}

/// The target of a virtual call, or of any other address without a function.
fn virtual_call(c: &mut Cpu, target: u32) {
    if !active() {
        return fakes::fake_call(c, target);
    }
    let lanes = with_script(|s| s.lanes.get(&target).copied());
    answer(
        c,
        target,
        lanes.expect("the lanes of a virtual target"),
        false,
    );
}

/// A producer on the side that calls it by address: the generated body, or the typed one if there
/// is one and the script asks for it.
/// `frame` is how much further down than the value form's its calls run.
fn produce(
    c: &mut Cpu,
    prev: &AtomicUsize,
    generated: fn(&mut Cpu),
    target: u32,
    frame: i32,
    table: &[(u32, GuestFn, &str)],
) {
    if !active() {
        return fall_back(c, prev, generated);
    }
    let ra = c.g[RA][0] as u32;
    let installed = table.iter().find(|(at, ..)| *at == target);
    let (body, frame) = match installed {
        Some((_, typed, _)) if with_script(|s| s.installed) => (*typed, 0),
        _ => (generated, frame),
    };
    with_script(|s| s.hidden += frame);
    body(c);
    // An unwound call has not given its stack back.
    if c.pc == ra {
        with_script(|s| s.hidden -= frame);
    }
}

macro_rules! callees {
    (
        fakes { $($fake:ident $shard:ident $generated:ident $slot:ident $target:literal $lanes:literal $floats:literal;)* }
        producers { $($producer:ident $pshard:ident $pgenerated:ident $pslot:ident $ptarget:literal $frame:literal $table:expr;)* }
    ) => {
        $(fn $fake(c: &mut Cpu) {
            if !active() {
                return fall_back(c, prev_cell($fake), ssx3_ee::$shard::$generated);
            }
            answer(c, $target, $lanes, $floats);
        })*
        $(fn $producer(c: &mut Cpu) {
            produce(
                c,
                prev_cell($producer),
                ssx3_ee::$pshard::$pgenerated,
                $ptarget,
                $frame,
                $table,
            );
        })*
        const PRODUCERS: &[u32] = &[$($ptarget),*];
        fn arm() {
            static ONCE: std::sync::Once = std::sync::Once::new();
            ONCE.call_once(|| {
                use std::ptr::addr_of_mut;
                $(hook(addr_of_mut!(ssx3_ee::$shard::$slot), $fake, prev_cell($fake));)*
                $(hook(addr_of_mut!(ssx3_ee::$pshard::$pslot), $producer, prev_cell($producer));)*
            });
        }
    };
}

// Each fake with the number of argument registers the real function reads, and whether it takes
// floats. Each producer with the stack its generated body has below the value form.
callees! {
    fakes {
        fake_lock s13 f_003b58a0__generated OVERRIDE_003B58A0 0x003b_58a0 0 false;
        fake_unlock s13 f_003b58d8__generated OVERRIDE_003B58D8 0x003b_58d8 0 false;
        fake_get_stream s13 f_003b6a38__generated OVERRIDE_003B6A38 0x003b_6a38 1 false;
        fake_find_request s13 f_003b7a70__generated OVERRIDE_003B7A70 0x003b_7a70 1 false;
        fake_umul s13 f_003c6380__generated OVERRIDE_003C6380 0x003c_6380 2 false;
        fake_udiv s13 f_003c64a8__generated OVERRIDE_003C64A8 0x003c_64a8 2 false;
        fake_buffered_bytes s13 f_003c6c98__generated OVERRIDE_003C6C98 0x003c_6c98 1 false;
        fake_channel_bytes s14 f_003e14c8__generated OVERRIDE_003E14C8 0x003e_14c8 1 false;
        fake_set_prebuffer s13 f_003b7d80__generated OVERRIDE_003B7D80 0x003b_7d80 2 false;
        fake_queue s13 f_003b78d8__generated OVERRIDE_003B78D8 0x003b_78d8 4 false;
        fake_play_trick s08 f_002a73a8__generated OVERRIDE_002A73A8 0x002a_73a8 3 false;
    }
    producers {
        stream_status s13 f_003b7b48__generated OVERRIDE_003B7B48 0x003b_7b48 0x50 ssx3_game_sys::sndstrm::TYPED;
        request_status s13 f_003b7c40__generated OVERRIDE_003B7C40 0x003b_7c40 0x50 ssx3_game_sys::sndstrm::TYPED;
        buffer_status s08 f_002aa020__generated OVERRIDE_002AA020 0x002a_a020 0 crate::streamsys::TYPED;
        buffer_request_status s08 f_002aa068__generated OVERRIDE_002AA068 0x002a_a068 0 crate::streamsys::TYPED;
        find_entry s14 f_003e2768__generated OVERRIDE_003E2768 0x003e_2768 0xe0 ssx3_game_sys::ealib::TYPED;
        find_entry_forward s14 f_003e2ce0__generated OVERRIDE_003E2CE0 0x003e_2ce0 0x10 ssx3_game_sys::ealib::TYPED;
    }
}

const GET_STREAM: u32 = 0x003b_6a38;
const FIND_REQUEST: u32 = 0x003b_7a70;
const UMUL: u32 = 0x003c_6380;
const UDIV: u32 = 0x003c_64a8;
const BUFFERED_BYTES: u32 = 0x003c_6c98;
const CHANNEL_BYTES: u32 = 0x003e_14c8;
/// The calls inside the driver's status queries, which [`Row::exits`] leaves out.
const INNER: [u32; 6] = [
    GET_STREAM,
    FIND_REQUEST,
    UMUL,
    UDIV,
    BUFFERED_BYTES,
    CHANNEL_BYTES,
];

/// A producer is a value on the typed side: its call is not compared, the calls it makes are.
fn map(c: &mut Cpu, call: &[u64; 7]) -> Map {
    let target = call[0] as u32;
    if PRODUCERS.contains(&target) && !row().kept.contains(&target) {
        return Map::Drop(0);
    }
    fakes::kernel_map(c, call)
}

#[derive(Clone, Copy, Default)]
struct Mode {
    /// The last call of every exit leaves `v0` as it finds it.
    keep_v0: bool,
    /// An event is due at every loop head.
    events: bool,
    installed: bool,
    unwind_at: Option<u32>,
}

fn setup(c: &mut Cpu, seed: u32, mode: Mode) {
    let row = row();
    let mut r = fakes::machine(c, seed, 0x6e5d_0000 ^ u64::from(row.entry), 0);
    c.hooks.miss = virtual_call;
    if mode.events {
        c.next_event = 0;
        c.hooks.event = loop_event;
    }
    c.pc = row.entry;
    arm();
    let mut script = Script {
        salt: u64::from(seed) << 8 ^ u64::from(row.entry),
        keep_v0: if mode.keep_v0 {
            let last = |(calls, _): &(&[u32], _)| calls.last().copied();
            let mut keep: BTreeSet<u32> = row.exits.iter().filter_map(last).collect();
            // By the digit sum: the rows pick their cases by `seed` modulo something.
            if seed.count_ones() % 2 == 1 {
                // Not the ones that other calls follow, so those find their answer in `v0`.
                for (calls, _) in row.exits {
                    let before_last = &calls[..calls.len().saturating_sub(1)];
                    keep.retain(|target| !before_last.contains(target));
                }
            }
            keep
        } else {
            BTreeSet::new()
        },
        installed: mode.installed,
        unwind_at: mode.unwind_at,
        ..Script::default()
    };
    (row.fixture)(c, &mut r, &mut script, seed);
    SCRIPT.with(|s| *s.borrow_mut() = Some(script));
}

/// Runs one side and takes its script down.
fn run(c: &mut Cpu, body: GuestFn) -> (Outcome, Script) {
    body(c);
    let mut script = SCRIPT.with(|s| s.take()).expect("a script");
    let outcome = Outcome {
        calls: std::mem::take(&mut script.calls),
        events: std::mem::take(&mut script.events),
        v0: c.g[V0][0],
        f0: c.f[0],
        pc: c.pc,
        sp: c.g[SP][0],
    };
    (outcome, script)
}

fn old_side(c: &mut Cpu) {
    let (outcome, _) = run(c, row().old);
    let outer = |k: &Call| (!INNER.contains(&k.target)).then_some(k.target);
    let calls = outcome.calls.iter().filter_map(outer).collect();
    EXITS.with(|e| e.borrow_mut().insert((calls, outcome.v0)));
    OLD.with(|o| *o.borrow_mut() = Some(outcome));
}

fn typed_side(c: &mut Cpu) {
    let row = row();
    let (typed, _) = run(c, typed_entry(row.table, row.entry));
    let old = OLD.with(|o| o.take()).expect("the old side ran first");
    assert_same_calls(&old.calls, &typed.calls, "");
    assert_eq!(old.events, typed.events, "events");
    assert_eq!(old.pc, typed.pc, "pc");
    assert_eq!(old.sp, typed.sp, "sp");
    match row.returns {
        Returns::Float => assert_eq!(old.f0, typed.f0, "f0"),
        Returns::Nothing => {}
        Returns::Word | Returns::LastCall => {
            assert_eq!(old.v0, typed.v0, "v0 {:#x} vs {:#x}", old.v0, typed.v0)
        }
    }
}

fn assert_same_calls(old: &[Call], typed: &[Call], at: &str) {
    if let Some(n) = (0..old.len().max(typed.len())).find(|&n| old.get(n) != typed.get(n)) {
        let (old, typed) = (old.get(n), typed.get(n));
        panic!("{at}: call {n} differs\nold:   {old:x?}\ntyped: {typed:x?}");
    }
}

fn compare(mode: Mode) {
    fakes::boundary_mapped(
        old_side,
        typed_side,
        row().seeds,
        &|c, seed| setup(c, seed, mode),
        map,
        &[],
    );
}

/// On each seed, every call the run makes unwinds in turn. Both bodies must stop there: no later
/// call, nothing stored after it, and the same calls, memory, `pc` and `sp` on both sides. `v0`
/// is compared when the `SND_Unlock` after a status query unwinds, where the game has the code in
/// it, and when the last call does, for a function that hands on what that call left.
fn unwinds(keep_v0: bool) {
    let row = row();
    let mut unwound = BTreeSet::new();
    for seed in 0..row.unwind_seeds {
        let end = |unwind_at: Option<u32>, body: GuestFn| {
            let mut c = crate::difftest::fresh();
            let mode = Mode {
                keep_v0,
                events: false,
                installed: false,
                unwind_at,
            };
            setup(&mut c, seed, mode);
            let (outcome, script) = run(&mut c, body);
            let memory = snapshot(&mut c);
            (outcome, script, memory)
        };
        let total = end(None, row.old).0.calls.len() as u32;
        for n in 0..total {
            let at = format!("seed {seed:#x}, call {n} of {total} unwinds");
            let old = end(Some(n), row.old);
            let typed = end(Some(n), typed_entry(row.table, row.entry));
            for (side, (outcome, script, memory)) in [("old", &old), ("typed", &typed)] {
                assert_eq!(outcome.calls.len() as u32, n + 1, "{at}: {side} went on");
                assert_eq!(outcome.pc, UNWOUND_PC | n << 4, "{at}: {side} pc");
                let (then, _) = script.at_unwind.as_ref().expect("the unwinding call");
                assert!(then == memory, "{at}: {side} stored after it");
            }
            assert_same_calls(&old.0.calls, &typed.0.calls, &at);
            assert!(old.2 == typed.2, "{at}: memory differs");
            let sp = |(outcome, script, _): &(Outcome, Script, _)| {
                let hidden = script.at_unwind.as_ref().map_or(0, |(_, hidden)| *hidden);
                (outcome.sp as u32).wrapping_add_signed(hidden)
            };
            assert_eq!(sp(&old), sp(&typed), "{at}: sp");
            let target = old.0.calls.last().map_or(0, |k| k.target);
            // `SND_GetSoundInfo` unlocks too, further down the stack, with nothing of use in `v0`.
            let in_producer = old
                .1
                .at_unwind
                .as_ref()
                .is_some_and(|(_, hidden)| *hidden != 0);
            let after_query = target == UNLOCK && !in_producer;
            if after_query || n + 1 == total && row.returns == Returns::LastCall {
                assert_eq!(old.0.v0, typed.0.v0, "{at}: v0 at {target:#x}");
            }
            unwound.insert(target);
        }
    }
    for target in row.exits.iter().flat_map(|(calls, _)| *calls) {
        assert!(unwound.contains(target), "{target:#x} never unwound");
    }
}

/// Runs `row` in every way the module documentation lists.
pub(crate) fn check(row: Row) {
    ROW.with(|r| r.set(Some(row)));
    EXITS.with(|e| e.borrow_mut().clear());
    compare(Mode::default());
    let seen = EXITS.with(|e| e.take());
    for (calls, v0) in row.exits {
        assert!(
            seen.iter()
                .any(|(s, v)| s == calls && v0.is_none_or(|want| want == *v)),
            "no seed took the exit with calls {calls:x?} and v0 {v0:x?}; seen: {seen:x?}"
        );
    }
    for (keep_v0, installed) in [(true, false), (false, true), (true, true)] {
        compare(Mode {
            keep_v0,
            events: keep_v0,
            installed,
            unwind_at: None,
        });
    }
    unwinds(false);
    unwinds(true);
}

// --- The driver's stream. ----------------------------------------------------------------------

/// A random word under a random upper half.
pub(crate) fn rand64(r: &mut Rng) -> u64 {
    u64::from(r.next_u32()) << 32 | u64::from(r.next_u32())
}

pub(crate) fn pick<T: Copy>(r: &mut Rng, of: &[T]) -> T {
    of[r.next_u32() as usize % of.len()]
}

/// `sx(a)`, or one time in four `a` under a random upper half: a pointer whose user may only look
/// at the low word.
pub(crate) fn pointer(r: &mut Rng, a: u32) -> u64 {
    if r.next_u32() % 4 == 0 {
        u64::from(r.next_u32()) << 32 | u64::from(a)
    } else {
        sx(a)
    }
}

/// What the driver knows about a stream, by the digit `0..STREAM_SHAPES`.
pub(crate) const STREAM_SHAPES: u32 = 6;
/// What the driver knows about a request, by the digit `0..REQUEST_SHAPES`.
pub(crate) const REQUEST_SHAPES: u32 = 6;

/// Milliseconds at the edges of the signed and float conversions, or random.
fn millis(r: &mut Rng) -> u32 {
    let random = r.next_u32();
    pick(
        r,
        &[
            0,
            1,
            u32::MAX,
            0x7fff_ffff,
            0x8000_0000,
            0x0100_0001,
            random,
            random >> 12,
        ],
    )
}

/// The driver's side of a stream query and of a query about a request, in that order; `stream`
/// is `None` when the function only asks about a request. Returns the handle to ask with.
///
/// A stream (`0..STREAM_SHAPES`) is unknown; holds no request; plays one whose rate is not known
/// yet; has frames buffered; or has none, with a request that has a data rate or not. A request
/// (`0..REQUEST_SHAPES`) has a negative handle, no stream, is unknown, inactive, playing or
/// queued.
pub(crate) fn driver_stream(
    c: &mut Cpu,
    r: &mut Rng,
    s: &mut Script,
    stream: Option<u32>,
    request: u32,
) -> u32 {
    for at in (0..0x300).step_by(4) {
        let v = r.next_u32();
        c.bus.write32(STREAM + at, v);
    }
    let mut streams = Vec::new();
    let mut requests = Vec::new();
    let handle = r.next_u32() & 0x7fff_ffff;
    let handle = if request == 0 {
        handle | 0x8000_0000
    } else {
        handle
    };
    c.bus.write32(REQUEST + 0xc, handle);
    c.bus.write32(STREAM + 0x11c, REQUEST);
    if let Some(shape) = stream {
        streams.push(if shape == 0 { 0 } else { sx(STREAM) });
        let held = if shape == 1 { 0 } else { 1 + r.next_u32() % 8 };
        let held = if r.next_u32() % 8 == 0 {
            held << 28
        } else {
            held
        };
        c.bus.write32(STREAM + 0x124, held);
        let rate = if shape == 2 {
            0
        } else {
            1 + r.next_u32() % 48_000
        };
        c.bus.write16(STREAM + 0x14, rate as u16);
        if shape >= 4 {
            s.answers(BUFFERED_BYTES, &[0]);
            requests.push(sx(REQUEST));
            let data_rate = if shape == 4 {
                0
            } else {
                1 + r.next_u32() % 9000
            };
            c.bus.write32(REQUEST + 0x10, data_rate);
            let bytes = pick(
                r,
                &[0, 1, 0x1000, 0x3d_08ff, 0x3d_0900, 0x3d_0901, 0x7fff_ffff],
            );
            s.answers(CHANNEL_BYTES, &[bytes]);
        } else {
            let frames = u64::from(1 + r.next_u32() % 0x10_0000);
            s.answers(BUFFERED_BYTES, &[frames]);
        }
    }
    streams.push(if request == 1 { 0 } else { sx(STREAM) });
    requests.push(match request {
        2 => 0,
        5 => sx(OTHER_REQUEST),
        _ => sx(REQUEST),
    });
    for at in [REQUEST, OTHER_REQUEST] {
        let active = if request == 3 {
            0
        } else {
            1 + r.next_u32() % 255
        };
        c.bus.write8(at + 0x24, active as u8);
    }
    let rate = 1 + r.next_u32() % 48_000;
    c.bus.write16(STREAM + 0x18, rate as u16);
    if stream.is_none() {
        c.bus.write16(STREAM + 0x14, rate as u16);
    }
    s.answers(GET_STREAM, &streams);
    s.answers(FIND_REQUEST, &requests);
    let times = [(); 2].map(|()| u64::from(r.next_u32()) << 32 | u64::from(millis(r)));
    s.answers(UDIV, &times);
    handle
}

/// One seed in two, the first call stores a random word at `addr`: what a function reads under
/// the sound lock, it must read after taking it.
pub(crate) fn change_under_lock(r: &mut Rng, s: &mut Script, addr: u32) {
    let value = r.next_u32();
    if r.next_u32() % 2 == 0 {
        s.store_at(0, addr, value);
    }
}

/// `SND_Lock` and `SND_Unlock`, for [`Row::exits`].
pub(crate) const LOCK: u32 = 0x003b_58a0;
pub(crate) const UNLOCK: u32 = 0x003b_58d8;

/// A stream buffer in `OBJECT` whose stream and request the driver knows as [`driver_stream`]
/// says, passed in `a0`. Its stream handle may change when the lock is taken.
pub(crate) fn stream_buffer(c: &mut Cpu, r: &mut Rng, s: &mut Script, stream: u32, request: u32) {
    for at in (0..0x100).step_by(4) {
        let v = r.next_u32();
        c.bus.write32(OBJECT + at, v);
    }
    driver_stream(c, r, s, Some(stream), request);
    change_under_lock(r, s, OBJECT + 8);
    c.g[A0][0] = pointer(r, OBJECT);
}

/// Where the stream of [`driver_stream`] has frames buffered, makes them `ms` milliseconds.
pub(crate) fn buffered(c: &mut Cpu, s: &mut Script, ms: u32) {
    if c.bus.read16(STREAM + 0x14) != 0 && s.words.get(&(BUFFERED_BYTES, 0)) != Some(&0) {
        c.bus.write16(STREAM + 0x14, 1000);
        s.answers(BUFFERED_BYTES, &[ms.into()]);
    }
}

/// The entries of the archive that [`big_file`] writes.
pub(crate) const BIG_ENTRIES: u32 = 4;

/// An archive of `BIG_ENTRIES` files at `OTHER`, named `aaa`, `bbb` and so on: a `BIGF` header
/// and big-endian offset and size words before each name. Returns the address of a name to look
/// up: entry `wanted`'s in capitals, or one the archive does not have.
pub(crate) fn big_file(c: &mut Cpu, r: &mut Rng, wanted: u32) -> u32 {
    const ENTRY: u32 = 12;
    let name = OTHER + 0x200;
    for (at, b) in (OTHER..).zip(*b"BIGF") {
        c.bus.write8(at, b);
    }
    let header = 0x10 + BIG_ENTRIES * ENTRY;
    c.bus.write32(OTHER + 0xc, header.swap_bytes());
    for i in 0..BIG_ENTRIES {
        let at = OTHER + 0x10 + ENTRY * i;
        let offset = r.next_u32();
        c.bus.write32(at, offset);
        // A size below 0x4100_0000: a letter here would start a footer.
        let size = r.next_u32() >> 4;
        c.bus.write32(at + 4, size.swap_bytes());
        c.bus.write32(at + 8, 0x0061_6161 + 0x0001_0101 * i);
    }
    c.bus.write32(name, 0x0041_4141 + 0x0001_0101 * wanted);
    name
}
