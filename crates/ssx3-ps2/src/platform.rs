//! The PS2 machine behind the EE core's [`Platform`] trait object.
//!
//! Generated EE code is compiled against `ssx3-ee-rt` only. Everything it
//! cannot reach inline (memory-mapped I/O, VU0 in macro mode, syscalls,
//! scheduled events) arrives here: [`Machine`] is the `Box<dyn Platform>` in
//! `c.bus.plat`, and [`HOOKS`] are the `fn(&mut Cpu, ..)` entry points the
//! core calls for operations that need the whole machine. Code in this crate
//! reaches the machine state with [`m!`](crate::m) (`m!(c).kernel`,
//! `m!(c).hw.gs`, ...), which borrows only the `c.bus.plat` field, so it can
//! be combined with `c.g`, `c.bus.ram` and the other `Cpu` fields.
//!
//! See `docs/archive/crate-split.md`.

use ssx3_ee_rt::vu0::{Efu, Src, Vu0};
use ssx3_ee_rt::{Cpu, Hooks, Platform};

use crate::hw::Hw;
use crate::kernel::Kernel;
use crate::machine::Sched;
use crate::sif::Sif;

/// Everything of the PS2 except the EE core: hardware, kernel HLE, SIF/IOP
/// services, the frame scheduler, and IOP RAM.
pub struct Machine {
    pub hw: Hw,
    pub kernel: Kernel,
    pub sif: Sif,
    pub sched: Sched,
    /// IOP RAM (2 MiB), visible to the EE at 0x1C00_0000.
    pub iop: Vec<u8>,
    /// Async jobs (the worker's load chains), polled once per frame.
    pub jobs: ssx3_ee_rt::exec::Executor,
}

impl Machine {
    pub fn new() -> Self {
        Self {
            hw: Hw::new(),
            kernel: Kernel::new(),
            sif: Sif::new(),
            sched: Sched::default(),
            iop: vec![0; 0x20_0000],
            jobs: Default::default(),
        }
    }
}

impl Default for Machine {
    fn default() -> Self {
        Self::new()
    }
}

/// The core's hooks into this crate.
pub const HOOKS: Hooks = Hooks {
    event: crate::machine::service_events,
    syscall: crate::kernel::syscall,
    jump_out: crate::machine::jump_out,
    fatal: crate::machine::fatal,
    miss: crate::machine::miss,
    thread_id: crate::kernel::thread_id_hook,
    sif_rpc: crate::sif::native_rpc,
    kick: crate::kick::kick_hook,
    add_handler: crate::kernel::add_handler_hook,
    remove_handler: crate::kernel::remove_handler_hook,
    irq_enable: crate::kernel::irq_enable_hook,
    start_job: crate::kernel::start_job_hook,
    firmware: crate::kernel::firmware,
    tick_timer: crate::machine::tick_timer,
    hardware: crate::machine::hardware,
    end_job: crate::kernel::end_job_hook,
    job_alive: crate::kernel::job_alive_hook,
};

/// A new EE attached to a fresh PS2 machine.
pub fn new_cpu() -> Box<Cpu> {
    Cpu::new(Box::new(Machine::new()), HOOKS)
}

/// The [`Machine`] behind a CPU's platform box. Panics if the CPU was not
/// created by [`new_cpu`].
#[inline]
pub fn machine_of(p: &mut Box<dyn Platform>) -> &mut Machine {
    let any: &mut dyn std::any::Any = &mut **p;
    any.downcast_mut::<Machine>()
        .expect("Cpu platform is not an ssx3_ps2 Machine")
}

/// Shared-reference form of [`machine_of`].
#[inline]
// The boxed `'static` object is what upcasts to `Any`.
#[allow(clippy::borrowed_box)]
pub fn machine_ref(p: &Box<dyn Platform>) -> &Machine {
    let any: &dyn std::any::Any = &**p;
    any.downcast_ref::<Machine>()
        .expect("Cpu platform is not an ssx3_ps2 Machine")
}

/// `m!(c)`: `&mut Machine` of `c: &mut Cpu`, borrowing only `c.bus.plat`.
#[macro_export]
macro_rules! m {
    ($c:expr) => {
        $crate::platform::machine_of(&mut $c.bus.plat)
    };
}

/// `mr!(c)`: `&Machine` of `c: &Cpu`.
#[macro_export]
macro_rules! mr {
    ($c:expr) => {
        $crate::platform::machine_ref(&$c.bus.plat)
    };
}

