//! # ssx3-game-base
//!
//! What every hand-written unit builds on: arguments and results in the MIPS registers
//! ([`abi`]), guest memory through typed views ([`guest`]), PS2 float semantics ([`ps2f`]),
//! MMI ops ([`mmi`]), calls to other guest functions ([`call`]), event checks in loops
//! ([`events`]), waits that let time pass ([`waits`]) and, for tests, the differential and
//! boundary oracles ([`difftest`], feature `difftest`). Split out of `ssx3-game` so the units
//! can live in several crates.

// The generated EE code.
#[cfg(feature = "ee-threads")]
extern crate ssx3_ee_threads as ssx3_ee;

pub mod abi;
pub mod call;
#[cfg(feature = "difftest")]
pub mod difftest;
pub mod events;
pub mod guest;
pub mod mmi;
pub mod object_calls;
pub mod ps2f;
pub mod race;
pub mod tick;
pub mod waits;
