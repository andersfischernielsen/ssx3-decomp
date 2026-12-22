//! `ssxapp_7` (main): `GameModule_Render` (`cGame::render`, 0x0022b008).
//!
//! **Held out of `TYPED` under Rule 4**; the old register-level body stays installed in
//! `ssx3-game` and this unit installs nothing. Its old `0x83e0`-byte frame carries three
//! legacy-callee-written regions that the body reads back or passes across calls:
//!
//! - `frame+0x20..frame+0x5f` (0x40 bytes): the `sMat_22B008` returned by the graphics vtable
//!   slot 43 (`vt+0x158` delta / `vt+0x15c` method) through the hidden out-pointer
//!   `A0 = frame+0x20` (stored earlier at `frame+0x8318`). The body then reads those four rows
//!   (`lqc2` at `frame+0x20/+0x30/+0x40/+0x50`) and copies them to `frame+0x60..0x9f`.
//! - `frame+0x60..frame+0x9f` (0x40 bytes): the `sMat_22B008` written in place by legacy
//!   `Mat4_Inverse` (0x0031b6c8) with `A0 = frame+0x60`; the body reads the inverted rows back
//!   (`lq` at `frame+0x60/+0x70/+0x80/+0x90`) and uses them to build the view box at
//!   `frame+0..0x1f` in VU0.
//! - `frame+0x140..frame+0x830f` (0x81d0 bytes): the `sWorld_22B008` passed as `A0 = frame+0x140`
//!   to legacy `Nash_GatherVisible` (0x0022add8), which fills it, and then passed on as the
//!   world pointer across calls to `GameModule_RenderModels` (0x0022c078),
//!   `GameModule_RenderFogParticles` (`cGame_renderFogVolumes`, 0x0022c708),
//!   `GameModule_RenderLensFlares` (`cGame_renderLightHalos`, 0x0022c790) and
//!   `GameModule_RenderBezierPatches` (0x0022c620) for each view.
//!
//! Exact frontier: `frame+0x20..frame+0x5f`, `frame+0x60..frame+0x9f` and
//! `frame+0x140..frame+0x830f` (frame = old `sp` after the `0x83e0`-byte allocation). The
//! `sBox_22B008` at `frame+0..0x1f` is typed-filled and lent only once to `Nash_GatherVisible`
//! (an accepted bridge); `frame+0xa0..frame+0x13f` (VU0 row/corner/scale scratch) and
//! `frame+0x8310..frame+0x831b` (render-state masks and the hidden out-pointer) are private
//! typed scratch, not part of the frontier. No typed body or boundary test is installed here.
//!
//! n43 status: still held. `Mat4_Inverse` now has an owned core
//! (`ssx3_game_bx::matrix_math::mat4_inverse_value`, rows in, rows out), so the `frame+0x60`
//! matrix is no longer a blocker by itself. What is left: (1) the graphics view matrix from the
//! slot-43 virtual (`frame+0x20`, hidden out pointer; needs an owned `_value` core of its
//! implementers in the graphics area), and (2) the 0x81d0-byte `sWorld` that the still
//! register-level `Nash_GatherVisible` (`ssxapp_2.rs`, itself held) fills and that is then
//! passed across calls to the four typed render passes (`render_passes.rs`, `game.rs`), which
//! take it as a guest pointer. Typing `Nash_GatherVisible` with an owned `sWorld` and giving
//! the four passes a Rust-side world is the prerequisite; this function follows.
//!
//! Kernel services: none. Not installed in `TYPED`.

use ssx3_ee_rt::funcs::GuestFn;

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[];