// `SSX3_MMIO_PROFILE=1`: counts of the game's hardware register accesses
// (register address, write), for the exit report ([`mmio_profile`]): what
// of the PS2 the game still talks to. `SSX3_MMIO_PROFILE=callers` also names
// the function above the machine layer that made the access, from a backtrace
// of one access in `CALLER_SAMPLE` per register ([`mmio_callers`]).
static MMIO_PROFILE: std::sync::OnceLock<u8> = std::sync::OnceLock::new();
static MMIO_COUNTS: std::sync::Mutex<Option<std::collections::HashMap<(u32, bool), u64>>> =
    std::sync::Mutex::new(None);
type CallerCounts = std::collections::HashMap<(u32, bool, String), u64>;
static MMIO_CALLERS: std::sync::Mutex<Option<CallerCounts>> = std::sync::Mutex::new(None);
const CALLER_SAMPLE: u64 = 64;

/// The profile's key for a VU0 microprogram start at `addr` (`vcallms`): above every
/// register, so `SSX3_MMIO_PROFILE` also counts the microprograms the game still runs.
pub const VCALLMS_KEY: u32 = 0xf000_0000;

fn profile_mode() -> u8 {
    *MMIO_PROFILE.get_or_init(|| match ssx3_core::config::var_os("SSX3_MMIO_PROFILE") {
        None => 0,
        Some(v) if v == "callers" => 2,
        Some(_) => 1,
    })
}

#[inline]
fn profile(p: u32, write: bool) {
    let mode = profile_mode();
    if mode == 0 {
        return;
    }
    let key = (p & !0xf, write);
    let n = {
        let mut g = MMIO_COUNTS.lock().unwrap();
        let n = g
            .get_or_insert_with(Default::default)
            .entry(key)
            .or_default();
        *n += 1;
        *n
    };
    if mode == 2 && (n - 1) % CALLER_SAMPLE == 0 {
        let who = caller_name();
        *MMIO_CALLERS
            .lock()
            .unwrap()
            .get_or_insert_with(Default::default)
            .entry((key.0, key.1, who))
            .or_default() += CALLER_SAMPLE;
    }
}

/// The first function of a backtrace above the machine layer (the bus, the CPU, this crate,
/// the hardware models, the standard library), without its hash.
fn caller_name() -> String {
    const MACHINE: &[&str] = &[
        "std::",
        "core::",
        "alloc::",
        "<std",
        "<core",
        "<alloc",
        "ssx3_ps2::",
        "<ssx3_ps2",
        "ssx3_ee_rt::bus",
        "ssx3_ee_rt::cpu",
        "<ssx3_ee_rt",
        "ssx3_hw",
        "ssx3_vu",
        "ssx3_gs",
        "backtrace",
        "__",
    ];
    let bt = std::backtrace::Backtrace::force_capture().to_string();
    for line in bt.lines() {
        let Some((num, sym)) = line.trim_start().split_once(": ") else {
            continue;
        };
        if num.parse::<u32>().is_err() || MACHINE.iter().any(|m| sym.starts_with(m)) {
            continue;
        }
        return match sym.rsplit_once("::h") {
            Some((name, hash)) if hash.len() == 16 => name.to_string(),
            _ => sym.to_string(),
        };
    }
    "?".to_string()
}

/// The sampled callers of the MMIO accesses, most first: (register, write, function, count).
pub fn mmio_callers() -> Vec<(u32, bool, String, u64)> {
    let g = MMIO_CALLERS.lock().unwrap();
    let mut v: Vec<_> = g
        .iter()
        .flat_map(|m| m.iter())
        .map(|((a, w, f), &n)| (*a, *w, f.clone(), n))
        .collect();
    v.sort_by_key(|a| std::cmp::Reverse(a.3));
    v
}

/// The MMIO profile, most accessed first: (register, write, count).
pub fn mmio_profile() -> Vec<(u32, bool, u64)> {
    let g = MMIO_COUNTS.lock().unwrap();
    let mut v: Vec<_> = g
        .iter()
        .flat_map(|m| m.iter())
        .map(|(&(a, w), &n)| (a, w, n))
        .collect();
    v.sort_by_key(|a| std::cmp::Reverse(a.2));
    v
}

