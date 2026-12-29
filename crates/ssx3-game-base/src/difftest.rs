//! Differential tests: run a generated function and its replacement from the
//! same state on two fresh machines and compare everything observable
//! (GPRs, FPU, VU0 VF/VI/Q, pc, cycles, RAM, scratchpad).
//!
//! Run with the game profile so the generated crates are reused:
//! `cargo test --profile game -p ssx3-game`.
//!
//! - [`check`]: the default comparison (hard state must match);
//!   [`check_lohi`] also requires equal LO/HI (opt in: some replacements,
//!   e.g. `__muldi3`, legitimately leave different LO/HI);
//!   [`check_paths`] also requires every listed path (total cycle cost) to
//!   be taken by some seed.
//! - [`fakes`]: fake callees for functions that make calls (log every
//!   register to RAM, forced results, unwinds at chosen call indices).
//! - [`events`]: delivering real events inside loops and re-entering
//!   dispatcher-shaped functions as the trampoline does.
//! - Input helpers: [`Rng`], [`scramble`], [`fill`], [`put_vec`],
//!   [`put_words`], [`Rng::edge_f32`], [`GAME_GP`].

pub mod cells;
pub mod events;
pub mod fakes;
pub mod vectors;

use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::prof::trace::BoundaryCall;

/// Where tests put their data (inside RAM, away from the stack).
pub const DATA: u32 = 0x0080_0000;
/// Initial stack pointer and a sentinel return address.
pub const SP: u32 = 0x01f0_0000;
pub const RA: u32 = 0x0012_3450;
/// The value of `gp` the game runs with (globals are addressed relative to
/// it; set it when a function reads gp-relative data).
pub const GAME_GP: u32 = 0x004a_30f0;

/// The game's slot table for this test process: `ssx3_game::install`, registered by each test
/// binary before `main` (`ssx3_game_base::test_ports!`).
static PORTS: std::sync::OnceLock<fn() -> usize> = std::sync::OnceLock::new();

/// Register the installer of the game's slot table ([`install_ports`] runs it once).
pub fn set_ports(install: fn() -> usize) {
    let _ = PORTS.set(install);
}

/// Put every port in its override slot, once per process, as the game does at boot: a function
/// under test, old or typed, reaches its callees' ports, never their generated bodies. Only the
/// old body itself is generated code, so the typed side runs the same with or without the oracle
/// (`vectors`). Called by [`fresh`] and by [`fakes::hook`] (a fake chains onto the port).
pub fn install_ports() {
    static DONE: std::sync::Once = std::sync::Once::new();
    DONE.call_once(|| {
        if let Some(install) = PORTS.get() {
            install();
            if !vectors::replay() {
                keep_removed_functions();
            }
        }
    });
}

/// Functions the game no longer has: their ports halt. The kernel's alarm, thread and semaphore
/// calls (the `libkernel` stubs), then the walks of the cell tree that `ssx3-game-intersect`
/// (`overlap_gather`, `cell_walk`) does in Rust.
const REMOVED_FUNCTIONS: [std::ops::Range<u32>; 18] = [
    0x0042_3b20..0x0042_3b40,
    0x0042_3b80..0x0042_3d80,
    0x0042_3da0..0x0042_3e00,
    0x0010_1a28..0x0010_1a2c,
    0x0014_4368..0x0014_436c,
    0x0017_4848..0x0017_484c,
    0x0017_6890..0x0017_6894,
    0x002b_83f8..0x002b_83fc,
    0x0033_09d8..0x0033_09dc,
    0x0033_9598..0x0033_959c,
    0x0033_b748..0x0033_b74c,
    0x0033_ccf8..0x0033_ccfc,
    0x0033_dbe8..0x0033_dbec,
    0x0033_dfd8..0x0033_dfdc,
    0x0034_0b18..0x0034_0b1c,
    0x0034_0dc0..0x0034_0dc4,
    0x0034_0fa0..0x0034_0fa4,
    0x0034_10c0..0x0034_10c4,
];

static REMOVED_FUNCTION_PORTS: std::sync::OnceLock<std::collections::BTreeMap<u32, GuestFn>> =
    std::sync::OnceLock::new();

