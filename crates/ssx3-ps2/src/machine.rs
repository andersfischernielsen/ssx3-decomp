//! Top-level execution: the frame driver, the runner of nested handler calls, the
//! event scheduler (VBlank, alarms, interrupts), and the address → function
//! table that generated code registers.
//!
//! Functions are plain Rust `fn(&mut Cpu)`. Direct calls between them are direct
//! Rust calls; the frame driver (`run_frame`) runs the native threads and tasks
//! (`kernel.rs`), and `run_nested` runs interrupt handlers to completion.

use crate::cpu::{Cpu, UNWIND};
use crate::kernel::{self, HANDLER_RETURN, IDLE, THREAD_EXIT};

use ssx3_ee_rt::Time;
pub use ssx3_ee_rt::funcs::{
    FnEntry, GuestFn, call_indirect, has_code, lookup, register_functions,
};
/// NTSC video timing.
pub use ssx3_ee_rt::time::video::{SCANLINE, VBLANK, VSYNC};

/// How often the frame driver looks at the machine at the latest, so pending I/O interrupts get
/// delivered.
const JOB_REPOLL: Time = Time::from_cycles(20_000);

/// The VSync rate in Hz (0: the original 59.94 Hz). The game's tick follows
/// VSync; `ssx3_game::tick` sets this and the game's own rate.
static VSYNC_HZ: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// Fire VSync at `hz` × 1000/1001 Hz (60: the original 59.94 Hz; 0 too).
/// Applies from the next VSync.
pub fn set_vsync_hz(hz: u32) {
    VSYNC_HZ.store(
        if hz == 60 { 0 } else { hz },
        std::sync::atomic::Ordering::Relaxed,
    );
}

/// The nominal VSync rate: 60 for the original 59.94 Hz.
pub fn vsync_hz() -> u32 {
    match VSYNC_HZ.load(std::sync::atomic::Ordering::Relaxed) {
        0 => 60,
        n => n,
    }
}

/// The time of one VSync at the VSync rate.
pub fn frame_time() -> Time {
    match VSYNC_HZ.load(std::sync::atomic::Ordering::Relaxed) {
        0 => VSYNC,
        n => ssx3_ee_rt::time::video::vsync_at(n as u64),
    }
}

/// How long VBlank lasts in a field of length `field`: 22 of its 263 lines.
fn vblank_in(field: Time) -> Time {
    use ssx3_ee_rt::time::video::{LINES, VBLANK_LINES};
    field.divided(LINES).times(VBLANK_LINES)
}

/// How long VBlank lasts at the VSync rate (60: [`VBLANK`]).
pub fn vblank_time() -> Time {
    vblank_in(frame_time())
}

/// Real-time mode (the window, not replays): the front end keeps game time on
/// the wall clock (`ssx3_game::tick::CatchUp`) and the native mixer keeps the
/// audio device fed even when the guest runs slower than real time.
static REALTIME: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn set_realtime(on: bool) {
    REALTIME.store(on, std::sync::atomic::Ordering::Relaxed);
}

pub fn realtime() -> bool {
    REALTIME.load(std::sync::atomic::Ordering::Relaxed)
}

/// Real-time mode: audio to keep queued for the device (48 kHz frames). The
/// front end raises it when frames take long (the guest, which mixes, does
/// not run while the host draws or presents).
static AUDIO_LEAD: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(2880);

pub fn set_audio_lead_frames(n: u32) {
    AUDIO_LEAD.store(n, std::sync::atomic::Ordering::Relaxed);
}

pub fn audio_lead_frames() -> u32 {
    AUDIO_LEAD.load(std::sync::atomic::Ordering::Relaxed)
}

/// Called at every VSync start (game-side bookkeeping, `ssx3_game::tick`).
static VBLANK_HOOK: std::sync::OnceLock<fn(&mut Cpu)> = std::sync::OnceLock::new();

/// Install the VSync hook (once).
pub fn set_vblank_hook(f: fn(&mut Cpu)) {
    let _ = VBLANK_HOOK.set(f);
}

