//! Game state, lists, input and replay: ported to the typed crates of those
//! areas. One address remains for the code that is still here.

use ssx3_ee_rt::funcs::GuestFn;

/// Replacements in this package: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

/// The back end's race setup globals.
pub mod race_setup {
    use crate::guest::Addr;

    /// `int` index of the current track.
    pub const TRACK_INDEX: Addr = Addr(0x0053_5c08);
}
