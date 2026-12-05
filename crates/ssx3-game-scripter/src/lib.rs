//! # ssx3-game-scripter
//!
//! SSX 3's event scripter (`src/scripter`: scripted events and their commands) as typed native Rust (`docs/plans/single-loop.md`, the game areas). Each unit
//! lists its replacements in `TYPED` (address, register adapter, name); `ssx3-game` installs
//! them over the register-level bodies.

// The generated EE code.
#[cfg(feature = "ee-threads")]
extern crate ssx3_ee_threads as ssx3_ee;

#[cfg(test)]
pub use ssx3_game_base::difftest;
pub use ssx3_game_base::{abi, call, events, guest, ps2f};

use ssx3_ee_rt::funcs::GuestFn;

pub mod bxscriptengine;
pub mod datamanager;
pub mod scanimmgr;
pub mod scsndmgr;
pub mod ssxscriptengine;
pub mod videngine;

/// Every replacement of this crate: (address, function, name).
pub fn typed() -> Vec<(u32, GuestFn, &'static str)> {
    [
        bxscriptengine::TYPED,
        datamanager::TYPED,
        scanimmgr::TYPED,
        scsndmgr::TYPED,
        ssxscriptengine::TYPED,
        videngine::TYPED,
    ]
    .concat()
}
