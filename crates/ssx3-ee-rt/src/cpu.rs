//! R5900 architectural state and instruction semantics.
//!
//! This is **not** an interpreter: there is no fetch/decode loop here. The
//! old EE recompiler decoded every instruction at build time and emitted
//! Rust that manipulates this state directly (simple ALU ops inline) or calls
//! the semantic helpers below (loads/stores, multiply/divide, MMI, FPU, COP0).
//! Keeping the semantics in one hand-written library keeps the generated code
//! small and lets every instruction be lowered exactly.
//!
//! `Cpu` also owns the rest of the machine, as a `Box<dyn Platform>` in
//! [`Bus::plat`] plus the [`Hooks`], so generated functions take a single
//! `&mut Cpu`.

use crate::bus::Bus;
use crate::platform::{NullPlatform, Platform};
use crate::time::Time;
use crate::vu0::Vu0;

/// Sign-extend a 32-bit result to 64 bits (MIPS64 convention for 32-bit ops).
#[inline(always)]
pub fn sx(v: u32) -> u64 {
    v as i32 as i64 as u64
}

/// ABI names for GPR indices, used by generated code (`c.g[SP][0]`).
#[allow(missing_docs)]
pub mod reg {
    pub const ZERO: usize = 0;
    pub const AT: usize = 1;
    pub const V0: usize = 2;
    pub const V1: usize = 3;
    pub const A0: usize = 4;
    pub const A1: usize = 5;
    pub const A2: usize = 6;
    pub const A3: usize = 7;
    pub const T0: usize = 8;
    pub const T1: usize = 9;
    pub const T2: usize = 10;
    pub const T3: usize = 11;
    pub const T4: usize = 12;
    pub const T5: usize = 13;
    pub const T6: usize = 14;
    pub const T7: usize = 15;
    pub const S0: usize = 16;
    pub const S1: usize = 17;
    pub const S2: usize = 18;
    pub const S3: usize = 19;
    pub const S4: usize = 20;
    pub const S5: usize = 21;
    pub const S6: usize = 22;
    pub const S7: usize = 23;
    pub const T8: usize = 24;
    pub const T9: usize = 25;
    pub const K0: usize = 26;
    pub const K1: usize = 27;
    pub const GP: usize = 28;
    pub const SP: usize = 29;
    pub const FP: usize = 30;
    pub const RA: usize = 31;
}

/// Bit 0 of `pc` set by the kernel means "unwind to the trampoline".
pub const UNWIND: u32 = 1;

/// Machine operations that need the whole `Cpu` (they run guest code, switch
/// threads, or touch kernel state). Installed by the hardware model.
#[derive(Clone, Copy)]
pub struct Hooks {
    /// Advance hardware time and deliver interrupts (`Cpu::event`). Returns
    /// true when the current thread must unwind.
    pub event: fn(&mut Cpu) -> bool,
    /// `syscall` at `pc` (on entry `c.pc` is the return address).
    pub syscall: fn(&mut Cpu, u32),
    /// A computed jump left a function's labels: `(pc, fn start, fn end)`.
    pub jump_out: fn(&mut Cpu, u32, u32, u32),
    /// Stop the machine with a diagnostic at `pc`.
    pub fatal: fn(&mut Cpu, u32, &str),
    /// No translated code at the target of an indirect call (`pc`).
    pub miss: fn(&mut Cpu, u32),
    /// The id of the thread whose job is being polled (`GetThreadId`, without the syscall).
    pub thread_id: fn(&mut Cpu) -> u32,
    /// A SIF RPC done natively (the typed libsif): the machine answers it directly. `None`
    /// without a machine (the boundary tests) or for a user command that is not the sound driver's:
    /// the caller falls back to the packets.
    pub sif_rpc: fn(&mut Cpu, SifRpc) -> Option<[u32; 3]>,
    /// The graphics manager's kick: `interrupt` false when a frame was queued (`EndFrame`),
    /// true from the VBlank handler (the display may flip); the kick runs after the handlers.
    pub kick: fn(&mut Cpu, bool),
    /// Route interrupt `cause` (a DMAC channel when `dmac`) to the native handler registered
    /// for `entry`, called with `arg`; the handler's id (`AddIntcHandler`/`AddDmacHandler`).
    pub add_handler: fn(&mut Cpu, bool, u32, u32, u32) -> i32,
    /// Remove handler `id`. Return the number left on its cause or channel, or -1 for an unknown id.
    pub remove_handler: fn(&mut Cpu, bool, i32) -> i32,
    /// Mask (`false`) or unmask interrupt `cause` (a DMAC channel when `dmac`); true when that
    /// changed it (`EnableIntc`/`DisableIntc`/`EnableDmac`/`DisableDmac`).
    pub irq_enable: fn(&mut Cpu, bool, u32, bool) -> bool,
    /// Start the job registered for `entry` with `arg` in `a0` and the given `gp` and `sp`;
    /// its id (what `CreateThread` + `StartThread` became).
    pub start_job: fn(&mut Cpu, u32, u32, u32, u32) -> i32,
    /// A hardware or firmware setting the game asks the machine for ([`Firmware`]): its result
    /// (`v0`), or `None` when the call stopped the machine (`Exit`, `LoadExecPS2`).
    pub firmware: fn(&mut Cpu, Firmware) -> Option<i64>,
    /// Call the native handler registered for `entry` every `period` from now on, in place of
    /// the counter interrupt a timer was programmed for (`EATimer_Init`); `None` stops it.
    pub tick_timer: fn(&mut Cpu, Option<TickTimer>),
    /// A DMAC, VIF or GIF operation of the game's libraries as one typed call ([`Hardware`]),
    /// complete on return; its result (`ResetDmac`: the old DMAE bit, `AckDmac`: the channels
    /// acknowledged; 0 for the others).
    pub hardware: fn(&mut Cpu, Hardware) -> u32,
    /// End the job `id` (a [`Hooks::start_job`] id) unfinished: it is not polled again. True
    /// when it was running. Ending the calling job takes effect when its poll returns.
    pub end_job: fn(&mut Cpu, i32) -> bool,
    /// Whether job `id` is still running (started and neither finished nor ended).
    pub job_alive: fn(&mut Cpu, i32) -> bool,
}

