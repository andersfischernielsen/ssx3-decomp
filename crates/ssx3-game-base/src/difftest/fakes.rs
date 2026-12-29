//! Fake callees for testing replacements that make calls.
//!
//! Callees at addresses outside the function table (vtable slots a test
//! points at [`FAKE`], jump tables in empty RAM) land in the `miss` /
//! `jump_out` / `syscall` hooks, which [`machine`] points at [`fake`]. The
//! fake records everything the caller set up (every GPR, both halves,
//! f12-f15, cycles, the target) in a log in RAM at [`LOG`], so the RAM
//! comparison checks the register dance; then it returns a pointer in v0
//! (or the result the setup forced at [`LOG_RESULTS`]), clobbers the
//! caller-saved registers, and either returns to `ra` or (at the call index
//! stored at [`LOG_UNWIND_AT`]) unwinds with `pc = 0xdead_0000 | n << 4`.
//! [`covered`] is `check` plus a requirement that the fakes were reached
//! and some calls unwound.

use super::{DATA, GAME_GP, Rng, SP, check, fill, scramble};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::prof::trace::BoundaryCall;
use std::collections::HashMap;
use std::sync::LazyLock;

pub const LOG: u32 = 0x0090_0000;
pub const LOG_NEXT: u32 = LOG;
pub const LOG_UNWIND_AT: u32 = LOG + 4;
pub const LOG_COUNT: u32 = LOG + 8;
/// Results the setup forces for fake call n (0: a pointer from a hash).
pub const LOG_RESULTS: u32 = LOG + 0x10;
pub const LOG_START: u32 = LOG + 0x40;
/// Fake method addresses (below the first translated function).
pub const FAKE: u32 = 0x0000_4000;

/// A 64-bit hash (murmur3 finaliser) for fake results.
pub fn mix(mut x: u64) -> u64 {
    x ^= x >> 33;
    x = x.wrapping_mul(0xff51_afd7_ed55_8ccd);
    x ^= x >> 33;
    x
}

