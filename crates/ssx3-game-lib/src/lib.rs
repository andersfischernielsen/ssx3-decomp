//! # ssx3-game-lib
//!
//! SSX 3's remaining C runtime and PS2 library helpers as typed native Rust (`docs/plans/single-loop.md`, the game areas). Each unit
//! lists its replacements in `TYPED` (address, register adapter, name); `ssx3-game` installs
//! them over the register-level bodies.

// The generated EE code.
#[cfg(feature = "ee-threads")]
extern crate ssx3_ee_threads as ssx3_ee;

#[cfg(test)]
pub use ssx3_game_base::difftest;
pub use ssx3_game_base::{abi, call, events, guest, ps2f};

use ssx3_ee_rt::funcs::GuestFn;

pub mod gcc;
pub mod libc;
pub mod libc_2;
pub mod libc_3;
pub mod libc_4;
pub mod libc_5;
pub mod libc_6;
pub mod libc_7;
pub mod mc;
pub mod scf;

/// Every replacement of this crate: (address, function, name).
pub fn typed() -> Vec<(u32, GuestFn, &'static str)> {
    [
        gcc::TYPED,
        libc::TYPED,
        libc_2::TYPED,
        libc_3::TYPED,
        libc_4::TYPED,
        libc_5::TYPED,
        libc_6::TYPED,
        libc_7::TYPED,
        mc::TYPED,
        scf::TYPED,
    ]
    .concat()
}
