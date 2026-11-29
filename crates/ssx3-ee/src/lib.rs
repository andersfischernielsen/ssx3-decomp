//! The EE function table, override slots and generated bodies.
//!
//! By default a skeleton made by `build.rs` from `generated/ee-symbols.tsv`:
//! every function has its slot, and every generated body panics, so a build
//! (or a game run) that reaches one is a function without a hand-written port.
//! With the `ee-reference` feature, the real translated code in `generated/ee`
//! (not in git: it is the game's code) takes its place, for the differential
//! tests and `SSX3_SHADOW`.
#![allow(non_snake_case, non_upper_case_globals)]

include!(concat!(env!("OUT_DIR"), "/ee.rs"));