/// Per-machine scheduling state that lives outside `Cpu`'s architectural part.
#[derive(Default)]
pub struct Sched {
    pub next_vblank: Time,
    pub next_vblank_end: Time,
    pub in_vblank: bool,
    pub frames: u64,
    pub field: u32,
    /// Set at VBlank start, cleared when `run_frame` starts an iteration: a VBlank
    /// came up during this iteration, so the driver returns.
    pub frame_ready: bool,
    /// Translated-code misses: pc → count.
    pub misses: std::collections::BTreeMap<u32, u64>,
    pub gs_crt: (u32, u32, u32),
    pub trace_calls: bool,
    /// The time at the last early event check, and what the checks since have counted while it
    /// stood still ([`drop_charges`]).
    pub stalled_at: Time,
    pub stalled: Time,
    /// Nesting of `service_events` calls on the frame driver's own stack (token 0).
    /// Coroutines have stacks of their own, and a call suspended there must not
    /// leave the count raised for the next context.
    pub service_depth: u32,
    /// Inside `run_frame` (the frame driver). Outside it, a unit test drives one
    /// function and a ready frame unwinds it.
    pub driving: u32,
    /// The periodic call `EATimer_Init` asked for ([`tick_timer`]) and when it is next due.
    pub tick: Option<(ssx3_ee_rt::TickTimer, Time)>,
}

/// [`ssx3_ee_rt::Hooks::tick_timer`]: start (from now) or stop the periodic call.
pub fn tick_timer(c: &mut Cpu, timer: Option<ssx3_ee_rt::TickTimer>) {
    let now = c.settle();
    m!(c).sched.tick = timer.map(|t| (t, now + t.period));
}

/// [`ssx3_ee_rt::Hooks::hardware`]: a DMAC/VIF/GIF operation on the model at the current time,
/// complete on return, with VU0 data memory lent to the model as an I/O write lends it.
pub fn hardware(c: &mut Cpu, op: ssx3_ee_rt::Hardware) -> u32 {
    use ssx3_ee_rt::Hardware;
    let now = c.now();
    let bus = &mut c.bus;
    let hw = &mut crate::platform::machine_of(&mut bus.plat).hw;
    let (ram, spr) = (&mut bus.ram[..], &mut bus.spr[..]);
    hw.now = now;
    std::mem::swap(&mut hw.vu0.data, &mut bus.vu0_data);
    let result = match op {
        Hardware::GifSend { madr, qwc } => {
            hw.gif_send(madr, qwc, ram, spr);
            0
        }
        Hardware::Vif0Chain { tadr } => {
            hw.vif0_chain(tadr, ram, spr);
            0
        }
        Hardware::ResetPath => {
            hw.reset_path();
            0
        }
        Hardware::ResetVif0 => {
            hw.reset_vif0();
            0
        }
        Hardware::ResetDmac { channels, enable } => hw.dmac_reset(channels, enable),
        Hardware::AckDmac { channels } => hw.dmac_ack(channels),
    };
    std::mem::swap(&mut hw.vu0.data, &mut bus.vu0_data);
    if hw.irq_dirty {
        c.request_event();
    }
    result
}

/// Make the periodic calls that are due, each at its own time: the handler runs as the timer
/// interrupt's did (on the kernel's interrupt stack, cause 10, argument 0).
fn service_tick(c: &mut Cpu, now: Time) {
    for _ in 0..64 {
        let Some((t, due)) = m!(c).sched.tick else {
            return;
        };
        if due > now || m!(c).kernel.in_handler || !kernel::interrupts_enabled(c) {
            return;
        }
        m!(c).sched.tick = Some((t, due + t.period));
        kernel::run_handler(c, t.entry, 10, 0);
    }
}

/// How long register-level code may run while time stands still before the machine halts: ten
/// seconds of EE time. The longest stretch seen in the game is a loading step of 0.003 s.
const STALL: Time = Time::from_secs(10);