thread_local! {
    /// The function under test runs its generated body.
    static GENERATED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Let the old body under test make its calls of [`REMOVED_FUNCTIONS`] (their old bodies run;
/// `reference_syscall` or the fakes answer the kernel's) instead of halting in their ports at the
/// first one.
fn keep_removed_functions() {
    fn removed(c: &mut Cpu) {
        let pc = c.pc;
        if GENERATED.get() {
            ssx3_ee::generated_body(pc).expect("a removed function")(c)
        } else {
            REMOVED_FUNCTION_PORTS.get().expect("installed")[&pc](c)
        }
    }
    let ports = REMOVED_FUNCTIONS
        .into_iter()
        .flatten()
        .step_by(4)
        .filter_map(|pc| Some((pc, crate::ports::get(pc)?)))
        .collect();
    let ports = REMOVED_FUNCTION_PORTS.get_or_init(|| ports);
    for &pc in ports.keys() {
        crate::ports::set(pc, removed);
    }
}

/// The bits of a host float a fixture computed, with every NaN as one pattern: which NaN an
/// operation on NaNs gives (its sign and payload) differs between architectures, and a recorded
/// outcome must replay anywhere. Use it in place of `to_bits` on host arithmetic that can meet
/// a NaN (an edge float, random bits).
pub fn canon(v: f32) -> u32 {
    if v.is_nan() { 0x7fc0_0000 } else { v.to_bits() }
}

/// `a.min(b)` with the same answer everywhere: `f32::min` may give either zero for `-0.0` and
/// `0.0` (arm64 gives `-0.0`, as this does) and either input for a NaN (this gives the other).
pub fn fmin(a: f32, b: f32) -> f32 {
    if a.is_nan() || b < a || (b == a && b.is_sign_negative()) {
        b
    } else {
        a
    }
}

/// Transcendental functions for fixtures (fakes of the game's `sinf`, `atanf`, ...) that give
/// the same bits on every platform: the host's libm differs between macOS and glibc in the last
/// place, and a recorded outcome must replay anywhere. Use these in test code, never
/// `f32::sin` and friends (`psin` for `sin`, and so on).
pub trait Portable: Copy {
    fn psin(self) -> Self;
    fn pcos(self) -> Self;
    fn ptan(self) -> Self;
    fn pasin(self) -> Self;
    fn pacos(self) -> Self;
    fn patan(self) -> Self;
    fn patan2(self, x: Self) -> Self;
    fn pexp(self) -> Self;
    fn pln(self) -> Self;
    fn ppowf(self, e: Self) -> Self;
    fn phypot(self, b: Self) -> Self;
    fn psin_cos(self) -> (Self, Self) {
        (self.psin(), self.pcos())
    }
}

macro_rules! portable {
    ($t:ty, $sin:ident, $cos:ident, $tan:ident, $asin:ident, $acos:ident, $atan:ident,
     $atan2:ident, $exp:ident, $ln:ident, $pow:ident, $hypot:ident) => {
        impl Portable for $t {
            fn psin(self) -> Self {
                libm::$sin(self)
            }
            fn pcos(self) -> Self {
                libm::$cos(self)
            }
            fn ptan(self) -> Self {
                libm::$tan(self)
            }
            fn pasin(self) -> Self {
                libm::$asin(self)
            }
            fn pacos(self) -> Self {
                libm::$acos(self)
            }
            fn patan(self) -> Self {
                libm::$atan(self)
            }
            fn patan2(self, x: Self) -> Self {
                libm::$atan2(self, x)
            }
            fn pexp(self) -> Self {
                libm::$exp(self)
            }
            fn pln(self) -> Self {
                libm::$ln(self)
            }
            fn ppowf(self, e: Self) -> Self {
                libm::$pow(self, e)
            }
            fn phypot(self, b: Self) -> Self {
                libm::$hypot(self, b)
            }
        }
    };
}
portable!(
    f32, sinf, cosf, tanf, asinf, acosf, atanf, atan2f, expf, logf, powf, hypotf
);
portable!(
    f64, sin, cos, tan, asin, acos, atan, atan2, exp, log, pow, hypot
);

/// A fresh CPU on a fresh machine, with `sp`/`ra` set and events off.
pub fn fresh() -> Box<Cpu> {
    install_ports();
    // Test machines never draw: no GS thread, no rasterizer worker pool.
    // (Thousands of machines per test run would otherwise each spawn
    // threads and oversubscribe the CPU.)
    static LIGHT: std::sync::Once = std::sync::Once::new();
    LIGHT.call_once(|| {
        // SAFETY: test-only, written once (`LIGHT`), as before Rust 2024 made it `unsafe`.
        unsafe { std::env::set_var("SSX3_MTGS", "0") };
        unsafe { std::env::set_var("SSX3_GS_THREADS", "1") };
    });
    // Indirect calls (virtual methods, function pointers) resolve through the
    // generated function table.
    ssx3_ee_rt::funcs::register_functions(crate::ports::ranges());
    let mut c = ssx3_ps2::new_cpu();
    c.g[29][0] = SP as u64;
    c.g[31][0] = RA as u64;
    // Cycle budget: generated loops call the event hook when `cycles >=
    // next_event`, so a function (or a real callee) that runs away on test
    // data fails fast instead of hanging the test run.
    c.next_event = cycle_budget();
    c.hooks.event = budget_event;
    c.hooks.syscall = reference_syscall;
    c
}

/// The kernel services the generated reference code still calls and the game's kernel no longer
/// has (`docs/plans/single-loop.md`, C3), answered for the oracle as the old kernel answered a
/// test machine: no thread is current (`GetThreadId` 0, `ReferThreadStatus` -1), semaphores count
/// (ids from 1, `PollSema` fails at 0, a `WaitSema` at 0 returns at once: nothing else could
/// run), thread calls and priorities are accepted, handlers get ids, alarms are never due.
/// Everything else goes to the machine's kernel.
fn reference_syscall(c: &mut Cpu, pc: u32) {
    #[derive(Default)]
    struct Semas(std::collections::BTreeMap<u32, i32>, u32);
    let raw = c.g[3][0] as u32;
    let n = if raw & 0x8000_0000 != 0 {
        0u32.wrapping_sub(raw)
    } else {
        raw
    };
    let a0 = c.g[4][0] as u32;
    let v0: Option<i32> = match n {
        0x40 => {
            let init = c.bus.read32(a0.wrapping_add(8)) as i32;
            let s = c.state::<Semas>();
            s.1 += 1;
            let id = s.1;
            s.0.insert(id, init);
            Some(id as i32)
        }
        0x41 => Some(if c.state::<Semas>().0.remove(&a0).is_some() {
            a0 as i32
        } else {
            -1
        }),
        0x42 | 0x43 => Some(match c.state::<Semas>().0.get_mut(&a0) {
            Some(n) => {
                *n += 1;
                a0 as i32
            }
            None => -1,
        }),
        0x44 => Some(match c.state::<Semas>().0.get_mut(&a0) {
            Some(n) => {
                *n = (*n - 1).max(0);
                a0 as i32
            }
            None => -1,
        }),
        0x45 | 0x46 => Some(match c.state::<Semas>().0.get_mut(&a0) {
            Some(n) if *n > 0 => {
                *n -= 1;
                a0 as i32
            }
            _ => -1,
        }),
        0x2f => Some(ssx3_ps2::mr!(c).kernel.current), // GetThreadId
        0x29 | 0x2a | 0x2b => Some(0),                 // priorities, rotate
        0x30 | 0x31 => Some(-1),                       // ReferThreadStatus
        0x20 => Some(1),                               // CreateThread
        0x21..=0x26 | 0x32..=0x3a => Some(0),          // start/exit/sleep/wakeup
        0x10 | 0x12 => Some(1),                        // Add*Handler
        0x11 | 0x13 => Some(0),                        // Remove*Handler
        0x14..=0x17 | 0x1a..=0x1d => Some(1),          // Enable/Disable Intc/Dmac
        0x18 | 0x1e | 0xfc | 0xfe => Some(1),          // (i)SetAlarm: never due
        0x19 | 0x1f | 0xfd | 0xff => Some(0),          // (i)ReleaseAlarm
        0x74 => Some(0),                               // SetSyscall
        _ => None,
    };
    match v0 {
        Some(v) => c.g[2][0] = v as i64 as u64,
        None => ssx3_ps2::kernel::syscall(c, pc),
    }
}

/// Cycles a single test machine may run before the test is failed as a
/// runaway (a replacement takes tens to thousands; a game frame ~5 million).
pub const CYCLE_BUDGET: u64 = 50_000_000;

/// The budget in force: `SSX3_CYCLE_BUDGET` (cycles) when set, else
/// [`CYCLE_BUDGET`]. The wave verification runs new modules with a small
/// budget (5 million) so a runaway fixture fails in a second or two.
pub fn cycle_budget() -> u64 {
    static BUDGET: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    *BUDGET.get_or_init(|| {
        std::env::var("SSX3_CYCLE_BUDGET")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(CYCLE_BUDGET)
    })
}

/// The event hook of test machines: fail past the budget, otherwise the
/// machine's real event hook (event-delivery tests set `next_event` lower).
fn budget_event(c: &mut Cpu) -> bool {
    if c.cycles >= cycle_budget() {
        panic!(
            "cycle budget exceeded ({} cycles, pc {:#x}): runaway on test data",
            c.cycles, c.pc
        );
    }
    (ssx3_ps2::platform::HOOKS.event)(c)
}

/// Everything compared. `hard` differences fail a test; `soft` ones (VU0
/// status/MAC/clip flags, caller-saved temporaries) are reported only. The
/// replay's full RAM comparison is the final check that soft state never
/// reaches memory. `lohi` (LO/HI of both pipelines) fails only in
/// [`check_lohi`].
#[derive(Debug)]
pub struct Report {
    pub hard: Vec<String>,
    pub soft: Vec<String>,
    pub lohi: Vec<String>,
}

/// Call a generated function, entering at its start unless `c.pc` is
/// already an entry inside it (the unwind form dispatches on `pc`).
pub fn run_generated(c: &mut Cpu, f: GuestFn) {
    let outer = GENERATED.replace(true);
    f(c);
    GENERATED.set(outer);
}

/// Run the old body `f` with the halting ports of the kernel services the game no longer has:
/// for a port that still makes such a call and halts there.
pub fn halting_at_services(c: &mut Cpu, f: GuestFn) {
    let outer = GENERATED.replace(false);
    f(c);
    GENERATED.set(outer);
}

/// Call a generated function at the `pc` its caller set (no entry lookup).
pub fn run_generated_at(c: &mut Cpu, f: GuestFn) {
    run_generated(c, f)
}

/// Run `generated` and `hand` after the same `setup`, return the differences.
pub fn compare(generated: GuestFn, hand: GuestFn, setup: &dyn Fn(&mut Cpu)) -> Report {
    compare_with(generated, hand, setup, |_, _, _| {})
}

/// A fixture outside RAM describes nothing: writes there are dropped and reads are zero.
fn fixture_in_ram(c: &Cpu) {
    assert_eq!(
        c.bus.unmapped, 0,
        "the fixture touches {:#x}, outside RAM",
        c.bus.last_unmapped
    );
}

/// Compare the two runs and allow the caller to add hard differences from either machine.
pub fn compare_with(
    generated: GuestFn,
    hand: GuestFn,
    setup: &dyn Fn(&mut Cpu),
    check_after: impl FnOnce(&Cpu, &Cpu, &mut Vec<String>),
) -> Report {
    if vectors::replay() {
        return replay_compare(hand, setup);
    }
    let mut a = fresh();
    let mut b = fresh();
    setup(&mut a);
    fixture_in_ram(&a);
    setup(&mut b);
    fixture_in_ram(&b);
    let args = [a.g[4][0], a.g[5][0], a.g[6][0], a.g[7][0]];
    ssx3_ee_rt::prof::trace::start();
    run_generated(&mut a, generated);
    a.flush_objects();
    let mut calls_a = ssx3_ee_rt::prof::trace::take();
    ssx3_ee_rt::prof::trace::start();
    hand(&mut b);
    b.flush_objects();
    let mut calls_b = ssx3_ee_rt::prof::trace::take();
    let mut hard = Vec::new();
    let mut soft = Vec::new();
    // The calls made, with their arguments. The function's own entry (the
    // generated body, or a slot wrapper, records it) is left out. When both
    // call the same functions in the same order, differing arguments are a
    // likely bug ("call args"); a different sequence ("calls") is expected
    // where a replacement computes a callee natively. Both are reported
    // with the scratch registers (`SSX3_DIFF_STRICT` fails on them).
    let me = [&calls_a, &calls_b]
        .iter()
        .find_map(|v| v.first().filter(|k| k[1..5] == args).map(|k| k[0]));
    if let Some(me) = me {
        calls_a.retain(|k| k[0] != me);
        calls_b.retain(|k| k[0] != me);
    }
    let show = |k: Option<&ssx3_ee_rt::prof::trace::Call>| {
        k.map_or("none".to_string(), |k| {
            format!(
                "{:#x}(a0-a3 {:x} {:x} {:x} {:x}, f12 {:#x} f13 {:#x})",
                k[0], k[1], k[2], k[3], k[4], k[5], k[6]
            )
        })
    };
    for k in calls_a.iter_mut().chain(calls_b.iter_mut()) {
        clear_unused_args(k);
    }
    let same_callees =
        calls_a.len() == calls_b.len() && calls_a.iter().zip(&calls_b).all(|(x, y)| x[0] == y[0]);
    if same_callees {
        if let Some(i) = calls_a.iter().zip(&calls_b).position(|(x, y)| x != y) {
            soft.push(format!(
                "call args {i}: {} vs {}",
                show(calls_a.get(i)),
                show(calls_b.get(i))
            ));
        }
    } else {
        let i = calls_a
            .iter()
            .zip(&calls_b)
            .take_while(|(x, y)| x[0] == y[0])
            .count();
        soft.push(format!(
            "calls {i}: {} vs {}",
            show(calls_a.get(i)),
            show(calls_b.get(i))
        ));
    }
    for r in 0..32 {
        // Results, callee-saved and special registers must match; caller-saved
        // temporaries (at, a0-a3, t0-t9, k0/k1; FPU f2-f19) are reported only:
        // callers can't rely on them after a call.
        let gpr_hard = matches!(r, 0 | 2 | 3 | 16..=23 | 28..=31);
        if a.g[r] != b.g[r] {
            let msg = format!("gpr {r}: {:x?} vs {:x?}", a.g[r], b.g[r]);
            if gpr_hard {
                hard.push(msg)
            } else {
                soft.push(msg)
            }
        }
        let fpr_hard = matches!(r, 0 | 1 | 20..=31);
        if a.f[r] != b.f[r] {
            let msg = format!("f{r}: {:#x} vs {:#x}", a.f[r], b.f[r]);
            if fpr_hard {
                hard.push(msg)
            } else {
                soft.push(msg)
            }
        }
        let (va, vb) = (a.bus.plat.vf(r), b.bus.plat.vf(r));
        if va != vb {
            hard.push(format!("vf{r}: {va:x?} vs {vb:x?}"));
        }
    }
    let (acc_a, acc_b) = (a.bus.plat.acc(), b.bus.plat.acc());
    if acc_a != acc_b {
        hard.push(format!("vu0 acc: {acc_a:x?} vs {acc_b:x?}"));
    }
    for reg in 0..23u32 {
        let (x, y) = (a.bus.plat.read_ctrl(reg), b.bus.plat.read_ctrl(reg));
        if x != y {
            let msg = format!("vu0 ctrl {reg}: {x:#x} vs {y:#x}");
            if (16..=18).contains(&reg) {
                soft.push(msg);
            } else {
                hard.push(msg);
            }
        }
    }
    for (name, x, y) in [
        ("fcr31", a.fcr31 as u64, b.fcr31 as u64),
        ("pc", a.pc as u64, b.pc as u64),
        ("cycles", a.cycles, b.cycles),
    ] {
        if x != y {
            hard.push(format!("{name}: {x:#x} vs {y:#x}"));
        }
    }
    let mut lohi = Vec::new();
    for p in 0..2 {
        for (name, x, y) in [("lo", a.lo[p], b.lo[p]), ("hi", a.hi[p], b.hi[p])] {
            if x != y {
                lohi.push(format!("{name}[{p}]: {x:#x} vs {y:#x}"));
            }
        }
    }
    // RAM: compare only pages written in either machine (`dirty-pages`);
    // comparing all 32 MiB per seed made the tests memory-bandwidth bound.
    let dirty: Vec<u64> = a
        .bus
        .dirty
        .iter()
        .zip(&b.bus.dirty)
        .map(|(x, y)| x | y)
        .collect();
    let pages = dirty.iter().enumerate().flat_map(|(w, bits)| {
        (0..64)
            .filter(move |i| bits >> i & 1 != 0)
            .map(move |i| w * 64 + i)
    });
    let mut ram_diffs = 0;
    for page in pages {
        let r = page * 4096..page * 4096 + 4096;
        if a.bus.ram[r.clone()] != b.bus.ram[r.clone()] {
            for i in r.step_by(4) {
                if a.bus.ram[i..i + 4] != b.bus.ram[i..i + 4] {
                    if ram_diffs < 8 {
                        hard.push(format!(
                            "ram {i:#x}: {:02x?} vs {:02x?}",
                            &a.bus.ram[i..i + 4],
                            &b.bus.ram[i..i + 4]
                        ));
                    }
                    ram_diffs += 1;
                }
            }
        }
    }
    if ram_diffs > 8 {
        hard.push(format!("ram: {ram_diffs} differing words in total"));
    }
    for (name, ma, mb) in [("spr", &a.bus.spr, &b.bus.spr)] {
        if ma == mb {
            continue;
        }
        let mut n = 0;
        for i in (0..ma.len()).step_by(4) {
            if ma[i..i + 4] != mb[i..i + 4] {
                if n < 8 {
                    hard.push(format!(
                        "{name} {i:#x}: {:02x?} vs {:02x?}",
                        &ma[i..i + 4],
                        &mb[i..i + 4]
                    ));
                }
                n += 1;
            }
        }
        if n > 8 {
            hard.push(format!("{name}: {n} differing words in total"));
        }
    }
    check_after(&a, &b, &mut hard);
    Report { hard, soft, lohi }
}

/// Registers some callees do not take, which callers may leave holding anything (slots: 1-4
/// a0-a3, 5 f12, 6 f13).
fn clear_unused_args(k: &mut ssx3_ee_rt::prof::trace::Call) {
    let unused: &[usize] = match k[0] {
        0x0031b748 => &[3, 4, 5, 6], // Mat4_ToPosQuat(out *, mat *)
        0x0031b7a8 => &[3, 4, 5, 6], // Quat_FromMatrix(out *, mat *)
        0x0031be50 => &[3, 4, 6],    // Math_SinCos(sin *, cos *, angle)
        _ => &[],
    };
    for &s in unused {
        k[s] = 0;
    }
}

/// What [`compare_with`] compares, from the replacement's machine alone (`vectors`): the calls
/// it made (its own entry left out), the registers compared hard, LO/HI, `fcr31`, `pc`, the
/// cycles, RAM and the scratchpad.
fn compare_digest(d: &mut vectors::Digest, b: &mut Cpu, calls: &[ssx3_ee_rt::prof::trace::Call]) {
    d.u64(calls.len() as u64);
    for k in calls {
        for &v in k {
            d.u64(v);
        }
    }
    for r in [0, 2, 3, 16, 17, 18, 19, 20, 21, 22, 23, 28, 29, 30, 31] {
        d.u64(b.g[r][0]);
        d.u64(b.g[r][1]);
    }
    for r in [0, 1, 20, 21, 22, 23, 24, 25, 26, 27, 28, 29, 30, 31] {
        d.u64(b.f[r] as u64);
    }
    for r in 0..32 {
        for x in b.bus.plat.vf(r) {
            d.u64(x as u64);
        }
    }
    for x in b.bus.plat.acc() {
        d.u64(x as u64);
    }
    for reg in (0..23u32).filter(|r| !(16..=18).contains(r)) {
        d.u64(b.bus.plat.read_ctrl(reg) as u64);
    }
    for v in [b.fcr31 as u64, b.pc as u64, b.cycles] {
        d.u64(v);
    }
    for p in 0..2 {
        d.u64(b.lo[p]);
        d.u64(b.hi[p]);
    }
    // The deadlines (`events::check_events` compares them). A `next_event` still at the
    // cycle budget `fresh` set is a marker: the budget is a local setting (`SSX3_CYCLE_BUDGET`).
    let m = ssx3_ps2::mr!(b);
    let next_event = if b.next_event == cycle_budget() {
        u64::MAX - 1
    } else {
        b.next_event
    };
    for v in [
        next_event,
        m.sched.next_vblank.cycles(),
        m.sched.next_vblank_end.cycles(),
    ] {
        d.u64(v);
    }
    d.u64(m.hw.next_timer_event().map_or(u64::MAX, |t| t.cycles()));
    d.ram(b, &[]);
    d.spr(b);
}

/// [`compare_with`] without the oracle: run the replacement and check its outcome against the
/// recorded one (a difference is the one hard entry).
fn replay_compare(hand: GuestFn, setup: &dyn Fn(&mut Cpu)) -> Report {
    let mut b = fresh();
    setup(&mut b);
    fixture_in_ram(&b);
    let args = [b.g[4][0], b.g[5][0], b.g[6][0], b.g[7][0]];
    ssx3_ee_rt::prof::trace::start();
    hand(&mut b);
    b.flush_objects();
    let mut calls = ssx3_ee_rt::prof::trace::take();
    if let Some(me) = calls.first().filter(|k| k[1..5] == args).map(|k| k[0]) {
        calls.retain(|k| k[0] != me);
    }
    for k in calls.iter_mut() {
        clear_unused_args(k);
    }
    let mut d = vectors::Digest::default();
    compare_digest(&mut d, &mut b, &calls);
    let hard = vectors::outcome(0, &d).err().into_iter().collect();
    Report {
        hard,
        soft: Vec::new(),
        lohi: Vec::new(),
    }
}

/// How many of a test's `seeds` to run: all by default (coverage
/// assertions in many tests need them; a seed costs ~4 ms).
/// `SSX3_DIFF_SEEDS=N` caps at N for a quick smoke run.
pub fn seed_count(seeds: u32) -> u32 {
    if vectors::replay() {
        // The recorded outcomes cover every seed.
        return seeds;
    }
    match ssx3_core::config::var("SSX3_DIFF_SEEDS").as_deref() {
        Some("all") => seeds,
        Some(v) => seeds.min(v.parse().unwrap_or(32)),
        None => seeds,
    }
}

/// `SSX3_DIFF_STRICT=1`: the scratch registers and the calls made must
/// match too (ports keep every register the generated body leaves; a sweep
/// finds the ones that do not, e.g. a constant without its sign
/// extension). `SSX3_DIFF_STRICT=args`: only the arguments of the calls
/// both make (a missing argument setup).
pub fn strict_ok(soft: &[String]) -> bool {
    match ssx3_core::config::var("SSX3_DIFF_STRICT").as_deref() {
        None => true,
        Some("args") => !soft.iter().any(|m| m.starts_with("call args")),
        Some(_) => soft.is_empty(),
    }
}

/// Assert no hard differences over many `setup(seed)` states.
pub fn check(generated: GuestFn, hand: GuestFn, seeds: u32, setup: &dyn Fn(&mut Cpu, u32)) {
    for seed in 0..seed_count(seeds) {
        let r = compare(generated, hand, &|c| setup(c, seed));
        assert!(r.hard.is_empty(), "seed {seed}: {:#?}", r.hard);
        assert!(strict_ok(&r.soft), "seed {seed} (scratch): {:#?}", r.soft);
    }
}

/// [`check`], and LO/HI must match too (for replacements of code with
/// `mult`/`div`, whose LO/HI a later `mflo`/`mfhi` could read).
pub fn check_lohi(generated: GuestFn, hand: GuestFn, seeds: u32, setup: &dyn Fn(&mut Cpu, u32)) {
    for seed in 0..seed_count(seeds) {
        let r = compare(generated, hand, &|c| setup(c, seed));
        assert!(r.hard.is_empty(), "seed {seed}: {:#?}", r.hard);
        assert!(r.lohi.is_empty(), "seed {seed} (LO/HI): {:#?}", r.lohi);
        assert!(strict_ok(&r.soft), "seed {seed} (scratch): {:#?}", r.soft);
    }
}

/// Require that the generated function takes every listed path (identified
/// by its total cycle cost) for some seed, so the seeds really cover them.
pub fn require_paths(generated: GuestFn, seeds: u32, paths: &[u64], setup: &dyn Fn(&mut Cpu, u32)) {
    if vectors::replay() {
        // The oracle's paths were checked when the outcomes were recorded; the fixtures still
        // have to lie in RAM.
        for seed in 0..seeds {
            let mut c = fresh();
            setup(&mut c, seed);
            fixture_in_ram(&c);
        }
        return;
    }
    let mut seen = std::collections::BTreeSet::new();
    for seed in 0..seeds {
        let mut c = fresh();
        setup(&mut c, seed);
        fixture_in_ram(&c);
        let before = c.cycles;
        run_generated(&mut c, generated);
        seen.insert(c.cycles - before);
    }
    let missing: Vec<u64> = paths
        .iter()
        .copied()
        .filter(|p| !seen.contains(p))
        .collect();
    assert!(
        missing.is_empty(),
        "paths costing {missing:?} cycles never taken (seen {seen:?})"
    );
}

/// [`check`] plus [`require_paths`].
pub fn check_paths(
    generated: GuestFn,
    hand: GuestFn,
    seeds: u32,
    paths: &[u64],
    setup: &dyn Fn(&mut Cpu, u32),
) {
    check(generated, hand, seeds, setup);
    require_paths(generated, seeds, paths, setup);
}

/// [`check_lohi`] plus [`require_paths`].
pub fn check_paths_lohi(
    generated: GuestFn,
    hand: GuestFn,
    seeds: u32,
    paths: &[u64],
    setup: &dyn Fn(&mut Cpu, u32),
) {
    check_lohi(generated, hand, seeds, setup);
    require_paths(generated, seeds, paths, setup);
}

/// Small deterministic RNG for test inputs.
pub struct Rng(pub u64);

impl Rng {
    pub fn next_u32(&mut self) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 16) as u32
    }
    /// A float in [-range, range).
    pub fn f32(&mut self, range: f32) -> u32 {
        let u = self.next_u32() as f32 / u32::MAX as f32;
        ((u * 2.0 - 1.0) * range).to_bits()
    }
}