/// A periodic call ([`Hooks::tick_timer`]): what timer 1's compare interrupt was.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TickTimer {
    pub period: Time,
    /// The guest entry the native handler is registered for.
    pub entry: u32,
}

/// The DMAC, VIF and GIF operations the game's libraries made through register write sequences,
/// as typed calls ([`Hooks::hardware`]). Each completes on return.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hardware {
    /// `Dma_SendGifNormal`: PATH3 unmasked (`MSKPATH3 0` through the VIF1 FIFO, `GIF_MODE` 4),
    /// then `qwc` qwords at `madr` (the MADR form: bit 31 selects the scratchpad) into the GS by
    /// PATH3 (DMA channel 2, normal mode).
    GifSend { madr: u32, qwc: u32 },
    /// `Vu0_UploadMicrocodeA/B`: the source chain at `tadr` through VIF0 (DMA channel 0).
    Vif0Chain { tadr: u32 },
    /// `sceGsResetPath`: VIF1 reset (FBRST 1, ERR 2), the VIF1 reset codes (`STCYCL 4,4`,
    /// `STMASK 0`, `STMOD 0`, `MSKPATH3 0`, `BASE 0`, `OFFSET 0`, `ITOP 0`), GIF reset.
    ResetPath,
    /// `sceDevVif0Reset`: VIF0 FBRST 1, ERR 6.
    ResetVif0,
    /// `sceDmaReset`: zero the registers of the `channels` in use (bit per channel), clear and
    /// mask the end status of channels 0-4/8/9 and SIS/MEIS/BEIS, publish the all-zero DMA
    /// environment, set DMAE if `enable`; returns the old DMAE.
    ResetDmac { channels: u32, enable: bool },
    /// Clear the pending DMAC end status in `channels` (bit per channel); returns the bits that
    /// were set.
    AckDmac { channels: u32 },
}

