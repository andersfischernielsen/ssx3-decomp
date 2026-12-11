//! # ssx3-game-fe
//!
//! SSX 3's front end as typed native Rust (`docs/plans/single-loop.md`, the game areas). Each unit
//! lists its replacements in `TYPED` (address, register adapter, name); `ssx3-game` installs
//! them over the register-level bodies.

// The generated EE code.
#[cfg(feature = "ee-threads")]
extern crate ssx3_ee_threads as ssx3_ee;

#[cfg(test)]
pub use ssx3_game_base::difftest;
pub use ssx3_game_base::{abi, call, events, guest, ps2f};

use ssx3_ee_rt::funcs::GuestFn;

pub mod all_in_one_fe;
pub mod feflowstate;
pub mod fereal_custom;
pub mod fereal_factory;
pub mod festatebonusmaterial;
pub mod festatecharequip;
pub mod festateload;
pub mod festateselectmp;
pub mod festatetransition;
pub mod module_boundaries;
pub mod ovstatemission;
pub mod ui_boundaries;

/// Every replacement of this crate: (address, function, name).
pub fn typed() -> Vec<(u32, GuestFn, &'static str)> {
    [
        all_in_one_fe::TYPED,
        feflowstate::TYPED,
        fereal_custom::TYPED,
        fereal_factory::TYPED,
        festatebonusmaterial::TYPED,
        festatecharequip::TYPED,
        festateload::TYPED,
        festateselectmp::TYPED,
        festatetransition::TYPED,
        module_boundaries::TYPED,
        ovstatemission::TYPED,
        ui_boundaries::TYPED,
    ]
    .concat()
}
