//! `particle_27` (render).
//!
//! Held out of `TYPED` under Rule 4 (private guest-stack scratch written by a legacy callee and
//! read back by the caller; the old register-level body stays in `ssx3-game`):
//!
//! - `PS2GraphicsMan_DrawModel` (0x0037e238): stores the packet cursor in the old frame cell
//!   `frame+0x140` and passes `t3 = frame+0x140` to legacy `PS2GraphicsMan_EmitModelHeader`
//!   (0x0037e120, itself held under Rule 4), which updates the pointer through `t3`. The body
//!   then reads the cell back at `frame+0x140` (0x37fd54, 0x37fd5c, 0x37fd68) to write the
//!   packet header, derives the packet pointer from it, and writes the advanced cursor back into
//!   the cell. Frontier: the 4-byte packet-cursor cell at `frame+0x140..frame+0x143`, between
//!   the `PS2GraphicsMan_EmitModelHeader` call and its uses.

use ssx3_ee_rt::funcs::GuestFn;

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[];
