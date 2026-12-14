//! `src/fe/all_in_one_fe.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use ssx3_ee_rt::funcs::GuestFn;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// The `cOVState` screens below derive from the UI state base: its constructor
// at 0x39e2a0 and destructor at 0x39e390, both reached through the function
// table (`call_ptr`). Their vtables sit in the game image at 0x47xxxx (the
// `+8` word of each object). Offsets of the state fields: `+0x48` done
// transition, `+0x4c` allow pause menu, `+0x54` remove PDA, `+0x58` chat
// buffer (u16), `+0x98` overlay id, `+0x9c` ping start tick, `+0xa0` display
// aux info flag, `+0xc4` thread.

#[cfg(test)]
pub(crate) mod tests {}
