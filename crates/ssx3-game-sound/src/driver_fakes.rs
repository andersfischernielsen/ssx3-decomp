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

use crate::difftest::fakes::{self, Map, fall_back, hook, mix, prev_cell};
use crate::difftest::{DATA, Rng, vectors};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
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

/// Targets for virtual calls: addresses without a function.
pub(crate) const VIRTUAL_A: u32 = fakes::FAKE;
pub(crate) const VIRTUAL_B: u32 = fakes::FAKE + 0x10;

/// The stack below the 0x1000 bytes that the comparison skips already, for [`check_folded`]: the
/// functions that the typed side does in Rust go that deep.
const DEEP_STACK: Range<u32> = crate::difftest::SP - 0x4000..crate::difftest::SP - 0x1000;

/// The frames below the fixture's `sp`, which each side lays out as it likes: an argument that
/// points into them counts as one token ([`vectors::value_or_stack`], as `fakes::boundary` does).
const STACK: Range<u32> = crate::difftest::SP - 0x4000..crate::difftest::SP;

const MAX_CALLS: u32 = 160;
const UNWOUND_PC: u32 = 0xdead_0000;

/// One faked call: the function, the argument registers it reads (`a0..a3`, `t0..t3`; the rest
/// 0), and as many of `f12` and `f13` as it takes.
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
    /// What an event does to memory, given how many came before it.
    on_event: Option<Effect>,
    /// The call that also stores a word: its number, the address and the word.
    store: Option<(u32, u32, u32)>,
    /// What a [`Script::store_at`] store means for typed state at the same address.
    store_hook: Option<Box<dyn Fn(&mut Cpu, u32, u32)>>,
    unwind_at: Option<u32>,
    /// Callees that leave `v0` as they find it.
    keep_v0: BTreeSet<u32>,
    installed: bool,
    /// Words where the game may leave an address of its stack, see [`Script::stack_addresses`].
    stack_addresses: Vec<u32>,
    /// How many argument registers the target of a virtual call gets.
    lanes: BTreeMap<u32, usize>,
    times: BTreeMap<u32, u32>,
    calls: Vec<Call>,
    /// The loop heads where the function under test delivered an event, each with the number of
    /// calls before it.
    events: Vec<(usize, u32)>,
    /// What callees found in the memory lent to them ([`record`]).
    records: Vec<Vec<u32>>,
    /// `v0` as the last call found it, if that call left it alone, and whether both sides must
    /// have the same there ([`Script::compare_kept_v0`]).
    kept_v0: Option<u64>,
    compares_kept_v0: bool,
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

    /// `target` answers `v0` on every call.
    pub(crate) fn always(&mut self, target: u32, v0: u64) {
        self.always.insert(target, v0);
    }

    /// `target` answers `f0` on its first call.
    pub(crate) fn float(&mut self, target: u32, f0: u32) {
        self.floats.insert((target, 0), f0);
    }

    /// `target` also runs `effect`, which gets how often it was called before.
    pub(crate) fn effect(&mut self, target: u32, effect: impl Fn(&mut Cpu, u32) + 'static) {
        self.effects.insert(target, Box::new(effect));
    }

    /// Every event at a loop head runs `effect`, which gets how many came before it.
    pub(crate) fn on_event(&mut self, effect: impl Fn(&mut Cpu, u32) + 'static) {
        self.on_event = Some(Box::new(effect));
    }

    /// The virtual call's `target` gets `lanes` argument registers.
    pub(crate) fn virtual_lanes(&mut self, target: u32, lanes: usize) {
        self.lanes.insert(target, lanes);
    }

    /// The game may leave an address in its own stack frame in the words at `at`, which nobody
    /// follows. The typed side has no such address and must store 0 instead.
    pub(crate) fn stack_addresses(&mut self, at: &[u32]) {
        self.stack_addresses.extend(at);
    }

    /// Both sides must have the same in `v0` before a last call that leaves it alone.
    pub(crate) fn compare_kept_v0(&mut self) {
        self.compares_kept_v0 = true;
    }

    /// Call number `call` also stores `value` at `addr`: a callee that changes the caller's
    /// objects.
    pub(crate) fn store_at(&mut self, call: u32, addr: u32, value: u32) {
        self.store = Some((call, addr, value));
    }

    /// After a [`Script::store_at`] store at an address, also run this (a callee that changes
    /// an object the typed side keeps in Rust changes the typed value there).
    pub(crate) fn on_store(&mut self, hook: impl Fn(&mut Cpu, u32, u32) + 'static) {
        self.store_hook = Some(Box::new(hook));
    }

    /// Whether this run's calls of `target` leave `v0` as they find it, unless they get an answer.
    pub(crate) fn keeps_v0(&self, target: u32) -> bool {
        self.keep_v0.contains(&target)
    }

    /// The number of the call that unwinds in this run.
    pub(crate) fn unwinding_call(&self) -> Option<u32> {
        self.unwind_at
    }
}

/// For effects: these words, from memory that the caller lent, must be the same on both sides.
pub(crate) fn record(words: impl Into<Vec<u32>>) {
    with_script(|s| s.records.push(words.into()));
}

/// For effects: the run came to `case`, one of those that [`check_cases`] asks for.
pub(crate) fn saw(case: u64) {
    CASES.with(|s| s.borrow_mut().insert(case));
}

/// What a function returns.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Returns {
    /// Its own answer in `v0`.
    Word,
    /// What the last call left in `v0`, on some path.
    LastCall,
    Float,
    /// A float in `f0`, and a word in `v0`.
    FloatAndWord,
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
    records: Vec<Vec<u32>>,
    v0: u64,
    kept_v0: Option<u64>,
    f0: u32,
    pc: u32,
    sp: u64,
    ra: u64,
}

thread_local! {
    static SCRIPT: RefCell<Option<Script>> = const { RefCell::new(None) };
    static ROW: Cell<Option<Row>> = const { Cell::new(None) };
    static OLD: RefCell<Option<Outcome>> = const { RefCell::new(None) };
    static EXITS: RefCell<BTreeSet<(Vec<u32>, u64)>> = const { RefCell::new(BTreeSet::new()) };
    static CASES: RefCell<BTreeSet<u64>> = const { RefCell::new(BTreeSet::new()) };
    static FOLDED: Cell<&'static [u32]> = const { Cell::new(&[]) };
}

/// Whether [`check_folded`] leaves the calls of `target` out.
fn is_folded(target: u32) -> bool {
    FOLDED.with(|f| f.get()).contains(&target)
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
    // Typed state is compared through its view: write it back before reading the bytes.
    c.flush_objects();
    let mut words = Vec::new();
    for range in std::iter::once(&(BASE..BASE + SPAN)).chain(row().watch) {
        words.extend(range.clone().step_by(4).map(|a| c.bus.read32(a)));
    }
    words
}

