//! `tagsunk_14` (dirtysock): the LobbyMan message and game-start handlers, native
//! (cluster n21, list `list-n21-dirtysock-tagsunk-14`).
//!
//! Both functions are held out of `TYPED` under Rule 4: their private guest-stack frames hold
//! out-records written by legacy callees and then read back by typed code or passed across
//! calls. The old register-level bodies stay installed in `ssx3-game`; no typed bodies or
//! boundary tests are installed here. Exact frontier:
//!
//! - `LobbyMan_OnMessage` (0x00259b10): its `0x430`-byte frame holds five legacy-written
//!   regions:
//!   - `sp+0x40..0x13f` (0x100 bytes): sender name, written by legacy `TagFieldGetString`
//!     (0x003ed378), then passed across `LobbyMan_CancelChallenge`, `LobbyMan_ChalRequestHost`,
//!     `LobbyMan_ChalRequestJoin`, `LobbyMan_PostChatEvent`, `BuddyMan_OnChallengeReceived` and
//!     `strcmp` (0x004165a8).
//!   - `sp+0x140..0x23f` (0x100 bytes): text, written by legacy `TagFieldGetStringUnescaped`
//!     (0x00259310), then passed to `LobbyMan_PostChatEvent` and lent as the `C_BxString`
//!     source to `C_BxString_ctor_cstr` (0x003182d8) / `C_BxString_op_plus_str_cstr`
//!     (0x00318630) / `C_BxString_dtor` (0x00318260).
//!   - `sp+0x240..0x33f` (0x100 bytes): parsed command line, written by legacy `sscanf`
//!     (0x004178b0), then passed to `strcmp` for the `lockChal`/`decline`/`ignore`/`badversion`/
//!     `abortChal` dispatch and to the `C_BxString` temporary in the `cast` path.
//!   - `sp+0x340..0x38f`: parsed version tag, written by legacy `sscanf` (0x004178b0), then
//!     passed to `strcmp` against `cCommSystem_GetVersionTag`.
//!   - `sp+0x3a0..0x3cf`: twelve parsed ints, written by legacy `sscanf` through its out-pointers
//!     (`a2` = `sp+0x240`, `a3`/`t0`..`t3` and `sp+0x0`..`sp+0x38` = `sp+0x3a0`..`sp+0x3cc`), then
//!     read back by typed `lw` at `sp+0x3ac`..`sp+0x3cc` (and `sp+0x3bc` in the inlined buddy
//!     manager getter) and passed to `BuddyMan_OnChallengeReceived`.
//!   Frontier: the `sscanf` out-record set `sp+0x240`, `sp+0x340`, `sp+0x3a0..0x3cf` and the
//!   legacy tag-string buffers `sp+0x40`, `sp+0x140` across calls.
//!
//! - `LobbyMan_OnGameStart` (0x0025a1d0): its `0x6d0`-byte frame holds six `0x100`-byte tag
//!   strings written by legacy `TagFieldGetString` (0x003ed378): NAME at `sp+0`, SELF at
//!   `sp+0x100`, HOST at `sp+0x200`, OPPO at `sp+0x300`, AUTH at `sp+0x400`, P1 text at
//!   `sp+0x500`. They are passed across calls to legacy `C_BxString_AssignCstr` (0x003184e8),
//!   `strcmp` (0x004165a8), `strlen` (0x00416810), `LobbyMan_LookupPeerAddr` (0x0025a730), and
//!   the SELF-buffer address stored at `sp+0x620` is read back by typed code and passed to
//!   `strcmp`. Frontier: the six legacy-written tag-string buffers `sp+0`..`sp+0x5ff` and the
//!   `sp+0x620` pointer slot read back for the SELF/HOST comparison.
//!
//! No other function is in this list. `TYPED` is empty because neither function may be
//! installed under Rule 4. Kernel services: none in either old body.

use ssx3_ee_rt::funcs::GuestFn;

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[];