thread_local! {
    /// Fake calls and unwinds made in this test thread.
    static STATS: std::cell::Cell<(u32, u32)> = const { std::cell::Cell::new((0, 0)) };
    /// The unwinds of a [`boundary_unwinding`] so far; `None` in every other boundary test.
    static UNWINDS: std::cell::Cell<Option<u32>> = const { std::cell::Cell::new(None) };
    /// The fixture said [`may_not_return`].
    static MAY_NOT_RETURN: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// `check`, and also require that the setups reached the fakes (the
/// calls were really compared) and made some of them unwind.
pub fn covered(
    generated: fn(&mut Cpu),
    hand: fn(&mut Cpu),
    seeds: u32,
    setup: &dyn Fn(&mut Cpu, u32),
) {
    STATS.with(|s| s.set((0, 0)));
    check(generated, hand, seeds, setup);
    if super::vectors::replay() {
        // The oracle's reach was checked when the outcomes were recorded.
        return;
    }
    let (calls, unwinds) = STATS.with(|s| s.get());
    assert!(
        calls >= seeds / 4 && unwinds > 0,
        "fake calls {calls}, unwinds {unwinds}"
    );
}

/// The boundary oracle over `seeds` fixtures: a typed rewrite (`typed`, run as a job) must make
/// the same guest calls with the same arguments, and leave the same RAM, as `old` (the
/// register-level body), apart from the stack window below the fixture's `sp`. The fakes answer
/// from the call index alone here (`fake_det`), so the two runs see the same results whatever
/// the registers and cycles hold. Of the registers only the result is compared: `v0` or `f0`, when
/// the function at the fixture's `pc` returns one ([`results`]). Both runs must come back, or stop
/// in the same fake, or, where the fixture allows it ([`may_not_return`]), both stop elsewhere.
pub fn boundary(old: fn(&mut Cpu), typed: fn(&mut Cpu), seeds: u32, setup: &dyn Fn(&mut Cpu, u32)) {
    boundary_inner(old, typed, seeds, setup, None, &[], seeds as usize / 4)
}

/// For a fixture's setup: the function may end where no fake unwound it (it throws or halts, or a
/// jump table has an entry that is wrong on purpose; a test of two typed forms, without their
/// adapters, ends at the last call). Without it, such an end fails the test.
pub fn may_not_return() {
    MAY_NOT_RETURN.with(|m| m.set(true));
}

/// How a run of a function ended.
#[derive(Debug, PartialEq)]
enum End {
    /// It came back to its caller, with these results ([`results`]).
    Returned { v0: Option<u64>, f0: Option<u32> },
    /// It did not: the mark of the fake that unwound, or `None` if none did ([`may_not_return`]:
    /// the typed side has no such place, so the address says nothing).
    Stopped(Option<u32>),
}

impl End {
    /// The end of the run of the function at `pc` that was called from `ra`.
    fn of(c: &Cpu, pc: u32, ra: u32, stack: &std::ops::Range<u32>) -> Self {
        if c.pc != ra {
            return Self::Stopped(crate::object_calls::testing::unwound(c.pc).then_some(c.pc));
        }
        let results = results(pc);
        Self::Returned {
            v0: results
                .v0
                .map(|bits| super::vectors::value_or_stack(c.g[V0][0], stack) & bits),
            f0: results.f0.then_some(c.f[0]),
        }
    }

    /// A function that came back without a result adds nothing.
    fn record(&self, d: &mut super::vectors::Digest) {
        match *self {
            Self::Returned { v0: None, f0: None } => {}
            Self::Returned { v0, f0 } => {
                d.u64(0);
                for v in v0.into_iter().chain(f0.map(u64::from)) {
                    d.u64(v);
                }
            }
            Self::Stopped(mark) => {
                d.u64(1);
                d.u64(mark.unwrap_or(0).into());
            }
        }
    }
}

/// The result registers of a function: the bits of `v0` that count, and whether `f0` does.
#[derive(Clone, Copy, Default)]
struct Results {
    v0: Option<u64>,
    f0: bool,
}

/// The first address of the function that `pc` is in, or `pc` itself if it is in none of the
/// table (`PackVertex` has no row there).
fn function_start(pc: u32) -> u32 {
    let code = &ssx3_ee::FUNCTIONS;
    let i = code.partition_point(|f| f.start <= pc);
    match i.checked_sub(1).map(|i| &code[i]) {
        Some(f) if pc < f.end => f.start,
        _ => pc,
    }
}

/// What the function that `pc` is in returns (`results.tsv` has its first address).
fn results(pc: u32) -> Results {
    static RESULTS: LazyLock<HashMap<u32, Results>> = LazyLock::new(|| {
        include_str!("results.tsv")
            .lines()
            .filter(|line| !line.starts_with('#'))
            .map(|line| {
                let (address, registers) = line.split_once('\t').expect("address, registers");
                let mut results = Results::default();
                for register in registers.split(',') {
                    match register {
                        "v0" => results.v0 = Some(u64::MAX),
                        "v0:32" => results.v0 = Some(u32::MAX.into()),
                        "f0" => results.f0 = true,
                        _ => panic!("results.tsv: {line}"),
                    }
                }
                let address = u32::from_str_radix(address, 16).expect("hex address");
                (address, results)
            })
            .collect()
    });
    RESULTS
        .get(&function_start(pc))
        .copied()
        .unwrap_or_default()
}

/// The frames below the fixture's `sp`: the two sides lay their buffers out differently there, so
/// pointers into them count as equal.
fn stack_window(sp: u32) -> std::ops::Range<u32> {
    sp.wrapping_sub(0x4000)..sp
}

/// [`boundary`] with the unwinds [`machine`] schedules at [`LOG_UNWIND_AT`]: that fake call unwinds
/// on both sides. The two must stop with the same `pc`, and some seed must unwind.
pub fn boundary_unwinding(
    old: fn(&mut Cpu),
    typed: fn(&mut Cpu),
    seeds: u32,
    setup: &dyn Fn(&mut Cpu, u32),
) {
    UNWINDS.with(|u| u.set(Some(0)));
    boundary_inner(old, typed, seeds, setup, None, &[], seeds as usize / 4);
    let unwinds = UNWINDS.with(|u| u.take());
    assert!(unwinds > Some(0), "no fake call unwound");
}

/// Which fakes the scheduled unwind applies to.
#[derive(Clone, Copy, PartialEq)]
enum Stops {
    Both,
    Standard,
    Own,
}

thread_local! {
    static STOPS: std::cell::Cell<Stops> = const { std::cell::Cell::new(Stops::Both) };
    /// Calls of [`may_unwind`] so far.
    static OWN_CALLS: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

/// [`boundary_mapped`] with unwinds, as in [`boundary_unwinding`]: in seed `n` the fake call
/// `n % calls` unwinds (calls the map drops are not counted). A fixture's own fakes
/// ([`may_unwind`]) count apart from the standard ones: a second pass stops them alone, so that
/// neither kind's low numbers hide the other's calls.
pub fn boundary_mapped_unwinding(
    old: fn(&mut Cpu),
    typed: fn(&mut Cpu),
    seeds: u32,
    calls: u32,
    setup: &dyn Fn(&mut Cpu, u32),
    map: MapFn,
    skip: &[std::ops::Range<u32>],
) {
    let scheduled = |c: &mut Cpu, seed: u32| {
        setup(c, seed);
        c.bus.write32(LOG_UNWIND_AT, seed % calls);
    };
    UNWINDS.with(|u| u.set(Some(0)));
    OWN_CALLS.with(|n| n.set(0));
    for stops in [Stops::Standard, Stops::Own] {
        if stops == Stops::Standard || OWN_CALLS.with(|n| n.get()) > 0 {
            STOPS.with(|s| s.set(stops));
            boundary_inner(old, typed, seeds, &scheduled, Some(map), skip, 0);
        }
    }
    STOPS.with(|s| s.set(Stops::Both));
    let unwinds = UNWINDS.with(|u| u.take());
    assert!(unwinds > Some(0), "no fake call unwound");
}

/// [`boundary_mapped`] over one path of exactly `calls` standard fake calls (the setup, given the
/// seeds `0..=calls`, takes it every time): in seed `n` the call `n` unwinds. Each of them must
/// have, and the last seed, whose call does not exist, must not.
pub fn boundary_mapped_every_stop(
    old: fn(&mut Cpu),
    typed: fn(&mut Cpu),
    calls: u32,
    setup: &dyn Fn(&mut Cpu, u32),
    map: MapFn,
    skip: &[std::ops::Range<u32>],
) {
    let scheduled = |c: &mut Cpu, seed: u32| {
        setup(c, seed);
        c.bus.write32(LOG_UNWIND_AT, seed);
    };
    UNWINDS.with(|u| u.set(Some(0)));
    boundary_inner(old, typed, calls + 1, &scheduled, Some(map), skip, 0);
    let unwinds = UNWINDS.with(|u| u.take());
    // Once in the old body and once in the typed one (a replay runs the typed one alone).
    let sides = if super::vectors::replay() { 1 } else { 2 };
    let all = sides * super::seed_count(calls + 1).min(calls);
    assert_eq!(unwinds, Some(all), "stops that happened");
}

/// The call a test kit stops at for its seeds from 240 on: every other block of 61 seeds stops at
/// each of the first 61 calls in turn, the rest at none. For kits whose own schedule stops only
/// among the first few calls, which leaves the ends of the long functions out. (61 is prime: the
/// fixtures pick their cases by the seed's small divisors.)
pub fn late_stop(seed: u32) -> u32 {
    if (seed / 61).is_multiple_of(2) {
        u32::MAX
    } else {
        seed % 61
    }
}

/// Run an old body that goes on where the game never does (behind a call that does not return
/// there, through a jump table entry that is wrong on purpose), so that its end finds the return
/// address of its own last call. The typed side just returns: so does the old one here.
pub fn run_past_last_call(c: &mut Cpu, old: fn(&mut Cpu)) {
    let ra = c.g[RA][0] as u32;
    old(c);
    if c.pc == c.g[RA][0] as u32 {
        c.pc = ra;
    }
}

/// For a fixture's own fakes, last: counts the call, and if [`boundary_mapped_unwinding`] scheduled
/// it, sets the `pc` of an unwound call.
pub fn may_unwind(c: &mut Cpu) {
    let Some(unwinds) = UNWINDS.with(|u| u.get()) else {
        return;
    };
    let n = c.bus.read32(LOG_COUNT);
    c.bus.write32(LOG_COUNT, n + 1);
    OWN_CALLS.with(|n| n.set(n.get() + 1));
    if STOPS.with(|s| s.get()) != Stops::Standard && n == c.bus.read32(LOG_UNWIND_AT) {
        UNWINDS.with(|u| u.set(Some(unwinds + 1)));
        c.pc = 0xdead_0000 | n << 4;
    }
}

fn boundary_inner(
    old: fn(&mut Cpu),
    typed: fn(&mut Cpu),
    seeds: u32,
    setup: &dyn Fn(&mut Cpu, u32),
    map: Option<MapFn>,
    skip: &[std::ops::Range<u32>],
    min_calls: usize,
) {
    let mut total_calls = 0;
    for seed in 0..super::seed_count(seeds) {
        let run = |f: fn(&mut Cpu), generated: bool| {
            let mut c = super::fresh();
            MAY_NOT_RETURN.with(|m| m.set(false));
            setup(&mut c, seed);
            // The results are looked up by it (`End::of`); `tools/fixture_pc.py` checks that it is
            // the function under test.
            assert!(
                super::in_game_code(c.pc),
                "the fixture's `pc` {:08x} is not the address of the function",
                c.pc
            );
            super::fixture_in_ram(&c);
            if generated {
                super::release_objects(&mut c);
            }
            c.hooks.kick = rec_kick;
            c.hooks.add_handler = rec_add_handler;
            c.hooks.remove_handler = rec_remove_handler;
            c.hooks.irq_enable = rec_irq_enable;
            c.hooks.start_job = rec_start_job;
            // A fixture's own firmware hook (which records through `record_firmware`) stays.
            let machine_fake: FirmwareFn = fake_firmware;
            if c.hooks.firmware as usize == ssx3_ps2::platform::HOOKS.firmware as usize
                || c.hooks.firmware as usize == machine_fake as usize
            {
                c.hooks.firmware = record_firmware;
            }
            let sp = c.g[29][0] as u32;
            let (pc, ra) = (c.pc, c.g[RA][0] as u32);
            DET.with(|d| *d.borrow_mut() = Some(Vec::new()));
            MAP.with(|m| m.set(map));
            ssx3_ee_rt::prof::trace::start_boundary();
            if generated {
                super::run_generated(&mut c, f);
            } else {
                f(&mut c);
            }
            c.flush_objects();
            MAP.with(|m| m.set(None));
            let mut log = DET.with(|d| d.borrow_mut().take()).unwrap();
            // Calls that ran real code (recorded by the generated entries), mapped as well.
            for t in ssx3_ee_rt::prof::trace::take_boundary() {
                // A stub that ran is compared by its syscall (mapped above), not its entry.
                if map.is_some() && stub_name(t.args[0] as u32).is_some() {
                    continue;
                }
                match map.map_or(Map::Keep, |m| m(&mut c, &t.args)) {
                    Map::Keep => log.push(t),
                    Map::Drop(_) => {}
                    Map::As(r) | Map::AsWith(r, _) => log.push(mapped(t, r)),
                }
            }
            let end = End::of(&c, pc, ra, &stack_window(sp));
            assert!(
                end != End::Stopped(None) || MAY_NOT_RETURN.with(|m| m.get()),
                "seed {seed}: the run ended at {:08x}, not at its caller, and no fake unwound it",
                c.pc
            );
            (c, log, sp, end)
        };
        if super::vectors::replay() {
            let (b, log_b, sp, end) = run(typed, false);
            total_calls += log_b.len();
            super::vectors::check_outcome(seed, &boundary_digest(&b, &log_b, sp, &end, skip));
            continue;
        }
        let (a, log_a, sp, end_a) = run(old, true);
        // The typed side's register-level callees make kernel calls too: the same map.
        let (b, log_b, _, end_b) = run(typed, false);
        total_calls += log_a.len();
        assert!(
            log_a.len() == log_b.len(),
            "seed {seed}: number of calls {} vs {}\nold:   {:x?}\ntyped: {:x?}",
            log_a.len(),
            log_b.len(),
            log_a.iter().map(|k| k.args[0]).collect::<Vec<_>>(),
            log_b.iter().map(|k| k.args[0]).collect::<Vec<_>>()
        );
        let stack = stack_window(sp);
        let stacky = |v: u64| stack.contains(&(v as u32));
        for (i, (x, y)) in log_a.iter().zip(&log_b).enumerate() {
            let mut y = *y;
            for i in 1..5 {
                if stacky(x.args[i]) && stacky(y.args[i]) {
                    y.args[i] = x.args[i];
                }
            }
            for j in 0..4 {
                if stacky(x.extra[j]) && stacky(y.extra[j]) {
                    y.extra[j] = x.extra[j];
                }
            }
            assert!(
                super::same_call(&x.args, &y.args),
                "seed {seed}: call {i}: {x:x?} vs {y:x?}"
            );
            super::audit_extended(x, &y, seed, i);
        }
        assert!(
            end_a == end_b,
            "seed {seed}: ended with {end_a:x?} vs {end_b:x?} (pc {:08x}, {:08x})",
            a.pc,
            b.pc
        );
        let mut ranges = vec![sp.wrapping_sub(0x1000)..sp];
        ranges.extend(skip.iter().cloned());
        let d = super::ram_diff_skipping(&a, &b, &ranges);
        assert!(d.is_empty(), "seed {seed}: {d:#?}");
    }
    assert!(total_calls >= min_calls, "fake calls {total_calls}");
}

/// What [`boundary`] compares, from the typed machine alone (`vectors`): the calls and their
/// arguments (pointers into the stack window as one token), the result, and RAM outside the stack
/// window below `sp` and `skip`.
fn boundary_digest(
    b: &Cpu,
    log: &[BoundaryCall],
    sp: u32,
    end: &End,
    skip: &[std::ops::Range<u32>],
) -> super::vectors::Digest {
    let mut d = super::vectors::Digest::default();
    d.u64(log.len() as u64);
    let stack = stack_window(sp);
    for k in log {
        d.call(k, &stack);
    }
    end.record(&mut d);
    let mut ranges = vec![sp.wrapping_sub(0x1000)..sp];
    ranges.extend(skip.iter().cloned());
    d.ram(b, &ranges);
    d
}

/// `check`, and also require that for each address in `rets` some seed's
/// generated run made a logged call (a fake or a syscall) returning there:
/// the arm making that call really ran.
pub fn check_reaching(
    generated: fn(&mut Cpu),
    hand: fn(&mut Cpu),
    seeds: u32,
    rets: &[u32],
    setup: &dyn Fn(&mut Cpu, u32),
) {
    check(generated, hand, seeds, setup);
    if super::vectors::replay() {
        return;
    }
    let mut seen = std::collections::BTreeSet::new();
    for seed in 0..seeds {
        let mut c = super::fresh();
        setup(&mut c, seed);
        super::fixture_in_ram(&c);
        super::run_generated(&mut c, generated);
        seen.extend(logged_returns(&mut c));
    }
    for ret in rets {
        assert!(
            seen.contains(ret),
            "no seed made the call returning to {ret:#x}"
        );
    }
}

/// Run test `name` of `module` (`module_path!()`) in a child process, this test binary with that one
/// test, where it runs `body`: for fixtures that replace the function table or fill override slots
/// without a gate ([`child_callees!`]), both one per process. The child is known by the test's
/// path in its environment and by its arguments: a marker some other process left there does not
/// make `body` run beside other tests.
pub fn in_child(module: &str, name: &str, body: fn()) {
    const CHILD: &str = "SSX3_DIFFTEST_CHILD";
    let path = format!("{}::{name}", module.split_once("::").map_or("", |p| p.1));
    let args = child_args(&path);
    if is_child(&path, std::env::var_os(CHILD), std::env::args().skip(1)) {
        return body();
    }
    let out = std::process::Command::new(std::env::current_exe().unwrap())
        .args(args)
        .env(CHILD, &path)
        .output()
        .unwrap();
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        out.status.success() && text.contains("1 passed"),
        "child run of {path}:\n{text}"
    );
}

/// `fn $install()`, for each machine of an [`in_child`] fixture: every callee is a fake that logs
/// the call and returns or unwinds. The listed ones `(address, shard, slot, function)` get it in
/// their override slot, or the function after `=>`; a function table of these (and of the `real`
/// ones, which run) makes all others miss. So a direct call of the generated body and a typed
/// call by address take the same way. Addresses ascending.
#[macro_export]
#[doc(hidden)]
macro_rules! child_callees {
    ($install:ident: $(($addr:literal, $shard:ident, $slot:ident, $f:ident $(=> $fake:expr)?),)*
     $(real: $(($real:literal, $real_shard:ident, $real_f:ident)),*)?) => {
        fn $install() {
            use ssx3_ee_rt::funcs::{FnEntry, register_functions};
            static TABLE: std::sync::LazyLock<Vec<FnEntry>> = std::sync::LazyLock::new(|| {
                let mut table: Vec<FnEntry> = vec![
                    $(FnEntry { start: $addr, end: $addr + 4, f: ssx3_ee::$shard::$f },)*
                    $($(FnEntry { start: $real, end: $real + 4, f: ssx3_ee::$real_shard::$real_f },)*)?
                ];
                table.sort_by_key(|f| f.start);
                table
            });
            // SAFETY: the child process runs this one test, on one thread.
            $(unsafe {
                ssx3_ee::$shard::$slot = $crate::child_callees!(@fake $addr $(, $fake)?);
            })*
            register_functions(&TABLE);
        }
    };
    (@fake $addr:literal) => { |c| $crate::difftest::fakes::fake_call(c, $addr) };
    (@fake $addr:literal, $fake:expr) => { $fake };
}
pub use crate::child_callees;

/// The return address (`ra`) of every call logged on this machine.
pub fn logged_returns(c: &mut Cpu) -> Vec<u32> {
    let n = c.bus.read32(LOG_COUNT);
    (0..n)
        .map(|i| c.bus.read64(LOG_START + 0x220 * i + 0x10 + 16 * RA as u32) as u32)
        .collect()
}

/// The target of every call logged on this machine.
pub fn logged_targets(c: &mut Cpu) -> Vec<u32> {
    let n = c.bus.read32(LOG_COUNT);
    (0..n)
        .map(|i| c.bus.read32(LOG_START + 0x220 * i))
        .collect()
}

/// The `miss` hook: a call to `target` returning to `ra`.
pub fn fake_call(c: &mut Cpu, target: u32) {
    let ra = c.g[RA][0] as u32;
    fake(c, target, ra)
}

/// A syscall: returns to `c.pc` (already the return address). In boundary mode a firmware call
/// (a libkernl stub's) is first offered to the map at its site (a map that drops it there
/// still does), then goes to the `firmware` hook, as the typed side's does.
pub fn fake_syscall(c: &mut Cpu, at: u32) {
    let a = [4, 5, 6, 7].map(|r| c.g[r][0] as u32);
    if let Some(call) = ssx3_ee_rt::Firmware::from_syscall(c.g[3][0] as u32, a) {
        if DET.with(|d| d.borrow().is_some())
            && let Some(map) = MAP.with(|m| m.get())
        {
            let raw = BoundaryCall::capture(c, at).args;
            if let Map::Drop(v0) = map(c, &raw) {
                c.g[V0][0] = v0;
                return;
            }
        }
        if let Some(v) = c.firmware(call) {
            c.g[V0][0] = v as u64;
        }
        return;
    }
    let ret = c.pc;
    fake(c, at, ret)
}

/// A `firmware` hook.
type FirmwareFn = fn(&mut Cpu, ssx3_ee_rt::Firmware) -> Option<i64>;

/// The `firmware` hook of [`machine`]: in boundary mode the call is recorded
/// ([`record_firmware`]); otherwise it is a fake call to `0xfff1_0000 | code` with the
/// arguments in `a0..a3`, which may unwind (`None`) like any fake.
pub fn fake_firmware(c: &mut Cpu, call: ssx3_ee_rt::Firmware) -> Option<i64> {
    if DET.with(|d| d.borrow().is_some()) {
        return record_firmware(c, call);
    }
    let (code, a) = call.syscall();
    for (i, v) in a.into_iter().enumerate() {
        c.g[A0 + i][0] = v as i32 as i64 as u64;
    }
    let pc = c.pc;
    fake(c, 0xfff1_0000 | (code & 0xffff), pc);
    (c.pc == pc).then_some(c.g[V0][0] as i64)
}

thread_local! {
    /// Boundary mode (`boundary`): the fakes answer from the call index and target alone and
    /// record the boundary arguments here instead of in RAM.
    static DET: std::cell::RefCell<Option<Vec<BoundaryCall>>> = const { std::cell::RefCell::new(None) };
}

thread_local! {
    /// Nesting depth of [`fold`].
    static FOLDING: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

/// For a fake whose callee is lent a buffer on the stack (a pointer the harness counts as equal):
/// fold the buffer's `words` words into the ones at `sums`, which the RAM comparison covers.
pub fn sum_lent(c: &mut Cpu, lent: u32, words: u32, sums: u32) {
    for at in (0..4 * words).step_by(4) {
        let v = c.bus.read32(lent.wrapping_add(at));
        let sum = c.bus.read32(sums + at);
        c.bus
            .write32(sums + at, sum.wrapping_mul(31).wrapping_add(v));
    }
}

/// For a fake whose callee changes words its caller read before the call: the changes, pairs of
/// address and value, for [`change_words`] to make.
pub fn set_changes(c: &mut Cpu, list: u32, changes: impl IntoIterator<Item = (u32, u32)>) {
    let mut end = list;
    for (at, v) in changes {
        c.bus.write32(end, at);
        c.bus.write32(end + 4, v);
        end += 8;
    }
    c.bus.write32(end, 0);
}

/// Make the changes [`set_changes`] put at `list`.
pub fn change_words(c: &mut Cpu, list: u32) {
    for pair in (list..).step_by(8) {
        let at = c.bus.read32(pair);
        if at == 0 {
            break;
        }
        let v = c.bus.read32(pair + 4);
        c.bus.write32(at, v);
    }
}

/// Run a producer the typed side folds into Rust (`sprintf`, `StrHash` on private text,
/// `strcat`, ...) for real, from a test's fake on the old side, and leave its whole call subtree
/// out of the boundary comparison: neither its own entry (recorded just before the override ran,
/// and removed here) nor anything it calls is recorded.
/// Its RAM effects stay in the RAM diff. Every callee inside must run real code: reaching a fake
/// from inside a fold panics, because its answer would differ from the producer the typed side
/// runs natively.
pub fn fold(c: &mut Cpu, body: fn(&mut Cpu)) {
    // The trace recorded the producer's entry before the override that called us ran: drop it.
    // In boundary mode only (outside it the trace is not recording); it must be this call.
    if DET.with(|d| d.borrow().is_some()) {
        let ra = c.g[RA][0] as u32;
        if let Some(entry) = ssx3_ee_rt::prof::trace::pop_last() {
            assert!(
                entry.ra == ra,
                "fold: the last recorded call ({:#x}, ra {:#x}) is not the folded call (ra {ra:#x})",
                entry.args[0],
                entry.ra
            );
        }
    }
    FOLDING.with(|f| f.set(f.get() + 1));
    ssx3_ee_rt::prof::trace::pause();
    body(c);
    ssx3_ee_rt::prof::trace::resume();
    FOLDING.with(|f| f.set(f.get() - 1));
}

fn fake_det(c: &mut Cpu, target: u32, ret: u32) -> bool {
    assert!(
        FOLDING.with(|f| f.get()) == 0,
        "fake reached at {target:#x} inside a folded producer: let it run real code"
    );
    if DET.with(|d| d.borrow().is_none()) {
        return false;
    }
    let mut rec = BoundaryCall::capture(c, target);
    let mut forced = None;
    if let Some(map) = MAP.with(|m| m.get()) {
        match map(c, &rec.args) {
            Map::Keep => {}
            Map::Drop(v0) => {
                c.g[V0][0] = v0;
                c.pc = ret;
                return true;
            }
            Map::As(r) => rec = mapped(rec, r),
            Map::AsWith(r, v0) => {
                rec = mapped(rec, r);
                forced = Some(v0);
            }
        }
    }
    let target = rec.args[0] as u32;
    DET.with(|d| {
        let mut d = d.borrow_mut();
        let Some(log) = d.as_mut() else { return false };
        let n = log.len() as u64;
        log.push(rec);
        // `Rider_LoadStep`: the load completes (state 7), as the other fixtures' fake does.
        if target == 0x0011_c298 {
            let rider = c.g[A0][0] as u32;
            c.sw(rider + 0x880, 7);
        }
        let h = mix(n << 32 ^ target as u64);
        c.g[V0][0] = forced.unwrap_or(0x0080_0000 + (h & 0x3fff0));
        c.g[V1][0] = mix(h);
        c.pc = ret;
        if let Some(unwinds) = UNWINDS.with(|u| u.get())
            && STOPS.with(|s| s.get()) != Stops::Own
            && n == u64::from(c.bus.read32(LOG_UNWIND_AT))
        {
            UNWINDS.with(|u| u.set(Some(unwinds + 1)));
            c.pc = 0xdead_0000 | (n as u32) << 4;
        }
        true
    })
}

// Normalizing arguments of the same guest call preserves the other lanes.
// A replacement target (e.g. a host hook) has only its mapped arguments.
fn mapped(mut call: BoundaryCall, args: [u64; 7]) -> BoundaryCall {
    if args[0] != call.args[0] {
        call.extra = [0; 6];
    }
    call.args = args;
    call
}

/// How [`boundary_mapped`] treats a call of the old body (`(target, a0..a3, f12, f13)`; a
/// syscall's target is the address of its `syscall` instruction).
pub enum Map {
    /// Compare it as it is.
    Keep,
    /// A kernel service the typed side does without: not compared; the old body gets this `v0`.
    Drop(u64),
    /// Compare it as this call (a hook call of the typed side, [`hook`]).
    As([u64; 7]),
    /// As [`Map::As`], and the old body gets this `v0` (what the hook's recorder answers).
    AsWith([u64; 7], u64),
}

pub type MapFn = fn(&mut Cpu, &[u64; 7]) -> Map;

thread_local! {
    static MAP: std::cell::Cell<Option<MapFn>> = const { std::cell::Cell::new(None) };
    /// The parameter block of the last `CreateThread` the old body made (for its `StartThread`).
    static THREAD_PARAM: std::cell::Cell<[u32; 4]> = const { std::cell::Cell::new([0; 4]) };
}

/// The pseudo-targets the typed side's hook calls are recorded under (and what [`kernel_map`]
/// turns the old body's kernel calls into).
pub mod hook {
    /// `Hooks::kick(interrupt)`: `[KICK, interrupt]`.
    pub const KICK: u32 = 0xfff0_0001;
    /// `Hooks::add_handler(dmac, cause, entry, arg)`: `[ADD_HANDLER, dmac, cause, entry, arg]`;
    /// answers the hashed id.
    pub const ADD_HANDLER: u32 = 0xfff0_0002;
    /// `Hooks::remove_handler(dmac, id)`: `[REMOVE_HANDLER, dmac, id]`.
    pub const REMOVE_HANDLER: u32 = 0xfff0_0003;
    /// `Hooks::irq_enable(dmac, n, enable)`: `[IRQ_ENABLE, dmac, n, enable]`; answers true (1).
    pub const IRQ_ENABLE: u32 = 0xfff0_0004;
    /// `Hooks::start_job(entry, arg, gp, sp)`: `[START_JOB, entry, arg, gp, sp]`; answers the
    /// hashed id.
    pub const START_JOB: u32 = 0xfff0_0005;
    /// `Hooks::firmware(call)`: `[FIRMWARE, code, a0, a1, a2, a3]` (`Firmware::syscall`), the
    /// old body's `syscall` of a libkernl stub decoded to the same call; answers the hashed id.
    pub const FIRMWARE: u32 = 0xfff0_0006;
}

/// Puts the gated test fake `fake` in an override slot, remembering in `prev`
/// what the slot held (the body the fake runs when its gate is off).
///
/// Each fake is hooked once per process: later calls do nothing. A fake that
/// re-records `prev` after another fake was chained on top of it would make
/// the two fall back to each other, and a test reaching the slot with neither
/// gate set would loop forever. Hooked once, every chain follows install
/// order and ends at the generated body. Never put the old body back on drop
/// either (a fake chained on top meanwhile would be lost or loop).
pub fn hook(slot: *mut fn(&mut Cpu), fake: fn(&mut Cpu), prev: &std::sync::atomic::AtomicUsize) {
    // The port is in the slot before a fake chains onto it.
    super::install_ports();
    use std::collections::HashSet;
    use std::sync::Mutex;
    static HOOKED: Mutex<Option<HashSet<usize>>> = Mutex::new(None);
    let mut hooked = HOOKED.lock().unwrap_or_else(|p| p.into_inner());
    if !hooked
        .get_or_insert_with(HashSet::new)
        .insert(fake as usize)
    {
        return;
    }
    // SAFETY: override slots are plain `fn` pointers; every test hooks them
    // under this lock.
    unsafe {
        prev.store(*slot as usize, std::sync::atomic::Ordering::Relaxed);
        *slot = fake;
    }
}

fn record_hook(c: &mut Cpu, rec: [u64; 7]) -> u64 {
    DET.with(|d| {
        let mut d = d.borrow_mut();
        let log = d.as_mut().expect("hook recorders run in boundary mode");
        let n = log.len() as u64;
        log.push(BoundaryCall {
            args: rec,
            ..Default::default()
        });
        let _ = c;
        0x0080_0000 + (mix(n << 32 ^ rec[0]) & 0x3fff0)
    })
}

fn rec_kick(c: &mut Cpu, interrupt: bool) {
    record_hook(c, [hook::KICK as u64, interrupt as u64, 0, 0, 0, 0, 0]);
}
fn rec_add_handler(c: &mut Cpu, dmac: bool, cause: u32, entry: u32, arg: u32) -> i32 {
    let r = [
        hook::ADD_HANDLER as u64,
        dmac as u64,
        cause as u64,
        entry as u64,
        arg as u64,
        0,
        0,
    ];
    record_hook(c, r) as i32
}

/// Result of a handler removal, shared by the syscall stand-in and the typed hook.
#[derive(Default)]
pub struct RemoveResult(pub i32);

fn rec_remove_handler(c: &mut Cpu, dmac: bool, id: i32) -> i32 {
    let r = [
        hook::REMOVE_HANDLER as u64,
        dmac as u64,
        id as u32 as u64,
        0,
        0,
        0,
        0,
    ];
    record_hook(c, r);
    c.state::<RemoveResult>().0
}
fn rec_irq_enable(c: &mut Cpu, dmac: bool, n: u32, enable: bool) -> bool {
    let r = [
        hook::IRQ_ENABLE as u64,
        dmac as u64,
        n as u64,
        enable as u64,
        0,
        0,
        0,
    ];
    record_hook(c, r);
    true
}
/// The boundary mode's `firmware` hook: records the call (`hook::FIRMWARE`) and answers the
/// hashed id. A fixture whose firmware call must change RAM installs its own hook, which
/// makes the change and then records through this.
pub fn record_firmware(c: &mut Cpu, call: ssx3_ee_rt::Firmware) -> Option<i64> {
    let mut r = firmware_record(call);
    let mut forced = None;
    if let Some(map) = MAP.with(|m| m.get()) {
        match map(c, &r) {
            Map::Keep => {}
            Map::Drop(v0) => return Some(v0 as i64),
            Map::As(m) => r = m,
            Map::AsWith(m, v0) => {
                r = m;
                forced = Some(v0);
            }
        }
    }
    let v = record_hook(c, r);
    Some(forced.unwrap_or(v) as i64)
}

/// The record of a firmware call (`hook::FIRMWARE`), as maps see it.
pub fn firmware_record(call: ssx3_ee_rt::Firmware) -> [u64; 7] {
    let (code, a) = call.syscall();
    [
        hook::FIRMWARE as u64,
        code as u64,
        a[0] as u64,
        a[1] as u64,
        a[2] as u64,
        a[3] as u64,
        0,
    ]
}

fn rec_start_job(c: &mut Cpu, entry: u32, arg: u32, gp: u32, sp: u32) -> i32 {
    let r = [
        hook::START_JOB as u64,
        entry as u64,
        arg as u64,
        gp as u64,
        sp as u64,
        0,
        0,
    ];
    record_hook(c, r) as i32
}

thread_local! {
    /// The [`Hooks::hardware`](ssx3_ee_rt::Hooks::hardware) operations made since the last
    /// [`take_hardware`] in this test thread.
    static HARDWARE: std::cell::RefCell<Vec<ssx3_ee_rt::Hardware>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

/// Record the hardware operations of the run: `c.hooks.hardware` logs each one
/// ([`take_hardware`]) and hands it to the machine (`ssx3_ps2::platform::HOOKS.hardware`), so
/// the machine state stays real. Call it in the fixture. The operations are not in the boundary
/// call log (the old bodies wrote registers, they made no call); the log keeps every run's
/// operations until it is taken (only the typed runs make any).
pub fn record_hardware(c: &mut Cpu) {
    c.hooks.hardware = rec_hardware;
}

fn rec_hardware(c: &mut Cpu, op: ssx3_ee_rt::Hardware) -> u32 {
    HARDWARE.with(|h| h.borrow_mut().push(op));
    (ssx3_ps2::platform::HOOKS.hardware)(c, op)
}

/// The hardware operations [`record_hardware`] logged since the last call, in order.
pub fn take_hardware() -> Vec<ssx3_ee_rt::Hardware> {
    HARDWARE.with(|h| std::mem::take(&mut *h.borrow_mut()))
}

/// The libkernel syscall stubs (`[start, end)`, name) the default map knows.
const STUBS: &[(u32, u32, &str)] = &[
    (0x0042_3a80, 0x0042_3aa0, "AddIntcHandler"),
    (0x0042_3aa0, 0x0042_3ab0, "RemoveIntcHandler"),
    (0x0042_3ab0, 0x0042_3ad0, "AddDmacHandler"),
    (0x0042_3ad0, 0x0042_3ae0, "RemoveDmacHandler"),
    (0x0042_3ae0, 0x0042_3af0, "EnableIntc"),
    (0x0042_3af0, 0x0042_3b00, "DisableIntc"),
    (0x0042_3b00, 0x0042_3b10, "EnableDmac"),
    (0x0042_3b10, 0x0042_3b20, "DisableDmac"),
    (0x0042_3b40, 0x0042_3b50, "EnableIntc"),
    (0x0042_3b50, 0x0042_3b60, "DisableIntc"),
    (0x0042_3b60, 0x0042_3b70, "EnableDmac"),
    (0x0042_3b70, 0x0042_3b80, "DisableDmac"),
    (0x0042_3ba0, 0x0042_3bb0, "CreateThread"),
    (0x0042_3bb0, 0x0042_3bc0, "DeleteThread"),
    (0x0042_3bc0, 0x0042_3be0, "StartThread"),
    (0x0042_3be0, 0x0042_3bf0, "ExitDeleteThread"),
    (0x0042_3bf0, 0x0042_3c10, "TerminateThread"),
    (0x0042_3c30, 0x0042_3c50, "ChangeThreadPriority"),
    (0x0042_3c50, 0x0042_3c60, "RotateThreadReadyQueue"),
    (0x0042_3c90, 0x0042_3ca0, "GetThreadId"),
    (0x0042_3ca0, 0x0042_3cc0, "ReferThreadStatus"),
    (0x0042_3cc0, 0x0042_3cd0, "SleepThread"),
    (0x0042_3cd0, 0x0042_3d10, "WakeupThread"),
    (0x0042_3d10, 0x0042_3d30, "SuspendThread"),
    (0x0042_3da0, 0x0042_3db0, "CreateSema"),
    (0x0042_3db0, 0x0042_3dc0, "DeleteSema"),
    (0x0042_3dc0, 0x0042_3dd0, "SignalSema"),
    (0x0042_3dd0, 0x0042_3de0, "iSignalSema"),
    (0x0042_3de0, 0x0042_3df0, "WaitSema"),
    (0x0042_3df0, 0x0042_3e00, "PollSema"),
    (0x0042_4020, 0x0042_4060, "FlushCache"),
    (0x0042_45f0, 0x0042_4800, "DCache"),
    // The guarded DisableIntc/EnableIntc/DisableDmac/EnableDmac wrappers (their syscalls map).
    (0x0042_4880, 0x0042_4aa0, "Wrapper"),
    // The interrupt-context thread calls libkernel queues for its helper thread
    // (`iWakeupThread`/`iRotateThreadReadyQueue`/`iSuspendThread`), and the helper's setup.
    (0x0042_4aa0, 0x0042_4d00, "ThreadHelper"),
];

/// The libkernel stub a call or syscall at `target` belongs to.
pub fn stub_name(target: u32) -> Option<&'static str> {
    STUBS
        .iter()
        .find(|(a, b, _)| (*a..*b).contains(&target))
        .map(|s| s.2)
}

/// The default [`MapFn`]: the old body's kernel calls as the typed side makes them. Semaphore
/// calls, thread ids, priorities, `ReferThreadStatus` and cache flushes are dropped (a semaphore
/// call answers its id: a poll succeeds, a wait does not block); `CreateThread` + `StartThread`
/// become [`hook::START_JOB`] (`sp` = stack + size - 0x2a0), handler registration
/// [`hook::ADD_HANDLER`]/[`hook::REMOVE_HANDLER`], interrupt masks [`hook::IRQ_ENABLE`]. Every
/// other call is kept. Wrap it for the cases a cluster maps differently (the kick semaphore).
pub fn kernel_map(c: &mut Cpu, r: &[u64; 7]) -> Map {
    let Some(name) = stub_name(r[0] as u32) else {
        return Map::Keep;
    };
    let a = |i: usize| r[1 + i] as u32 as u64;
    let h = |rec: [u64; 7]| rec;
    match name {
        "CreateSema" => Map::Drop(0x40),
        "DeleteSema" | "SignalSema" | "iSignalSema" | "WaitSema" | "PollSema" => Map::Drop(a(0)),
        "GetThreadId" => Map::Drop(1),
        "ReferThreadStatus" => Map::Drop(0x10),
        "ChangeThreadPriority"
        | "RotateThreadReadyQueue"
        | "FlushCache"
        | "DCache"
        | "Wrapper"
        | "DeleteThread"
        | "ExitDeleteThread"
        | "TerminateThread"
        | "SleepThread"
        | "WakeupThread"
        | "SuspendThread"
        | "ThreadHelper" => Map::Drop(0),
        "CreateThread" => {
            let p = r[1] as u32;
            let w = |c: &mut Cpu, o: u32| c.bus.read32(p.wrapping_add(o));
            let param = [w(c, 4), w(c, 8), w(c, 12), w(c, 16)];
            THREAD_PARAM.with(|t| t.set(param));
            Map::Drop(0x41)
        }
        "StartThread" => {
            let [entry, stack, size, gp] = THREAD_PARAM.with(|t| t.get());
            let sp = stack.wrapping_add(size).wrapping_sub(0x2a0);
            Map::As(h([
                hook::START_JOB as u64,
                entry as u64,
                a(1),
                gp as u64,
                sp as u64,
                0,
                0,
            ]))
        }
        "AddIntcHandler" | "AddDmacHandler" => Map::As([
            hook::ADD_HANDLER as u64,
            (name == "AddDmacHandler") as u64,
            a(0),
            a(1),
            a(3),
            0,
            0,
        ]),
        "RemoveIntcHandler" | "RemoveDmacHandler" => Map::AsWith(
            [
                hook::REMOVE_HANDLER as u64,
                (name == "RemoveDmacHandler") as u64,
                a(1),
                0,
                0,
                0,
                0,
            ],
            c.state::<RemoveResult>().0 as u64,
        ),
        "EnableIntc" | "DisableIntc" | "EnableDmac" | "DisableDmac" => Map::AsWith(
            [
                hook::IRQ_ENABLE as u64,
                name.ends_with("Dmac") as u64,
                a(0),
                name.starts_with("Enable") as u64,
                0,
                0,
                0,
            ],
            1,
        ),
        _ => Map::Keep,
    }
}

/// [`boundary`] across the kernel boundary: the old body's calls go through `map` first
/// ([`kernel_map`] or a wrapper of it), the typed side's hook calls (`kick`, `add_handler`,
/// `remove_handler`, `irq_enable`, `start_job`) are recorded as [`hook`] calls, and the RAM in
/// `skip` (kernel object ids the old body stored, say) is not compared.
pub fn boundary_mapped(
    old: fn(&mut Cpu),
    typed: fn(&mut Cpu),
    seeds: u32,
    setup: &dyn Fn(&mut Cpu, u32),
    map: MapFn,
    skip: &[std::ops::Range<u32>],
) {
    boundary_inner(old, typed, seeds, setup, Some(map), skip, 0)
}

/// Log the call, set results, clobber temporaries, return to `ret` or unwind.
pub fn fake(c: &mut Cpu, target: u32, ret: u32) {
    if fake_det(c, target, ret) {
        return;
    }
    let n = c.bus.read32(LOG_COUNT);
    c.bus.write32(LOG_COUNT, n + 1);
    let mut p = c.bus.read32(LOG_NEXT);
    if p == 0 {
        p = LOG_START;
    }
    c.bus.write32(p, target);
    c.bus.write32(p + 4, c.pc);
    c.bus.write64(p + 8, c.cycles);
    for r in 0..32 {
        c.bus.write64(p + 0x10 + 16 * r as u32, c.g[r][0]);
        c.bus.write64(p + 0x18 + 16 * r as u32, c.g[r][1]);
    }
    for i in 0..4 {
        c.bus.write32(p + 0x210 + 4 * i, c.f[12 + i as usize]);
    }
    c.bus.write32(LOG_NEXT, p + 0x220);
    let h = mix(c.g[A0][0] ^ (n as u64) << 40 ^ c.g[A1][0].rotate_left(17) ^ c.cycles);
    let forced = if n < 8 {
        c.bus.read32(LOG_RESULTS + 4 * n)
    } else {
        0
    };
    c.g[V0][0] = if forced != 0 {
        forced as u64
    } else {
        0x0080_0000 + (h & 0x3fff0)
    };
    c.g[V1][0] = mix(h);
    for (i, r) in [AT, A0, A1, A2, A3, T0, T1, T2, T3, T4, T5, T6, T7, T8, T9]
        .into_iter()
        .enumerate()
    {
        c.g[r][0] = mix(h + i as u64);
    }
    c.f[0] = mix(h + 99) as u32;
    c.cycles += 3 + (h & 7);
    let unwind = n == c.bus.read32(LOG_UNWIND_AT);
    STATS.with(|s| {
        let (a, b) = s.get();
        s.set((a + 1, b + unwind as u32));
    });
    c.pc = if unwind { 0xdead_0000 | n << 4 } else { ret };
}

/// The `jump_out` hook: treated as a call to `pc`.
pub fn fake_jump_out(c: &mut Cpu, pc: u32, _start: u32, _end: u32) {
    fake_call(c, pc)
}

/// Scrambled registers, the fake hooks, a game-like gp, and the call
/// index (if any) at which a fake unwinds.
pub fn machine(c: &mut Cpu, seed: u32, salt: u64, calls: u32) -> Rng {
    let mut r = Rng(0x9e37_79b9_7f4a_7c15 ^ (seed as u64) << 8 ^ salt);
    scramble(c, &mut r);
    c.g[GP][0] = GAME_GP as u64;
    c.hooks.miss = fake_call;
    c.hooks.jump_out = fake_jump_out;
    c.hooks.syscall = fake_syscall;
    c.hooks.firmware = fake_firmware;
    let unwind = if calls > 0 && r.next_u32() % 3 == 0 {
        r.next_u32() % calls
    } else {
        u32::MAX
    };
    c.bus.write32(LOG_UNWIND_AT, unwind);
    // Random bytes around the stack frame (the saves overwrite them).
    fill(c, &mut r, SP - 0x100, 0x40);
    r
}

/// [`machine`] plus the runtime a callee that allocates needs: the engine's
/// size-class pool allocator with its dlmalloc arena ([`test_allocator`]) and
/// the BELibrary dummy at `gp - 0x1f04`. Use it for fixtures whose real
/// callees (constructors, popups, string tables) call `EA_MemAllocNamed`:
/// without it they spin in `EAFile_AllocRequest` (pc 0x3de768 / 0x31ef40).
/// The registers the allocator setup used are scrambled again.
pub fn machine_rt(c: &mut Cpu, seed: u32, salt: u64, calls: u32) -> Rng {
    let mut r = machine(c, seed, salt, calls);
    test_allocator(c);
    c.bus
        .write32(GAME_GP.wrapping_sub(0x1f04), DATA + 0x30_0000);
    scramble(c, &mut r);
    c.g[GP][0] = GAME_GP as u64;
    r
}

/// The engine's size-class pool allocator (enabled through `gp + 0xdd8`)
/// plus the dlmalloc arena the sub-constructors' allocations fall back to
/// (the heap at 0x4ff250, backed by `DATA+0x40000..+0x80000`). Leaves the
/// argument registers and `pc` as the arena setup call left them.
pub fn test_allocator(c: &mut Cpu) {
    // What the setup changes inside the game image is recorded, so a later
    // `elf_image` keeps it (see `difftest::RT_PATCH`).
    static SPAN: std::sync::OnceLock<(usize, usize)> = std::sync::OnceLock::new();
    let (at, len) = *SPAN.get_or_init(super::image_span);
    let before = c.bus.ram[at..at + len].to_vec();
    c.bus.write32(GAME_GP + 0xdd8, 1);
    // The BELibrary dummy: `getBE` finds a singleton instead of building one.
    c.bus
        .write32(GAME_GP.wrapping_sub(0x1f04), DATA + 0x30_0000);
    const POOLS: [(u32, u32, u32); 7] = [
        (0x2a70, 0x800, 8),
        (0x2a60, 0x2000, 0x10),
        (0x2a6c, 0x32000, 0x20),
        (0x2a7c, 0x25800, 0x40),
        (0x2a84, 0x25800, 0x80),
        (0x2a78, 0x20000, 0x100),
        (0x2a68, 0x20000, 0x200),
    ];
    let mut nodes = DATA + 0x24_000;
    for (i, (slot, head, block)) in POOLS.into_iter().enumerate() {
        let pool = DATA + 0x20_000 + 0x100 * i as u32;
        for n in 0..16u32 {
            let node = nodes + block * n;
            c.bus.write32(node, if n == 15 { 0 } else { node + block });
        }
        c.bus.write32(pool + head, nodes);
        c.bus.write32(GAME_GP + slot, pool);
        nodes += block * 16;
    }
    // The EAFile request and handle pools (the file manager at 0x519ab0):
    // a few free slots each, so real callees that open or queue a file do not
    // spin forever in `EAFile_AllocRequest` / `EAFile_AllocFileHandle` on an
    // exhausted pool. Counts at +0 (requests, 0x30-byte slots behind +0x28)
    // and +4 (handles, 0x110-byte slots behind +0x2c); a zeroed slot is free.
    const FILE_SLOTS: u32 = 4;
    let (requests, handles) = (DATA + 0x3e_0000, DATA + 0x3e_8000);
    c.bus.write32(0x0051_9ab0, FILE_SLOTS);
    c.bus.write32(0x0051_9ab0 + 4, FILE_SLOTS);
    c.bus.write32(0x0051_9ab0 + 0x28, requests);
    c.bus.write32(0x0051_9ab0 + 0x2c, handles);
    c.g[A0][0] = 0x004f_f250;
    c.g[A1][0] = (DATA + 0x4_0000) as u64;
    c.g[A2][0] = 0x4_0000;
    c.g[RA][0] = super::RA as u64;
    c.pc = 0x0031_ff60;
    ssx3_ee::s10::DLHeap_InitArena(c);
    let mut patch = Vec::new();
    let mut i = 0;
    while i < len {
        if c.bus.ram[at + i] != before[i] {
            let start = i;
            while i < len && (c.bus.ram[at + i] != before[i] || i - start < 1) {
                i += 1;
            }
            patch.push((at + start, c.bus.ram[at + start..at + i].to_vec()));
        } else {
            i += 1;
        }
    }
    super::RT_PATCH.with(|p| *p.borrow_mut() = patch);
}

/// A random pointer into the test data area (16-byte aligned).
pub fn ptr(r: &mut Rng) -> u32 {
    DATA + (r.next_u32() & 0xf_fff0)
}

/// A vtable at a random address whose slot `off` is `{delta, fake}`.
pub fn vtable(c: &mut Cpu, r: &mut Rng, slots: &[u32]) -> u32 {
    let vt = ptr(r);
    for (i, &off) in slots.iter().enumerate() {
        let delta = (r.next_u32() as i16 as i32 & !3) as u32;
        c.bus.write16(vt + off, delta as u16);
        c.bus.write32(vt + off + 4, FAKE + 0x10 * i as u32);
    }
    vt
}

/// What a gated fake runs with its gate off: the body [`hook`] found in the
/// slot (`prev`), or `generated` if the fake was never hooked.
pub fn fall_back(c: &mut Cpu, prev: &std::sync::atomic::AtomicUsize, generated: fn(&mut Cpu)) {
    let p = prev.load(std::sync::atomic::Ordering::Relaxed);
    if p == 0 {
        return generated(c);
    }
    // SAFETY: `hook` stored a `fn(&mut Cpu)` read from an override slot.
    let f = unsafe { std::mem::transmute::<usize, fn(&mut Cpu)>(p) };
    f(c)
}

/// The `prev` cell of a fake that has no static of its own (fakes a macro
/// stamps out without naming one): one leaked cell per fake, for [`hook`] to
/// fill and [`fall_back`] to read. Fakes look it up on every gate-off call,
/// so the common path is a shared read lock.
pub fn prev_cell(fake: fn(&mut Cpu)) -> &'static std::sync::atomic::AtomicUsize {
    use std::collections::HashMap;
    use std::sync::RwLock;
    use std::sync::atomic::AtomicUsize;
    static CELLS: RwLock<Option<HashMap<usize, &'static AtomicUsize>>> = RwLock::new(None);
    let key = fake as usize;
    if let Some(cell) = CELLS
        .read()
        .unwrap_or_else(|p| p.into_inner())
        .as_ref()
        .and_then(|m| m.get(&key).copied())
    {
        return cell;
    }
    let mut cells = CELLS.write().unwrap_or_else(|p| p.into_inner());
    *cells
        .get_or_insert_with(HashMap::new)
        .entry(key)
        .or_insert_with(|| Box::leak(Box::new(AtomicUsize::new(0))))
}

/// The arguments [`in_child`] gives the test binary to run the test at `path` alone.
fn child_args(path: &str) -> [&str; 4] {
    [path, "--exact", "--test-threads=1", "--nocapture"]
}

/// Whether a process with this marker and these arguments is the child of the test at `path`.
fn is_child(
    path: &str,
    marker: Option<std::ffi::OsString>,
    args: impl Iterator<Item = String>,
) -> bool {
    marker.is_some_and(|m| m == path) && args.eq(child_args(path))
}

#[cfg(test)]
mod machine_rt_tests {
    use super::*;

    /// Only the process [`in_child`] started runs the body.
    #[test]
    fn a_child_is_known_by_its_marker_and_its_arguments() {
        let child = |marker: Option<&str>, args: &[&str]| {
            let args = args.iter().map(|a| a.to_string());
            is_child("a::test", marker.map(Into::into), args)
        };
        let own = child_args("a::test");
        assert!(child(Some("a::test"), &own));
        for marker in [None, Some(""), Some("0"), Some("1"), Some("a::test_2")] {
            assert!(!child(marker, &own), "{marker:?}");
        }
        for args in [&[][..], &["a::test"], &own[..2], &["--test-threads=4"]] {
            assert!(!child(Some("a::test"), args), "{args:?}");
        }
    }

    /// Every difference in how a run ended shows, live and in the recorded digest.
    #[test]
    fn different_ends_differ() {
        const RETURNS_V0: u32 = 0x0010_0610;
        const RETURNS_LOW_V0: u32 = 0x0041_e9e0;
        const RETURNS_F0: u32 = 0x0010_0250;
        const RETURNS_NOTHING: u32 = 0x0010_0000;
        let ends = |pc: u32, ends: &[(u32, u64, u32)]| {
            let mut c = super::super::fresh();
            let ends = ends.iter().map(|&(at, v0, f0)| {
                (c.pc, c.g[V0][0], c.f[0]) = (at, v0, f0);
                let end = End::of(&c, pc, super::super::RA, &stack_window(SP));
                let mut digest = crate::difftest::vectors::Digest::default();
                end.record(&mut digest);
                (end, digest.value())
            });
            ends.collect::<Vec<_>>()
        };
        let all_differ = |ends: Vec<(End, u32)>| {
            for (i, a) in ends.iter().enumerate() {
                for b in &ends[..i] {
                    assert!(a.0 != b.0 && a.1 != b.1, "{a:x?} vs {b:x?}");
                }
            }
        };
        let all_same = |ends: Vec<(End, u32)>| {
            assert!(ends.iter().all(|end| *end == ends[0]), "{ends:x?}");
        };
        let back = super::super::RA;
        let stops = [(RETURNS_V0, 0, 0), (0xdead_0000, 0, 0), (0xdead_0010, 0, 0)];
        let v0 = [
            (back, 0, 0),
            (back, 1, 0),
            (back, 1 << 32, 0),
            (back, u64::MAX, 0),
        ];
        all_differ(ends(RETURNS_V0, &[&v0[..], &stops].concat()));
        // The two zeros, and a NaN.
        let f0 = [0, 0x8000_0000, 0x7fc0_0000].map(|f0| (back, 0, f0));
        all_differ(ends(RETURNS_F0, &[&f0[..], &stops].concat()));
        all_differ(ends(RETURNS_LOW_V0, &v0[..2]));
        all_differ(ends(RETURNS_NOTHING, &[&v0[..1], &stops].concat()));
        all_same(ends(RETURNS_LOW_V0, &[v0[0], v0[2]]));
        all_same(ends(RETURNS_NOTHING, &[v0[0], v0[1], f0[1]]));
        // Buffers below `sp`, and two ways to get lost.
        let buffers = [0x10, 0x20].map(|at| (back, u64::from(SP - at), 0));
        all_same(ends(RETURNS_V0, &buffers));
        all_same(ends(RETURNS_V0, &[(RETURNS_V0, 0, 0), (0x74f3_c1f2, 0, 0)]));
    }

    /// `machine_rt` leaves the runtime a real allocating callee needs.
    #[test]
    fn machine_rt_sets_up_the_runtime() {
        let mut c = super::super::fresh();
        machine_rt(&mut c, 3, 0x77, 0);
        assert_eq!(c.g[GP][0], GAME_GP as u64);
        assert_eq!(c.bus.read32(GAME_GP + 0xdd8), 1, "pool allocator enabled");
        assert_eq!(
            c.bus.read32(GAME_GP.wrapping_sub(0x1f04)),
            DATA + 0x30_0000,
            "BELibrary dummy"
        );
        assert_ne!(
            c.bus.read32(GAME_GP + 0x2a70),
            0,
            "size-class pool installed"
        );
    }

    #[test]
    fn extended_arguments_reach_the_audit_from_both_recorders() {
        use ssx3_ee_rt::prof::enter;
        use std::{env, fs, process};
        // A second exact filter marks the child independently of the inherited environment.
        const CHILD: &str = "__boundary_audit_child__";
        if !env::args_os().any(|arg| arg == CHILD) {
            let mut n = 0;
            let path = loop {
                let path = env::temp_dir().join(format!("boundary-{}-{n}.audit", process::id()));
                match fs::File::create_new(&path) {
                    Ok(_) => break path,
                    Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => n += 1,
                    Err(e) => panic!("cannot create {}: {e}", path.display()),
                }
            };
            let thread = std::thread::current();
            let name = thread.name().unwrap();
            let status = process::Command::new(env::current_exe().unwrap())
                .args(["--exact", name, CHILD])
                .env("SSX3_DIFF_ARGS_AUDIT", &path)
                .status();
            let rows = fs::read_to_string(&path);
            fs::remove_file(path).unwrap();
            assert!(status.unwrap().success());
            let rows = rows.unwrap();
            assert_eq!(
                rows,
                format!(
                    "00002000 t0 5 6 00001020 0 0 {name}\n00003000 f14 3f800000 0 00001030 0 0 {name}\n"
                )
            );
            return;
        }
        boundary_inner(
            |c| {
                c.g[RA][0] = 0x1020;
                c.g[A0][0] = 1;
                c.g[T0][0] = 5;
                c.g[T1][0] = c.g[29][0] - 16;
                fake_call(c, 0x2000);
            },
            |c| {
                c.g[T0][0] = 6;
                c.g[T1][0] = c.g[29][0] - 32;
                enter(c, 0x2000);
            },
            1,
            &|c, _| {
                may_not_return();
                c.pc = 0x0010_0008;
            },
            Some(|_, args| {
                let mut mapped = *args;
                mapped[1] = 0;
                Map::As(mapped)
            }),
            &[],
            1,
        );
        let diffs = super::super::compare_boundary(
            |c| {
                c.g[A0][0] = 1;
                c.g[RA][0] = 0x1030;
                c.f[14] = 1.0f32.to_bits();
                enter(c, 0x3000);
            },
            |c| {
                c.g[A0][0] = 1;
                enter(c, 0x3000);
            },
            &|c| c.g[A0][0] = 0,
            0..0,
        );
        assert!(diffs.is_empty(), "{diffs:?}");
    }
}
