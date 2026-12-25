//! # ssx3-game-bx
//!
//! SSX 3's BX library as typed native Rust (`docs/plans/single-loop.md`, the game areas). Each unit
//! lists its replacements in `TYPED` (address, register adapter, name); `ssx3-game` installs
//! them over the register-level bodies.

// The generated EE code.
#[cfg(feature = "ee-threads")]
extern crate ssx3_ee_threads as ssx3_ee;

#[cfg(test)]
pub use ssx3_game_base::difftest;
pub use ssx3_game_base::{abi, call, events, guest, ps2f, waits};

use ssx3_ee_rt::funcs::GuestFn;

pub mod appman;
pub mod bigfile;
pub mod blockman;
pub mod bxrandom;
pub mod bxstring;
pub mod bxstring_2;
pub mod bxstringctor;
pub mod bxstringctor_2;
pub mod bxstringctor_3;
pub mod bxstringctor_4;
pub mod cubicspline;
pub mod cubicspline_2;
pub mod cubicspline_3;
pub mod cubicspline_4;
pub mod cubicspline_5;
pub mod cubicspline_6;
pub mod cubicspline_7;
pub mod cubicspline_8;
pub mod execman;
pub mod matrix_math;
pub mod memblockman;
pub mod memblockman_2;
pub mod ps2main;
pub mod random_state;
pub mod seg_1ba100;

/// Every replacement of this crate: (address, function, name).
pub fn typed() -> Vec<(u32, GuestFn, &'static str)> {
    [
        appman::TYPED,
        bigfile::TYPED,
        blockman::TYPED,
        bxrandom::TYPED,
        bxstring::TYPED,
        bxstring_2::TYPED,
        bxstringctor::TYPED,
        bxstringctor_2::TYPED,
        bxstringctor_3::TYPED,
        bxstringctor_4::TYPED,
        cubicspline::TYPED,
        cubicspline_2::TYPED,
        cubicspline_3::TYPED,
        cubicspline_4::TYPED,
        cubicspline_5::TYPED,
        cubicspline_6::TYPED,
        cubicspline_7::TYPED,
        cubicspline_8::TYPED,
        execman::TYPED,
        matrix_math::TYPED,
        memblockman::TYPED,
        memblockman_2::TYPED,
        ps2main::TYPED,
        random_state::TYPED,
        seg_1ba100::TYPED,
    ]
    .concat()
}

ssx3_game_base::test_ports!();
