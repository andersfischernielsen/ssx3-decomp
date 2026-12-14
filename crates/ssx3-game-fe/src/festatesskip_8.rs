//! n19 writer 8: `cOVStateHUD1P_Update` (0x1ea930) and `cOVStateHUD1P_DrawProgressMeter`
//! (0x20eda0): the two remaining `cOVStateHUD1P` functions the n17 and n18 writers left legacy.
//!
//! Both entries stay legacy with their exact rule-4 frontiers; see
//! `target/gate/native/n19/festatesskip_8/report.txt` and `candidates.json`:
//!
//! - `cOVStateHUD1P_Update` reads back the out-vectors of two `HUD_GetElemScale` (0x1e9290)
//!   calls from its private stack frame (sp+0x10 and sp+0) and uses them to scale both HUD
//!   fonts and their shadow offsets; the installed getter port lives in
//!   `crates/ssx3-game/src/ui.rs`, which this crate cannot call. The body is also 6336 MIPS
//!   bytes / 3062 twin lines with 47 call sites and 140 labelled blocks over rate-following
//!   float state machines.
//! - `cOVStateHUD1P_DrawProgressMeter` calls `sprintf` (0x417828, format "%d%%" at 0x4a2690)
//!   to write its label into a private stack buffer (sp+0xc0) and then hands that buffer to
//!   `Font_DrawTextCentered` (0x392908): callee-written scratch that holds state across calls.
//!   The body is 3488 MIPS bytes / 1286 twin lines with 12 call sites and 42 labelled blocks
//!   of float geometry and renderer virtual calls.
//!
//! No typed body is installed here. `TYPED` is empty on purpose.

use ssx3_ee_rt::funcs::GuestFn;

/// Nothing is installed yet: both assigned entries remain legacy (reasons in
/// `target/gate/native/n19/festatesskip_8/report.txt`).
pub const TYPED: &[(u32, GuestFn, &'static str)] = &[];
