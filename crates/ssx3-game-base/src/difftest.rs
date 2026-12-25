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

pub mod events;
pub mod fakes;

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

/// A fresh CPU on a fresh machine, with `sp`/`ra` set and events off.
pub fn fresh() -> Box<Cpu> {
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
    ssx3_ee_rt::funcs::register_functions(&ssx3_ee::FUNCTIONS);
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
    f(c);
}

/// Call a generated function at the `pc` its caller set (no entry lookup).
pub fn run_generated_at(c: &mut Cpu, f: GuestFn) {
    run_generated(c, f)
}

/// Run `generated` and `hand` after the same `setup`, return the differences.
pub fn compare(generated: GuestFn, hand: GuestFn, setup: &dyn Fn(&mut Cpu)) -> Report {
    compare_with(generated, hand, setup, |_, _, _| {})
}

/// Compare the two runs and allow the caller to add hard differences from either machine.
pub fn compare_with(
    generated: GuestFn,
    hand: GuestFn,
    setup: &dyn Fn(&mut Cpu),
    check_after: impl FnOnce(&Cpu, &Cpu, &mut Vec<String>),
) -> Report {
    let mut a = fresh();
    let mut b = fresh();
    setup(&mut a);
    setup(&mut b);
    let args = [a.g[4][0], a.g[5][0], a.g[6][0], a.g[7][0]];
    ssx3_ee_rt::prof::trace::start();
    generated(&mut a);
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
    // Registers some callees do not take, which callers may leave holding
    // anything (slots: 1-4 a0-a3, 5 f12, 6 f13).
    for k in calls_a.iter_mut().chain(calls_b.iter_mut()) {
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

/// How many of a test's `seeds` to run: all by default (coverage
/// assertions in many tests need them; a seed costs ~4 ms).
/// `SSX3_DIFF_SEEDS=N` caps at N for a quick smoke run.
pub fn seed_count(seeds: u32) -> u32 {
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
    let mut seen = std::collections::BTreeSet::new();
    for seed in 0..seeds {
        let mut c = fresh();
        setup(&mut c, seed);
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

/// Copy the game's loaded image (the ELF's PT_LOAD segment from
/// `orig/SLUS_207.72`: code, constants, initialised data) into RAM, for tests
/// whose real callees read game data (libc state, tables, `.lit4`).
pub fn elf_image(c: &mut Cpu) {
    static IMAGE: std::sync::OnceLock<(u32, Vec<u8>)> = std::sync::OnceLock::new();
    let (vaddr, bytes) = IMAGE.get_or_init(|| {
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../orig/SLUS_207.72");
        let d = std::fs::read(path).expect("orig/SLUS_207.72");
        let u32_at = |o: usize| u32::from_le_bytes(d[o..o + 4].try_into().unwrap());
        let ph = u32_at(0x1c) as usize;
        let (off, vaddr, size) = (
            u32_at(ph + 4) as usize,
            u32_at(ph + 8),
            u32_at(ph + 16) as usize,
        );
        (vaddr, d[off..off + size].to_vec())
    });
    // `fakes::test_allocator` changed some of the image's own data (the gp pool
    // table, the dlmalloc statics): reapply exactly those bytes, so
    // `machine_rt` and `elf_image` work in either order.
    let at = *vaddr as usize;
    c.bus.ram[at..at + bytes.len()].copy_from_slice(bytes);
    if c.bus.read32(GAME_GP + 0xdd8) == 1 {
        RT_PATCH.with(|p| {
            for (a, b) in p.borrow().iter() {
                c.bus.ram[*a..*a + b.len()].copy_from_slice(b);
            }
        });
    }
}

thread_local! {
    /// The bytes inside the game image that the last `fakes::test_allocator`
    /// call changed (address, new bytes), for [`elf_image`] to keep.
    pub static RT_PATCH: std::cell::RefCell<Vec<(usize, Vec<u8>)>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

/// The span `elf_image` writes: (start address, length).
pub fn image_span() -> (usize, usize) {
    // Read the segment header the same way `elf_image` does.
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../orig/SLUS_207.72");
    let d = std::fs::read(path).expect("orig/SLUS_207.72");
    let u32_at = |o: usize| u32::from_le_bytes(d[o..o + 4].try_into().unwrap());
    let ph = u32_at(0x1c) as usize;
    (u32_at(ph + 8) as usize, u32_at(ph + 16) as usize)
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
    let mut a = fresh();
    let mut b = fresh();
    setup(&mut a);
    setup(&mut b);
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
    out.extend(ram_diff(&a, &b, skip));
    out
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
    /// function the oracle runs.
    #[test]
    #[should_panic(expected = "seed 0")]
    fn a_raw_access_on_the_typed_side_fails() {
        compare(raw);
    }
}
