//! `ssxapp_5` (main), native (`docs/plans/single-loop.md`, cluster n24, list
//! `list-n24-main-ssxapp-5`).
//!
//! Held out of `TYPED` under Rule 4 (private guest-stack scratch written by a callee and read
//! back by the body; the old register-level body stays in `ssx3-game`):
//!
//! - `InputMap_LoadFromFile` (0x00226b60): its `0x50`-byte frame holds the 12-byte
//!   `sParseBuf_5F48` parse buffer at `frame+0x00..frame+0x0b` (`size`, `cap`, `data`) and the
//!   `int size` out-word at `frame+0x10..frame+0x13`, both written by `InputPreproc_Run`
//!   (0x00325f48, called by address through its `a0`/`a2` pointers); the body then reads
//!   `size` back (`lw`) and passes it as `a2` to `cInputMap_loadMapFile` (0x00320db0).
//!   Frontier: `frame+0x00..frame+0x0b` and `frame+0x10..frame+0x13`.
//!
//! Kernel services: none. No function is converted in this unit.

use ssx3_ee_rt::funcs::GuestFn;

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[];
