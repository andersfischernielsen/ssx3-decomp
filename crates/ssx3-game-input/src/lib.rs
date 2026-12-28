//! # ssx3-game-input
//!
//! SSX 3's input mapping and pad parsing (`src/input`) as typed native Rust (`docs/plans/single-loop.md`, the game areas). Each unit
//! lists its replacements in `TYPED` (address, register adapter, name); `ssx3-game` installs
//! them over the register-level bodies.

// The generated EE code.
#[cfg(feature = "ee-threads")]
extern crate ssx3_ee_threads as ssx3_ee;

#[cfg(test)]
pub use ssx3_game_base::difftest;
pub use ssx3_game_base::{abi, call, events, guest, ps2f};

use ssx3_ee_rt::funcs::GuestFn;

pub mod inputmap;
pub mod inputparse;
pub mod pad;
pub mod pad_queue;
pub mod ssxapp;
pub mod vmdata;

ssx3_game_base::test_ports!();

/// Every replacement of this crate: (address, function, name).
pub fn typed() -> Vec<(u32, GuestFn, &'static str)> {
    [
        inputmap::TYPED,
        inputparse::TYPED,
        pad_queue::TYPED,
        ssxapp::TYPED,
    ]
    .concat()
}
