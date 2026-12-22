//! World cache streaming and animated objects.
//!
//! Its functions are typed Rust now: `view_streaming` in `ssx3-game-world`,
//! `anim_object_state` in `ssx3-game-intersect`, `root_rotation` in `ssx3-game-animation` and
//! `modifier_passes` in `ssx3-game-object`.

use ssx3_ee_rt::funcs::GuestFn;

/// Replacements in this package: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];
