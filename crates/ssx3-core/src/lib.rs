//! # ssx3-core
//!
//! Machine model for the PlayStation 2 "Emotion Engine" (R5900) as used by
//! **SSX 3 (USA)**, serial `SLUS_207.72`.
//!
//! The constants and segment layout in [`memory_map`] are transcribed from the
//! Ghidra program imported from `orig/SLUS_207.72` (language
//! `r5900:LE:32:default`, image base `0x00100000`, entry `0x00100008`).
//!
//! Few dependencies, so it can be reused by the recompiler, the runtime, the
//! tools and tests alike.

pub mod config;
pub mod detmath;
pub mod devices;
pub mod elf;
pub mod gs;
pub mod hash;
pub mod icon;
pub mod input_wait;
pub mod iso;
pub mod memory;
pub mod memory_map;
pub mod pack;
pub mod platform_paths;
pub mod png;
pub mod refused;
pub mod session;
pub mod sha256;
pub mod syscall;
pub mod view;

pub use devices::Devices;
pub use elf::Elf;
pub use memory::Memory;
