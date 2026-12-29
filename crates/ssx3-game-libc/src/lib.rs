//! # ssx3-game-libc
//!
//! The C library and EA memory leaves that code in every game area calls (`memset`, `strcmp`,
//! `strcpy`, `EA_MemSet`, `EA_MemCopy`, `EA_ShellSortPairs`) as typed native Rust. The crate sits
//! right above `ssx3-game-base`, so every area crate can call them directly. Each unit lists its
//! replacements in `TYPED` (address, register adapter, name); `ssx3-game` installs them over the
//! register-level bodies.

#[cfg(test)]
pub use ssx3_game_base::difftest;
pub use ssx3_game_base::{abi, call, events, guest, ps2f};

use ssx3_ee_rt::funcs::GuestFn;

pub mod mem;

/// Every replacement of this crate: (address, function, name).
pub fn typed() -> Vec<(u32, GuestFn, &'static str)> {
    [mem::TYPED].concat()
}

ssx3_game_base::test_ports!();
