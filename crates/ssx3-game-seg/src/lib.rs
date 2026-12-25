//! # ssx3-game-seg
//!
//! SSX 3's segment loader as typed native Rust (`docs/plans/single-loop.md`, the game areas). Each unit
//! lists its replacements in `TYPED` (address, register adapter, name); `ssx3-game` installs
//! them over the register-level bodies.

// The generated EE code.
#[cfg(feature = "ee-threads")]
extern crate ssx3_ee_threads as ssx3_ee;

#[cfg(test)]
pub use ssx3_game_base::difftest;
pub use ssx3_game_base::{abi, call, events, guest, ps2f, waits};

use ssx3_ee_rt::funcs::GuestFn;

pub mod bounded_copy;
pub mod cubic_segment;
pub mod seg_14b10;
pub mod seg_156860;
pub mod seg_1d3510;
pub mod seg_1dcd10;
pub mod seg_1f1548;
pub mod seg_1fbe38;
pub mod seg_1fbe38_10;
pub mod seg_1fbe38_11;
pub mod seg_1fbe38_12;
pub mod seg_1fbe38_13;
pub mod seg_1fbe38_14;
pub mod seg_1fbe38_15;
pub mod seg_1fbe38_16;
pub mod seg_1fbe38_17;
pub mod seg_1fbe38_2;
pub mod seg_1fbe38_3;
pub mod seg_1fbe38_4;
pub mod seg_1fbe38_5;
pub mod seg_1fbe38_6;
pub mod seg_1fbe38_7;
pub mod seg_1fbe38_8;
pub mod seg_1fbe38_9;
pub mod seg_21e5a8;
pub mod seg_2fe810;
pub mod seg_2fe810_10;
pub mod seg_2fe810_11;
pub mod seg_2fe810_2;
pub mod seg_2fe810_3;
pub mod seg_2fe810_4;
pub mod seg_2fe810_5;
pub mod seg_2fe810_6;
pub mod seg_2fe810_7;
pub mod seg_2fe810_8;
pub mod seg_2fe810_9;
pub mod seg_316fb8;
pub mod seg_316fb8_2;
pub mod seg_316fb8_3;
pub mod seg_316fb8_4;
pub mod seg_3249a0;
pub mod seg_325220;

/// Every replacement of this crate: (address, function, name).
pub fn typed() -> Vec<(u32, GuestFn, &'static str)> {
    [
        bounded_copy::TYPED,
        cubic_segment::TYPED,
        seg_14b10::TYPED,
        seg_156860::TYPED,
        seg_1d3510::TYPED,
        seg_1dcd10::TYPED,
        seg_1f1548::TYPED,
        seg_1fbe38::TYPED,
        seg_1fbe38_2::TYPED,
        seg_1fbe38_3::TYPED,
        seg_1fbe38_4::TYPED,
        seg_1fbe38_5::TYPED,
        seg_1fbe38_6::TYPED,
        seg_1fbe38_7::TYPED,
        seg_1fbe38_8::TYPED,
        seg_1fbe38_9::TYPED,
        seg_1fbe38_10::TYPED,
        seg_1fbe38_11::TYPED,
        seg_1fbe38_12::TYPED,
        seg_1fbe38_13::TYPED,
        seg_1fbe38_14::TYPED,
        seg_1fbe38_15::TYPED,
        seg_1fbe38_16::TYPED,
        seg_1fbe38_17::TYPED,
        seg_21e5a8::TYPED,
        seg_2fe810::TYPED,
        seg_2fe810_2::TYPED,
        seg_2fe810_3::TYPED,
        seg_2fe810_4::TYPED,
        seg_2fe810_5::TYPED,
        seg_2fe810_6::TYPED,
        seg_2fe810_7::TYPED,
        seg_2fe810_8::TYPED,
        seg_2fe810_9::TYPED,
        seg_2fe810_10::TYPED,
        seg_2fe810_11::TYPED,
        seg_316fb8::TYPED,
        seg_316fb8_2::TYPED,
        seg_316fb8_3::TYPED,
        seg_316fb8_4::TYPED,
        seg_3249a0::TYPED,
        seg_325220::TYPED,
    ]
    .concat()
}

ssx3_game_base::test_ports!();