/// The calls of the PS2 kernel that are hardware or firmware settings, not services: what the
/// game's libkernl stubs asked for with a `syscall`, as typed calls ([`Hooks::firmware`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Firmware {
    /// `SetGsCrt(interlace, mode, field)`: the display mode.
    SetGsCrt {
        interlace: u32,
        mode: u32,
        field: u32,
    },
    /// `Exit(code)`: stops the machine.
    Exit { code: u32 },
    /// `LoadExecPS2(path, ..)`: stops the machine.
    LoadExecPs2 { path: u32 },
    /// `InitMainThread(gp, stack, size, args, ..)`: the boot thread's stack and arguments (the
    /// argument block at `args` is filled); the stack top the thread starts at.
    InitMainThread {
        gp: u32,
        stack: u32,
        size: u32,
        args: u32,
    },
    /// `InitHeap(start, size)`: the end of the heap.
    InitHeap { start: u32, size: u32 },
    /// `EndOfHeap()`.
    EndOfHeap,
    /// `SetOsdConfigParam(&param)`: the word at `param`.
    SetOsdConfigParam { param: u32 },
    /// `GetOsdConfigParam(&param)`: written to `param`.
    GetOsdConfigParam { param: u32 },
    /// `GetOsdConfigParam2(out, size, offset)`: the extended configuration (none: 0).
    GetOsdConfigParam2 { out: u32, size: u32, offset: u32 },
    /// `kCopy(dst, src, n)` (`code` 0x5a) and the other kernel patching and TLB setup
    /// `_InitSys` does: accepted.
    KernelPatch { code: u32 },
    /// `SetSyscall(index, address)`: patching the syscall table, which the machine does not
    /// have (halts).
    SetSyscall { index: u32, address: u32 },
    /// `SifStopDma()`.
    SifStopDma,
    /// `GsGetIMR()`: the GS interrupt mask.
    GsGetImr,
    /// `GsPutIMR(imr)`: the old mask.
    GsPutImr { imr: u32 },
    /// `SetVSyncFlag(flag, data)`: where the VBlank handler reports.
    SetVSyncFlag { flag: u32, data: u32 },
    /// `sceSifDmaStat(id)` (`isceSifDmaStat` too).
    SifDmaStat { id: u32 },
    /// `sceSifSetDma(transfers, count)` (`isceSifSetDma` too): the DMA id.
    SifSetDma { transfers: u32, count: u32 },
    /// `sceSifSetDChain()`; `interrupt` for `isceSifSetDChain`, which also marks the packet
    /// in flight processed.
    SifSetDChain { interrupt: bool },
    /// `sceSifSetReg(reg, value)`.
    SifSetReg { reg: u32, value: u32 },
    /// `sceSifGetReg(reg)`.
    SifGetReg { reg: u32 },
    /// `Deci2Call(function, param)`: no debugger (-1 for the calls that open one, else 0).
    Deci2Call { function: u32, param: u32 },
    /// `_ExecOSD(argc, argv)`.
    ExecOsd { argc: u32, argv: u32 },
    /// `_InitTLB()`.
    InitTlb,
    /// `GetMemorySize()`.
    MemorySize,
    /// `FindAddress(start, end, value)`: `_InitSys` looks up two syscall-table entries.
    FindAddress { start: u32, end: u32, value: u32 },
}

impl Firmware {
    /// The call a libkernl stub's `syscall` makes: `code` from `v1` (negative for the interrupt
    /// variants), `a` the argument registers. `None` for a syscall that is not a firmware call.
    pub fn from_syscall(code: u32, a: [u32; 4]) -> Option<Firmware> {
        let interrupt = code & 0x8000_0000 != 0;
        let n = if interrupt { code.wrapping_neg() } else { code };
        Some(match n {
            0x02 => Firmware::SetGsCrt {
                interlace: a[0],
                mode: a[1],
                field: a[2],
            },
            0x04 => Firmware::Exit { code: a[0] },
            0x06 | 0x07 => Firmware::LoadExecPs2 { path: a[0] },
            0x3C => Firmware::InitMainThread {
                gp: a[0],
                stack: a[1],
                size: a[2],
                args: a[3],
            },
            0x3D => Firmware::InitHeap {
                start: a[0],
                size: a[1],
            },
            0x3E => Firmware::EndOfHeap,
            0x4A => Firmware::SetOsdConfigParam { param: a[0] },
            0x4B => Firmware::GetOsdConfigParam { param: a[0] },
            0x55..=0x5B | 0x64 | 0x68 => Firmware::KernelPatch { code: n },
            0x6B => Firmware::SifStopDma,
            0x74 => Firmware::SetSyscall {
                index: a[0],
                address: a[1],
            },
            0x6F => Firmware::GetOsdConfigParam2 {
                out: a[0],
                size: a[1],
                offset: a[2],
            },
            0x70 => Firmware::GsGetImr,
            0x71 => Firmware::GsPutImr { imr: a[0] },
            0x73 => Firmware::SetVSyncFlag {
                flag: a[0],
                data: a[1],
            },
            0x76 => Firmware::SifDmaStat { id: a[0] },
            0x77 => Firmware::SifSetDma {
                transfers: a[0],
                count: a[1],
            },
            0x78 => Firmware::SifSetDChain { interrupt },
            0x79 => Firmware::SifSetReg {
                reg: a[0],
                value: a[1],
            },
            0x7A => Firmware::SifGetReg { reg: a[0] },
            0x7B => Firmware::ExecOsd {
                argc: a[0],
                argv: a[1],
            },
            0x7C => Firmware::Deci2Call {
                function: a[0],
                param: a[1],
            },
            0x7F => Firmware::MemorySize,
            0x82 => Firmware::InitTlb,
            0x83 => Firmware::FindAddress {
                start: a[0],
                end: a[1],
                value: a[2],
            },
            _ => return None,
        })
    }