/// An event check before anything is due: only charges brought `cycles` this far, and they are not
/// time. Drop them. A loop that keeps coming back waits for time to pass without letting it:
/// halt, and panic if the loop goes on regardless (a structured loop ignores the unwind). What it
/// charged is not read: each check counts as the time to the next event, the least the loop must
/// have run to come back to it.
fn drop_charges(c: &mut Cpu) -> bool {
    let now = c.settle();
    let ran = c.until_event().max(Time::CYCLE);
    let sched = &mut m!(c).sched;
    if sched.stalled_at != now {
        (sched.stalled_at, sched.stalled) = (now, Time::ZERO);
    }
    sched.stalled += ran;
    if sched.stalled <= STALL {
        return false;
    }
    sched.stalled = Time::ZERO;
    let pc = c.pc;
    let msg = "a loop waits for time that never passes (wait through ssx3_game_base::waits; \
               generated code needs SSX3_CHARGES=1)";
    assert!(m!(c).kernel.halted.is_none(), "{msg} at {pc:#010x}");
    fatal(c, pc, msg);
    true
}

/// A debug switch read once (`getenv` takes a process-wide lock and scans
/// the environment: far too slow for paths taken per call).
fn env_flag(cell: &'static std::sync::OnceLock<bool>, name: &str) -> bool {
    *cell.get_or_init(|| ssx3_core::config::var_os(name).is_some())
}

/// No translated code at `target` (hook for `call_indirect`).
pub fn miss(c: &mut Cpu, target: u32) {
    *m!(c).sched.misses.entry(target).or_default() += 1;
    fatal(c, target, "no translated code at target");
}

/// Stop the machine with a diagnostic.
pub fn fatal(c: &mut Cpu, pc: u32, msg: &str) {
    if m!(c).kernel.halted.is_none() {
        let ra = c.g[31][0] as u32;
        eprintln!(
            "[fatal] {msg} at {pc:#010x} (ra {ra:#010x}, thread {}, cycles {})",
            m!(c).kernel.current,
            c.cycles
        );
        m!(c).kernel.halted = Some(format!("{msg} at {pc:#010x}"));
    }
    c.pc = IDLE | UNWIND;
}

/// Called from a generated function whose dispatcher got a `pc` that is not
/// one of its block labels.
pub fn bad_entry(c: &mut Cpu, pc: u32) {
    fatal(c, pc, "pc is not a block label of the enclosing function");
}

/// Run guest code from `c.pc` until `stop` is reached (interrupt handlers and
/// custom syscalls run as nested calls) or the machine halts.
pub fn run_nested(c: &mut Cpu, stop: u32) {
    loop {
        c.pc &= !UNWIND;
        if c.pc == stop {
            return;
        }
        if m!(c).kernel.halted.is_some() {
            return;
        }
        match c.pc {
            IDLE => {
                fatal(c, IDLE, "idle inside a nested guest call");
                return;
            }
            THREAD_EXIT => {
                fatal(
                    c,
                    THREAD_EXIT,
                    "the boot thread returned inside a nested guest call",
                );
                return;
            }
            HANDLER_RETURN => {
                fatal(c, HANDLER_RETURN, "handler return outside a handler");
                return;
            }
            _ => {}
        }
        if c.event_due() && service_events(c) {
            continue;
        }
        c.depth = 0;
        let pc = c.pc;
        match lookup(pc) {
            Some(f) => f(c),
            None => miss(c, pc),
        }
    }
}

/// Bring the hardware up to the time and deliver interrupts, if anything is due. Returns true
/// when the current thread must unwind (thread switch, or the host wants a frame).
pub fn service_events(c: &mut Cpu) -> bool {
    if c.clock.is_some() && !c.event_due() {
        return drop_charges(c);
    }
    m!(c).sched.service_depth += 1;
    let r = service_events_inner(c);
    m!(c).sched.service_depth -= 1;
    r
}

