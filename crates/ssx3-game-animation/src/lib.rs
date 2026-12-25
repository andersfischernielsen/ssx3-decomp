//! # ssx3-game-animation
//!
//! SSX 3's animation (`src/animation`: models, sequencer, rider animation) as typed native Rust (`docs/plans/single-loop.md`, the game areas). Each unit
//! lists its replacements in `TYPED` (address, register adapter, name); `ssx3-game` installs
//! them over the register-level bodies.

// The generated EE code.
#[cfg(feature = "ee-threads")]
extern crate ssx3_ee_threads as ssx3_ee;

#[cfg(test)]
pub use ssx3_game_base::difftest;
pub use ssx3_game_base::{abi, call, events, guest, ps2f};

use ssx3_ee_rt::funcs::GuestFn;

pub mod animmodel;
pub mod animsequencer;
pub mod bone_matrix;
pub mod gameanimmap;
pub mod mdfarchive;
pub mod rideranim;
pub mod rideranimbase;
pub mod root_rotation;
pub mod skeleton;
pub mod track_blend;

/// Every replacement of this crate: (address, function, name).
pub fn typed() -> Vec<(u32, GuestFn, &'static str)> {
    [
        animmodel::TYPED,
        animsequencer::TYPED,
        bone_matrix::TYPED,
        gameanimmap::TYPED,
        mdfarchive::TYPED,
        rideranim::TYPED,
        rideranimbase::TYPED,
        root_rotation::TYPED,
        skeleton::TYPED,
        track_blend::TYPED,
    ]
    .concat()
}

ssx3_game_base::test_ports!();