/// Random values in every register a function might read by accident: GPRs
/// (both 64-bit halves; not zero/gp/sp/ra), FPRs, the FPU condition bit and
/// VU0 VF1-VF31. Call before the test's own setup so incidental leftovers
/// (v1, upper halves, FCC) are actually checked.
pub fn scramble(c: &mut Cpu, r: &mut Rng) {
    for reg in 1..32 {
        if matches!(reg, 28 | 29 | 31) {
            continue;
        }
        c.g[reg] = [
            (r.next_u32() as u64) << 32 | r.next_u32() as u64,
            (r.next_u32() as u64) << 32 | r.next_u32() as u64,
        ];
    }
    for f in c.f.iter_mut() {
        *f = r.next_u32();
    }
    c.fcr31 = if r.next_u32() & 1 != 0 {
        ssx3_ee_rt::fpu::FCC
    } else {
        0
    };
    for reg in 1..32 {
        let v = [r.next_u32(), r.next_u32(), r.next_u32(), r.next_u32()];
        c.bus.plat.set_vf(reg, v);
    }
    c.bus
        .plat
        .set_acc([r.next_u32(), r.next_u32(), r.next_u32(), r.next_u32()]);
}

/// Fill `words` 32-bit words at `addr` with random values.
pub fn fill(c: &mut Cpu, r: &mut Rng, addr: u32, words: u32) {
    for i in 0..words {
        c.bus.write32(addr + i * 4, r.next_u32());
    }
}

