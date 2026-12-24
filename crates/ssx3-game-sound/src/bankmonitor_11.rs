//! `bankmonitor_11` (sound system, bank manager/monitor, audio and stream states), native
//! (`docs/plans/single-loop.md`, cluster n20, list `list-n20-sound-bankmonitor-11`). Its one
//! function, `MusicPlayer_ctor` (0x002b28c0), is in [`crate::music_config`].

use ssx3_ee_rt::funcs::GuestFn;

/// The replacements of this unit: (address, adapter, name). None is left.
pub const TYPED: &[(u32, GuestFn, &str)] = &[];