impl Platform for Machine {
    fn read32(&mut self, p: u32) -> u32 {
        profile(p, false);
        self.hw.read32(p)
    }
    fn read64(&mut self, p: u32) -> u64 {
        profile(p, false);
        self.hw.read64(p)
    }
    fn read128(&mut self, p: u32) -> u128 {
        profile(p, false);
        self.hw.read128(p)
    }
    fn write8(&mut self, p: u32, v: u8, ram: &mut [u8], spr: &mut [u8]) {
        profile(p, true);
        self.hw.write8(p, v, ram, spr)
    }
    fn write16(&mut self, p: u32, v: u16, ram: &mut [u8], spr: &mut [u8]) {
        profile(p, true);
        self.hw.write16(p, v, ram, spr)
    }
    fn write32(&mut self, p: u32, v: u32, ram: &mut [u8], spr: &mut [u8]) {
        profile(p, true);
        self.hw.write32(p, v, ram, spr)
    }
    fn write64(&mut self, p: u32, v: u64, ram: &mut [u8], spr: &mut [u8]) {
        profile(p, true);
        self.hw.write64(p, v, ram, spr)
    }
    fn lend_vu0_data(&mut self, data: &mut Vec<u8>) {
        std::mem::swap(&mut self.hw.vu0.data, data);
    }
    fn write128(&mut self, p: u32, v: u128, ram: &mut [u8], spr: &mut [u8]) {
        profile(p, true);
        self.hw.write128(p, v, ram, spr)
    }
    fn set_now(&mut self, now: ssx3_ee_rt::Time) {
        self.hw.now = now;
    }
    fn irq_dirty(&self) -> bool {
        self.hw.irq_dirty
    }
    fn debug_thread(&self) -> u32 {
        self.kernel.current as u32
    }
}

// One macro op = the VU's per-op semantics bracketed by the macro-mode
// pipeline begin/end, exactly what `Vu::macro_op` does after decoding.
macro_rules! vu0_end {
    (upper, $v:expr) => {
        $v.macro_end_upper()
    };
    (lower, $v:expr) => {
        $v.macro_end_lower()
    };
}

macro_rules! impl_vu0 {
    ($($kind:ident $name:ident($($a:ident: $t:ty),*);)*) => {
        impl Vu0 for Machine {
            $(
                fn $name(&mut self, $($a: $t),*) {
                    let v = &mut self.hw.vu0;
                    v.macro_begin();
                    v.$name($($a),*);
                    vu0_end!($kind, v);
                }
            )*
            fn vnop(&mut self) {
                let v = &mut self.hw.vu0;
                v.macro_begin();
                v.macro_end_upper();
            }
            fn macro_op(&mut self, word: u32, data: &mut Vec<u8>) {
                // The bus owns VU0 data memory: lend it to the model for the op.
                std::mem::swap(&mut self.hw.vu0.data, data);
                self.hw.vu0.macro_op(word);
                std::mem::swap(&mut self.hw.vu0.data, data);
            }
            fn vf(&self, r: usize) -> [u32; 4] {
                self.hw.vu0.vf[r]
            }
            fn set_vf(&mut self, r: usize, v: [u32; 4]) {
                self.hw.vu0.vf[r] = v;
            }
            fn acc(&self) -> [u32; 4] {
                self.hw.vu0.acc
            }
            fn set_acc(&mut self, v: [u32; 4]) {
                self.hw.vu0.acc = v;
            }
            fn read_ctrl(&mut self, reg: u32) -> u32 {
                self.hw.vu0.read_ctrl(reg)
            }
            fn write_ctrl(&mut self, reg: u32, val: u32) {
                self.hw.vu0.write_ctrl(reg, val);
            }
            fn vcallms(&mut self, addr: u32, data: &mut Vec<u8>) {
                profile(VCALLMS_KEY | addr << 4, true);
                let vu = &mut self.hw.vu0;
                // The bus owns VU0 data memory: lend it to the model for the run.
                std::mem::swap(&mut vu.data, data);
                vu.start(addr);
                let cap = crate::vu::capture::begin(vu, vu.tpc);
                vu.run(1_000_000, &mut |_| {});
                if let Some(c) = cap {
                    crate::vu::capture::end(c, vu);
                }
                std::mem::swap(&mut vu.data, data);
            }
        }
    };
}

ssx3_ee_rt::for_each_vu0_op!(impl_vu0);
