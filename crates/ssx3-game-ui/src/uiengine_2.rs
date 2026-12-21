//! `uiengine_2` (ui), native list `list-n28-ui-uiengine-2`.
//!
//! Nothing is installed from this list. `UIIcon_Render` is held under Rule 4 (private
//! guest-stack scratch written by legacy callees and read back/passed on across calls; the old
//! register-level body stays in `ssx3-game`).
//!
//! Held out of `TYPED`:
//!
//! - `UIIcon_Render` (0x00398a78): its `0x2a0`-byte frame holds the 12-byte size vector at
//!   `frame+0xd0..frame+0xdb` written through the `a1` pointer by the icon's virtual size getter
//!   (vtable slot `+0xa0`, delta `+0xa0`/method `+0xa4`, e.g. `UIObject_GetVec3At60`
//!   0x003a_4c90), read back to scale it and then passed as `a2` to `UIObject_ApplyAlignment`
//!   (0x0039_feb8); that call rewrites the aligned position at `frame+0xc0..frame+0xc7`, read
//!   back for the corner transforms. `UIIcon_SwapWords` (0x0039_8a60) rewrites the vertex uvs
//!   at `frame+0x00..0x07`, `frame+0x30..0x37`, `frame+0x60..0x67` and `frame+0x90..0x97`, read
//!   back by the quarter-turn loop, and the three `Math_SinCos` (0x0031_be50) calls write their
//!   sin/cos pairs at `frame+0x1f0..frame+0x207`, read back by the rotation matrix multiply.
//!   Frontier: `frame+0x00..0x07`, `frame+0x30..0x37`, `frame+0x60..0x67`,
//!   `frame+0x90..frame+0x97`, `frame+0xc0..frame+0xc7`, `frame+0xd0..frame+0xdb`, and
//!   `frame+0x1f0..frame+0x207`.
//!
//! Kernel services: none.

use ssx3_ee_rt::funcs::GuestFn;

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[];
