//! # ssx3-game-luno
//!
//! SSX 3's Luno script VM (`src/luno/lunovm.cpp`) as typed native Rust (`docs/plans/single-loop.md`, the game areas). Each unit
//! lists its replacements in `TYPED` (address, register adapter, name); `ssx3-game` installs
//! them over the register-level bodies.

// The generated EE code.
#[cfg(feature = "ee-threads")]
extern crate ssx3_ee_threads as ssx3_ee;

#[cfg(test)]
pub use ssx3_game_base::difftest;
pub use ssx3_game_base::{abi, call, events, guest, ps2f, waits};

use ssx3_ee_rt::funcs::GuestFn;

pub mod lunovm;

/// Every replacement of this crate: (address, function, name).
pub fn typed() -> Vec<(u32, GuestFn, &'static str)> {
    [lunovm::TYPED].concat()
}

ssx3_game_base::test_ports!();