fn service_events_inner(c: &mut Cpu) -> bool {
    if m!(c).kernel.trace_threads {
        eprintln!(
            "[thread] svc-enter cyc {} cur {}",
            c.cycles,
            m!(c).kernel.current
        );
    }
    let now = c.settle();
    m!(c).hw.now = now;
    // VBlank start/end.
    if now >= m!(c).sched.next_vblank {
        m!(c).sched.next_vblank += frame_time();
        m!(c).sched.next_vblank_end = now + vblank_time();
        m!(c).sched.in_vblank = true;
        m!(c).sched.frames += 1;
        m!(c).sched.field ^= 1;
        let field = m!(c).sched.field;
        m!(c).hw.gs.vblank(field);
        m!(c).hw.raise(crate::hw::int::VBON);
        kernel::on_vblank_start(c);
        crate::frame_sink::on_vblank(c);
        crate::pad::refresh(c);
        crate::sif::vblank(c);
        m!(c).sched.frame_ready = true;
        if let Some(f) = VBLANK_HOOK.get() {
            f(c);
        }
    }
    if m!(c).sched.in_vblank && now >= m!(c).sched.next_vblank_end {
        m!(c).sched.in_vblank = false;
        m!(c).hw.raise(crate::hw::int::VBOF);
    }
    m!(c).hw.timers_service();
    service_tick(c, now);
    if m!(c).hw.gs.irq_pending() {
        m!(c).hw.raise(crate::hw::int::GS);
    }
    crate::iop_bridge::sync(c); // recompiled IOP (SSX3_IOP=1); no-op otherwise
    let snd_tick = crate::snd_native::service(c); // SSX3_SND=native; no-op otherwise
    crate::sif::pump(c);
    m!(c).hw.irq_dirty = false;
    kernel::service(c);
    // Schedule the next check. (The handlers may have charged cycles, or waited.)
    let now = c.settle();
    let mut next = m!(c).sched.next_vblank;
    if m!(c).sched.in_vblank {
        next = next.min(m!(c).sched.next_vblank_end);
    }
    if let Some(t) = m!(c).hw.next_timer_event() {
        next = next.min(t.max(now + Time::CYCLE));
    }
    if let Some((_, t)) = m!(c).sched.tick {
        next = next.min(t.max(now + Time::CYCLE));
    }
    if let Some(t) = snd_tick {
        next = next.min(t.max(now + Time::CYCLE));
    }
    next = next.min(now + JOB_REPOLL);
    c.next_event = next.cycles();
    if m!(c).kernel.trace_threads {
        eprintln!(
            "[thread] svc cyc {} next {} cur {}",
            c.cycles,
            next,
            m!(c).kernel.current
        );
    }
    let want_frame = m!(c).sched.frame_ready && !m!(c).kernel.in_handler;
    if m!(c).sched.driving > 0 {
        // Under the frame driver nothing unwinds for a frame boundary: the jobs
        // run to their next wait and the driver loop returns then.
        return false;
    }
    // A call made outside the frame driver (a unit test driving one function):
    // a ready frame unwinds it, as a wait does.
    if want_frame {
        c.pc |= UNWIND;
    }
    c.pc & UNWIND != 0
}

/// SetGsCrt(interlace, mode, field/frame).
pub fn set_gs_crt(c: &mut Cpu, interlace: u32, mode: u32, ffmd: u32) {
    m!(c).sched.gs_crt = (interlace, mode, ffmd);
    // SMODE2: INT bit 0, FFMD bit 1.
    m!(c)
        .hw
        .gs
        .write_priv(0x20, (interlace & 1) as u64 | ((ffmd & 1) as u64) << 1);
}

/// Run until a VBlank (one video field) has passed or the machine halts. A
/// thread's slice cannot hand control back mid-way, so more than one VBlank
/// can pass: `sched.frames` says how many have. Returns false once halted.
pub fn run_frame(c: &mut Cpu) -> bool {
    m!(c).sched.frame_ready = false;
    m!(c).sched.driving += 1;
    run_frame_threads(c);
    m!(c).sched.driving -= 1;
    // Finish background rasterization so `vram` / `display()` are current.
    m!(c).hw.gs.sync();
    m!(c).kernel.halted.is_none()
}

