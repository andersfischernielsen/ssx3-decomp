//! # ssx3-game-render
//!
//! SSX 3's renderer as typed native Rust (`docs/plans/single-loop.md`, the game areas). Each unit
//! lists its replacements in `TYPED` (address, register adapter, name); `ssx3-game` installs
//! them over the register-level bodies.

// The generated EE code.
#[cfg(feature = "ee-threads")]
extern crate ssx3_ee_threads as ssx3_ee;

#[cfg(test)]
pub use ssx3_game_base::difftest;
pub use ssx3_game_base::{abi, call, events, guest, ps2f, waits};

use ssx3_ee_rt::funcs::GuestFn;

pub mod bezierman;
pub mod bezierman_2;
pub mod bezierman_3;
pub mod bezierman_4;
pub mod bezierman_5;
pub mod font;
pub mod font_2;
pub mod font_3;
pub mod font_4;
pub mod font_5;
pub mod graphicsman;
pub mod graphicsman_2;
pub mod graphicsman_3;
pub mod graphicsman_4;
pub mod graphicsman_5;
pub mod graphicsman_6;
pub mod graphicsman_7;
pub mod graphicsman_8;
pub mod graphicsman_9;
pub mod irradiance;
pub mod irradiance_samples;
pub mod lightman;
pub mod lightman_2;
pub mod lightman_3;
pub mod lightman_4;
pub mod lightman_5;
pub mod lightman_6;
pub mod model_view;
pub mod particle;
pub mod particle_10;
pub mod particle_11;
pub mod particle_12;
pub mod particle_13;
pub mod particle_14;
pub mod particle_15;
pub mod particle_16;
pub mod particle_17;
pub mod particle_18;
pub mod particle_19;
pub mod particle_2;
pub mod particle_20;
pub mod particle_21;
pub mod particle_22;
pub mod particle_23;
pub mod particle_24;
pub mod particle_25;
pub mod particle_26;
pub mod particle_27;
pub mod particle_28;
pub mod particle_29;
pub mod particle_3;
pub mod particle_30;
pub mod particle_31;
pub mod particle_32;
pub mod particle_33;
pub mod particle_34;
pub mod particle_4;
pub mod particle_5;
pub mod particle_6;
pub mod particle_7;
pub mod particle_8;
pub mod particle_9;
pub mod projection;
pub mod ps2bezierman;
pub mod ps2graphicsman;
pub mod ps2graphicsman_2;
pub mod ps2graphicsman_3;
pub mod ps2graphicsman_4;
pub mod ps2lightman;
pub mod scratchpad;
pub mod shps;
pub mod text_draw;
pub mod texture_packets;
pub mod viewport_rect;

/// Every replacement of this crate: (address, function, name).
pub fn typed() -> Vec<(u32, GuestFn, &'static str)> {
    [
        bezierman::TYPED,
        bezierman_2::TYPED,
        bezierman_3::TYPED,
        bezierman_4::TYPED,
        bezierman_5::TYPED,
        font::TYPED,
        font_2::TYPED,
        font_3::TYPED,
        font_4::TYPED,
        font_5::TYPED,
        graphicsman::TYPED,
        graphicsman_2::TYPED,
        graphicsman_3::TYPED,
        graphicsman_4::TYPED,
        graphicsman_5::TYPED,
        graphicsman_6::TYPED,
        graphicsman_7::TYPED,
        graphicsman_8::TYPED,
        graphicsman_9::TYPED,
        irradiance::TYPED,
        irradiance_samples::TYPED,
        lightman::TYPED,
        lightman_2::TYPED,
        lightman_3::TYPED,
        lightman_4::TYPED,
        lightman_5::TYPED,
        lightman_6::TYPED,
        model_view::TYPED,
        particle::TYPED,
        particle_2::TYPED,
        particle_3::TYPED,
        particle_4::TYPED,
        particle_5::TYPED,
        particle_6::TYPED,
        particle_7::TYPED,
        particle_8::TYPED,
        particle_9::TYPED,
        particle_10::TYPED,
        particle_11::TYPED,
        particle_12::TYPED,
        particle_13::TYPED,
        particle_14::TYPED,
        particle_15::TYPED,
        particle_16::TYPED,
        particle_17::TYPED,
        particle_18::TYPED,
        particle_19::TYPED,
        particle_20::TYPED,
        particle_21::TYPED,
        particle_22::TYPED,
        particle_23::TYPED,
        particle_24::TYPED,
        particle_25::TYPED,
        particle_26::TYPED,
        particle_27::TYPED,
        particle_28::TYPED,
        particle_29::TYPED,
        particle_30::TYPED,
        particle_31::TYPED,
        particle_32::TYPED,
        particle_33::TYPED,
        particle_34::TYPED,
        projection::TYPED,
        ps2bezierman::TYPED,
        ps2graphicsman::TYPED,
        ps2graphicsman_2::TYPED,
        ps2graphicsman_3::TYPED,
        ps2graphicsman_4::TYPED,
        ps2lightman::TYPED,
        scratchpad::TYPED,
        shps::TYPED,
        text_draw::TYPED,
        texture_packets::TYPED,
        viewport_rect::TYPED,
    ]
    .concat()
}

ssx3_game_base::test_ports!();
