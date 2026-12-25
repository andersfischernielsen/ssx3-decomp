//! # ssx3-game-misc
//!
//! SSX 3's misc and small leftover functions as typed native Rust (`docs/plans/single-loop.md`,
//! the game areas). Each unit lists its replacements in `TYPED` (address, register adapter, name);
//! `ssx3-game` installs them over the register-level bodies.

// The generated EE code.
#[cfg(feature = "ee-threads")]
extern crate ssx3_ee_threads as ssx3_ee;

#[cfg(test)]
pub use ssx3_game_base::difftest;
pub use ssx3_game_base::{abi, call, events, guest, ps2f};

use ssx3_ee_rt::funcs::GuestFn;

pub mod animmodel;
pub mod animmodel_2;
pub mod crt0;
pub mod gcc;
pub mod hashvalue;
pub mod md5;
pub mod md5_2;
pub mod md5_3;
pub mod misc;
pub mod misc_10;
pub mod misc_11;
pub mod misc_12;
pub mod misc_13;
pub mod misc_14;
pub mod misc_15;
pub mod misc_16;
pub mod misc_17;
pub mod misc_18;
pub mod misc_19;
pub mod misc_2;
pub mod misc_20;
pub mod misc_21;
pub mod misc_22;
pub mod misc_3;
pub mod misc_4;
pub mod misc_5;
pub mod misc_6;
pub mod misc_7;
pub mod misc_8;
pub mod misc_9;
pub mod movieplayer;
pub mod movieplayer_2;
pub mod wscriptman;

/// Every replacement of this crate: (address, function, name).
pub fn typed() -> Vec<(u32, GuestFn, &'static str)> {
    [
        misc::TYPED,
        misc_2::TYPED,
        misc_3::TYPED,
        misc_4::TYPED,
        misc_5::TYPED,
        misc_6::TYPED,
        misc_7::TYPED,
        misc_8::TYPED,
        misc_9::TYPED,
        misc_10::TYPED,
        misc_11::TYPED,
        misc_12::TYPED,
        misc_13::TYPED,
        misc_14::TYPED,
        misc_15::TYPED,
        misc_16::TYPED,
        misc_17::TYPED,
        misc_18::TYPED,
        misc_19::TYPED,
        misc_20::TYPED,
        misc_21::TYPED,
        misc_22::TYPED,
        animmodel::TYPED,
        animmodel_2::TYPED,
        hashvalue::TYPED,
        gcc::TYPED,
        md5::TYPED,
        md5_2::TYPED,
        md5_3::TYPED,
        movieplayer::TYPED,
        movieplayer_2::TYPED,
        crt0::TYPED,
        wscriptman::TYPED,
    ]
    .concat()
}

ssx3_game_base::test_ports!();