/// The frame driver: polls the jobs until each waits, then moves time on to the next event
/// (interrupts, the VBlank), and returns at each VBlank.
fn run_frame_threads(c: &mut Cpu) {
    loop {
        kernel::run_steps(c);
        if m!(c).kernel.halted.is_some() || m!(c).sched.frame_ready {
            if m!(c).kernel.trace_threads {
                eprintln!("[thread] frame returns to host cyc {}", c.cycles);
            }
            return;
        }
        if m!(c).kernel.trace_threads {
            eprintln!(
                "[thread] driver idle cyc {} next_event {}",
                c.cycles, c.next_event
            );
        }
        c.pc = IDLE;
        c.pass(c.until_event());
        service_events(c);
    }
}

/// Load the executable's segments and start the main thread at its entry.
pub fn boot(c: &mut Cpu, elf: &[u8], argv0: &str) -> Result<u32, String> {
    let entry = crate::elf::load(c, elf)?;
    // Boot arguments block at a free kernel-area address.
    let argv = 0x0000_2000;
    let s = 0x0000_2100;
    let mut bytes = argv0.as_bytes().to_vec();
    bytes.push(0);
    c.bus.write_bytes(s, &bytes);
    c.bus.write32(argv, s);
    kernel::start_main_thread(c, entry, 1, argv);
    m!(c).sched.next_vblank = frame_time();
    c.next_event = 0;
    if !charges_are_time() {
        c.start_clock();
    }
    Ok(entry)
}

/// Charges are not time, unless generated code runs the game (`SSX3_CHARGES=1`, which needs
/// `ee-reference`): it waits by charging.
fn charges_are_time() -> bool {
    let asked = ssx3_core::config::var("SSX3_CHARGES").is_some_and(|v| v != "0");
    if asked && !cfg!(feature = "ee-reference") {
        eprintln!("[machine] SSX3_CHARGES needs a build with ee-reference: ignored");
        return false;
    }
    asked
}

