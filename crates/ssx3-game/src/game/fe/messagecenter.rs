//! `src/fe/messagecenter.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).


use ssx3_ee_rt::funcs::GuestFn;


/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// Callees (the generated crate's readable aliases, which dispatch through
// their override slot exactly as the generated `jal`/`call_indirect` does).

pub(crate) mod callee {}

// ---------------------------------------------------------------------------
// Money / cash text hooks: format the value and hand the string to a text.

// ---------------------------------------------------------------------------
// `cFEStateRequestLine_SortSongList` (0x197ad8): stable-partition the song
// list by the selection mask into `list`: first the selected indices, then
// the unselected ones.

// ---------------------------------------------------------------------------
// Front end: request line.

// ---------------------------------------------------------------------------
// Request line: song count / slot icons.

#[cfg(test)]
pub(crate) mod tests {







    // The request line object (`cFEStateRequestLine`) and what it points at.

    // Fakes are active only while this word of the machine's RAM holds the magic.

    // Offsets in the request line.




}
