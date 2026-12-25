//! # ssx3-game-worldpainter
//!
//! SSX 3's world painter as typed native Rust (`docs/plans/single-loop.md`, the game areas). Each unit
//! lists its replacements in `TYPED` (address, register adapter, name); `ssx3-game` installs
//! them over the register-level bodies.

// The generated EE code.
#[cfg(feature = "ee-threads")]
extern crate ssx3_ee_threads as ssx3_ee;

#[cfg(test)]
pub use ssx3_game_base::difftest;
pub use ssx3_game_base::{abi, call, events, guest, ps2f};

use ssx3_ee_rt::funcs::GuestFn;

pub mod quadtree;
pub mod quadtree_10;
pub mod quadtree_2;
pub mod quadtree_3;
pub mod quadtree_4;
pub mod quadtree_5;
pub mod quadtree_6;
pub mod quadtree_7;
pub mod quadtree_8;
pub mod quadtree_9;
pub mod view_blend;
pub mod worldpainterman;
pub mod worldpainterman_2;
pub mod worldpaintermanquery;
pub mod worldpaintermanquery_2;
pub mod worldpaintermanquery_3;
pub mod worldpaintermanquery_4;
pub mod worldpainterquery;
pub mod worldpainterqueryctor;
pub mod wpfile;
pub mod wpigd;
pub mod wpigd_2;
pub mod wpigd_3;

/// Every replacement of this crate: (address, function, name).
pub fn typed() -> Vec<(u32, GuestFn, &'static str)> {
    [
        quadtree::TYPED,
        quadtree_2::TYPED,
        quadtree_3::TYPED,
        quadtree_4::TYPED,
        quadtree_5::TYPED,
        quadtree_6::TYPED,
        quadtree_7::TYPED,
        quadtree_8::TYPED,
        quadtree_9::TYPED,
        quadtree_10::TYPED,
        view_blend::TYPED,
        worldpainterman::TYPED,
        worldpainterman_2::TYPED,
        worldpaintermanquery::TYPED,
        worldpaintermanquery_2::TYPED,
        worldpaintermanquery_3::TYPED,
        worldpaintermanquery_4::TYPED,
        worldpainterquery::TYPED,
        worldpainterqueryctor::TYPED,
        wpfile::TYPED,
        wpigd::TYPED,
        wpigd_2::TYPED,
        wpigd_3::TYPED,
    ]
    .concat()
}

ssx3_game_base::test_ports!();