/// For fixtures: adopt the `T` at `addr` as its block holds it, then invert every byte it owns
/// there, so that a raw read of the block, or a raw write to it, gives another result. The
/// generated side writes the object back ([`Cpu::release_object`]) before it runs. Fakes change
/// the object's words with [`store32`].
pub fn adopt_stale<T: ssx3_ee_rt::GuestObject>(c: &mut Cpu, addr: u32) {
    c.object::<T>(addr);
    for (at, len) in T::guard_ranges() {
        for byte in backing(c, addr + at, len) {
            *byte = !*byte;
        }
    }
}

/// [`adopt_stale`] half of the time.
pub fn maybe_stale<T: ssx3_ee_rt::GuestObject>(c: &mut Cpu, r: &mut Rng, addr: u32) {
    if r.next_u32() % 2 == 0 {
        adopt_stale::<T>(c, addr);
    }
}

/// The RAM behind a live object, which a fixture makes wrong on purpose: not an access that the
/// guard (feature `guard`) should report.
fn backing(c: &mut Cpu, addr: u32, len: u32) -> &mut [u8] {
    let at = addr as usize & (ssx3_ee_rt::bus::RAM_SIZE - 1);
    &mut c.bus.ram[at..at + len as usize]
}

/// Write every typed object back and drop it: what the generated side of a test starts from.
pub(crate) fn release_objects(c: &mut Cpu) {
    c.flush_objects();
    c.forget_objects(0, u32::MAX);
}

/// A fake's store to a word that may be typed: into the live object that owns it (the block then
/// holds another word), else into the block.
pub fn store32(c: &mut Cpu, at: u32, v: u32) {
    c.lend_span(at, 4, |c| c.bus.write32(at, v));
    backing(c, at, 4).copy_from_slice(&(!v).to_le_bytes());
    let live = c.peek_span(at, 4, |c| c.bus.read32(at)) == v;
    let block = if live { !v } else { v };
    backing(c, at, 4).copy_from_slice(&block.to_le_bytes());
}

impl Rng {
    /// A float bit pattern biased toward edge cases: ±0, denormals,
    /// exponent 255 (PS2 has no inf/NaN), ±1, small integers and halves.
    pub fn edge_f32(&mut self) -> u32 {
        let sign = (self.next_u32() & 1) << 31;
        match self.next_u32() % 10 {
            0 => sign,
            1 => sign | (self.next_u32() & 0x007f_ffff),
            2 => sign | 0x7f80_0000 | (self.next_u32() & 0x007f_ffff),
            3 => sign | 0x3f80_0000,
            4 => sign | ((self.next_u32() % 64) as f32).to_bits(),
            5 => sign | ((self.next_u32() % 64) as f32 + 0.5).to_bits(),
            _ => self.f32(1000.0),
        }
    }
}

/// Write 32-bit words at `addr` (constant tables such as `.lit4`
/// literals: the test machine's RAM starts empty).
pub fn put_words(c: &mut Cpu, addr: u32, words: &[u32]) {
    for (i, w) in words.iter().enumerate() {
        c.bus.write32(addr + 4 * i as u32, *w);
    }
}

ssx3_ee_rt::guest_struct! {
    /// Eight quads of a typed object: what a pointer that a faked getter returns leads to
    /// (a rider's position, its velocity, its matrix). For [`hold_live`].
    pub struct LiveQuads: 0x80 {
        0x00 => pub quads: [u32; 32],
    }
}

/// Keep the object at `addr` typed, as it is in a race, and invert the bytes it owns: code that
/// reads the block instead of the object then sees wrong ones, and what it writes there is lost.
/// Call it last in a fixture. [`fakes::boundary`] writes the objects back before the
/// register-level body runs.
pub fn hold_live<T: ssx3_ee_rt::GuestObject>(c: &mut Cpu, addr: u32) {
    c.object::<T>(addr);
    for (at, len) in T::guard_ranges() {
        invert(c, addr + at..addr + at + len);
    }
}