    /// The syscall code and arguments of the call (the inverse of [`Firmware::from_syscall`],
    /// with the unused arguments 0 and the interrupt variants that behave alike folded).
    pub fn syscall(&self) -> (u32, [u32; 4]) {
        match *self {
            Firmware::SetGsCrt {
                interlace,
                mode,
                field,
            } => (0x02, [interlace, mode, field, 0]),
            Firmware::Exit { code } => (0x04, [code, 0, 0, 0]),
            Firmware::LoadExecPs2 { path } => (0x06, [path, 0, 0, 0]),
            Firmware::InitMainThread {
                gp,
                stack,
                size,
                args,
            } => (0x3C, [gp, stack, size, args]),
            Firmware::InitHeap { start, size } => (0x3D, [start, size, 0, 0]),
            Firmware::EndOfHeap => (0x3E, [0; 4]),
            Firmware::SetOsdConfigParam { param } => (0x4A, [param, 0, 0, 0]),
            Firmware::GetOsdConfigParam { param } => (0x4B, [param, 0, 0, 0]),
            Firmware::KernelPatch { code } => (code, [0; 4]),
            Firmware::SifStopDma => (0x6B, [0; 4]),
            Firmware::SetSyscall { index, address } => (0x74, [index, address, 0, 0]),
            Firmware::GetOsdConfigParam2 { out, size, offset } => (0x6F, [out, size, offset, 0]),
            Firmware::GsGetImr => (0x70, [0; 4]),
            Firmware::GsPutImr { imr } => (0x71, [imr, 0, 0, 0]),
            Firmware::SetVSyncFlag { flag, data } => (0x73, [flag, data, 0, 0]),
            Firmware::SifDmaStat { id } => (0x76, [id, 0, 0, 0]),
            Firmware::SifSetDma { transfers, count } => (0x77, [transfers, count, 0, 0]),
            Firmware::SifSetDChain { interrupt } => (
                if interrupt {
                    0x78u32.wrapping_neg()
                } else {
                    0x78
                },
                [0; 4],
            ),
            Firmware::SifSetReg { reg, value } => (0x79, [reg, value, 0, 0]),
            Firmware::SifGetReg { reg } => (0x7A, [reg, 0, 0, 0]),
            Firmware::ExecOsd { argc, argv } => (0x7B, [argc, argv, 0, 0]),
            Firmware::Deci2Call { function, param } => (0x7C, [function, param, 0, 0]),
            Firmware::MemorySize => (0x7F, [0; 4]),
            Firmware::InitTlb => (0x82, [0; 4]),
            Firmware::FindAddress { start, end, value } => (0x83, [start, end, value, 0]),
        }
    }
}

/// A SIF RPC request for [`Hooks::sif_rpc`].
#[derive(Clone, Copy, Debug)]
pub enum SifRpc {
    /// Bind to `server`; the answer is `[serve, buff, cbuff]`, the words the bind reply stores
    /// in the client.
    Bind { server: u32 },
    /// Call function `fno` of the bound server `serve` (a client's `serve` word) with `ssize`
    /// bytes at `send`; the reply is written to `recv` (`rsize` bytes).
    Call {
        serve: u32,
        fno: u32,
        send: u32,
        ssize: u32,
        recv: u32,
        rsize: u32,
    },
    /// One EE → IOP transfer of `size` bytes (`sceSifSetDma` of one `{src, dest, size}`); the
    /// answer is `[dma id, 0, 0]`.
    Dma { src: u32, dst: u32, size: u32 },
    /// `sceSifSetDma(transfers, count)` with the transfer list in EE memory; `[dma id, 0, 0]`.
    SetDma { transfers: u32, count: u32 },
    /// `sceSifDmaStat(id)`; `[status, 0, 0]`.
    DmaStat { id: u32 },
    /// A user command packet (48 bytes at `packet`) for the sound driver, which the machine
    /// answers directly. `None` when it does not (the packet goes out through libsif).
    UserCmd { packet: u32 },
}

fn no_event(_: &mut Cpu) -> bool {
    false
}
fn no_syscall(_: &mut Cpu, pc: u32) {
    panic!("syscall at {pc:#x} without a platform");
}
fn no_jump_out(_: &mut Cpu, pc: u32, _: u32, _: u32) {
    panic!("jump_out to {pc:#x} without a platform");
}
fn no_fatal(_: &mut Cpu, pc: u32, msg: &str) {
    panic!("{msg} at {pc:#x}");
}
fn no_thread(_: &mut Cpu) -> u32 {
    0
}
fn no_sif(_: &mut Cpu, _: SifRpc) -> Option<[u32; 3]> {
    None
}
fn no_kick(_: &mut Cpu, _: bool) {}
fn no_add_handler(_: &mut Cpu, _: bool, _: u32, _: u32, _: u32) -> i32 {
    panic!("add_handler without a platform");
}
fn no_remove_handler(_: &mut Cpu, _: bool, _: i32) -> i32 {
    -1
}
fn no_irq_enable(_: &mut Cpu, _: bool, _: u32, _: bool) -> bool {
    false
}
fn no_start_job(_: &mut Cpu, entry: u32, _: u32, _: u32, _: u32) -> i32 {
    panic!("start_job({entry:#x}) without a platform");
}
fn no_tick_timer(_: &mut Cpu, _: Option<TickTimer>) {}
fn no_job_query(_: &mut Cpu, _: i32) -> bool {
    false
}
fn no_firmware(_: &mut Cpu, call: Firmware) -> Option<i64> {
    panic!("{call:?} without a platform");
}
fn no_hardware(_: &mut Cpu, op: Hardware) -> u32 {
    panic!("{op:?} without a platform");
}
fn no_miss(_: &mut Cpu, pc: u32) {
    panic!("no translated code at {pc:#x}");
}

