//! `lightman_5` (render), native (`docs/plans/single-loop.md`, cluster n25, list
//! `list-n25-render-lightman-5`): the two whole-texture swizzlers.
//!
//! Both stay legacy under Rule 4 (private guest-stack scratch written by legacy callees and
//! consumed across calls by other legacy callees); nothing is installed in `TYPED`.
//!
//! - `TexMan_SwizzleT4` (0x0038fed0): legacy `memset` (0x00416210) clears the 0x2000-byte tile
//!   buffer at `frame+0x0000..0x1fff` and the 0x2000-byte output buffer at
//!   `frame+0x2000..0x3fff`; legacy `0x0041605c` fills the tile rows; the tile pointer is passed
//!   to legacy `TexMan_SwizzleT4Page` (0x0038f9c0), which writes the output buffer; legacy
//!   `0x0041605c` then reads the output buffer row by row into the destination. Frontier:
//!   `frame+0x0000..0x3fff`.
//! - `TexMan_SwizzleT8` (0x00390198): the same two 0x2000-byte stack buffers (`bufA` at
//!   `frame+0x0000..0x1fff`, `bufB` at `frame+0x2000..0x3fff`) are cleared by legacy `memset`
//!   (0x00416210) and filled by legacy `0x0041605c`; `bufA` is passed to legacy
//!   `TexMan_SwizzleT8Page` (0x0038fc48), which writes `bufB`; legacy `0x0041605c` then reads
//!   `bufB` row by row into the destination. Frontier: `frame+0x0000..0x3fff`.

use ssx3_ee_rt::funcs::GuestFn;

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[];
