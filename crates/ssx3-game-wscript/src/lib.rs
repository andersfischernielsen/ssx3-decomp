//! # ssx3-game-wscript
//!
//! SSX 3's world script system (`src/wscript`: script manager, processes, missions, compiler) as typed native Rust (`docs/plans/single-loop.md`, the game areas). Each unit
//! lists its replacements in `TYPED` (address, register adapter, name); `ssx3-game` installs
//! them over the register-level bodies.

// The generated EE code.
#[cfg(feature = "ee-threads")]
extern crate ssx3_ee_threads as ssx3_ee;

#[cfg(test)]
pub use ssx3_game_base::difftest;
pub use ssx3_game_base::{abi, call, events, guest, ps2f};

use ssx3_ee_rt::funcs::GuestFn;

pub mod event_ring;
pub mod object_script;
pub mod object_script3;
pub mod object_slots;
pub mod table_entry;
pub mod wscriptcompile;
pub mod wscriptman;
pub mod wscriptmission;
pub mod wscriptprocess;

/// Every replacement of this crate: (address, function, name).
pub fn typed() -> Vec<(u32, GuestFn, &'static str)> {
    [
        event_ring::TYPED,
        object_script::TYPED,
        object_script3::TYPED,
        object_slots::TYPED,
        table_entry::TYPED,
        wscriptcompile::TYPED,
        wscriptman::TYPED,
        wscriptmission::TYPED,
        wscriptprocess::TYPED,
    ]
    .concat()
}

ssx3_game_base::test_ports!();
