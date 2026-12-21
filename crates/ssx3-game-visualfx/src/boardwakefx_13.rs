//! `boardwakefx_13` (visual effects): the board-spray emitter-1 update from
//! `src/visualfx/boardwakefx.cpp` (cluster n27, list `list-n27-visualfx-boardwakefx-13`).
//!
//! Held out of `TYPED` under Rule 4 (private guest-stack scratch written by a legacy callee
//! and passed on to another callee across calls; the old register-level body stays in
//! `ssx3-game`):
//!
//! - `cDynamicSprayFX_UpdateEmitter1` (0x002e02b8): in its carve/spray loop the body copies
//!   `fx->pos` into `frame+0x40..0x4f`, calls `cDynamicSprayFX_AddRandomVelocity`
//!   (0x002de398, return `0x002e087c`) with `a1 = frame+0x40`, which writes the 16-byte
//!   position vector there, and the same pointer is passed as the position (`a1`) to
//!   `DynamicEmitter_SpawnAt` (0x003717c0, return `0x002e0e2c`) for each emitter. Frontier:
//!   the AddRandomVelocity-written 16-byte position vector at `frame+0x40..frame+0x4f`.

use ssx3_ee_rt::funcs::GuestFn;

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[];
