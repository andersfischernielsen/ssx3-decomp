//! `misc` (misc): held entries (Rule 4, callee-written guest-stack scratch read back).
//!
//! - `LensFX_UpdateSunPosition` (0x002f4db8): the camera-interface virtual slot `+0x2e0`
//!   (`call_ptr` at `0x002f_5060`) writes the 16-byte projected screen point through `a0 = sp+0x20`;
//!   the body reads it back into `fx+0x1f0..0x1ff` and `fx+0x24`. `Math_SinCos` (0x0031be50)
//!   also writes its four out-floats at `sp+0x40..0x4f`, read back for the direction vector.
//!   Frontier: `frame+0x20..frame+0x2f` and `frame+0x40..frame+0x4f`.
//! - `HUD_DrawMeterBar` (0x0021d1a0): the HUD getters `HUD_GetElemPos` (0x001e91f8),
//!   `HUD_GetElemSize` (0x001e9220), `HUD_GetElemScale` (0x001e9290) write `pos` at
//!   `frame+0x00..0x07`, `size` at `frame+0x20..0x27` and `scale` at `frame+0x30..0x37`;
//!   `HUD_AlignElemPos` (0x001f10f8) writes `drawPos` at `frame+0x10..0x17`. The body reads them
//!   back, scales/overwrites `size` and `scale`, and passes `pos`/`size`/`drawPos` on.
//!   Frontier: `frame+0x00..frame+0x07`, `frame+0x10..frame+0x17`, `frame+0x20..frame+0x27`
//!   and `frame+0x30..frame+0x37`.

use ssx3_ee_rt::funcs::GuestFn;

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[];