/// [`hold_live`] for the words at `offsets` alone: for a fixture whose other callees run at
/// register level and read the rest of the block.
pub fn hold_live_at<T: ssx3_ee_rt::GuestObject>(c: &mut Cpu, addr: u32, offsets: &[u32]) {
    c.object::<T>(addr);
    let owned = T::guard_ranges();
    for &word in offsets {
        for &(at, len) in &owned {
            let (from, to) = (word.max(at), (word + 4).min(at + len));
            invert(c, addr + from..addr + to.max(from));
        }
    }
}

fn invert(c: &mut Cpu, bytes: std::ops::Range<u32>) {
    for at in bytes {
        let byte = c.bus.read8(at);
        c.bus.write8(at, !byte);
    }
}

/// The body of a faked `LoadState` method: fill the state block it is given (`a1`, `a2` bytes)
/// as a snapshot does, with a float pattern that differs in every word.
pub fn load_words(c: &mut Cpu) {
    use ssx3_ee_rt::cpu::reg::{A1, A2};
    let (block, len) = (c.g[A1][0] as u32, c.g[A2][0] as u32);
    for off in (0..len).step_by(4) {
        c.bus.write32(block + off, 0x3f00_0000 + off);
    }
}

/// The static colour initializers load 69 distinct scalars, reusing them
/// across 56 RGBA records. Each index is the first destination lane for
/// that load, in increasing order of source address.
pub fn colour_pool(c: &mut Cpu, at: u32, lane: impl Fn(usize) -> u32) {
    let mut fields = [
        4, 8, 12, 15, 16, 20, 24, 27, 28, 32, 13, 14, 17, 18, 25, 26, 29, 33, 36, 39, 51, 34, 37,
        38, 50, 87, 92, 86, 90, 85, 93, 94, 111, 119, 117, 129, 130, 110, 102, 105, 106, 109, 114,
        113, 148, 155, 159, 167, 137, 153, 154, 157, 162, 165, 191, 195, 189, 194, 198, 201, 202,
        211, 215, 205, 206, 209, 210, 213, 214,
    ];
    // The same 56 records are emitted by different translation units.
    // Their scalar pools differ in load order (GP-relative lwc1 -> swc1).
    match at {
        0x0049_d1bc | 0x0049_f9ec | 0x0049_fc40 => (),
        _ => fields[27..30].copy_from_slice(&[85, 86, 90]),
    }
    match at {
        0x004a_0444 | 0x0049_e6b8 => {
            fields[34..43].copy_from_slice(&[102, 105, 106, 109, 110, 114, 117, 129, 130])
        }
        0x0049_e97c => {
            fields[9..21].copy_from_slice(&[13, 14, 17, 18, 25, 26, 29, 32, 36, 39, 51, 33]);
            fields[32..44]
                .copy_from_slice(&[117, 129, 130, 113, 111, 119, 102, 106, 105, 109, 110, 114]);
            fields[47..54].rotate_left(1);
            fields[59..63].rotate_left(2);
        }
        0x004a_0d44 => {
            fields.swap(4, 5);
            fields.swap(8, 9);
            fields[37..42].rotate_left(1);
        }
        0x0049_e230 | 0x0049_e11c | 0x0049_dfd4 => {
            fields[37] = 113;
            fields[42..44].copy_from_slice(&[110, 114]);
            if at == 0x0049_e11c {
                fields.swap(33, 34);
                fields.swap(35, 36);
            } else if at == 0x0049_dfd4 {
                fields[32..35].rotate_right(1);
            }
        }
        0x0049_d1bc | 0x0049_f9ec | 0x0049_fc40 => (),
        _ => unreachable!("unknown colour pool"),
    }
    put_words(c, at, &fields.map(lane));
}

/// Write the float constants a test's function reads from the image, as `(address, value)`: with
/// [`elf_image`]'s hash words there its comparisons go one way for every seed. Of equal values
/// each one after the first is a little larger, so that a constant read from the wrong address
/// shows. Where the function compares equal ones, see [`put_equal_floats`].
pub fn put_floats(c: &mut Cpu, constants: &[(u32, f32)]) {
    for (i, &(address, value)) in constants.iter().enumerate() {
        let repeats = constants[..i].iter().filter(|(_, v)| *v == value).count();
        c.bus
            .write32(address, value.to_bits() + 64 * repeats as u32);
    }
}

/// [`put_floats`] with equal values left equal, as in the game: for the seeds of a function that
/// compares one of them with another.
pub fn put_equal_floats(c: &mut Cpu, constants: &[(u32, f32)]) {
    for &(address, value) in constants {
        c.bus.write32(address, value.to_bits());
    }
}

/// Write a jump table indexed by character, `count` words from the character `first` on: `arms`
/// lists the characters of each arm, the others go to `other`. The real tables are over
/// [`elf_image`] only with the oracle, so that without this a replay halts at the first jump.
pub fn put_char_table(
    c: &mut Cpu,
    at: u32,
    first: u8,
    count: u32,
    arms: &[(&[u8], u32)],
    other: u32,
) {
    for i in 0..count {
        let ch = first + i as u8;
        let arm = arms.iter().find(|(chars, _)| chars.contains(&ch));
        c.bus
            .write32(at + 4 * i, arm.map_or(other, |&(_, arm)| arm));
    }
}

/// Write a string and its zero byte: a name or a format a test's function reads from the image.
pub fn put_c_str(c: &mut Cpu, at: u32, text: &str) {
    for (i, b) in text.bytes().chain([0]).enumerate() {
        c.bus.write8(at + i as u32, b);
    }
}

/// The game's loaded image: the span of the executable's one load segment (its file bytes,
/// from 0x100000; `bss` follows and stays zero).
pub const IMAGE: (usize, usize) = (0x0010_0000, 0x003a_4bf4);

/// Fill the game's loaded image with synthetic data, for tests whose real callees read game
/// data (tables, `.lit4`, libc state). No byte of the executable is used, so the fixtures and
/// their recorded outcomes (`vectors`) hold none: every word is a hash of its address. A fixture
/// that needs a particular value there writes it itself after this call.
///
/// With the oracle (live and record runs) the old bodies' switch jump tables are laid over it
/// from the local `orig/SLUS_207.72` ([`jump_tables`]): only the generated code reads them, and
/// the recorded digests leave the image's own words out ([`image_word`]).
pub fn elf_image(c: &mut Cpu) {
    let (at, len) = IMAGE;
    let bytes = image_bytes();
    // `fakes::test_allocator` changed some of the image's own data (the gp pool
    // table, the dlmalloc statics): reapply exactly those bytes, so
    // `machine_rt` and `elf_image` work in either order.
    c.bus.ram[at..at + len].copy_from_slice(bytes);
    if c.bus.read32(GAME_GP + 0xdd8) == 1 {
        RT_PATCH.with(|p| {
            for (a, b) in p.borrow().iter() {
                c.bus.ram[*a..*a + b.len()].copy_from_slice(b);
            }
        });
    }
}

/// The C library's state as newlib initialises it, which the synthetic image does not hold: the
/// reent pointer (`_impure_ptr`), the reent's locale name ("C"), `MB_CUR_MAX` and the built-in C
/// locale's `lconv` (`_localeconv_r`: "." and empty strings), at the executable's addresses. For
/// fixtures whose code reads them (printf's locale, the stdio entry points), after
/// [`elf_image`].
pub fn c_library(c: &mut Cpu) {
    const IMPURE_PTR: u32 = 0x0045_4944;
    const REENT: u32 = 0x0045_4658;
    const REENT_LOCALE: u32 = 0x34;
    const LOCALE_NAME: u32 = 0x0049_9d88;
    const MB_CUR_MAX: u32 = 0x0045_5140;
    const LCONV: u32 = 0x0049_a790;
    const EMPTY: u32 = 0x0049_a7c0;
    const POINT: u32 = 0x0049_a7c8;
    let text = |c: &mut Cpu, at: u32, bytes: &[u8]| {
        for (a, &b) in (at..).zip(bytes) {
            c.bus.write8(a, b);
        }
    };
    c.bus.write32(IMPURE_PTR, REENT);
    c.bus.write32(REENT + REENT_LOCALE, LOCALE_NAME);
    text(c, LOCALE_NAME, b"C\0");
    c.bus.write32(MB_CUR_MAX, 1);
    text(c, EMPTY, b"\0");
    text(c, POINT, b".\0");
    c.bus.write32(LCONV, POINT);
    for field in (4..0x28).step_by(4) {
        c.bus.write32(LCONV + field, EMPTY);
    }
}

/// The image [`elf_image`] writes in this process: synthetic words, with the oracle's jump
/// tables over them when the oracle runs.
fn image_bytes() -> &'static [u8] {
    static BYTES: std::sync::OnceLock<Vec<u8>> = std::sync::OnceLock::new();
    BYTES.get_or_init(|| {
        let (at, len) = IMAGE;
        let mut b: Vec<u8> = (0..len / 4 + 1)
            .flat_map(|i| {
                let a = (at + 4 * i) as u64;
                ((fakes::mix(a ^ 0x5eed_0000_0000) >> 16) as u32).to_le_bytes()
            })
            .take(len)
            .collect();
        for (a, v) in library_constants() {
            let o = a as usize - at;
            b[o..o + v.len()].copy_from_slice(&v);
        }
        if !vectors::replay() {
            for (a, w) in jump_tables() {
                let o = a as usize - at;
                b[o..o + 4].copy_from_slice(&w.to_le_bytes());
            }
        }
        b
    })
}

