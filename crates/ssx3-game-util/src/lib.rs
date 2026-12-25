//! # ssx3-game-util
//!
//! SSX 3's utilities (`src/util`: lists, locale, menus, object interface, state machines) as typed native Rust (`docs/plans/single-loop.md`, the game areas). Each unit
//! lists its replacements in `TYPED` (address, register adapter, name); `ssx3-game` installs
//! them over the register-level bodies.

// The generated EE code.
#[cfg(feature = "ee-threads")]
extern crate ssx3_ee_threads as ssx3_ee;

#[cfg(test)]
pub use ssx3_game_base::difftest;
pub use ssx3_game_base::{abi, call, events, guest, ps2f};

use ssx3_ee_rt::funcs::GuestFn;

pub mod fractal_noise;
pub mod list;
pub mod list_node;
pub mod locale;
pub mod math_arc;
pub mod math_sincos;
pub mod menu;
pub mod menu_10;
pub mod menu_11;
pub mod menu_8;
pub mod menu_9;
pub mod menu_state;
pub mod objectinterface;
pub mod statemachine;
pub mod value_noise;
pub mod vu_cache;

/// Every replacement of this crate: (address, function, name).
pub fn typed() -> Vec<(u32, GuestFn, &'static str)> {
    [
        fractal_noise::TYPED,
        list::TYPED,
        list_node::TYPED,
        locale::TYPED,
        math_arc::TYPED,
        math_sincos::TYPED,
        menu::TYPED,
        menu_state::TYPED,
        objectinterface::TYPED,
        statemachine::TYPED,
        menu_8::TYPED,
        menu_9::TYPED,
        menu_10::TYPED,
        menu_11::TYPED,
        value_noise::TYPED,
        vu_cache::TYPED,
    ]
    .concat()
}

ssx3_game_base::test_ports!();
