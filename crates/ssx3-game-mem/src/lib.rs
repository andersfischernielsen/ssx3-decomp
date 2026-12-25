//! # ssx3-game-mem
//!
//! SSX 3's memory manager (`src/mem/memstd.cpp`: heaps, blocks, allocation) as typed native Rust (`docs/plans/single-loop.md`, the game areas). Each unit
//! lists its replacements in `TYPED` (address, register adapter, name); `ssx3-game` installs
//! them over the register-level bodies.

// The generated EE code.
#[cfg(feature = "ee-threads")]
extern crate ssx3_ee_threads as ssx3_ee;

#[cfg(test)]
pub use ssx3_game_base::difftest;
pub use ssx3_game_base::{abi, call, events, guest, ps2f, waits};

use ssx3_ee_rt::funcs::GuestFn;

pub mod allocate;
pub mod block_alloc;
pub mod delete;
pub mod memstd;
pub mod pool;

/// Every replacement of this crate: (address, function, name).
pub fn typed() -> Vec<(u32, GuestFn, &'static str)> {
    [
        allocate::TYPED,
        block_alloc::TYPED,
        delete::TYPED,
        memstd::TYPED,
        pool::TYPED,
    ]
    .concat()
}

ssx3_game_base::test_ports!();
