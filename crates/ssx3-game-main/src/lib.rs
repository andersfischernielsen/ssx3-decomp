//! # ssx3-game-main
//!
//! SSX 3's main loop and game modes as typed native Rust (`docs/plans/single-loop.md`, the game areas). Each unit
//! lists its replacements in `TYPED` (address, register adapter, name); `ssx3-game` installs
//! them over the register-level bodies.

// The generated EE code.
#[cfg(feature = "ee-threads")]
extern crate ssx3_ee_threads as ssx3_ee;

#[cfg(test)]
pub use ssx3_game_base::difftest;
pub use ssx3_game_base::{abi, call, events, guest, ps2f};

use ssx3_ee_rt::funcs::GuestFn;

pub mod all_in_one_main;
pub mod debugmenu;
pub mod debugmenu_10;
pub mod debugmenu_11;
pub mod debugmenu_12;
pub mod debugmenu_13;
pub mod debugmenu_14;
pub mod debugmenu_15;
pub mod debugmenu_2;
pub mod debugmenu_3;
pub mod debugmenu_4;
pub mod debugmenu_5;
pub mod debugmenu_6;
pub mod debugmenu_7;
pub mod debugmenu_8;
pub mod debugmenu_9;
pub mod fade_level;
pub mod game;
pub mod game_2;
pub mod game_3;
pub mod gameload;
pub mod gameload_2;
pub mod gameload_3;
pub mod gameload_4;
pub mod gameload_5;
pub mod gameload_6;
pub mod gamemode;
pub mod gamemode_2;
pub mod gamemode_3;
pub mod gamemode_4;
pub mod gamemode_5;
pub mod gamemode_6;
pub mod gamemode_7;
pub mod gamerender;
pub mod gamestate;
pub mod gamestate_2;
pub mod gamestate_3;
pub mod gamestate_4;
pub mod gamestate_5;
pub mod load_indicator;
pub mod loadscreens;
pub mod loadscreens_2;
pub mod loadscreens_prestart;
pub mod loadscreens_prestart_2;
pub mod module_requests;
pub mod nash_culling;
pub mod overlay_request;
pub mod racestate;
pub mod render_passes;
pub mod section_queue;
pub mod sectionman;
pub mod ssxapp;
pub mod ssxapp_2;
pub mod ssxapp_3;
pub mod ssxapp_4;
pub mod ssxapp_5;
pub mod ssxapp_6;
pub mod ssxapp_7;
pub mod ssxappdtor;
pub mod ssxappdtor_2;
pub mod ssxappdtor_3;
pub mod streampause;
pub mod view_cameras;

/// Every replacement of this crate: (address, function, name).
pub fn typed() -> Vec<(u32, GuestFn, &'static str)> {
    [
        all_in_one_main::TYPED,
        debugmenu::TYPED,
        debugmenu_2::TYPED,
        debugmenu_3::TYPED,
        debugmenu_4::TYPED,
        debugmenu_5::TYPED,
        debugmenu_6::TYPED,
        debugmenu_7::TYPED,
        debugmenu_8::TYPED,
        debugmenu_9::TYPED,
        debugmenu_10::TYPED,
        debugmenu_11::TYPED,
        debugmenu_12::TYPED,
        debugmenu_13::TYPED,
        debugmenu_14::TYPED,
        debugmenu_15::TYPED,
        fade_level::TYPED,
        game::TYPED,
        game_2::TYPED,
        game_3::TYPED,
        gameload::TYPED,
        gameload_2::TYPED,
        gameload_3::TYPED,
        gameload_4::TYPED,
        gameload_5::TYPED,
        gameload_6::TYPED,
        gamemode::TYPED,
        gamemode_2::TYPED,
        gamemode_3::TYPED,
        gamemode_4::TYPED,
        gamemode_5::TYPED,
        gamemode_6::TYPED,
        gamemode_7::TYPED,
        gamerender::TYPED,
        gamestate::TYPED,
        gamestate_2::TYPED,
        gamestate_3::TYPED,
        gamestate_4::TYPED,
        gamestate_5::TYPED,
        load_indicator::TYPED,
        loadscreens::TYPED,
        loadscreens_2::TYPED,
        loadscreens_prestart::TYPED,
        loadscreens_prestart_2::TYPED,
        module_requests::TYPED,
        overlay_request::TYPED,
        racestate::TYPED,
        render_passes::TYPED,
        section_queue::TYPED,
        sectionman::TYPED,
        ssxapp::TYPED,
        nash_culling::TYPED,
        ssxapp_2::TYPED,
        ssxapp_3::TYPED,
        ssxapp_4::TYPED,
        ssxapp_5::TYPED,
        ssxapp_6::TYPED,
        ssxapp_7::TYPED,
        ssxappdtor::TYPED,
        ssxappdtor_2::TYPED,
        ssxappdtor_3::TYPED,
        streampause::TYPED,
        view_cameras::TYPED,
    ]
    .concat()
}

ssx3_game_base::test_ports!();
