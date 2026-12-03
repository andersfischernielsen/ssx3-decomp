//! # ssx3-game-camera
//!
//! SSX 3's cameras (`src/camera`: chase, script and replay cameras, camera manager) as typed native Rust (`docs/plans/single-loop.md`, the game areas). Each unit
//! lists its replacements in `TYPED` (address, register adapter, name); `ssx3-game` installs
//! them over the register-level bodies.

// The generated EE code.
#[cfg(feature = "ee-threads")]
extern crate ssx3_ee_threads as ssx3_ee;

#[cfg(test)]
pub use ssx3_game_base::difftest;
pub use ssx3_game_base::{abi, call, events, guest, ps2f};

use ssx3_ee_rt::funcs::GuestFn;

pub mod camera;
pub mod cameraalgolist;
pub mod cameraalgorithms;
pub mod cameracontroller;

/// Every replacement of this crate: (address, function, name).
pub fn typed() -> Vec<(u32, GuestFn, &'static str)> {
    [
        camera::TYPED,
        cameraalgolist::TYPED,
        cameraalgorithms::TYPED,
        cameracontroller::TYPED,
    ]
    .concat()
}
