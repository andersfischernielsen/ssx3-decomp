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
pub mod ssxscriptengine_10;
pub mod ssxscriptengine_11;
pub mod ssxscriptengine_3;
pub mod ssxscriptengine_4;
pub mod ssxscriptengine_5;
pub mod ssxscriptengine_6;
pub mod ssxscriptengine_7;
pub mod ssxscriptengine_8;
pub mod ssxscriptengine_9;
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
        ssxscriptengine_3::TYPED,
        ssxscriptengine_4::TYPED,
        ssxscriptengine_5::TYPED,
        ssxscriptengine_6::TYPED,
        ssxscriptengine_7::TYPED,
        ssxscriptengine_8::TYPED,
        ssxscriptengine_9::TYPED,
        ssxscriptengine_10::TYPED,
        ssxscriptengine_11::TYPED,
    ]
    .concat()
}

ssx3_game_base::test_ports!();