impl Hooks {
    /// Hooks for a CPU without a machine (unit tests): events are no-ops,
    /// everything else panics.
    pub const DETACHED: Hooks = Hooks {
        event: no_event,
        syscall: no_syscall,
        jump_out: no_jump_out,
        fatal: no_fatal,
        miss: no_miss,
        thread_id: no_thread,
        sif_rpc: no_sif,
        kick: no_kick,
        add_handler: no_add_handler,
        remove_handler: no_remove_handler,
        irq_enable: no_irq_enable,
        start_job: no_start_job,
        firmware: no_firmware,
        tick_timer: no_tick_timer,
        hardware: no_hardware,
        end_job: no_job_query,
        job_alive: no_job_query,
    };
}

/// [`Cpu::vu0`]: the platform's VU0 with the bus's VU0 data memory lent to it; dropping the
/// guard gives the memory back.
pub struct Vu0Guard<'a> {
    bus: &'a mut Bus,
}

impl std::ops::Deref for Vu0Guard<'_> {
    type Target = dyn Vu0;
    fn deref(&self) -> &(dyn Vu0 + 'static) {
        &*self.bus.plat
    }
}

impl std::ops::DerefMut for Vu0Guard<'_> {
    fn deref_mut(&mut self) -> &mut (dyn Vu0 + 'static) {
        &mut *self.bus.plat
    }
}

impl Drop for Vu0Guard<'_> {
    fn drop(&mut self) {
        self.bus.plat.lend_vu0_data(&mut self.bus.vu0_data);
    }
}

pub struct Cpu {
    /// 32 × 128-bit GPRs as `[low64, high64]`. Non-MMI ops touch only `[0]`.
    pub g: [[u64; 2]; 32],
    /// HI/LO: `[0]` is HI/LO, `[1]` is HI1/LO1 (the pipeline-1 pair).
    pub hi: [u64; 2],
    pub lo: [u64; 2],
    /// Shift amount register (in bits) used by QFSRV.
    pub sa: u32,
    /// FPU registers (raw single-precision bits), accumulator, and FCR31.
    pub f: [u32; 32],
    pub facc: u32,
    pub fcr31: u32,
    /// COP0 registers (Status, Cause, EPC, Count, ...).
    pub cop0: [u32; 32],
    /// Address of the next guest instruction to run, as seen by the trampoline.
    pub pc: u32,
    /// What register-level (generated) code counts: the time ([`Cpu::now`]) in EE cycles plus what
    /// it has charged since time last moved (approximate: one per instruction). Typed code charges
    /// nothing.
    pub cycles: u64,
    /// The time when charges do not count as time: the game ([`Cpu::start_clock`]). `None`:
    /// charges are the time, for unit tests.
    pub clock: Option<Time>,
    /// The time of the next event, in EE cycles: when `cycles` reaches it generated code calls
    /// [`Cpu::event`]; typed code compares [`Cpu::now`] ([`Cpu::event_due`]).
    pub next_event: u64,
    /// Host call depth; capped so deep guest recursion unwinds to the trampoline.
    pub depth: u32,
    /// The start of the function the last table call entered ([`crate::funcs::call_indirect`]):
    /// the game's table entries run the slot of the function it names.
    pub entered: u32,
    /// RAM, scratchpad, and the hardware model (`bus.plat`).
    pub bus: Bus,
    pub hooks: Hooks,
    /// Typed per-machine state of the native game ([`crate::state`]).
    pub state: crate::state::State,
}

const MAX_DEPTH: u32 = 160;

impl Cpu {
    /// A CPU attached to `plat`, with `hooks` for syscalls and events.
    pub fn new(plat: Box<dyn Platform>, hooks: Hooks) -> Box<Self> {
        Box::new(Self {
            g: [[0; 2]; 32],
            hi: [0; 2],
            lo: [0; 2],
            sa: 0,
            f: [0; 32],
            facc: 0,
            fcr31: 0,
            cop0: [0; 32],
            pc: 0,
            cycles: 0,
            clock: None,
            next_event: 0,
            depth: 0,
            entered: 0,
            bus: Bus::new(plat),
            hooks,
            state: Default::default(),
        })
    }

    /// A CPU with no hardware ([`NullPlatform`], [`Hooks::DETACHED`]), for
    /// unit tests of instruction semantics.
    pub fn detached() -> Box<Self> {
        Self::new(Box::new(NullPlatform::default()), Hooks::DETACHED)
    }

