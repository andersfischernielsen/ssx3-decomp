//! `beintecon_3` (be), native (`docs/plans/single-loop.md`, cluster n23, list
//! `list-n23-be-beintecon-3`).
//!
//! Held out of `TYPED` under Rule 4 (`ssx3-game` keeps the old body):
//! - `BE_EnsureDefaultBoltsEquipped` (0x001521f0): its `0x840`-byte private guest-stack out-array
//!   `list[528]` at the old frame base (`frame+0`) is written by the legacy callee
//!   `Bolts_CollectChildren` (0x0014d608) and read back by the function's own loop
//!   (`list[j]->id` at `+4` and `list[j]->flags` at `+0x34`). The callee-written scratch is not a
//!   typed value. Frontier: the `0x840`-byte out-array at `frame+0..frame+0x83f` (old frame size
//!   `0x8b0`, saved registers at `frame+0x840..frame+0x8af`).

use ssx3_ee_rt::funcs::GuestFn;

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[];
