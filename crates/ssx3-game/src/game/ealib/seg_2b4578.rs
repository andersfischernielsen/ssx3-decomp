//! `src/ealib/seg_2b4578.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use ssx3_ee_rt::funcs::GuestFn;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// Streaming / sound DSP.

/// The sound block (`0x510000 - 0x5718`) holding the tick callback table.
#[allow(dead_code)]
pub(crate) const MIDI_BLOCK: u32 = 0x0050_a8e8;

#[cfg(test)]
pub(crate) mod tests {

    // ------------------------------------------------------------ fake callees
}