/// newlib's constant tables inside the image, written from their definitions (the decimal
/// literals and strings of newlib's source), not copied from the executable: `dtoa`'s powers of
/// ten (`__mprec_tens`, `__mprec_bigtens`, `__mprec_tinytens`), the small powers of five of
/// `__pow5mult` (`p05`) and its special-value strings, the padding, digits and names of the two
/// `printf` engines, `scanf`'s radixes (`basefix`), the locale names and the ASCII state of the
/// JIS decoder (`mbtowc_r.c`), the constants of `floor` and `fmod`, the character classes of
/// `ctype.h` (`_ctype_`), and the tables of the float argument reduction (`e_rem_pio2f.c`,
/// `kf_rem_pio2f.c`). With hash words there the conversion loops of `dtoa` and `printf` would not
/// end, `__kernel_rem_pio2f` would search for minutes, and a parser would take letters for spaces.
fn library_constants() -> Vec<(u32, Vec<u8>)> {
    let doubles = |lits: &mut dyn Iterator<Item = String>| -> Vec<u8> {
        lits.flat_map(|l| l.parse::<f64>().unwrap().to_le_bytes())
            .collect()
    };
    let words = |ws: &[u32]| -> Vec<u8> { ws.iter().flat_map(|w| w.to_le_bytes()).collect() };
    // `two_over_pi[]`: 2/pi in 8-bit pieces (e_rem_pio2f.c).
    #[rustfmt::skip]
    let two_over_pi: [u32; 198] = [
        0xA2, 0xF9, 0x83, 0x6E, 0x4E, 0x44, 0x15, 0x29, 0xFC,
        0x27, 0x57, 0xD1, 0xF5, 0x34, 0xDD, 0xC0, 0xDB, 0x62,
        0x95, 0x99, 0x3C, 0x43, 0x90, 0x41, 0xFE, 0x51, 0x63,
        0xAB, 0xDE, 0xBB, 0xC5, 0x61, 0xB7, 0x24, 0x6E, 0x3A,
        0x42, 0x4D, 0xD2, 0xE0, 0x06, 0x49, 0x2E, 0xEA, 0x09,
        0xD1, 0x92, 0x1C, 0xFE, 0x1D, 0xEB, 0x1C, 0xB1, 0x29,
        0xA7, 0x3E, 0xE8, 0x82, 0x35, 0xF5, 0x2E, 0xBB, 0x44,
        0x84, 0xE9, 0x9C, 0x70, 0x26, 0xB4, 0x5F, 0x7E, 0x41,
        0x39, 0x91, 0xD6, 0x39, 0x83, 0x53, 0x39, 0xF4, 0x9C,
        0x84, 0x5F, 0x8B, 0xBD, 0xF9, 0x28, 0x3B, 0x1F, 0xF8,
        0x97, 0xFF, 0xDE, 0x05, 0x98, 0x0F, 0xEF, 0x2F, 0x11,
        0x8B, 0x5A, 0x0A, 0x6D, 0x1F, 0x6D, 0x36, 0x7E, 0xCF,
        0x27, 0xCB, 0x09, 0xB7, 0x4F, 0x46, 0x3F, 0x66, 0x9E,
        0x5F, 0xEA, 0x2D, 0x75, 0x27, 0xBA, 0xC7, 0xEB, 0xE5,
        0xF1, 0x7B, 0x3D, 0x07, 0x39, 0xF7, 0x8A, 0x52, 0x92,
        0xEA, 0x6B, 0xFB, 0x5F, 0xB1, 0x1F, 0x8D, 0x5D, 0x08,
        0x56, 0x03, 0x30, 0x46, 0xFC, 0x7B, 0x6B, 0xAB, 0xF0,
        0xCF, 0xBC, 0x20, 0x9A, 0xF4, 0x36, 0x1D, 0xA9, 0xE3,
        0x91, 0x61, 0x5E, 0xE6, 0x1B, 0x08, 0x65, 0x99, 0x85,
        0x5F, 0x14, 0xA0, 0x68, 0x40, 0x8D, 0xFF, 0xD8, 0x80,
        0x4D, 0x73, 0x27, 0x31, 0x06, 0x06, 0x15, 0x56, 0xCA,
        0x73, 0xA8, 0xC9, 0x60, 0xE2, 0x7B, 0xC0, 0x8C, 0x6B,
    ];
    // `npio2_hw[]`: the high 24 bits of n * pi/2 for n = 1..32 (e_rem_pio2f.c).
    #[rustfmt::skip]
    let npio2_hw: [u32; 32] = [
        0x3fc90f00, 0x40490f00, 0x4096cb00, 0x40c90f00, 0x40fb5300, 0x4116cb00,
        0x412fed00, 0x41490f00, 0x41623100, 0x417b5300, 0x418a3a00, 0x4196cb00,
        0x41a35c00, 0x41afed00, 0x41bc7e00, 0x41c90f00, 0x41d5a000, 0x41e23100,
        0x41eec200, 0x41fb5300, 0x4203f200, 0x420a3a00, 0x42108300, 0x4216cb00,
        0x421d1400, 0x42235c00, 0x4229a500, 0x422fed00, 0x42363600, 0x423c7e00,
        0x4242c700, 0x42490f00,
    ];
    // `init_jk[] = {4, 7, 9}` (and the zero word after it) and `PIo2[]`, pi/2 in 8-bit pieces
    // (kf_rem_pio2f.c).
    #[rustfmt::skip]
    let pio2: [u32; 11] = [
        0x3fc90000, 0x39f00000, 0x37da0000, 0x33a20000, 0x2e840000, 0x2b500000,
        0x27c20000, 0x22d00000, 0x1fc40000, 0x1bc60000, 0x17440000,
    ];
    let big = [16, 32, 64, 128, 256];
    // `printf`'s padding, digits and null string, once for each of its two engines.
    let printf = [0x0049_a3b0, 0x0049_a5a0].into_iter().flat_map(|at| {
        [
            (at, vec![b' '; 16]),
            (at + 0x10, vec![b'0'; 16]),
            (at + 0x20, b"0123456789abcdef\0".to_vec()),
            (at + 0x38, b"(null)\0".to_vec()),
            (at + 0x40, b"0123456789ABCDEF\0".to_vec()),
        ]
    });
    let mut constants = vec![
        (0x0049_9228, words(&two_over_pi)),
        (0x0049_9540, words(&npio2_hw)),
        (0x0049_95e8, words(&[4, 7, 9, 0])),
        (0x0049_95f8, words(&pio2)),
        (0x0049_a8f8, doubles(&mut (0..25).map(|i| format!("1e{i}")))),
        (
            0x0049_a9c0,
            doubles(&mut big.iter().map(|e| format!("1e{e}"))),
        ),
        (
            0x0049_a9e8,
            doubles(&mut big.iter().map(|e| format!("1e-{e}"))),
        ),
        (0x0049_aaa0, b"Infinity\0".to_vec()),
        (0x0049_aab0, b"NaN\0".to_vec()),
        (0x0049_aab8, b"0\0".to_vec()),
        (
            0x0049_a8e8,
            [5u32, 25, 125]
                .iter()
                .flat_map(|p| p.to_le_bytes())
                .collect(),
        ),
        (0x0049_a200, b"C-SJIS\0".to_vec()),
        (0x0049_a208, b"C-EUCJP\0".to_vec()),
        (0x0049_a210, b"C-JIS\0".to_vec()),
        // `@`, a JIS character and any other character keep the decoder in its ASCII state.
        (0x0045_4b04, words(&[0])),
        (0x0045_4b14, words(&[0, 0])),
        (0x0049_a300, b"-Inf\0".to_vec()),
        (0x0049_a308, b"Inf\0".to_vec()),
        (0x0049_a310, b"NaN\0".to_vec()),
        (
            0x0045_4cb0,
            b"0123456789abcdefghijklmnopqrstuvwxyz\0".to_vec(),
        ),
        // `floor`'s `huge`, and the zeros `fmod` picks by their sign.
        (0x0049_a7f8, 1.0e300f64.to_le_bytes().to_vec()),
        (0x0049_a808, 0.0f64.to_le_bytes().to_vec()),
        (0x0049_a810, (-0.0f64).to_le_bytes().to_vec()),
        // `scanf`'s radix table: "auto" is decimal.
        (
            0x0049_9d90,
            std::iter::once(10u16)
                .chain(1..=16)
                .flat_map(|radix| radix.to_le_bytes())
                .collect(),
        ),
        // The entry of `EOF` (-1) comes first.
        (
            0x0049_9c80,
            std::iter::once(0)
                .chain((0..=255).map(character_class))
                .collect(),
        ),
    ];
    constants.extend(printf);
    constants
}

