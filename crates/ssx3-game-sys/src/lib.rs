//! # ssx3-game-sys
//!
//! The PS2 system libraries the game links, as native Rust (`docs/plans/single-loop.md`,
//! milestone C3): the execution manager's frame handshake, the graphics manager's kick, libcdvd,
//! the EA file layer, sceFs, libmc, libusbkb and libkernel's setup. Semaphores are counters and
//! flags in typed machine state (`Cpu::state`), threads are jobs (`Hooks::start_job`), interrupt
//! handlers are routed by `Hooks::add_handler`. Each unit lists its replacements in `TYPED`
//! (address, register adapter, name); `ssx3-game` installs them over the register-level bodies.

// The generated EE code.
#[cfg(feature = "ee-threads")]
extern crate ssx3_ee_threads as ssx3_ee;

#[cfg(test)]
pub use ssx3_game_base::difftest;
pub use ssx3_game_base::{abi, call, events, guest, mmi, ps2f};

use ssx3_ee_rt::funcs::GuestFn;

pub mod cdvd;
pub mod dirtyrpc;
pub mod eafile;
pub mod execman;
pub mod fs;
pub mod gfxman;
pub mod kernel;
pub mod mc;
pub mod mpeg;
pub mod sif;
pub mod usbkb;

/// Every replacement of this crate: (address, function, name).
pub fn typed() -> Vec<(u32, GuestFn, &'static str)> {
    [
        cdvd::TYPED,
        dirtyrpc::TYPED,
        eafile::TYPED,
        execman::TYPED,
        fs::TYPED,
        gfxman::TYPED,
        kernel::TYPED,
        mc::TYPED,
        mpeg::TYPED,
        sif::TYPED,
        usbkb::TYPED,
    ]
    .concat()
}
