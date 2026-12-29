//! # ssx3-ee-rt
//!
//! The stable core that recompiled EE code (`generated/ee/*`) is compiled
//! against. It holds only what generated functions reference directly:
//!
//! - [`Cpu`]: R5900 registers, guest RAM/scratchpad with inline fast paths,
//!   and the instruction semantics (`cpu`, `fpu`, `mmi`, `cop2`, `float`);
//! - the address → function table and `call_indirect` ([`funcs`]);
//! - the [`Platform`] trait object through which everything else is reached:
//!   memory-mapped I/O, VU0 (COP2 macro mode, [`vu0::Vu0`]), and the
//!   [`Hooks`] (syscalls, scheduled events, fatal errors).
//!
//! The PS2 hardware and firmware model (`ssx3-ps2`: DMAC, INTC, timers,
//! VIF/VU, GS, IPU, SIF/IOP, kernel HLE) implements [`Platform`]. Because
//! the generated crates depend only on this crate, a change to the hardware
//! model rebuilds `ssx3-ps2` and relinks; it does not recompile the ~80 MB
//! of generated code. Keep this crate small and change it rarely:
//! `docs/archive/crate-split.md`.

pub mod bus;
pub mod census;
pub mod cop2;
pub mod cpu;
pub mod exec;
pub mod float;
pub mod fpu;
pub mod funcs;
pub mod guard;
pub mod guest_struct;
pub mod mmi;
pub mod platform;
pub mod prof;
pub mod state;
pub mod task;
pub mod time;
pub mod vu0;

pub use bus::Bus;
pub use cpu::{Cpu, Firmware, Hardware, Hooks, TickTimer};
pub use platform::Platform;
pub use state::{GuestArray, GuestObject};
pub use time::Time;

/// One 128-bit quadword as moved by DMA, GIF and VIF.
pub type Qword = u128;
