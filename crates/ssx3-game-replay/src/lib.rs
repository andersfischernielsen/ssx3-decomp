//! # ssx3-game-replay
//!
//! SSX 3's replay system (`src/replay`: recording and playback of races) as typed native Rust (`docs/plans/single-loop.md`, the game areas). Each unit
//! lists its replacements in `TYPED` (address, register adapter, name); `ssx3-game` installs
//! them over the register-level bodies.

// The generated EE code.
#[cfg(feature = "ee-threads")]
extern crate ssx3_ee_threads as ssx3_ee;

#[cfg(test)]
pub use ssx3_game_base::difftest;
pub use ssx3_game_base::{abi, call, events, guest, ps2f};

use ssx3_ee_rt::funcs::GuestFn;

pub mod frameptr;
pub mod playbackman;
pub mod replay;
pub mod replay_stream;
pub mod replaycache;
pub mod replaycache_6;
pub mod replaycache_7;
pub mod replaycache_8;
pub mod replaycache_9;
#[cfg(test)]
mod sections;
pub mod snapshot_control;
pub mod stream_copy;

/// Every replacement of this crate: (address, function, name).
pub fn typed() -> Vec<(u32, GuestFn, &'static str)> {
    [
        frameptr::TYPED,
        playbackman::TYPED,
        replay::TYPED,
        replay_stream::TYPED,
        replaycache::TYPED,
        replaycache_6::TYPED,
        replaycache_7::TYPED,
        replaycache_8::TYPED,
        replaycache_9::TYPED,
        snapshot_control::TYPED,
        stream_copy::TYPED,
    ]
    .concat()
}

ssx3_game_base::test_ports!();