/// A computed jump (`jr`) left the current function's labels: either a jump
/// into the middle of this function that isn't a known label (an error), or a
/// tail jump to other code.
pub fn jump_out(c: &mut Cpu, pc: u32, start: u32, end: u32) {
    static JUMPOUT: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if env_flag(&JUMPOUT, "SSX3_TRACE_JUMPOUT") {
        eprintln!(
            "[jump_out] pc {pc:#x} from fn {start:#x}..{end:#x} ra {:#x} thread {}",
            c.g[31][0] as u32,
            m!(c).kernel.current
        );
    }
    if pc >= start && pc < end {
        bad_entry(c, pc);
        return;
    }
    // `jr t9`-style returns: a computed jump to the current return address is
    // a return, not a tail call into the caller.
    if pc == c.g[31][0] as u32 {
        c.pc = pc;
        return;
    }
    c.pc = pc;
    call_indirect(c, pc);
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::kernel::register_native_handler;

    #[test]
    fn vblank_is_22_lines_of_the_field_at_every_rate() {
        use ssx3_ee_rt::time::video::vsync_at;
        assert_eq!(vblank_in(VSYNC), VBLANK);
        assert_eq!(
            vblank_in(vsync_at(120)),
            vsync_at(120).divided(263).times(22)
        );
        assert!(vblank_in(vsync_at(120)) < VBLANK && vblank_in(vsync_at(30)) > VBLANK);
    }

    const LOOP: u32 = 0x0010_0040;
    const HANDLER: u32 = 0x0000_7200;

    /// A booted machine that has serviced its first event: nothing is due.
    fn machine(clock: Option<u64>) -> Box<Cpu> {
        let mut c = crate::new_cpu();
        c.clock = clock.map(Time::from_cycles);
        c.pc = LOOP;
        m!(&mut c).sched.driving = 1;
        m!(&mut c).sched.next_vblank = VSYNC;
        c.event();
        c
    }

    /// The event check of a register-level loop.
    fn loop_check(c: &mut Cpu, charge: u64) -> bool {
        c.cycles += charge;
        c.cycles >= c.next_event && c.event()
    }

    #[test]
    fn charges_are_not_time() {
        let mut c = machine(Some(0));
        let next = c.next_event;
        for _ in 0..3 {
            assert!(!loop_check(&mut c, 2 * VSYNC.cycles()));
            assert_eq!((c.cycles, c.now(), c.next_event), (0, Time::ZERO, next));
        }
        assert_eq!(m!(&mut c).sched.frames, 0);
        c.cycles += 7;
        c.pass(VSYNC);
        assert_eq!((c.cycles, c.now()), (VSYNC.cycles(), VSYNC));
        c.event();
        assert_eq!(m!(&mut c).sched.frames, 1);
    }

    /// `SSX3_CHARGES=1`, and every unit test of a function.
    #[test]
    fn charges_are_time_without_a_clock() {
        let mut c = machine(None);
        loop_check(&mut c, VSYNC.cycles() + 7);
        assert_eq!(c.now(), VSYNC + Time::from_cycles(7));
        assert_eq!(m!(&mut c).sched.frames, 1);
    }

    #[test]
    fn a_requested_event_comes_at_the_next_check() {
        fn count(c: &mut Cpu, _: u32, _: u32) -> u32 {
            let n = c.bus.read32(0x2000);
            c.bus.write32(0x2000, n + 1);
            // What a handler charges is not time either.
            c.cycles += 50_000;
            0
        }
        register_native_handler(HANDLER, count);
        let mut c = machine(Some(1_000));
        kernel::add_handler_hook(&mut c, false, 3, HANDLER, 0);
        kernel::irq_enable_hook(&mut c, false, 3, true);
        c.cop0[12] = 1;
        c.cycles += 300;
        m!(&mut c).hw.i_stat |= 1 << 3;
        c.ei();
        loop_check(&mut c, 0);
        assert_eq!(c.bus.read32(0x2000), 1);
        assert_eq!((c.cycles, c.now()), (1_000, Time::from_cycles(1_000)));
        assert!(c.next_event > 1_000);
    }

    #[test]
    fn hardware_and_the_cpu_counter_read_the_time() {
        let mut c = machine(Some(512));
        c.cycles += 100_000;
        c.mfc0(2, 9);
        assert_eq!(c.g[2][0], 512);
        c.lw(0x1000_0000);
        assert_eq!(m!(&mut c).hw.now, Time::from_cycles(512));
    }

    const SECOND: u64 = ssx3_ee_rt::time::HZ;

    /// Charge `charge` a check until the machine halts; how many checks that took.
    fn spin(c: &mut Cpu, charge: u64) -> u64 {
        for n in 1.. {
            if loop_check(c, charge) {
                return n;
            }
        }
        unreachable!()
    }

    /// Each early check counts as the time to the next event: ten seconds of them halt.
    #[test]
    fn a_loop_that_waits_on_charges_halts_with_its_address() {
        let mut c = machine(Some(0));
        for _ in 0..3 {
            // Up to the bound: no halt.
            for _ in 0..STALL / c.until_event() {
                assert!(!loop_check(&mut c, SECOND));
            }
            // Time passes: the count starts again.
            c.pass(Time::CYCLE);
        }
        let ran = c.until_event();
        assert_eq!(spin(&mut c, SECOND), STALL / ran + 1);
        let halted = m!(&mut c).kernel.halted.clone().unwrap();
        assert!(halted.ends_with("at 0x00100040"), "{halted}");
    }

    /// What the loop charges does not count: a check is worth the time to the next event (the
    /// frame driver's repoll after the first service), however much was charged to reach it.
    #[test]
    fn the_stall_count_does_not_read_charges() {
        fn checks(charge: fn(&Cpu) -> u64) -> u64 {
            let mut c = machine(Some(0));
            let charge = charge(&c);
            spin(&mut c, charge)
        }
        let least = checks(|c| c.until_event().cycles());
        assert_eq!(least, checks(|_| SECOND));
        assert_eq!(least, STALL / JOB_REPOLL + 1);
    }

    #[test]
    #[should_panic(expected = "a loop waits for time that never passes")]
    fn a_loop_that_ignores_the_halt_panics() {
        let mut c = machine(Some(0));
        spin(&mut c, SECOND);
        spin(&mut c, SECOND);
    }
}
