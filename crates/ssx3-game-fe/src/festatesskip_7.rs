//! n19 writer 7: `cOVStateHUD1P_Render` (0x1ec3f8, `onRender2D`) — LEFT LEGACY.
//!
//! The 19.7 KB one-/two-player race HUD draw is left in the old register-level body
//! (`crates/ssx3-game/src/game/fe/ovstatehud.rs:904`, 8545 lines; generated twin
//! `target/gate/native/n19/festatesskip_7/twin.rs`, 6979 lines) with its exact rule-4
//! frontier; see `target/gate/native/n19/festatesskip_7/report.txt` and `candidates.json`.
//!
//! The body calls the register-level HUD element getters/aligner 85 times
//! (`HUD_GetElemPos` x18, `HUD_GetElemSize` x12, `HUD_GetElemScale` x15, `HUD_GetElemColor`
//! x25, `HUD_AlignElemPos` x15), which write their out-vectors into the body's private stack
//! frame; the body then reads those vectors back (and modifies and hands them on by pointer to
//! the draw calls). That is callee-written stack scratch read back (n19 writer-notes rule 4).
//! The installed hand ports of the getters live in `crates/ssx3-game/src/ui.rs`
//! (`hud_get_elem_pos`/`size`/`scale`/`color`, `hud_align_elem_pos`), which this crate cannot
//! call: `ssx3-game` depends on `ssx3-game-fe`, not the reverse, and those ports are not typed
//! owners anyway (`HUD_GetElemPos` also applies the widescreen edge slide). They stay legacy
//! until typed HUD element getter/aligner owners reachable from `ssx3-game-fe` exist.
//!
//! In addition the body is 8545 old-body lines over 397 `pc` labels with 212 call sites
//! (194 table callees and 18 direct/virtual `call_ptr` sites) and no fixture in n17/n19
//! bounds its 533 branches. The earlier writer's partial lift (`part1.rs`..`part5.rs` and
//! `lifted.txt` in the scratch folder) covered only 15 of the 26 item arms and omitted the
//! whole after-items block (0x1efad4..0x1f07b0) and the message tail (0x1f07ec..0x1f1068),
//! and its `font_setup` reversed the font shadow-colour/offset copies of 0x1ec9f0..0x1ecab0;
//! it was withdrawn rather than completed without a bounded boundary fixture.
//!
//! n43 update: the getter blockers are gone (owned `hud_elements::elem_*_value`,
//! `align_elem_position_value`, `text_draw::measure_text_value`, owned `printf`/`wprintf`), but the
//! function stays HELD. Remaining frontier (counted from the old body, 8542 lines):
//! - there is no C++ for `onRender2D` (`ovstatehud.cpp` has only `INCLUDE_ASM`) and no Ghidra
//!   pseudo-C, so the structure (26 item arms, the after-items block 0x1efad4..0x1f07b0, the message
//!   tail 0x1f07ec..0x1f1068) can only be recovered from the 386 PS2-float operations of the old body;
//! - about 90 draw calls (`HUD_DrawTextElem` x22, `HUD_DrawSprite` x15, `HUD_DrawTextLerp` x6,
//!   `FE_FormatMoney` x7, `HUD_DrawMeterBar`, `HUD_DrawPositionPanel`, `HUD_DrawStretchedPanel`,
//!   `HUD_DrawPipMeter`, `HUD_DrawTime*`, `cOVStateHUD1P_Draw*`, ...) are still register-level and take
//!   colour/position/size vectors by pointer that the body builds and modifies in its 0x470-byte frame
//!   (no owned value-taking core exists for any of them);
//! - 14 virtual calls, `BEI_GetInstance/GetInterface`, `Font_FindLineBreak`, `TrickBuildName`,
//!   `WScriptMan_GetHudTargetHeight`, `HUD_AlignX/Y`, `HUD_GetElemColorRotated` have no owned result;
//! - no fixture bounds its 533 branches (HUD modes x rider states x message states x race types).
//! A blind rewrite without a compiler and fixtures would be unverifiable, so none is authored.
//!
//! No typed body is installed here. `TYPED` is empty on purpose and no adapter is authored.

use ssx3_ee_rt::funcs::GuestFn;

/// Nothing is installed yet: the assigned entry remains legacy (reason and frontier in
/// `target/gate/native/n19/festatesskip_7/report.txt` and `candidates.json`).
pub const TYPED: &[(u32, GuestFn, &'static str)] = &[];

/// Authored adapters: none (the entry is left legacy).
#[cfg(test)]
pub const CANDIDATES: &[(u32, GuestFn, &str)] = &[];
