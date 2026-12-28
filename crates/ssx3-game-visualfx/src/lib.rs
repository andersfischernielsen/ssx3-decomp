//! # ssx3-game-visualfx
//!
//! SSX 3's visual effects as typed native Rust (`docs/plans/single-loop.md`, the game areas). Each unit
//! lists its replacements in `TYPED` (address, register adapter, name); `ssx3-game` installs
//! them over the register-level bodies.

// The generated EE code.
#[cfg(feature = "ee-threads")]
extern crate ssx3_ee_threads as ssx3_ee;

#[cfg(test)]
pub use ssx3_game_base::difftest;
pub use ssx3_game_base::{abi, call, events, guest, ps2f, waits};

use ssx3_ee_rt::funcs::GuestFn;

pub mod angerfx;
pub mod angerfx_2;
pub mod attachedemitterfx;
pub mod avalanche;
pub mod avalanche_2;
pub mod avalanche_3;
pub mod avalanche_4;
pub mod avalanche_5;
pub mod avalanche_6;
pub mod boardsparkfx;
pub mod boardsparkfx_2;
pub mod boardtrailfx;
pub mod boardtrailfx_2;
pub mod boardtrailfx_3;
pub mod boardtrailfx_4;
pub mod boardtrailfx_5;
pub mod boardtrailfx_6;
pub mod boardwakefx;
pub mod boardwakefx_10;
pub mod boardwakefx_11;
pub mod boardwakefx_12;
pub mod boardwakefx_13;
pub mod boardwakefx_14;
pub mod boardwakefx_15;
pub mod boardwakefx_16;
pub mod boardwakefx_17;
pub mod boardwakefx_2;
pub mod boardwakefx_3;
pub mod boardwakefx_4;
pub mod boardwakefx_5;
pub mod boardwakefx_6;
pub mod boardwakefx_7;
pub mod boardwakefx_8;
pub mod boardwakefx_9;
pub mod cheat_input;
pub mod crowdrender2d;
pub mod effect_state;
pub mod fx_buffers;
pub mod hud_messages;
pub mod hudfx;
pub mod lensfx;
pub mod lensfx_2;
pub mod lensfx_3;
pub mod lensfx_state;
pub mod renderstateman;
pub mod renderstateman_2;
pub mod renderstateman_3;
pub mod renderstateman_4;
mod snowstate;
pub mod sprayfx_render;
pub mod vfx_state;
pub mod view_colours;
pub mod worldlightman;
pub mod worldlightman_10;
pub mod worldlightman_11;
pub mod worldlightman_2;
pub mod worldlightman_3;
pub mod worldlightman_4;
pub mod worldlightman_5;
pub mod worldlightman_6;
pub mod worldlightman_7;
pub mod worldlightman_8;
pub mod worldlightman_9;

/// Every replacement of this crate: (address, function, name).
pub fn typed() -> Vec<(u32, GuestFn, &'static str)> {
    [
        angerfx::TYPED,
        angerfx_2::TYPED,
        attachedemitterfx::TYPED,
        avalanche::TYPED,
        avalanche_2::TYPED,
        avalanche_3::TYPED,
        avalanche_4::TYPED,
        avalanche_5::TYPED,
        avalanche_6::TYPED,
        boardsparkfx::TYPED,
        boardsparkfx_2::TYPED,
        boardtrailfx::TYPED,
        boardtrailfx_2::TYPED,
        boardtrailfx_3::TYPED,
        boardtrailfx_4::TYPED,
        boardtrailfx_5::TYPED,
        boardtrailfx_6::TYPED,
        boardwakefx::TYPED,
        boardwakefx_2::TYPED,
        boardwakefx_3::TYPED,
        boardwakefx_4::TYPED,
        boardwakefx_5::TYPED,
        boardwakefx_6::TYPED,
        boardwakefx_7::TYPED,
        boardwakefx_8::TYPED,
        boardwakefx_9::TYPED,
        boardwakefx_10::TYPED,
        boardwakefx_11::TYPED,
        boardwakefx_12::TYPED,
        boardwakefx_13::TYPED,
        boardwakefx_14::TYPED,
        boardwakefx_15::TYPED,
        boardwakefx_16::TYPED,
        boardwakefx_17::TYPED,
        cheat_input::TYPED,
        crowdrender2d::TYPED,
        effect_state::TYPED,
        hud_messages::TYPED,
        hudfx::TYPED,
        lensfx::TYPED,
        lensfx_2::TYPED,
        lensfx_3::TYPED,
        renderstateman::TYPED,
        renderstateman_2::TYPED,
        renderstateman_3::TYPED,
        renderstateman_4::TYPED,
        sprayfx_render::TYPED,
        view_colours::TYPED,
        worldlightman::TYPED,
        worldlightman_2::TYPED,
        worldlightman_3::TYPED,
        worldlightman_4::TYPED,
        worldlightman_5::TYPED,
        worldlightman_6::TYPED,
        worldlightman_7::TYPED,
        worldlightman_8::TYPED,
        worldlightman_9::TYPED,
        worldlightman_10::TYPED,
        worldlightman_11::TYPED,
    ]
    .concat()
}

ssx3_game_base::test_ports!();