/// The `_ctype_` entry of `ch` in the C locale (`_U`, `_L`, `_N`, `_S`, `_P`, `_C`, `_X`, `_B`).
fn character_class(ch: u8) -> u8 {
    let hex = if ch.is_ascii_hexdigit() { 0x40 } else { 0 };
    match ch {
        b'A'..=b'Z' => 0x01 | hex,
        b'a'..=b'z' => 0x02 | hex,
        b'0'..=b'9' => 0x04,
        b' ' => 0x08 | 0x80,
        b'\t'..=b'\r' => 0x20 | 0x08,
        _ if ch.is_ascii_punctuation() => 0x10,
        _ if ch.is_ascii_control() => 0x20,
        _ => 0,
    }
}

/// The word at `addr` of the image [`elf_image`] writes, if `addr` is inside it.
pub fn image_word(addr: u32) -> Option<u32> {
    let (at, len) = IMAGE;
    let o = (addr as usize).checked_sub(at).filter(|o| o + 4 <= len)?;
    Some(u32::from_le_bytes(
        image_bytes()[o..o + 4].try_into().unwrap(),
    ))
}

/// The switch jump tables of the old bodies, read from the local `orig/SLUS_207.72` (the
/// oracle runs need it; it is never in the repository): every aligned word of the load segment
/// that holds an address inside a function but not its start. The typed code never reads them.
fn jump_tables() -> Vec<(u32, u32)> {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../orig/SLUS_207.72");
    let d = std::fs::read(path).unwrap_or_else(|e| {
        panic!("{path}: {e} (the oracle's tests need the executable for its jump tables)")
    });
    let u32_at = |o: usize| u32::from_le_bytes(d[o..o + 4].try_into().unwrap());
    let ph = u32_at(0x1c) as usize;
    let (off, vaddr, size) = (
        u32_at(ph + 4) as usize,
        u32_at(ph + 8),
        u32_at(ph + 16) as usize,
    );
    assert_eq!(
        (vaddr as usize, size),
        IMAGE,
        "the executable's load segment moved"
    );
    (0..size / 4)
        .filter_map(|i| {
            let w = u32_at(off + 4 * i);
            jump_table_like(w).then_some((vaddr + 4 * i as u32, w))
        })
        .collect()
}

/// Whether `pc` is in the game's code, whatever function table a fixture has registered.
pub(crate) fn in_game_code(pc: u32) -> bool {
    let code = crate::ports::ranges();
    (code[0].start..code[code.len() - 1].end).contains(&pc)
}

/// A word that could be a switch jump-table entry: an aligned address inside a function but
/// not its start. The digest leaves such words in the image out: the oracle runs lay the real
/// tables over the image and some fixtures write them themselves, so only words like these can
/// differ between a record run and a replay without the typed side doing anything.
pub fn jump_table_like(w: u32) -> bool {
    struct Code {
        starts: std::collections::HashSet<u32>,
        spans: Vec<(u32, u32)>,
    }
    static CODE: std::sync::OnceLock<Code> = std::sync::OnceLock::new();
    let code = CODE.get_or_init(|| {
        let table = crate::ports::ranges();
        let mut spans: Vec<(u32, u32)> = table.iter().map(|f| (f.start, f.end)).collect();
        spans.sort_unstable();
        Code {
            starts: table.iter().map(|f| f.start).collect(),
            spans,
        }
    });
    let i = code.spans.partition_point(|s| s.0 <= w);
    w & 3 == 0 && i > 0 && w < code.spans[i - 1].1 && !code.starts.contains(&w)
}

thread_local! {
    /// The bytes inside the game image that the last `fakes::test_allocator`
    /// call changed (address, new bytes), for [`elf_image`] to keep.
    pub static RT_PATCH: std::cell::RefCell<Vec<(usize, Vec<u8>)>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

/// The span `elf_image` writes: (start address, length).
pub fn image_span() -> (usize, usize) {
    IMAGE
}

/// Write a quadword of four float bit patterns.
pub fn put_vec(c: &mut Cpu, addr: u32, v: [u32; 4]) {
    let q = (v[0] as u128) | (v[1] as u128) << 32 | (v[2] as u128) << 64 | (v[3] as u128) << 96;
    c.bus.write128(addr, q);
}

/// Run an async job to completion on `c` (it may sleep for frames: they are polled through).
pub fn run_job<F: std::future::Future<Output = ()> + 'static>(
    c: &mut Cpu,
    f: impl FnOnce(ssx3_ee_rt::exec::Ctx) -> F,
) {
    let mut ex = ssx3_ee_rt::exec::Executor::new();
    ex.spawn(c, 0, None, f);
    for _ in 0..10_000 {
        if ex.pending() == 0 {
            return;
        }
        ex.poll(c);
    }
    panic!("job did not finish");
}

/// The boundary oracle for a typed rewrite (`docs/plans/single-loop.md`): run the old
/// register-level body and the typed function after the same `setup` and compare what the
/// function does to its surroundings: the guest calls it makes (callee and arguments, in
/// order), `v0`, and RAM, except the words in `skip` (the stack its frames used). Registers
/// and stack contents are not compared. Returns the differences.
pub fn compare_boundary(
    old: GuestFn,
    typed: GuestFn,
    setup: &dyn Fn(&mut Cpu),
    skip: std::ops::Range<u32>,
) -> Vec<String> {
    if vectors::replay() {
        let mut b = fresh();
        setup(&mut b);
        fixture_in_ram(&b);
        let args = [b.g[4][0], b.g[5][0], b.g[6][0], b.g[7][0]];
        ssx3_ee_rt::prof::trace::start_boundary();
        typed(&mut b);
        b.flush_objects();
        let mut calls = ssx3_ee_rt::prof::trace::take_boundary();
        if let Some(me) = calls
            .first()
            .filter(|k| k.args[1..5] == args)
            .map(|k| k.args[0])
        {
            calls.retain(|k| k.args[0] != me);
        }
        let d = boundary_digest(&b, &calls, std::slice::from_ref(&skip));
        return vectors::outcome(0, &d).err().into_iter().collect();
    }
    let mut a = fresh();
    let mut b = fresh();
    setup(&mut a);
    fixture_in_ram(&a);
    setup(&mut b);
    fixture_in_ram(&b);
    let args = [a.g[4][0], a.g[5][0], a.g[6][0], a.g[7][0]];
    ssx3_ee_rt::prof::trace::start_boundary();
    old(&mut a);
    a.flush_objects();
    let mut calls_a = ssx3_ee_rt::prof::trace::take_boundary();
    ssx3_ee_rt::prof::trace::start_boundary();
    typed(&mut b);
    b.flush_objects();
    let mut calls_b = ssx3_ee_rt::prof::trace::take_boundary();
    let me = [&calls_a, &calls_b].iter().find_map(|v| {
        v.first()
            .filter(|k| k.args[1..5] == args)
            .map(|k| k.args[0])
    });
    if let Some(me) = me {
        calls_a.retain(|k| k.args[0] != me);
        calls_b.retain(|k| k.args[0] != me);
    }
    let mut out = Vec::new();
    if calls_a.len() != calls_b.len() {
        out.push(format!("calls: {} vs {}", calls_a.len(), calls_b.len()));
    }
    for (i, (x, y)) in calls_a.iter().zip(&calls_b).enumerate() {
        if x.args != y.args {
            out.push(format!("call {i}: {x:x?} vs {y:x?}"));
            break;
        }
        audit_extended(x, y, 0, i);
    }
    if a.g[2][0] != b.g[2][0] {
        out.push(format!("v0: {:x} vs {:x}", a.g[2][0], b.g[2][0]));
    }
    out.extend(ram_diff(&a, &b, skip.clone()));
    out
}

/// What [`compare_boundary`] compares, from the typed machine alone: the calls, `v0` and RAM
/// outside `skip`.
fn boundary_digest(
    b: &Cpu,
    calls: &[BoundaryCall],
    skip: &[std::ops::Range<u32>],
) -> vectors::Digest {
    let mut d = vectors::Digest::default();
    d.u64(calls.len() as u64);
    for k in calls {
        d.u64(k.args[0]);
        for &v in &k.args[1..] {
            d.u64(v);
        }
    }
    d.u64(b.g[2][0]);
    d.ram(b, skip);
    d
}

/// The words of RAM that differ between two machines (pages written in either), except those in
/// `skip`; at most eight are listed, then a total.
pub fn ram_diff(a: &Cpu, b: &Cpu, skip: std::ops::Range<u32>) -> Vec<String> {
    ram_diff_skipping(a, b, &[skip])
}

