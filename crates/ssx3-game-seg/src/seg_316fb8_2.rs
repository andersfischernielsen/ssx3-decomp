//! `seg_316fb8_2` (segment loader): `__svfscanf` (0x00417ab8).
//!
//! Held out of `TYPED` under Rule 4 (callee-written private guest-stack scratch read back by the
//! body); the old register-level body stays installed in `ssx3-game`
//! (`crates/ssx3-game/src/game/seg/seg_316fb8.rs`).
//!
//! The old body's `0x320`-byte guest frame holds scratch written by legacy callees that is read
//! back or forwarded across calls:
//! - legacy `__sccl` (0x004185d0) writes the 256-byte `[` class table at `frame+0x00..frame+0xff`,
//!   which `CT_CCL` reads for every input byte (`frame + byte`).
//! - legacy `_mbtowc_r` (0x00418958) writes the decoded format wide character `wc` at
//!   `frame+0x260..frame+0x261` (read by the directive loop) and updates the multibyte state at
//!   `frame+0x264..frame+0x267` (passed back to subsequent `_mbtowc_r` calls).
//!
//! Exact frontier: `frame+0x00..frame+0xff` and `frame+0x260..frame+0x267`.
//!
//! Not part of the frontier: the number buffer `frame+0x100..frame+0x25f` is filled by the body
//! itself and lent to a single `strtol`/`strtoul`/`atof` call each time; `__srefill`, `fread`
//! and `ungetc` mutate the guest `FILE` object (guest state kept at its real layout), and
//! `fread`'s destination is a caller output pointer taken from `va_list`.
//!
//! Module gate/magic for a future boundary test: `DATA+0x4660` / `0x5e31_0024`. No typed body,
//! adapter or boundary test is installed while the function is held.

use ssx3_ee_rt::funcs::GuestFn;

/// The replacements of this unit: (address, adapter, name).
///
/// `__svfscanf` (0x00417ab8) is held out under Rule 4; its old body stays installed.
pub const TYPED: &[(u32, GuestFn, &str)] = &[];
