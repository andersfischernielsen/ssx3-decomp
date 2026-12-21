//! `avalanche_4` (visualfx): `Avalanche_BakeNodeHistory` from `src/visualfx/avalanche.cpp`
//! (cluster n27, list `list-n27-visualfx-avalanche-4`).
//!
//! Held out of `TYPED` under Rule 4 (private guest-stack scratch written by callees and read
//! back or passed on across calls; the old register-level body stays in `ssx3-game`):
//!
//! - `Avalanche_BakeNodeHistory` (0x002d66a0, `tAvalancheNode_calculate` in the peak3 fork):
//!   its `0x3e0`-byte frame holds the rolling snowball simulation state and callee outputs:
//!   - `frame+0x20..frame+0x2f`: the 16-byte velocity vector, written in place through `a1`
//!     by `Avalanche_ClampVector` (0x002d64d8, returns `0x002d6968`, `0x002d6cac`,
//!     `0x002d74d4`, `0x002d7680`), read back and passed on to the next clamp call;
//!   - `frame+0x80..frame+0x8f` and `frame+0x90..frame+0x9f`: the 16-byte surface colour
//!     vectors `colA` and `colB`, written through `a1`/`a2` by
//!     `WorldPainter_SampleSurfaceColours` (0x002edb20, return `0x002d770c`), read back,
//!     blended and interpolated across the `Avalanche_PackClamped255x3` calls;
//!   - `frame+0xa0..frame+0x11f`: the 0x80-byte hit record, written through `a2` by
//!     `Nash_FindClosestObjectContact` (0x003378c0, return `0x002d699c`) and by 0x00336850
//!     (return `0x002d6e50`); its object (`+0x50`, `frame+0xf0`), triangle (`+0x54`,
//!     `frame+0xf4`), normal (`+0x10`, `frame+0xb0`), point (`+0x00`, `frame+0xa0`) and
//!     index (`+0x4c`, `frame+0xec`) and surface parameters (`+0x6c`/`+0x70`,
//!     `frame+0x10c`/`frame+0x110`) are read back across calls;
//!   - `frame+0x140..frame+0x1df`: the 0xa0-byte first sweep record, written through `a0` by
//!     the sweep constructor 0x0032fb48 (return `0x002d6988`) and passed as `a1` to
//!     0x003378c0;
//!   - `frame+0x220..frame+0x2bf`: the 0xa0-byte second sweep record, written through `a0`
//!     by 0x0032fb48 (return `0x002d6e3c`) and passed as `a1` to 0x00336850.
//!
//!   Frontier: the callee-written stack vectors and records at `frame+0x20..0x2f`,
//!   `frame+0x80..0x9f`, `frame+0xa0..0x11f`, `frame+0x140..0x1df` and
//!   `frame+0x220..0x2bf` (the position vector at `frame+0x30..0x3f` and the remaining
//!   stack vectors are typed-filled and only lent to the sweep calls).

use ssx3_ee_rt::funcs::GuestFn;

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[];