/// [`ram_diff`] leaving out several ranges (the counts cover only the compared words).
pub fn ram_diff_skipping(a: &Cpu, b: &Cpu, skip: &[std::ops::Range<u32>]) -> Vec<String> {
    let mut out = Vec::new();
    let mut diffs = 0;
    let n = a.bus.ram.len().min(b.bus.ram.len());
    for page in (0..n / 4096).filter(|p| {
        a.bus.dirty[p / 64] >> (p % 64) & 1 != 0 || b.bus.dirty[p / 64] >> (p % 64) & 1 != 0
    }) {
        for i in (page * 4096..page * 4096 + 4096).step_by(4) {
            if skip.iter().any(|r| r.contains(&(i as u32))) {
                continue;
            }
            if a.bus.ram[i..i + 4] != b.bus.ram[i..i + 4] {
                if diffs < 8 {
                    out.push(format!(
                        "ram {i:#x}: {:02x?} vs {:02x?}",
                        &a.bus.ram[i..i + 4],
                        &b.bus.ram[i..i + 4]
                    ));
                }
                diffs += 1;
            }
        }
    }
    if diffs > 8 {
        out.push(format!("ram: {diffs} differing words in total"));
    }
    out
}

/// Two recorded calls `(target, a0..a3, f12, f13)` agree for the boundary oracle when the target
/// and the float arguments are equal and the integer arguments are equal up to the last one the
/// typed side passes (nonzero): the old register-level body leaves stale values in the argument
/// registers a callee does not take, which typed code does not reproduce.
/// A 32-bit argument (the typed side passes it sign-extended) is compared on its low 32 bits: the
/// register-level bodies leave stale upper halves the typed code does not reproduce. A genuine
/// 64-bit argument (a soft double, a `long long`) is compared whole.
pub fn same_call(old: &[u64; 7], typed: &[u64; 7]) -> bool {
    let used = (1..=4)
        .rev()
        .find(|&i| typed[i] as u32 != 0 || typed[i] != 0)
        .unwrap_or(0);
    let ok = old[0] == typed[0]
        && old[5..] == typed[5..]
        && (1..=used).all(|i| same_integer(old[i], typed[i]));
    if ok {
        audit_dropped_args(old, used);
    }
    ok
}

/// Audit aid: with `SSX3_DIFF_ARGS_AUDIT=<file>`, append `target register old-value` for every
/// argument register past the typed side's last one that the old body left nonzero. Most are
/// stale values the callee ignores; the ones it reads are arguments the typed side dropped.
fn audit_dropped_args(old: &[u64; 7], used: usize) {
    let Some(path) = std::env::var_os("SSX3_DIFF_ARGS_AUDIT") else {
        return;
    };
    let lines: String = (used + 1..=4)
        .filter(|&i| old[i] as u32 != 0)
        .map(|i| format!("{:08x} a{} {:x}\n", old[0] as u32, i - 1, old[i] as u32))
        .collect();
    append_audit(path, &lines);
}

fn append_audit(path: std::ffi::OsString, lines: &str) {
    if !lines.is_empty() {
        use std::io::Write;
        std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .and_then(|mut file| file.write_all(lines.as_bytes()))
            .expect("write argument audit");
    }
}

fn same_integer(old: u64, typed: u64) -> bool {
    if typed == typed as u32 as i32 as i64 as u64 || typed >> 32 == 0 {
        old as u32 == typed as u32
    } else {
        old == typed
    }
}

/// gcall preserves unspecified temporaries and floats. Keep both values (even
/// zero) and the old return address for the caller/callee check in argreads.py.
fn audit_extended(old: &BoundaryCall, typed: &BoundaryCall, seed: u32, index: usize) {
    if old.extra != typed.extra {
        if let Some(path) = std::env::var_os("SSX3_DIFF_ARGS_AUDIT") {
            append_audit(path, &extended_rows(old, typed, seed, index));
        }
    }
}

fn extended_rows(old: &BoundaryCall, typed: &BoundaryCall, seed: u32, index: usize) -> String {
    use std::fmt::Write;
    let target = old.args[0] as u32;
    let thread = std::thread::current();
    let test = thread.name().unwrap_or("-");
    let mut rows = String::new();
    for (i, name) in ["t0", "t1", "t2", "t3", "f14", "f15"]
        .into_iter()
        .enumerate()
    {
        let (x, y) = (old.extra[i], typed.extra[i]);
        if x == y || (i < 4 && same_integer(x, y)) {
            continue;
        }
        writeln!(
            rows,
            "{target:08x} {name} {x:x} {y:x} {:08x} {seed} {index} {test}",
            old.ra
        )
        .unwrap();
    }
    rows
}

#[cfg(test)]
mod fixture_tests {
    use super::*;

    fn back(c: &mut Cpu) {
        c.pc = c.g[31][0] as u32;
    }

    /// A setup that writes past the end of RAM on its `bad`-th run only.
    fn misses_on(bad: u32) -> impl Fn(&mut Cpu) {
        let runs = std::cell::Cell::new(0);
        move |c| {
            runs.set(runs.get() + 1);
            if runs.get() == bad {
                c.bus.write32(0x0208_3000, 1);
            }
        }
    }

    /// The typed side's fixture: the second of a live run, the only one of a replay.
    fn typed_fixture() -> u32 {
        if vectors::replay() { 1 } else { 2 }
    }

    #[test]
    #[should_panic(expected = "the fixture touches 0x2083000")]
    fn compare_checks_the_second_fixture() {
        compare(back, back, &misses_on(typed_fixture()));
    }

    #[test]
    #[should_panic(expected = "the fixture touches 0x2083000")]
    fn compare_boundary_checks_the_second_fixture() {
        compare_boundary(back, back, &misses_on(typed_fixture()), 0..0);
    }

    /// `require_paths` runs every seed, also those the comparison leaves out.
    #[test]
    #[should_panic(expected = "the fixture touches 0x2083000")]
    fn require_paths_checks_every_fixture() {
        let setup = misses_on(3);
        require_paths(back, 3, &[], &|c, _| setup(c));
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::race::{Rider, read_rider, with_rider};
    use ssx3_ee_rt::GuestObject;

    const RIDER: u32 = DATA + 0x1000;
    const SEEN: u32 = DATA + 0x100;
    /// `penalty_ticks` of the rider, and a halfword field with untyped bytes after it.
    const PENALTY: u32 = 0x47c;
    const HALF: u32 = 0x2d4;

    fn rider(c: &mut Cpu) {
        for at in 0..Rider::SIZE {
            c.bus.write8(RIDER + at, at as u8 ^ 0x5a);
        }
    }

    /// The bytes a rider owns are inverted, and the ones between its fields are not; the rider
    /// itself still has the old values.
    #[test]
    fn a_held_object_leaves_its_neighbours_alone() {
        let owned = |at: u32| {
            let ranges = Rider::guard_ranges();
            ranges.iter().any(|&(o, n)| (o..o + n).contains(&at))
        };
        assert!(owned(HALF + 1) && !owned(HALF + 2));
        for words in [None, Some([HALF, PENALTY])] {
            let mut c = fresh();
            rider(&mut c);
            match words {
                None => hold_live::<Rider>(&mut c, RIDER),
                Some(at) => hold_live_at::<Rider>(&mut c, RIDER, &at),
            }
            for at in 0..Rider::SIZE {
                let held = words.is_none_or(|w| w.contains(&(at & !3))) && owned(at);
                let old = at as u8 ^ 0x5a;
                let want = if held { !old } else { old };
                assert_eq!(c.bus.read8(RIDER + at), want, "+{at:#x}");
            }
            c.flush_objects();
            for at in 0..Rider::SIZE {
                assert_eq!(c.bus.read8(RIDER + at), at as u8 ^ 0x5a, "+{at:#x}");
            }
        }
    }

    fn done(c: &mut Cpu) {
        c.pc = c.g[31][0] as u32;
    }

    fn raw(c: &mut Cpu) {
        let ticks = c.bus.read32(RIDER + PENALTY);
        c.bus.write32(SEEN, ticks);
        c.bus.write32(RIDER + PENALTY, ticks.wrapping_add(1));
        done(c);
    }

    fn typed(c: &mut Cpu) {
        let ticks = read_rider(c, RIDER, |r| r.penalty_ticks);
        c.bus.write32(SEEN, ticks as u32);
        with_rider(c, RIDER, |r| r.penalty_ticks = ticks.wrapping_add(1));
        done(c);
    }

    fn compare(new: fn(&mut Cpu)) {
        let setup = |c: &mut Cpu, _| {
            c.pc = 0x0010_0008;
            rider(c);
            hold_live::<Rider>(c, RIDER);
        };
        fakes::boundary(raw, new, 1, &setup);
    }

    /// The register-level side reads the fixture's values, and what it writes stays.
    #[test]
    fn the_oracle_works_on_the_blocks() {
        compare(typed);
    }

    /// The same raw body on the typed side reads the inverted bytes, even though it is the very
    /// function the oracle runs. A replay has no old side to compare with: there the raw read
    /// itself is checked.
    #[test]
    fn a_raw_access_on_the_typed_side_fails() {
        if vectors::replay() {
            let mut c = fresh();
            rider(&mut c);
            hold_live::<Rider>(&mut c, RIDER);
            let held = read_rider(&mut c, RIDER, |r| r.penalty_ticks);
            assert_ne!(c.bus.read32(RIDER + PENALTY), held as u32);
            return;
        }
        let caught = std::panic::catch_unwind(|| compare(raw)).unwrap_err();
        let msg = caught.downcast_ref::<String>().map_or("", String::as_str);
        assert!(msg.contains("seed 0"), "{msg}");
    }
}