    /// VU0 (COP2 macro mode) on the hardware model, with VU0 data memory (the bus owns it)
    /// lent to it while the guard lives: the loads and stores (`lqi`, `sqi`, ...) reach it.
    #[inline(always)]
    pub fn vu0(&mut self) -> Vu0Guard<'_> {
        self.bus.plat.lend_vu0_data(&mut self.bus.vu0_data);
        Vu0Guard { bus: &mut self.bus }
    }

    /// `syscall` at `pc` (generated code sets `c.pc` to the return address first).
    #[inline(always)]
    pub fn syscall(&mut self, pc: u32) {
        (self.hooks.syscall)(self, pc)
    }

    /// A hardware or firmware setting ([`Hooks::firmware`]): its result, or `None` when the
    /// call stopped the machine.
    pub fn firmware(&mut self, call: Firmware) -> Option<i64> {
        (self.hooks.firmware)(self, call)
    }

    /// Stop the machine with a diagnostic.
    #[inline(never)]
    pub fn fatal(&mut self, pc: u32, msg: &str) {
        (self.hooks.fatal)(self, pc, msg)
    }

    /// A computed jump (`jr`) left the current function's labels.
    #[inline(never)]
    pub fn jump_out(&mut self, pc: u32, start: u32, end: u32) {
        (self.hooks.jump_out)(self, pc, start, end)
    }

    // ----------------------------------------------------------------- time

    /// The time. Only [`Cpu::pass`] moves it, unless charges count (`clock` is `None`).
    #[inline(always)]
    pub fn now(&self) -> Time {
        match self.clock {
            Some(t) => t,
            None => Time::from_cycles(self.cycles),
        }
    }

    /// From now on charges are not time: the clock starts at the time and only [`Cpu::pass`]
    /// moves it.
    pub fn start_clock(&mut self) {
        self.clock = Some(self.now());
    }

    /// Put `cycles` back to the time, dropping what was charged since; returns the time.
    pub fn settle(&mut self) -> Time {
        let now = self.now();
        self.cycles = now.cycles();
        now
    }

    /// Let `d` pass. For the frame driver and `ssx3_game_base::waits` only.
    pub fn pass(&mut self, d: Time) {
        let now = self.now().saturating_add(d);
        self.cycles = now.cycles();
        if let Some(clock) = &mut self.clock {
            *clock = now;
        }
    }

    /// The time of the next event.
    #[inline(always)]
    pub fn next_event_at(&self) -> Time {
        Time::from_cycles(self.next_event)
    }

    /// Is an event due? Typed code's check; charges do not make one due.
    #[inline(always)]
    pub fn event_due(&self) -> bool {
        self.now() >= self.next_event_at()
    }

    /// The time left to the next event (zero when one is due).
    #[inline(always)]
    pub fn until_event(&self) -> Time {
        self.next_event_at().saturating_sub(self.now())
    }

    /// Ask for an event at the next check.
    #[inline(always)]
    pub fn request_event(&mut self) {
        self.next_event = self.now().cycles();
    }

    // ---------------------------------------------------------------- calls

    /// Called by generated code before a direct call. Returns false if the
    /// host stack is too deep; the caller then unwinds and lets the trampoline
    /// make the call at depth 0.
    #[inline(always)]
    pub fn enter(&mut self, target: u32) -> bool {
        self.pc = target;
        if self.depth >= MAX_DEPTH {
            return false;
        }
        self.depth += 1;
        true
    }

    #[inline(always)]
    pub fn leave(&mut self) {
        self.depth -= 1;
    }

    /// Generated code calls this when `cycles >= next_event` (at backward
    /// branches and calls). Returns true if the current thread must unwind.
    #[inline(always)]
    pub fn event(&mut self) -> bool {
        (self.hooks.event)(self)
    }

    // ------------------------------------------------------------- memory

    #[inline(always)]
    pub fn lb(&mut self, a: u32) -> u64 {
        self.bus.read8(a) as i8 as i64 as u64
    }
    #[inline(always)]
    pub fn lbu(&mut self, a: u32) -> u64 {
        self.bus.read8(a) as u64
    }
    #[inline(always)]
    pub fn lh(&mut self, a: u32) -> u64 {
        self.bus.read16(a) as i16 as i64 as u64
    }
    #[inline(always)]
    pub fn lhu(&mut self, a: u32) -> u64 {
        self.bus.read16(a) as u64
    }
    #[inline(always)]
    pub fn lw(&mut self, a: u32) -> u64 {
        if a < 0x0200_0000 {
            let o = (a & !3) as usize;
            crate::census::read(o, 4);
            self.bus.guard.check(o, 4, false);
            return sx(u32::from_le_bytes(
                self.bus.ram[o..o + 4].try_into().unwrap(),
            ));
        }
        self.bus.plat.set_now(self.now());
        sx(self.bus.read32(a))
    }
    #[inline(always)]
    pub fn lwu(&mut self, a: u32) -> u64 {
        self.bus.plat.set_now(self.now());
        self.bus.read32(a) as u64
    }
    #[inline(always)]
    pub fn ld(&mut self, a: u32) -> u64 {
        self.bus.read64(a)
    }
    #[inline(always)]
    pub fn lq(&mut self, rt: usize, a: u32) {
        let v = self.bus.read128(a);
        if rt != 0 {
            self.g[rt] = [v as u64, (v >> 64) as u64];
        }
    }
    #[inline(always)]
    pub fn sb(&mut self, a: u32, v: u64) {
        self.bus.write8(a, v as u8)
    }
    #[inline(always)]
    pub fn sh(&mut self, a: u32, v: u64) {
        self.bus.write16(a, v as u16)
    }
    #[inline(always)]
    pub fn sw(&mut self, a: u32, v: u64) {
        if a < 0x0200_0000 {
            let o = (a & !3) as usize;
            self.bus.guard.check(o, 4, true);
            self.bus.mark(o);
            self.bus.ram[o..o + 4].copy_from_slice(&(v as u32).to_le_bytes());
            return;
        }
        self.bus.plat.set_now(self.now());
        self.bus.write32(a, v as u32);
        if self.bus.plat.irq_dirty() {
            self.request_event();
        }
    }
    #[inline(always)]
    pub fn sd(&mut self, a: u32, v: u64) {
        self.bus.write64(a, v)
    }
    #[inline(always)]
    pub fn sq(&mut self, rt: usize, a: u32) {
        let v = (self.g[rt][0] as u128) | ((self.g[rt][1] as u128) << 64);
        self.bus.write128(a, v)
    }

    pub fn lwl(&mut self, rt: usize, a: u32) {
        const MASK: [u32; 4] = [0x00ff_ffff, 0x0000_ffff, 0x0000_00ff, 0];
        const SHIFT: [u32; 4] = [24, 16, 8, 0];
        let s = (a & 3) as usize;
        let mem = self.bus.read32(a & !3);
        let v = (self.g[rt][0] as u32 & MASK[s]) | (mem << SHIFT[s]);
        if rt != 0 {
            self.g[rt][0] = sx(v);
        }
    }
    pub fn lwr(&mut self, rt: usize, a: u32) {
        const MASK: [u32; 4] = [0, 0xff00_0000, 0xffff_0000, 0xffff_ff00];
        const SHIFT: [u32; 4] = [0, 8, 16, 24];
        let s = (a & 3) as usize;
        let mem = self.bus.read32(a & !3);
        if rt == 0 {
            return;
        }
        if s == 0 {
            self.g[rt][0] = sx(mem);
        } else {
            let v = (self.g[rt][0] as u32 & MASK[s]) | (mem >> SHIFT[s]);
            self.g[rt][0] = (self.g[rt][0] & 0xffff_ffff_0000_0000) | v as u64;
        }
    }
    pub fn ldl(&mut self, rt: usize, a: u32) {
        let s = a & 7;
        let mem = self.bus.read64(a & !7);
        let mask = if s == 7 { 0 } else { u64::MAX >> ((s + 1) * 8) };
        let shift = 56 - s * 8;
        if rt != 0 {
            self.g[rt][0] = (self.g[rt][0] & mask) | (mem << shift);
        }
    }
    pub fn ldr(&mut self, rt: usize, a: u32) {
        let s = a & 7;
        let mem = self.bus.read64(a & !7);
        let mask = if s == 0 { 0 } else { u64::MAX << ((8 - s) * 8) };
        if rt != 0 {
            self.g[rt][0] = (self.g[rt][0] & mask) | (mem >> (s * 8));
        }
    }
    pub fn swl(&mut self, rt: usize, a: u32) {
        const MASK: [u32; 4] = [0xffff_ff00, 0xffff_0000, 0xff00_0000, 0];
        const SHIFT: [u32; 4] = [24, 16, 8, 0];
        let s = (a & 3) as usize;
        let mem = self.bus.read32(a & !3);
        let v = (mem & MASK[s]) | ((self.g[rt][0] as u32) >> SHIFT[s]);
        self.bus.write32(a & !3, v);
    }
    pub fn swr(&mut self, rt: usize, a: u32) {
        const MASK: [u32; 4] = [0, 0x0000_00ff, 0x0000_ffff, 0x00ff_ffff];
        const SHIFT: [u32; 4] = [0, 8, 16, 24];
        let s = (a & 3) as usize;
        let mem = self.bus.read32(a & !3);
        let v = (mem & MASK[s]) | ((self.g[rt][0] as u32) << SHIFT[s]);
        self.bus.write32(a & !3, v);
    }
    pub fn sdl(&mut self, rt: usize, a: u32) {
        let s = a & 7;
        let mem = self.bus.read64(a & !7);
        let mask = if s == 7 { 0 } else { u64::MAX << ((s + 1) * 8) };
        let v = (mem & mask) | (self.g[rt][0] >> (56 - s * 8));
        self.bus.write64(a & !7, v);
    }
    pub fn sdr(&mut self, rt: usize, a: u32) {
        let s = a & 7;
        let mem = self.bus.read64(a & !7);
        let mask = if s == 0 { 0 } else { u64::MAX >> ((8 - s) * 8) };
        let v = (mem & mask) | (self.g[rt][0] << (s * 8));
        self.bus.write64(a & !7, v);
    }
    pub fn lwc1(&mut self, ft: usize, a: u32) {
        self.f[ft] = self.bus.read32(a);
    }
    pub fn swc1(&mut self, ft: usize, a: u32) {
        let v = self.f[ft];
        self.bus.write32(a, v);
    }
    pub fn lqc2(&mut self, ft: usize, a: u32) {
        let v = self.bus.read128(a);
        if ft != 0 {
            let r = [
                v as u32,
                (v >> 32) as u32,
                (v >> 64) as u32,
                (v >> 96) as u32,
            ];
            self.bus.plat.set_vf(ft, r);
        }
    }
    pub fn sqc2(&mut self, ft: usize, a: u32) {
        let r = self.bus.plat.vf(ft);
        let v = (r[0] as u128) | (r[1] as u128) << 32 | (r[2] as u128) << 64 | (r[3] as u128) << 96;
        self.bus.write128(a, v);
    }

    // ------------------------------------------------------ multiply/divide

    #[inline]
    fn set_rd(&mut self, rd: usize, v: u64) {
        if rd != 0 {
            self.g[rd][0] = v;
        }
    }

    pub fn mult(&mut self, p: usize, rd: usize, rs: usize, rt: usize) {
        let r = (self.g[rs][0] as i32 as i64) * (self.g[rt][0] as i32 as i64);
        self.lo[p] = sx(r as u32);
        self.hi[p] = sx((r >> 32) as u32);
        self.set_rd(rd, self.lo[p]);
    }
    pub fn multu(&mut self, p: usize, rd: usize, rs: usize, rt: usize) {
        let r = (self.g[rs][0] as u32 as u64) * (self.g[rt][0] as u32 as u64);
        self.lo[p] = sx(r as u32);
        self.hi[p] = sx((r >> 32) as u32);
        self.set_rd(rd, self.lo[p]);
    }
    pub fn div(&mut self, p: usize, rs: usize, rt: usize) {
        let n = self.g[rs][0] as i32;
        let d = self.g[rt][0] as i32;
        let (q, r) = if d == 0 {
            (if n < 0 { 1 } else { -1 }, n)
        } else if n == i32::MIN && d == -1 {
            (i32::MIN, 0)
        } else {
            (n / d, n % d)
        };
        self.lo[p] = sx(q as u32);
        self.hi[p] = sx(r as u32);
    }
    pub fn divu(&mut self, p: usize, rs: usize, rt: usize) {
        let n = self.g[rs][0] as u32;
        let d = self.g[rt][0] as u32;
        let (q, r) = if d == 0 {
            (u32::MAX, n)
        } else {
            (n / d, n % d)
        };
        self.lo[p] = sx(q);
        self.hi[p] = sx(r);
    }
    pub fn madd(&mut self, p: usize, rd: usize, rs: usize, rt: usize) {
        let acc = ((self.hi[p] as u32 as u64) << 32 | self.lo[p] as u32 as u64) as i64;
        let r = acc.wrapping_add((self.g[rs][0] as i32 as i64) * (self.g[rt][0] as i32 as i64));
        self.lo[p] = sx(r as u32);
        self.hi[p] = sx((r >> 32) as u32);
        self.set_rd(rd, self.lo[p]);
    }
    pub fn maddu(&mut self, p: usize, rd: usize, rs: usize, rt: usize) {
        let acc = (self.hi[p] as u32 as u64) << 32 | self.lo[p] as u32 as u64;
        let r = acc.wrapping_add((self.g[rs][0] as u32 as u64) * (self.g[rt][0] as u32 as u64));
        self.lo[p] = sx(r as u32);
        self.hi[p] = sx((r >> 32) as u32);
        self.set_rd(rd, self.lo[p]);
    }

    // ------------------------------------------------------------- COP0

    pub fn mfc0(&mut self, rt: usize, rd: usize) {
        let v = match rd {
            9 => self.now().cycles() as u32,
            15 => 0x2e20,
            _ => self.cop0[rd],
        };
        self.set_rd(rt, sx(v));
    }
    pub fn mtc0(&mut self, rt: usize, rd: usize) {
        self.cop0[rd] = self.g[rt][0] as u32;
    }

    // ------------------------------------------------------------- traps

    /// `break` / unhandled trap: log and stop the machine.
    pub fn brk(&mut self, pc: u32, code: u32) {
        self.fatal(pc, &format!("break {code:#x}"));
    }
}