/// A fake for `target`, which reads `lanes` argument registers and `floats` of `f12` and `f13`.
fn answer(c: &mut Cpu, target: u32, lanes: usize, floats: usize) {
    // Every address inside a function leads to its slot.
    assert_eq!(c.pc, target, "a call into {target:#x}");
    let mut call = Call {
        target,
        words: [0; 8],
        floats: [0; 2],
    };
    for (word, r) in call.words.iter_mut().zip(A0..=T3).take(lanes) {
        *word = vectors::value_or_stack(c.g[r][0], &STACK);
    }
    for (float, r) in call.floats.iter_mut().zip([12, 13]).take(floats) {
        *float = c.f[r];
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
            let hook = with_script(|s| s.store_hook.take());
            if let Some(hook) = hook {
                // A callee that changes typed state changes only the live value;
                // the generated side has no live value and writes RAM instead.
                hook(c, addr, value);
                with_script(|s| s.store_hook = Some(hook));
            } else {
                c.bus.write32(addr, value);
            }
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
        s.kept_v0 = None;
        match scripted {
            Some(v) => c.g[V0][0] = *v,
            None if s.keep_v0.contains(&target) => s.kept_v0 = Some(c.g[V0][0]),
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

/// The event hook of [`Mode::events`]. The loops of other functions are for their own rows, but
/// for the loop heads that a [`check_folded`] names.
fn loop_event(c: &mut Cpu) -> bool {
    let function = |pc| ssx3_ee_rt::funcs::lookup(pc).map(|f| f as usize);
    let in_folded = is_folded(c.pc);
    if active() && (in_folded || function(c.pc) == function(row().entry)) {
        let (n, effect) = with_script(|s| {
            let n = s.events.len() as u32;
            s.events.push((s.calls.len(), c.pc));
            assert!(n < 10_000, "a loop without an end");
            (n, s.on_event.take())
        });
        if let Some(effect) = effect {
            effect(c, n);
            with_script(|s| s.on_event = Some(effect));
        }
    }
    false
}

/// The target of a virtual call, or of any other address without a function.
fn virtual_call(c: &mut Cpu, target: u32) {
    if !active() {
        return fakes::fake_call(c, target);
    }
    let lanes = with_script(|s| s.lanes.get(&target).copied());
    answer(c, target, lanes.expect("the lanes of a virtual target"), 0);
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
    if table.is_empty() && !parser_frames() {
        return fall_back(c, prev, generated);
    }
    if !active() {
        return fall_back(c, prev, generated);
    }
    assert_eq!(c.pc, target, "a call into {target:#x}");
    let ra = c.g[RA][0] as u32;
    let installed = table.iter().find(|(at, ..)| *at == target);
    // A replay has no generated body: a typed side that calls a producer by address gets the
    // installed one, as in the game (the old side, which needs the generated one, runs live only).
    let use_installed = with_script(|s| s.installed) || vectors::replay();
    let (body, frame) = match installed {
        Some((_, typed, _)) if use_installed => (*typed, 0),
        _ => (generated, frame),
    };
    with_script(|s| s.hidden += frame);
    body(c);
    // An unwound call has not given its stack back.
    if c.pc == ra {
        with_script(|s| s.hidden -= frame);
    }
}

// The installed parser and scanner omit the frames that the value parser
// models; `hidden` tells an unwind inside a producer from one in the row.
fn parser_frames() -> bool {
    is_folded(0x002a_77f8)
}

macro_rules! callees {
    (
        fakes { $($fake:ident $shard:ident $generated:ident $slot:ident $target:literal $lanes:literal $floats:literal;)* }
        stand_ins { $($stand_in:ident $sshard:ident $sgenerated:ident $sslot:ident $starget:literal $body:ident;)* }
        producers { $($producer:ident $pshard:ident $pgenerated:ident $pslot:ident $ptarget:literal $frame:literal $table:expr;)* }
    ) => {
        $(fn $fake(c: &mut Cpu) {
            if !active() || is_folded($target) {
                return fall_back(c, prev_cell($fake), ssx3_ee::$shard::$generated);
            }
            answer(c, $target, $lanes, $floats);
        })*
        $(fn $stand_in(c: &mut Cpu) {
            if !active() {
                return fall_back(c, prev_cell($stand_in), ssx3_ee::$sshard::$sgenerated);
            }
            $body(c);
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
        const STAND_INS: &[u32] = &[$($starget),*];
        const PRODUCERS: &[u32] = &[$($ptarget),*];
        fn arm() {
            static ONCE: std::sync::Once = std::sync::Once::new();
            ONCE.call_once(|| {
                $(hook(ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)), $fake, prev_cell($fake));)*
                $(hook(ssx3_game_base::ports::named(stringify!(ssx3_ee::$sshard::$sslot)), $stand_in, prev_cell($stand_in));)*
                $(hook(ssx3_game_base::ports::named(stringify!(ssx3_ee::$pshard::$pslot)), $producer, prev_cell($producer));)*
            });
        }
    };
}

// Each fake with the number of argument registers the real function reads, and how many floats
// it takes; `SND_ParseStreamHeader` and `EAFile_CallWithPriority` without the addresses of their
// records, which the value forms keep elsewhere. Stand-ins are not journaled. Each producer with how
// much lower its generated body leaves `sp` than the value form when a call unwinds.
callees! {
    fakes {
        fake_lock s13 f_003b58a0__generated OVERRIDE_003B58A0 0x003b_58a0 0 0;
        fake_unlock s13 f_003b58d8__generated OVERRIDE_003B58D8 0x003b_58d8 0 0;
        fake_get_stream s13 f_003b6a38__generated OVERRIDE_003B6A38 0x003b_6a38 1 0;
        fake_find_request s13 f_003b7a70__generated OVERRIDE_003B7A70 0x003b_7a70 1 0;
        fake_umul s13 f_003c6380__generated OVERRIDE_003C6380 0x003c_6380 2 0;
        fake_udiv s13 f_003c64a8__generated OVERRIDE_003C64A8 0x003c_64a8 2 0;
        fake_buffered_bytes s13 f_003c6c98__generated OVERRIDE_003C6C98 0x003c_6c98 1 0;
        fake_channel_bytes s14 f_003e14c8__generated OVERRIDE_003E14C8 0x003e_14c8 1 0;
        fake_set_prebuffer s13 f_003b7d80__generated OVERRIDE_003B7D80 0x003b_7d80 2 0;
        fake_queue s13 f_003b78d8__generated OVERRIDE_003B78D8 0x003b_78d8 4 0;
        fake_bank_validate s13 f_003b64d8__generated OVERRIDE_003B64D8 0x003b_64d8 1 0;
        fake_bank_get_patch s13 f_003c6540__generated OVERRIDE_003C6540 0x003c_6540 2 0;
        fake_parse_header s13 f_003bb820__generated OVERRIDE_003BB820 0x003b_b820 2 0;
        fake_time_remaining s13 f_003b8ad8__generated OVERRIDE_003B8AD8 0x003b_8ad8 1 0;
        fake_get_volume s13 f_003b86c0__generated OVERRIDE_003B86C0 0x003b_86c0 1 0;
        fake_stream_volume s13 f_003b7f18__generated OVERRIDE_003B7F18 0x003b_7f18 1 0;
        fake_bank_add s13 f_003b6098__generated OVERRIDE_003B6098 0x003b_6098 2 0;
        fake_bank_remove s13 f_003b6300__generated OVERRIDE_003B6300 0x003b_6300 1 0;
        fake_bank_get_size s13 f_003b6528__generated OVERRIDE_003B6528 0x003b_6528 1 0;
        fake_bank_move s13 f_003b6548__generated OVERRIDE_003B6548 0x003b_6548 2 0;
        fake_bank_unload s07 f_0028b528__generated OVERRIDE_0028B528 0x0028_b528 1 0;
        fake_bank_unload_linked s07 f_0028b2d0__generated OVERRIDE_0028B2D0 0x0028_b2d0 1 0;
        fake_finish_current s07 f_00289df0__generated OVERRIDE_00289DF0 0x0028_9df0 2 0;
        fake_start_next s07 f_0028a298__generated OVERRIDE_0028A298 0x0028_a298 1 0;
        fake_call_with_priority s14 f_003dddf0__generated OVERRIDE_003DDDF0 0x003d_ddf0 3 0;
        fake_load_into s14 f_003e1bb8__generated OVERRIDE_003E1BB8 0x003e_1bb8 3 0;
        fake_is_done s14 f_003df980__generated OVERRIDE_003DF980 0x003d_f980 1 0;
        fake_mutex_lock s14 f_003e5700__generated OVERRIDE_003E5700 0x003e_5700 1 0;
        fake_mutex_unlock s14 f_003e5760__generated OVERRIDE_003E5760 0x003e_5760 1 0;
        fake_from_handle s14 f_003def70__generated OVERRIDE_003DEF70 0x003d_ef70 1 0;
        fake_wait_request s14 f_003dd1d8__generated OVERRIDE_003DD1D8 0x003d_d1d8 1 0;
        fake_free_request s14 f_003defc0__generated OVERRIDE_003DEFC0 0x003d_efc0 1 0;
        fake_mem_copy s14 f_003e6574__generated OVERRIDE_003E6574 0x003e_6574 3 0;
        fake_mem_alloc s06 f_00252fa0__generated OVERRIDE_00252FA0 0x0025_2fa0 3 0;
        fake_mem_free s06 f_002523a8__generated OVERRIDE_002523A8 0x0025_23a8 1 0;
        fake_strcpy s15 f_004166f4__generated OVERRIDE_004166F4 0x0041_66f4 2 0;
        fake_get_app s07 f_0028b1c0__generated OVERRIDE_0028B1C0 0x0028_b1c0 0 0;
        fake_get_game_module s07 f_0028b1c8__generated OVERRIDE_0028B1C8 0x0028_b1c8 0 0;
        fake_math_atan s10 f_0031c228__generated OVERRIDE_0031C228 0x0031_c228 0 1;
        fake_update_range s08 f_002ac7f0__generated OVERRIDE_002AC7F0 0x002a_c7f0 2 1;
        fake_calc_doppler s08 f_002abca0__generated OVERRIDE_002ABCA0 0x002a_bca0 0 2;
        fake_set_pan s08 f_002abd90__generated OVERRIDE_002ABD90 0x002a_bd90 3 0;
        fake_set_pitch s08 f_002abe78__generated OVERRIDE_002ABE78 0x002a_be78 2 0;
        fake_get_falloff s08 f_002abc80__generated OVERRIDE_002ABC80 0x002a_bc80 2 2;
        fake_set_volume s08 f_002abf60__generated OVERRIDE_002ABF60 0x002a_bf60 2 0;
        fake_instance_done s08 f_002aba40__generated OVERRIDE_002ABA40 0x002a_ba40 1 0;
        fake_memset s15 f_00416210__generated OVERRIDE_00416210 0x0041_6210 3 0;
        fake_strrchr s15 f_0041acc0__generated OVERRIDE_0041ACC0 0x0041_acc0 2 0;
        fake_mem_man_alloc s10 f_00317d70__generated OVERRIDE_00317D70 0x0031_7d70 4 0;
        fake_path_exists s10 f_00317f38__generated OVERRIDE_00317F38 0x0031_7f38 1 0;
        fake_load_file_ex s14 f_003e18c8__generated OVERRIDE_003E18C8 0x003e_18c8 2 0;
        fake_speech_bank_ctor s08 f_002af8e0__generated OVERRIDE_002AF8E0 0x002a_f8e0 1 0;
        fake_spch_add_bank s14 f_003d69f0__generated OVERRIDE_003D69F0 0x003d_69f0 1 0;
        fake_path_find_track s14 f_003d5290__generated OVERRIDE_003D5290 0x003d_5290 1 0;
        fake_path_track_get_status s14 f_003d0cc8__generated OVERRIDE_003D0CC8 0x003d_0cc8 1 0;
        fake_path_debug_printf s14 f_003d1658__generated OVERRIDE_003D1658 0x003d_1658 2 0;
        fake_path_queue_append s14 f_003d0b18__generated OVERRIDE_003D0B18 0x003d_0b18 2 0;
        fake_path_copy_event s14 f_003d2068__generated OVERRIDE_003D2068 0x003d_2068 1 0;
        fake_path_add_event s14 f_003d1f80__generated OVERRIDE_003D1F80 0x003d_1f80 2 0;
        fake_path_skip_actions s14 f_003d0c20__generated OVERRIDE_003D0C20 0x003d_0c20 2 0;
        fake_path_skip_block s14 f_003d0b78__generated OVERRIDE_003D0B78 0x003d_0b78 3 0;
        fake_path_set_mark s14 f_003d21c0__generated OVERRIDE_003D21C0 0x003d_21c0 2 0;
        fake_path_clear_marks s14 f_003d2218__generated OVERRIDE_003D2218 0x003d_2218 0 0;
        fake_path_select_branch s14 f_003d37a0__generated OVERRIDE_003D37A0 0x003d_37a0 2 0;
        fake_path_remap_node s14 f_003d3c90__generated OVERRIDE_003D3C90 0x003d_3c90 2 0;
        fake_path_queue_node s14 f_003d3900__generated OVERRIDE_003D3900 0x003d_3900 3 0;
        fake_path_post_events s14 f_003d4050__generated OVERRIDE_003D4050 0x003d_4050 1 0;
        fake_path_submit_queue s14 f_003d41a8__generated OVERRIDE_003D41A8 0x003d_41a8 1 0;
        fake_path_set_volume s14 f_003d62c8__generated OVERRIDE_003D62C8 0x003d_62c8 2 0;
        fake_path_fade_volume s14 f_003d6378__generated OVERRIDE_003D6378 0x003d_6378 3 0;
        fake_path_fade_send s14 f_003d63f8__generated OVERRIDE_003D63F8 0x003d_63f8 3 0;
        fake_path_fade_3 s14 f_003d6448__generated OVERRIDE_003D6448 0x003d_6448 3 0;
        fake_plat_refresh s08 f_002aec28__generated OVERRIDE_002AEC28 0x002a_ec28 1 0;
        fake_plat_stop s08 f_002af838__generated OVERRIDE_002AF838 0x002a_f838 1 0;
        fake_plat_pause s08 f_002af7a0__generated OVERRIDE_002AF7A0 0x002a_f7a0 2 0;
        fake_plat_set_send s08 f_002af4e0__generated OVERRIDE_002AF4E0 0x002a_f4e0 3 0;
        fake_plat_set_dry s08 f_002af580__generated OVERRIDE_002AF580 0x002a_f580 2 0;
        fake_plat_get_send s08 f_002af4b0__generated OVERRIDE_002AF4B0 0x002a_f4b0 1 0;
        fake_plat_get_dry s08 f_002af480__generated OVERRIDE_002AF480 0x002a_f480 1 0;
        fake_int_to_double s15 f_00412550__generated OVERRIDE_00412550 0x0041_2550 1 0;
        fake_double_mul s15 f_00411fd8__generated OVERRIDE_00411FD8 0x0041_1fd8 2 0;
        fake_double_to_int s15 f_00412608__generated OVERRIDE_00412608 0x0041_2608 1 0;
        fake_path_select_map s14 f_003d5450__generated OVERRIDE_003D5450 0x003d_5450 1 0;
        fake_path_find_map s14 f_003d4bb0__generated OVERRIDE_003D4BB0 0x003d_4bb0 1 0;
        fake_plat_refresh_status s08 f_002aefa8__generated OVERRIDE_002AEFA8 0x002a_efa8 1 0;
        fake_plat_request_position s08 f_002aeaa8__generated OVERRIDE_002AEAA8 0x002a_eaa8 2 0;
        fake_plat_queue s08 f_002ae7a8__generated OVERRIDE_002AE7A8 0x002a_e7a8 8 0;
        fake_plat_get_volume s08 f_002af428__generated OVERRIDE_002AF428 0x002a_f428 1 0;
        fake_song_stream_handle s08 f_002b2488__generated OVERRIDE_002B2488 0x002b_2488 1 0;
        fake_song_phrase_ms s08 f_002b26b8__generated OVERRIDE_002B26B8 0x002b_26b8 1 0;
        fake_play_trick s08 f_002a73a8__generated OVERRIDE_002A73A8 0x002a_73a8 3 0;
        fake_bank_load s07 f_0028bd10__generated OVERRIDE_0028BD10 0x0028_bd10 4 0;
        fake_channel_gain s07 f_00287968__generated OVERRIDE_00287968 0x0028_7968 3 0;
        fake_rider_listener s07 f_00288a20__generated OVERRIDE_00288A20 0x0028_8a20 2 0;
        fake_play_pushed s07 f_002906b8__generated OVERRIDE_002906B8 0x0029_06b8 1 0;
        fake_find_rider s07 f_00285d98__generated OVERRIDE_00285D98 0x0028_5d98 2 0;
        fake_stop_handle s08 f_002ad5f0__generated OVERRIDE_002AD5F0 0x002a_d5f0 3 1;
        fake_pick_loop s08 f_002b24c0__generated OVERRIDE_002B24C0 0x002b_24c0 1 0;
        fake_load_song_data s08 f_002b4a20__generated OVERRIDE_002B4A20 0x002b_4a20 3 0;
        fake_song_update s08 f_002b21e0__generated OVERRIDE_002B21E0 0x002b_21e0 2 0;
        fake_operator_new s10 f_00317e30__generated OVERRIDE_00317E30 0x0031_7e30 4 0;
        fake_path_player_size s14 f_003d3058__generated OVERRIDE_003D3058 0x003d_3058 2 0;
        fake_speech_has_id s08 f_002afa58__generated OVERRIDE_002AFA58 0x002a_fa58 2 0;
        fake_speech_context s08 f_002b1520__generated OVERRIDE_002B1520 0x002b_1520 3 0;
        fake_speech_language s08 f_002b03b8__generated OVERRIDE_002B03B8 0x002b_03b8 1 0;
        fake_stream_remaining s08 f_002aae78__generated OVERRIDE_002AAE78 0x002a_ae78 2 0;
        fake_stream_requests s08 f_002aae08__generated OVERRIDE_002AAE08 0x002a_ae08 2 0;
        fake_stream_playing s08 f_002ab028__generated OVERRIDE_002AB028 0x002a_b028 2 0;
        fake_stream_scale s08 f_002ab0d0__generated OVERRIDE_002AB0D0 0x002a_b0d0 3 0;
        fake_add_timer s08 f_002adca0__generated OVERRIDE_002ADCA0 0x002a_dca0 8 0;
        fake_is_replay s07 f_00288ae0__generated OVERRIDE_00288AE0 0x0028_8ae0 0 0;
        fake_get_race s07 f_0028b1d8__generated OVERRIDE_0028B1D8 0x0028_b1d8 0 0;
        fake_avalanche_volume s08 f_0029e438__generated OVERRIDE_0029E438 0x0029_e438 2 0;
        fake_radius_vanish s08 f_002a9988__generated OVERRIDE_002A9988 0x002a_9988 1 2;
        fake_load_bank_file s07 f_0028bc58__generated OVERRIDE_0028BC58 0x0028_bc58 4 0;
        fake_set_bank_memory s07 f_0028bda8__generated OVERRIDE_0028BDA8 0x0028_bda8 5 0;
        fake_alloc_async s07 f_0028a1e8__generated OVERRIDE_0028A1E8 0x0028_a1e8 3 0;
        fake_setup_gains s07 f_00288d18__generated OVERRIDE_00288D18 0x0028_8d18 2 0;
        fake_set_mode s07 f_00285be0__generated OVERRIDE_00285BE0 0x0028_5be0 2 0;
        fake_set_fade_mode s07 f_00287f00__generated OVERRIDE_00287F00 0x0028_7f00 2 2;
        fake_set_song_tag s08 f_002b49c0__generated OVERRIDE_002B49C0 0x002b_49c0 2 0;
        fake_resume_audio s07 f_00289bb8__generated OVERRIDE_00289BB8 0x0028_9bb8 1 0;
        fake_library_instance s01 f_0014dc80__generated OVERRIDE_0014DC80 0x0014_dc80 0 0;
        fake_library_interface s01 f_0014dd58__generated OVERRIDE_0014DD58 0x0014_dd58 2 0;
        fake_load_grunts s08 f_0029f3f8__generated OVERRIDE_0029F3F8 0x0029_f3f8 2 0;
        fake_clear_playlist s08 f_002b3eb0__generated OVERRIDE_002B3EB0 0x002b_3eb0 1 0;
        fake_enable_song s08 f_002b3ee8__generated OVERRIDE_002B3EE8 0x002b_3ee8 2 0;
        fake_playlist_hook s08 f_002b4060__generated OVERRIDE_002B4060 0x002b_4060 1 0;
        fake_add_sample_file s08 f_002a4c28__generated OVERRIDE_002A4C28 0x002a_4c28 3 0;
        fake_free_samples s08 f_002a4cf8__generated OVERRIDE_002A4CF8 0x002a_4cf8 1 0;
        fake_init_crowd s08 f_002a4d68__generated OVERRIDE_002A4D68 0x002a_4d68 1 0;
        fake_path_size s10 f_00317f98__generated OVERRIDE_00317F98 0x0031_7f98 1 0;
        fake_load_file_into s14 f_003e1b68__generated OVERRIDE_003E1B68 0x003e_1b68 3 0;
        fake_free s10 f_00317e98__generated OVERRIDE_00317E98 0x0031_7e98 1 0;
        fake_atof s15 f_004187a0__generated OVERRIDE_004187A0 0x0041_87a0 1 0;
        fake_strtol s15 f_0041e9e0__generated OVERRIDE_0041E9E0 0x0041_e9e0 3 0;
        fake_default_config s13 f_003c0c90__generated OVERRIDE_003C0C90 0x003c_0c90 0 0;
        fake_set_config s13 f_003b4fc0__generated OVERRIDE_003B4FC0 0x003b_4fc0 1 0;
        fake_install_dts s13 f_003bc930__generated OVERRIDE_003BC930 0x003b_c930 0 0;
        fake_load_file_at s14 f_003e1908__generated OVERRIDE_003E1908 0x003e_1908 2 0;
        fake_archive_entry s14 f_003e2df0__generated OVERRIDE_003E2DF0 0x003e_2df0 2 0;
        fake_archive_count s14 f_003e2ee0__generated OVERRIDE_003E2EE0 0x003e_2ee0 1 0;
        fake_add_events s14 f_003d66c0__generated OVERRIDE_003D66C0 0x003d_66c0 2 0;
        fake_add_speech_bank s08 f_002b0348__generated OVERRIDE_002B0348 0x002b_0348 4 0;
        fake_set_stream_file s08 f_002aab98__generated OVERRIDE_002AAB98 0x002a_ab98 3 0;
        fake_song_settings_ctor s08 f_002b1a98__generated OVERRIDE_002B1A98 0x002b_1a98 1 0;
        fake_sound_ctor s08 f_002ade88__generated OVERRIDE_002ADE88 0x002a_de88 2 0;
        fake_bank_man_ctor s07 f_0028b9b8__generated OVERRIDE_0028B9B8 0x0028_b9b8 4 0;
        fake_stream_array_ctor s08 f_002aa490__generated OVERRIDE_002AA490 0x002a_a490 5 0;
    }
    stand_ins {
        fake_sprintf s15 f_00417828__generated OVERRIDE_00417828 0x0041_7828 a_sprintf;
    }
    producers {
        stream_status s13 f_003b7b48__generated OVERRIDE_003B7B48 0x003b_7b48 0x50 ssx3_game_sys::sndstrm::TYPED;
        request_status s13 f_003b7c40__generated OVERRIDE_003B7C40 0x003b_7c40 0x50 ssx3_game_sys::sndstrm::TYPED;
        buffer_status s08 f_002aa020__generated OVERRIDE_002AA020 0x002a_a020 0 crate::streamsys::TYPED;
        buffer_request_status s08 f_002aa068__generated OVERRIDE_002AA068 0x002a_a068 0 crate::streamsys::TYPED;
        sound_info s13 f_003b6670__generated OVERRIDE_003B6670 0x003b_6670 0x80 ssx3_game_sys::snd_util::TYPED;
        load_file s14 f_003e1a70__generated OVERRIDE_003E1A70 0x003e_1a70 0x40 ssx3_game_sys::eafile::TYPED;
        async_result s14 f_003df9d8__generated OVERRIDE_003DF9D8 0x003d_f9d8 0 ssx3_game_sys::ea_stream_file::TYPED;
        compute_3d_pan s07 f_00285930__generated OVERRIDE_00285930 0x0028_5930 0xa0 crate::ssxaudio::TYPED;
        track_status s08 f_002aec58__generated OVERRIDE_002AEC58 0x002a_ec58 0 crate::bankmonitor_14::TYPED;
        plat_status s08 f_002af2f0__generated OVERRIDE_002AF2F0 0x002a_f2f0 0x40 crate::bankmonitor_2::TYPED;
        path_status s14 f_003d11b8__generated OVERRIDE_003D11B8 0x003d_11b8 0x80 crate::bankmonitor_20::TYPED;
        song_stream_status s08 f_002b2578__generated OVERRIDE_002B2578 0x002b_2578 0x30 crate::bankmonitor_15::TYPED;
        song_request_status s08 f_002b25c8__generated OVERRIDE_002B25C8 0x002b_25c8 0x30 crate::bankmonitor_2::TYPED;
        repeat_count s14 f_003d3658__generated OVERRIDE_003D3658 0x003d_3658 0x60 crate::bankmonitor_17::TYPED;
        beat_pos s14 f_003d32b8__generated OVERRIDE_003D32B8 0x003d_32b8 0x70 crate::bankmonitor_17::TYPED;
        find_entry s14 f_003e2768__generated OVERRIDE_003E2768 0x003e_2768 0xe0 ssx3_game_sys::ealib::TYPED;
        find_entry_forward s14 f_003e2ce0__generated OVERRIDE_003E2CE0 0x003e_2ce0 0x10 ssx3_game_sys::ealib::TYPED;
        scan_format s15 f_00417ab8__generated OVERRIDE_00417AB8 0x0041_7ab8 0 &[];
        read_format s15 f_004178b0__generated OVERRIDE_004178B0 0x0041_78b0 0 &[];
        parser_get_int s08 f_002a80d8__generated OVERRIDE_002A80D8 0x002a_80d8 0 &[];
        parser_get_float s08 f_002a8070__generated OVERRIDE_002A8070 0x002a_8070 0 &[];
        parser_open s08 f_002a77f8__generated OVERRIDE_002A77F8 0x002a_77f8 0 &[];
        parser_close s08 f_002a7890__generated OVERRIDE_002A7890 0x002a_7890 0 crate::bankmonitor::TYPED;
        parser_at_section_end s08 f_002a7f90__generated OVERRIDE_002A7F90 0x002a_7f90 0 crate::bankmonitor::TYPED;
        bank_type s14 f_003d8330__generated OVERRIDE_003D8330 0x003d_8330 0x10 ssx3_game_sys::speech::TYPED;
        sound_config s13 f_003b4dd8__generated OVERRIDE_003B4DD8 0x003b_4dd8 0x50 ssx3_game_sys::snd::TYPED;
        avalanche_proximity s09 f_002da1c0__generated OVERRIDE_002DA1C0 0x002d_a1c0 0x60 ssx3_game_visualfx::avalanche_6::TYPED;
    }
}

/// The native `sprintf`, for bodies that call it where the typed side formats the text itself.
fn a_sprintf(c: &mut Cpu) {
    let [dest, format] = [A0, A1].map(|reg| c.g[reg][0] as u32);
    let regs = [A2, A3, T0, T1, T2, T3].map(|reg| c.g[reg][0]);
    let rest = c.g[SP][0] as u32;
    let length = ssx3_game_sys::printf::sprintf_entry(c, dest, format, &regs, rest);
    c.g[V0][0] = sx(length);
    c.pc = c.g[RA][0] as u32;
}

const GET_STREAM: u32 = 0x003b_6a38;
const FIND_REQUEST: u32 = 0x003b_7a70;
const UMUL: u32 = 0x003c_6380;
const UDIV: u32 = 0x003c_64a8;
const BUFFERED_BYTES: u32 = 0x003c_6c98;
const CHANNEL_BYTES: u32 = 0x003e_14c8;
const BANK_VALIDATE: u32 = 0x003b_64d8;
const BANK_GET_PATCH: u32 = 0x003c_6540;
const PARSE_HEADER: u32 = 0x003b_b820;
const TIME_REMAINING: u32 = 0x003b_8ad8;
const MUTEX_LOCK: u32 = 0x003e_5700;
const MUTEX_UNLOCK: u32 = 0x003e_5760;
const FROM_HANDLE: u32 = 0x003d_ef70;
const WAIT_REQUEST: u32 = 0x003d_d1d8;
const FREE_REQUEST: u32 = 0x003d_efc0;
pub(crate) const GET_APP: u32 = 0x0028_b1c0;
pub(crate) const GET_GAME_MODULE: u32 = 0x0028_b1c8;
const GET_RACE: u32 = 0x0028_b1d8;
const IS_REPLAY: u32 = 0x0028_8ae0;
const SET_PAN: u32 = 0x002a_bd90;
pub(crate) const MATH_ATAN: u32 = 0x0031_c228;
/// The calls inside the producers (but for the driver's lock), which [`Row::exits`] leaves out.
const INNER: [u32; 17] = [
    GET_STREAM,
    FIND_REQUEST,
    UMUL,
    UDIV,
    BUFFERED_BYTES,
    CHANNEL_BYTES,
    BANK_VALIDATE,
    BANK_GET_PATCH,
    PARSE_HEADER,
    MUTEX_LOCK,
    MUTEX_UNLOCK,
    FROM_HANDLE,
    WAIT_REQUEST,
    FREE_REQUEST,
    GET_APP,
    GET_GAME_MODULE,
    MATH_ATAN,
];

/// A producer is a value on the typed side: its call is not compared, the calls it makes are. A
/// stand-in makes none.
fn map(c: &mut Cpu, call: &[u64; 7]) -> Map {
    let target = call[0] as u32;
    let replaced = PRODUCERS.contains(&target) || STAND_INS.contains(&target);
    if replaced && !row().kept.contains(&target) || is_folded(target) {
        return Map::Drop(0);
    }
    if [GET_GAME_MODULE, GET_RACE, IS_REPLAY].contains(&target) {
        // They take no arguments: the registers are what the call before left, here a fake.
        return Map::As([call[0], 0, 0, 0, 0, call[5], call[6]]);
    }
    if target == SET_PAN {
        // It takes no floats: `f12` and `f13` are what the game last worked with.
        return Map::As([call[0], call[1], call[2], call[3], call[4], 0, 0]);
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
        records: std::mem::take(&mut script.records),
        v0: c.g[V0][0],
        kept_v0: script.kept_v0.filter(|_| script.compares_kept_v0),
        f0: c.f[0],
        pc: c.pc,
        sp: c.g[SP][0],
        ra: c.g[RA][0],
    };
    (outcome, script)
}

/// Replaces the stack addresses that the game left in its objects, see
/// [`Script::stack_addresses`].
fn drop_stack_addresses(c: &mut Cpu, script: &Script) {
    const DEPTH: u32 = 0x1000;
    let stack = crate::difftest::SP;
    for &at in &script.stack_addresses {
        if (stack - DEPTH..stack).contains(&c.bus.read32(at)) {
            c.bus.write32(at, 0);
        }
    }
}

fn old_side(c: &mut Cpu) {
    let (outcome, script) = run(c, row().old);
    drop_stack_addresses(c, &script);
    let outer = |k: &Call| (!INNER.contains(&k.target)).then_some(k.target);
    let calls = outcome.calls.iter().filter_map(outer).collect();
    EXITS.with(|e| e.borrow_mut().insert((calls, outcome.v0)));
    OLD.with(|o| *o.borrow_mut() = Some(outcome));
}

fn typed_side(c: &mut Cpu) {
    let row = row();
    let (typed, script) = run(c, typed_entry(row.table, row.entry));
    // The recorded outcome covers what this compares beyond the harness (the replay has no old
    // side to compare with).
    let o = &typed;
    crate::difftest::vectors::note_debug(&(
        &o.calls, &o.events, &o.records, o.pc, o.sp, o.ra, o.kept_v0, o.f0, o.v0,
    ));
    if crate::difftest::vectors::replay() {
        return;
    }
    let old = OLD.with(|o| o.take()).expect("the old side ran first");
    let at = format!("seed {}", (script.salt ^ u64::from(row.entry)) >> 8);
    assert_same_calls(&old.calls, &typed.calls, &at);
    assert_eq!(old.events, typed.events, "{at}: events");
    assert_eq!(old.records, typed.records, "{at}: lent memory");
    assert_eq!(old.pc, typed.pc, "{at}: pc");
    assert_eq!(old.sp, typed.sp, "{at}: sp");
    assert_eq!(old.ra, typed.ra, "{at}: ra");
    assert_eq!(old.kept_v0, typed.kept_v0, "{at}: v0 before the last call");
    if matches!(row.returns, Returns::Float | Returns::FloatAndWord) {
        assert_eq!(old.f0, typed.f0, "{at}: f0");
    }
    if !matches!(row.returns, Returns::Float | Returns::Nothing) {
        assert_eq!(
            old.v0, typed.v0,
            "{at}: v0 {:#x} vs {:#x}",
            old.v0, typed.v0
        );
    }
}

fn assert_same_calls(old: &[Call], typed: &[Call], at: &str) {
    if let Some(n) = (0..old.len().max(typed.len())).find(|&n| old.get(n) != typed.get(n)) {
        let (old, typed) = (old.get(n), typed.get(n));
        panic!("{at}: call {n} differs\nold:   {old:x?}\ntyped: {typed:x?}");
    }
}

fn compare(mode: Mode) {
    let skipped: &[Range<u32>] = if FOLDED.with(|f| f.get()).is_empty() {
        &[]
    } else {
        &[DEEP_STACK]
    };
    fakes::boundary_mapped(
        old_side,
        typed_side,
        row().seeds,
        &|c, seed| setup(c, seed, mode),
        map,
        skipped,
    );
}

/// On each seed, every call the run makes unwinds in turn. Both bodies must stop there: no later
/// call, nothing stored after it, and the same calls, memory and `pc` on both sides (not `sp`:
/// the old body leaves its frame open, the typed side has none or gives back what it lent). `v0`
/// is compared when the `SND_Unlock` after a status query unwinds, where the game has the code in
/// it, and when the last call does, for a function that hands on what that call left. See also
/// [`Script::compare_kept_v0`].
fn unwinds(keep_v0: bool) {
    let row = row();
    let mut unwound = BTreeSet::new();
    for seed in 0..crate::difftest::seed_count(row.unwind_seeds) {
        let end = |unwind_at: Option<u32>, body: GuestFn| {
            let mut c = crate::difftest::fresh();
            let mode = Mode {
                keep_v0,
                events: false,
                installed: false,
                unwind_at,
            };
            setup(&mut c, seed, mode);
            // As in `fakes::boundary_mapped`: the generated body sees the fixture's typed
            // objects written back, never the stale blocks under them.
            if std::ptr::fn_addr_eq(body, row.old) {
                c.flush_objects();
                c.forget_objects(0, u32::MAX);
            }
            let (outcome, script) = run(&mut c, body);
            let memory = snapshot(&mut c);
            (outcome, script, memory, c)
        };
        let replay = vectors::replay();
        let body = typed_entry(row.table, row.entry);
        let total = end(None, if replay { body } else { row.old }).0.calls.len() as u32;
        for n in 0..total {
            let at = format!("seed {seed:#x}, call {n} of {total} unwinds");
            let typed = end(Some(n), body);
            // Not `sp`: the old body left its frame open where the call unwound, the typed side
            // has none or has given back what it lent.
            let mut d = vectors::Digest::default();
            d.u64(typed.0.v0);
            if n + 1 == total
                && let Some(v0) = typed.0.kept_v0
            {
                d.u64(v0);
            }
            vectors::check_outcome(seed * MAX_CALLS + n, &d);
            if replay {
                assert_eq!(typed.0.calls.len() as u32, n + 1, "{at}: typed went on");
                assert_eq!(typed.0.pc, UNWOUND_PC | n << 4, "{at}: typed pc");
                let (then, _) = typed.1.at_unwind.as_ref().expect("the unwinding call");
                assert!(then == &typed.2, "{at}: typed stored after it");
                unwound.extend(typed.0.calls.last().map(|call| call.target));
                continue;
            }
            let mut old = end(Some(n), row.old);
            for (side, (outcome, script, memory, _)) in [("old", &old), ("typed", &typed)] {
                assert_eq!(outcome.calls.len() as u32, n + 1, "{at}: {side} went on");
                assert_eq!(outcome.pc, UNWOUND_PC | n << 4, "{at}: {side} pc");
                let (then, _) = script.at_unwind.as_ref().expect("the unwinding call");
                assert!(then == memory, "{at}: {side} stored after it");
            }
            assert_same_calls(&old.0.calls, &typed.0.calls, &at);
            drop_stack_addresses(&mut old.3, &old.1);
            assert!(snapshot(&mut old.3) == typed.2, "{at}: memory differs");
            let target = old.0.calls.last().map_or(0, |k| k.target);
            // `SND_GetSoundInfo` unlocks too, further down the stack, with nothing of use in `v0`.
            let in_producer = old
                .1
                .at_unwind
                .as_ref()
                .is_some_and(|(_, hidden)| *hidden != 0);
            let after_query = target == UNLOCK && !in_producer;
            if n + 1 == total {
                assert_eq!(
                    old.0.kept_v0, typed.0.kept_v0,
                    "{at}: v0 before {target:#x}"
                );
            }
            if after_query || n + 1 == total && row.returns == Returns::LastCall {
                assert_eq!(old.0.v0, typed.0.v0, "{at}: v0 at {target:#x}");
            }
            unwound.insert(target);
        }
    }
    let all_seeds = crate::difftest::seed_count(row.unwind_seeds) == row.unwind_seeds;
    let exits = row.exits.iter().filter(|_| all_seeds);
    for target in exits.flat_map(|(calls, _)| *calls) {
        assert!(unwound.contains(target), "{target:#x} never unwound");
    }
}

/// Runs `row` in every way the module documentation lists.
pub(crate) fn check(row: Row) {
    ROW.with(|r| r.set(Some(row)));
    EXITS.with(|e| e.borrow_mut().clear());
    compare(Mode::default());
    let seen = EXITS.with(|e| e.take());
    // Fewer seeds than the row wants (`SSX3_DIFF_SEEDS`) need not reach every exit, and a replay
    // has no old side to see them (they were checked when the outcomes were recorded).
    let all_seeds =
        crate::difftest::seed_count(row.seeds) == row.seeds && !crate::difftest::vectors::replay();
    for (calls, v0) in row.exits.iter().filter(|_| all_seeds) {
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

/// As [`check`]; its runs must also come to each of `cases` ([`saw`]) and to no other.
pub(crate) fn check_cases(row: Row, cases: &[u64]) {
    CASES.with(|s| s.borrow_mut().clear());
    check(row);
    if crate::difftest::seed_count(row.seeds) == row.seeds {
        assert_eq!(CASES.with(|s| s.take()), cases.iter().copied().collect());
    }
}

/// As [`check_cases`], for a function that does in Rust what the game calls other functions for:
/// `folded` are those functions, which run the game's code and are not compared, and the loop
/// heads in them where the function under test checks for events itself.
pub(crate) fn check_folded(row: Row, folded: &'static [u32], cases: &[u64]) {
    FOLDED.with(|f| f.set(folded));
    check_cases(row, cases);
    FOLDED.with(|f| f.set(&[]));
}

/// Runs `f` on `row`'s fixture and returns what it answers, the calls it makes and the memory it
/// leaves, to compare a value form with the pointer form it shares its body with.
pub(crate) fn run_form<T>(row: Row, seed: u32, f: impl FnOnce(&mut Cpu) -> T) -> (T, String) {
    ROW.with(|r| r.set(Some(row)));
    let mut c = crate::difftest::fresh();
    setup(&mut c, seed, Mode::default());
    let answer = f(&mut c);
    let script = SCRIPT.with(|s| s.take()).expect("a script");
    drop_stack_addresses(&mut c, &script);
    let memory = snapshot(&mut c);
    (answer, format!("{:x?} {memory:x?}", script.calls))
}

/// Runs `f` with the fakes of `script`, for a test with its own machines. `folded` as in
/// [`check_folded`]. Returns what `f` does, and the calls and lent memory in words.
pub(crate) fn with_fakes<T>(
    folded: &'static [u32],
    script: Script,
    f: impl FnOnce() -> T,
) -> (T, String) {
    arm();
    FOLDED.with(|f| f.set(folded));
    SCRIPT.with(|s| *s.borrow_mut() = Some(script));
    let answer = f();
    FOLDED.with(|f| f.set(&[]));
    let script = SCRIPT.with(|s| s.take()).expect("a script");
    (answer, format!("{:x?} {:x?}", script.calls, script.records))
}

/// What a typed function did on its own.
pub(crate) struct Alone {
    pub calls: Vec<u32>,
    pub records: Vec<Vec<u32>>,
    pub c: Box<Cpu>,
}

/// Runs only the typed function of `row`, for what it does otherwise than the game.
pub(crate) fn run_alone(row: Row, seed: u32) -> Alone {
    ROW.with(|r| r.set(Some(row)));
    let mut c = crate::difftest::fresh();
    setup(&mut c, seed, Mode::default());
    let (outcome, _) = run(&mut c, typed_entry(row.table, row.entry));
    Alone {
        calls: outcome.calls.iter().map(|call| call.target).collect(),
        records: outcome.records,
        c,
    }
}

/// Runs a typed function once on its own, for a test that expects it to halt: that panics here.
pub(crate) fn run_typed(
    entry: u32,
    typed: GuestFn,
    fixture: impl Fn(&mut Cpu, &mut Rng, &mut Script),
) {
    let mut c = crate::difftest::fresh();
    let mut r = fakes::machine(&mut c, 0, u64::from(entry), 0);
    c.hooks.fatal = |_, _, what| panic!("{what}");
    arm();
    let mut script = Script::default();
    fixture(&mut c, &mut r, &mut script);
    SCRIPT.with(|s| *s.borrow_mut() = Some(script));
    typed(&mut c);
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

/// Random answers about banks and their voices: a bank or a sound in it is unknown one time in
/// eight, and the ticks a voice has left cover both halves of the register.
pub(crate) fn sound_library(r: &mut Rng, s: &mut Script) {
    let mut one_in_eight =
        |rare: u64, usual: u64| [(); 4].map(|()| if r.next_u32() % 8 == 0 { rare } else { usual });
    s.answers(BANK_VALIDATE, &one_in_eight(-8i64 as u64, 0));
    s.answers(BANK_GET_PATCH, &one_in_eight(0, sx(OTHER + 0x800)));
    let ticks = [(); 4].map(|()| {
        let random = rand64(r);
        pick(r, &[0, 7, 0x1_ffff_ffff, u64::MAX, 1 << 63, random])
    });
    s.answers(TIME_REMAINING, &ticks);
}

/// What `SND_ParseStreamHeader` finds in every header: the rate and the number of samples of a
/// sound without extra tracks.
pub(crate) fn sound_header(s: &mut Script, rate: u16, samples: u32) {
    s.effect(PARSE_HEADER, move |c, _| {
        let (info, extra) = (c.g[A2][0] as u32, c.g[T0][0] as u32);
        c.bus.write16(info, rate);
        c.bus.write16(info + 2, 0);
        c.bus.write32(extra, samples);
    });
}

/// One stream with a playing, a queued and an inactive request, and small times. Each query finds
/// a random one of them, or none, or no stream.
pub(crate) fn playing_requests(c: &mut Cpu, r: &mut Rng, s: &mut Script) {
    const QUERIES: usize = 48;
    const INACTIVE: u32 = OTHER_REQUEST + 0x80;
    const RQ_OUTSTANDING: u32 = 0x1c;
    driver_stream(c, r, s, Some(3), 4);
    for rate_at in [0x14, 0x18] {
        c.bus.write16(STREAM + rate_at, 1000);
    }
    for (at, active) in [(REQUEST, 1), (OTHER_REQUEST, 0x80), (INACTIVE, 0)] {
        let outstanding = r.next_u32() % 4;
        c.bus.write32(at + RQ_OUTSTANDING, outstanding);
        c.bus.write8(at + 0x24, active);
    }
    let queries = [(); QUERIES];
    let found = queries.map(|()| pick(r, &[0, REQUEST, REQUEST, OTHER_REQUEST, INACTIVE]).into());
    s.answers(FIND_REQUEST, &found);
    let streams = queries.map(|()| if r.next_u32() % 8 == 0 { 0 } else { sx(STREAM) });
    s.answers(GET_STREAM, &streams);
    let times = queries.map(|()| pick(r, &[0, 0, 1, 2, 3, 0xffff_ffff]));
    s.answers(UDIV, &times);
    let frames = queries.map(|()| 1 + u64::from(r.next_u32() % 9));
    s.answers(BUFFERED_BYTES, &frames);
}

/// A vtable entry at `at`: a random offset for `this`, and the target.
pub(crate) fn method(c: &mut Cpu, r: &mut Rng, at: u32, target: u32) {
    let offset = pick(r, &[0, 4, 0x7ffc, 0x8000, 0xfffc]);
    c.bus.write16(at, offset);
    c.bus.write32(at + 4, target);
}

/// `EAFile_CallWithPriority`: every load by `EAFile_LoadFileGetSize` goes through it.
pub(crate) const CALL_WITH_PRIORITY: u32 = 0x003d_ddf0;

/// `EAFile_LoadFileGetSize` answers with `buffer`, and the size `size` unless that is 0. The request
/// record must hold the path and the alignment.
pub(crate) fn loaded_file(s: &mut Script, buffer: u64, size: u32) {
    // The installed pointer form answers 32 bits.
    let buffer = if s.installed {
        sx(buffer as u32)
    } else {
        buffer
    };
    s.answers(CALL_WITH_PRIORITY, &[buffer]);
    s.effect(CALL_WITH_PRIORITY, move |c, _| {
        let request = c.g[A3][0] as u32;
        record([0, 0xc, 0x10].map(|at| c.bus.read32(request + at)));
        if buffer != 0 {
            c.bus.write32(request + 8, size);
        }
    });
}

/// `AsyncFile_GetResult` finds, by `shape`: a request that has read `bytes`, one cancelled
/// before, one cancelled during the wait, or none.
pub(crate) fn async_read(c: &mut Cpu, r: &mut Rng, s: &mut Script, shape: u32, bytes: u32) {
    let request = OTHER + 0x800;
    for at in (0..0x30).step_by(4) {
        let v = r.next_u32();
        c.bus.write32(request + at, v);
    }
    c.bus.write32(request + 8, bytes);
    c.bus.write32(request + 0x10, (shape == 1).into());
    c.bus.write32(request + 0x1c, 1 + r.next_u32() % 9);
    let found = if shape == 3 {
        0
    } else {
        u64::from(r.next_u32()) << 32 | u64::from(request)
    };
    s.answers(FROM_HANDLE, &[found]);
    s.effect(WAIT_REQUEST, move |c, _| {
        c.bus.write32(request + 0x10, (shape == 2).into());
        c.bus.write32(request + 0x1c, 0);
    });
}
