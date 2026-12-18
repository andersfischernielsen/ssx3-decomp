//! `particle_32` (render).
//!
//! Held out of `TYPED` under Rule 4 (private guest-stack scratch written by a legacy callee and
//! read back / passed on across calls; the old register-level body stays in `ssx3-game`):
//!
//! - `cPS2GridMesh_Draw` (0x00385c10, alias `cPS2GridMesh_Render1`): stores the packet cursor
//!   returned by `SprStream_BeginBlock` (0x0038f460) in the old frame cell `frame+0xd0`, passes
//!   `t3 = frame+0xd0` to legacy `PS2GraphicsMan_EmitModelHeader` (0x0037e120, itself held under
//!   Rule 4), which updates the pointer through `pp = t3`. The body then reads the cell back
//!   three times after the call to write the DMA header words, advances it by `0x10` and writes
//!   it back, and passes the advanced pointer as `a1` to `SprStream_EndBlockAligned`
//!   (0x0038f668). Frontier: the 4-byte packet-cursor cell at `frame+0xd0..frame+0xd3`, between
//!   the `PS2GraphicsMan_EmitModelHeader` call and its uses. The body-filled matrix/scale quad
//!   buffers at `frame+0x00..frame+0xcf` are a one-call bridge to `EmitModelHeader`.

use ssx3_ee_rt::funcs::GuestFn;

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[];
