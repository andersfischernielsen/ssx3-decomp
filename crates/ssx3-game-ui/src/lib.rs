//! # ssx3-game-ui
//!
//! SSX 3's user interface as typed native Rust (`docs/plans/single-loop.md`, the game areas). Each unit
//! lists its replacements in `TYPED` (address, register adapter, name); `ssx3-game` installs
//! them over the register-level bodies.

// The generated EE code.
#[cfg(feature = "ee-threads")]
extern crate ssx3_ee_threads as ssx3_ee;

#[cfg(test)]
pub use ssx3_game_base::difftest;
pub use ssx3_game_base::{abi, call, events, guest, ps2f};

use ssx3_ee_rt::funcs::GuestFn;

pub mod engine_render;
pub mod focusman;
pub mod state_passes;
pub mod uianimation;
pub mod uiengine;
pub mod uiengine_2;
pub mod uiengine_3;
pub mod uiengine_4;
pub mod uilistbox;
pub mod uimenu;
pub mod uimenu_2;
pub mod uiscreen;
pub mod uiscreen_2;
pub mod uiscreen_3;
pub mod uistate;
pub mod uistatestack;
pub mod uitext;
pub mod uitext_2;
pub mod uitext_3;
pub mod uitext_4;
pub mod uitext_5;
pub mod uithing;
pub mod uivector;
pub mod uivector_2;
pub mod uivector_3;

/// Every replacement of this crate: (address, function, name).
pub fn typed() -> Vec<(u32, GuestFn, &'static str)> {
    [
        engine_render::TYPED,
        focusman::TYPED,
        state_passes::TYPED,
        uianimation::TYPED,
        uiengine::TYPED,
        uiengine_2::TYPED,
        uiengine_3::TYPED,
        uiengine_4::TYPED,
        uilistbox::TYPED,
        uimenu::TYPED,
        uimenu_2::TYPED,
        uiscreen::TYPED,
        uiscreen_2::TYPED,
        uiscreen_3::TYPED,
        uistate::TYPED,
        uistatestack::TYPED,
        uitext::TYPED,
        uitext_2::TYPED,
        uitext_3::TYPED,
        uitext_4::TYPED,
        uitext_5::TYPED,
        uithing::TYPED,
        uivector::TYPED,
        uivector_2::TYPED,
        uivector_3::TYPED,
    ]
    .concat()
}

ssx3_game_base::test_ports!();
