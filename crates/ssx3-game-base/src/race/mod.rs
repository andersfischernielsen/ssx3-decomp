//! The race objects as typed state (`docs/plans/typed-state.md`): the game module, the AI race
//! manager and the cameras are Rust structs kept by the machine ([`ssx3_ee_rt::Cpu::object`]),
//! their guest blocks only handles until a view writes them back (the RAM dump, a free, a test
//! run, the renderer's snapshot).
//!
//! Every crate reaches them here, so the types live below the area crates. Offsets are the old
//! guest layout (`docs/investigation/structs/`, C++ `cGame`, `cAI`, `cCamera`); a range another
//! typed object owns (an embedded sub-object with its own methods) is a `skip` range.

pub mod ai;
pub mod camera;
pub mod game_module;
pub mod rider;

pub use ai::{Ai, ai_table_word};
pub use camera::{CameraBase, ChaseAlgorithm, GameCamera, camera_base, read_camera_base};
pub use game_module::GameModule;
pub use rider::{Rider, lend_rider, read_rider, with_rider};
