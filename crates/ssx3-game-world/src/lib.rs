//! # ssx3-game-world
//!
//! SSX 3's world state as typed native Rust (`docs/plans/single-loop.md`, the game areas). Each unit
//! lists its replacements in `TYPED` (address, register adapter, name); `ssx3-game` installs
//! them over the register-level bodies.

// The generated EE code.
#[cfg(feature = "ee-threads")]
extern crate ssx3_ee_threads as ssx3_ee;

#[cfg(test)]
pub use ssx3_game_base::difftest;
pub use ssx3_game_base::{abi, call, events, guest, ps2f};

use ssx3_ee_rt::funcs::GuestFn;

pub mod streamman;
pub mod view_streaming;
pub mod world;
pub mod world_queries;
pub mod world_update;
pub mod worldcache;
pub mod worldcache_2;
pub mod worldcache_3;
pub mod worldview;
pub mod worldview_2;
pub mod worldview_3;
pub mod worldview_4;
pub mod worldview_5;
pub mod wscriptcache;
pub mod wscriptcache_10;
pub mod wscriptcache_11;
pub mod wscriptcache_12;
pub mod wscriptcache_13;
pub mod wscriptcache_2;
pub mod wscriptcache_3;
pub mod wscriptcache_4;
pub mod wscriptcache_5;
pub mod wscriptcache_6;
pub mod wscriptcache_7;
pub mod wscriptcache_8;
pub mod wscriptcache_9;

/// Every replacement of this crate: (address, function, name).
pub fn typed() -> Vec<(u32, GuestFn, &'static str)> {
    [
        world_queries::TYPED,
        streamman::TYPED,
        view_streaming::TYPED,
        world::TYPED,
        world_update::TYPED,
        worldcache::TYPED,
        worldcache_2::TYPED,
        worldcache_3::TYPED,
        worldview::TYPED,
        worldview_2::TYPED,
        worldview_3::TYPED,
        worldview_4::TYPED,
        worldview_5::TYPED,
        wscriptcache::TYPED,
        wscriptcache_2::TYPED,
        wscriptcache_3::TYPED,
        wscriptcache_4::TYPED,
        wscriptcache_5::TYPED,
        wscriptcache_6::TYPED,
        wscriptcache_7::TYPED,
        wscriptcache_8::TYPED,
        wscriptcache_9::TYPED,
        wscriptcache_10::TYPED,
        wscriptcache_11::TYPED,
        wscriptcache_12::TYPED,
        wscriptcache_13::TYPED,
    ]
    .concat()
}

ssx3_game_base::test_ports!();
