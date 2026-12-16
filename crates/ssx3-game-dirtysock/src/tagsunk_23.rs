//! `tagsunk_23` (dirtysock), native (cluster n21, list
//! `list-n21-dirtysock-tagsunk-23`): `BuddyMan_ChangeRosterEntry` (0x261ef8) and
//! `BuddyMan_FindRosterEntryNoCase` (0x2624f8).
//!
//! `BuddyMan_ChangeRosterEntry` moves a roster entry between the buddy/blocked/temporary classes
//! through guest calls by address (`BuddyApi_Find`, `BuddyApi_Del`, `BuddyMan_HasChallenger`,
//! `BuddyMan_AddRosterEntry`, `BuddyMan_RemoveChallenger`). Its `err` output word is the caller's
//! pointer, written through the callees and read back at the same points. The one `AddRosterEntry`
//! retry call passes the old frame base as a throwaway `err` out-word that is never read again;
//! the typed body lends the same scratch frame word for that call. The caller's kind is compared
//! as the old body compares it (whole 64-bit register), and outgoing whole-register lanes are
//! forwarded intact.
//!
//! `BuddyMan_FindRosterEntryNoCase` walks the roster through `BuddyMan_GetRosterCount` and
//! `BuddyMan_GetRosterEntry`, comparing `*name` with each entry name through `strcasecmp`
//! (0x41aa88), with the old event check at loop head 0x262540. Its result is the matched index or
//! -1. It uses no stack scratch beyond the old body's `0x50` frame (replaced by a Rust value).
//!
//! Held out of `TYPED` under Rule 4 (private guest-stack scratch written by legacy callees and
//! then read back by typed code or passed across calls; the old register-level bodies stay
//! installed in `ssx3-game`):
//!
//! - `BuddyMan_OnMessageReceived` (0x00261a28): its `0x1230`-byte frame holds legacy-written
//!   tag buffers and out-records:
//!   - `sp+0x10d0..0x110f` (`USER`, 0x40 bytes): written by legacy `TagFieldGetString`
//!     (0x003ed378) at 0x261aac, then passed across `BuddyMan_IsBlocked` (0x002623b0),
//!     `BuddyMan_AddMessage` (0x00261cd0), `BuddyMan_CountMessagesFrom` (0x00262a08) and
//!     `strcmp` (0x004165a8).
//!   - `sp+0x800..0x10cf` (`SUBJ`, 0x8cf bytes): written by `TagFieldGetString` at 0x261af4;
//!     `sp+0..0x7ff` (`BODY`, 0x800 bytes): written by legacy `TagFieldGetStringUnescaped`
//!     (0x00259310) at 0x261b1c; legacy `strcat` (0x004162d0) at 0x261b28 appends `sp+0` to
//!     `sp+0x800`, and the joined text is passed to `BuddyMan_AddMessage`.
//!   - `sp+0x1180..0x1197` (six out-words): written by legacy `TagFieldGetDateYMDHMS`
//!     (0x003edd70) at 0x261b5c, then read back by typed `lw`s at 0x261b68..0x261b7c and passed
//!     to `sprintf` (0x00417828) at 0x261b84.
//!   - `sp+0x1110..0x114f` (date text): written by legacy `sprintf` and passed to
//!     `BuddyMan_AddMessage` (0x00261cd0) at 0x261b98.
//!   (The `TYPE` buffer at `sp+0x1150`, written by `TagFieldGetString` at 0x261a84, is never read
//!   again.) Frontier: `frame+0x0..0x7ff`, `frame+0x800..0x10cf`, `frame+0x10d0..0x110f`,
//!   `frame+0x1110..0x114f` and `frame+0x1180..0x1197`, plus the `sp+0x1150` tag string.
//!
//! - `BuddyMan_AddMessage` (0x00261cd0): its `0xd0`-byte frame's out-word at `sp+0x20` is written
//!   by legacy `BuddyMan_AddRosterEntry` (0x002620d8) at 0x261d5c (`a3 = sp+0x20`) and read back
//!   by typed `lw sp+0x20` (`err == 2` test at 0x261d60/0x261d68); the second `AddRosterEntry`
//!   call at 0x261dcc also passes `sp+0x20` as its out-word (not read afterwards). Frontier:
//!   `sp+0x20` after the temporary-roster `BuddyMan_AddRosterEntry` out-record. (`sp+0x24`, the
//!   new message pointer lent to the legacy message-vector insert 0x00267128, and `sp+0x10`,
//!   the lobby event head, are filled by typed code and are not part of this frontier.)
//!
//! - `BuddyMan_AddRosterEntry` (0x002620d8): its `0x140`-byte frame holds a tag record at `sp+0`
//!   whose name field (`sp+0`, written by legacy `strcpy` 0x004166f4 at 0x262170), own-name field
//!   (`sp+0x40`, written by `strcpy` at 0x262180) and flags word (`sp+0xa8`, seeded from the old
//!   stack word reloaded in each class-limit path and ORed with 4/0x200/0x900000) are passed as
//!   `a1 = sp` to legacy `BuddyApi_Add` (0x003f0e38) at 0x262258 (`t0 = 0x258`), together with the
//!   NUL typed code writes at `sp+0x20`. Frontier: the tag record at `frame+0` with its name,
//!   own-name and flags fields at `+0`, `+0x40`, `+0xa8` (and the stale stack seed of `+0xa8`),
//!   plus the byte at `+0x20`.
//!
//! - `BuddyMan_SendMessage` (0x00262690): its `0x1040`-byte frame holds a `0x1000`-byte tag
//!   buffer at `sp+0` (typed NUL at `sp+0`) built across legacy `TagFieldSetString`
//!   (0x003ec180) calls at 0x2626d0/0x2626ec/0x262704, legacy `TagFieldSetStringEscaped`
//!   (0x00259288) at 0x26271c and legacy `TagFieldSetNumber` (0x003ebe40) at 0x262734, then
//!   passed as `a1 = sp` to legacy `BuddyApi_Send` (0x003f16d8) at 0x262750. Frontier:
//!   `frame+0..+0xfff` across the tag-setter calls and into `BuddyApi_Send`.
//!
//! - `BuddyMan_SetPresence` (0x00262768): its `0xc0`-byte frame holds a `0x50`-byte presence tag
//!   buffer at `sp+0` (typed NUL at `sp+0`) written across legacy `TagFieldSetString`
//!   (0x003ec180) at 0x2627c4/0x262810/0x26282c/0x262848 and legacy `TagFieldSetNumber`
//!   (0x003ebe40) at 0x2627dc/0x2627f4, then passed as `a1 = sp` to legacy
//!   `BuddyApi_SetPresenceText` (0x003f1548) at 0x26285c. Frontier: `frame+0..+0x4f` across the
//!   tag-setter calls and into `BuddyApi_SetPresenceText`.
//!
//! Floats: none. Not reproduced on purpose: cycle charges, stack frames and saved registers,
//! stale argument registers for callees that ignore them, and the old `v0` leftovers of the void
//! `BuddyMan_ChangeRosterEntry`. Kernel services: none in either old body.

use crate::abi::{arg64, set_ret};
use crate::call::{call_ptr, Unwound, JOB_RA};
use crate::events::{deliver_event_here, event_due};
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const BUDDY_API_FIND: u32 = 0x003f_14d8;
const BUDDY_API_DEL: u32 = 0x003f_11f8;
const BUDDY_MAN_ADD_ROSTER_ENTRY: u32 = 0x0026_20d8;
const BUDDY_MAN_HAS_CHALLENGER: u32 = 0x0026_3128;
const BUDDY_MAN_REMOVE_CHALLENGER: u32 = 0x0026_3018;
const BUDDY_MAN_GET_ROSTER_COUNT: u32 = 0x0026_2598;
const BUDDY_MAN_GET_ROSTER_ENTRY: u32 = 0x0026_25c8;
const STR_CASE_CMP: u32 = 0x0041_aa88;

// --- Guest state, frame sizes and constants. --------------------------------------------------

/// `BuddyMan` fields read by `BuddyMan_ChangeRosterEntry`.
const BUDDY_SESSION: u32 = 0xc8;
const BUDDY_ENTRY_FLAGS: u32 = 0xa8;

/// `BuddyMan` roster-change constants.
const ROSTER_REMOVE_REPLY_THUNK: u32 = 0x0026_8f90;
const ADD_ROSTER_T0: u64 = 0x258;

/// Old stack frame sizes for the two functions whose private frames held a call argument.
const CHANGE_ROSTER_FRAME: u32 = 0x90;
const FIND_LOOP_HEAD: u32 = 0x0026_2540;

// --- Helpers. ----------------------------------------------------------------------------------

/// Run `f` in a scratch frame of `bytes` bytes below `sp`, restoring `sp` when `f` completes.
/// On a thread unwind the frame is left open, as the old body's early return from a call did.
fn with_stack<T>(c: &mut Cpu, bytes: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let stack = c.g[SP][0];
    let base = (stack as u32).wrapping_sub(bytes) & !0xf;
    c.g[SP][0] = sx(base);
    let r = f(c, base);
    if r.is_ok() {
        c.g[SP][0] = stack;
    }
    r
}

/// Call `target` with whole 64-bit register arguments and return its whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    for (r, v) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(regs) {
        c.g[r][0] = v;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

// --- BuddyMan_ChangeRosterEntry (0x261ef8). ----------------------------------------------------

/// Remove a pending challenger if `has_challenger` is nonzero, then clear `*err`.
fn finish_found(c: &mut Cpu, self_: u64, name: u64, err_lo: u32, has_challenger: u64) -> R<()> {
    if has_challenger != 0 {
        call_full(
            c,
            BUDDY_MAN_REMOVE_CHALLENGER,
            [self_, name, 0, 0, 0, 0, 0, 0],
        )?;
    }
    c.sw(err_lo, 0);
    Ok(())
}

/// `void BuddyMan_ChangeRosterEntry(BuddyMan* self, const char* name, int kind, int* err)`
/// (0x261ef8): look the name up through `BuddyApi_Find`. Absent: add it as `kind` through
/// `BuddyMan_AddRosterEntry`; clear `*err` when the callee left it zero. Present: delete it
/// (`BuddyApi_Del`), note whether a challenger exists, then re-add according to `kind` and the
/// old record's flags:
/// - kind 1 (blocked): unless already blocked (`flags & 0x200`), re-add as blocked; on a failed
///   re-add either return or (when a challenger exists) drop the challenger and return without
///   clearing `*err`; otherwise fall through to the cleanup.
/// - kind 2 (temporary): unless already temporary (`flags & 0x100000`), re-add as temporary;
///   failed re-add returns without cleanup; success cleans up.
/// - kind 0 (buddy): unless already a buddy (`flags & 4`), re-add as buddy; on a failed re-add
///   return without cleanup unless the old entry was temporary, in which case retry as temporary
///   with the old frame base as the throwaway `*err` out-word. On success, a temporary old entry
///   drops the challenger flag before cleanup.
/// - any other kind only deletes and cleans up.
/// Cleanup drops a pending challenger and clears `*err`. Whole-register argument lanes are kept
/// as the generated body passes them; `kind` is compared whole 64-bit.
pub fn buddy_man_change_roster_entry(
    c: &mut Cpu,
    self_: u64,
    name: u64,
    kind: u64,
    err: u64,
) -> R<()> {
    with_stack(c, CHANGE_ROSTER_FRAME, |c, frame| {
        let self_lo = self_ as u32;
        let err_lo = err as u32;
        let api = c.lw(self_lo.wrapping_add(BUDDY_SESSION));
        let entry = call_full(c, BUDDY_API_FIND, [api, name, kind, err, 0, 0, 0, 0])?;
        if entry == 0 {
            call_full(
                c,
                BUDDY_MAN_ADD_ROSTER_ENTRY,
                [self_, name, kind, err, 0, 0, 0, 0],
            )?;
            if c.lw(err_lo) != 0 {
                return Ok(());
            }
            c.sw(err_lo, 0);
            return Ok(());
        }
        let api = c.lw(self_lo.wrapping_add(BUDDY_SESSION));
        let flags = c.lw((entry as u32).wrapping_add(BUDDY_ENTRY_FLAGS));
        call_full(
            c,
            BUDDY_API_DEL,
            [
                api,
                entry,
                ROSTER_REMOVE_REPLY_THUNK as u64,
                self_,
                ADD_ROSTER_T0,
                0,
                0,
                0,
            ],
        )?;
        let has_challenger =
            call_full(c, BUDDY_MAN_HAS_CHALLENGER, [self_, name, 0, 0, 0, 0, 0, 0])?;
        if kind == 1 {
            if (flags & 0x200) != 0 {
                call_full(
                    c,
                    BUDDY_MAN_ADD_ROSTER_ENTRY,
                    [self_, name, 2, err, entry, 0, 0, 0],
                )?;
                if c.lw(err_lo) != 0 {
                    return Ok(());
                }
                finish_found(c, self_, name, err_lo, has_challenger)
            } else {
                call_full(
                    c,
                    BUDDY_MAN_ADD_ROSTER_ENTRY,
                    [self_, name, 1, err, entry, 0, 0, 0],
                )?;
                if c.lw(err_lo) == 0 {
                    return finish_found(c, self_, name, err_lo, has_challenger);
                }
                if has_challenger == 0 {
                    return Ok(());
                }
                call_full(
                    c,
                    BUDDY_MAN_REMOVE_CHALLENGER,
                    [self_, name, 0, 0, 0, 0, 0, 0],
                )?;
                Ok(())
            }
        } else if (kind as i64) < 2 {
            if kind == 0 {
                if (flags & 0x4) != 0 {
                    return finish_found(c, self_, name, err_lo, has_challenger);
                }
                call_full(
                    c,
                    BUDDY_MAN_ADD_ROSTER_ENTRY,
                    [self_, name, 0, err, entry, 0, 0, 0],
                )?;
                if c.lw(err_lo) == 0 {
                    let has = if (flags & 0x100000) != 0 {
                        0
                    } else {
                        has_challenger
                    };
                    return finish_found(c, self_, name, err_lo, has);
                }
                if (flags & 0x100000) == 0 {
                    return Ok(());
                }
                call_full(
                    c,
                    BUDDY_MAN_ADD_ROSTER_ENTRY,
                    [self_, name, 2, sx(frame), entry, 0, 0, 0],
                )?;
                Ok(())
            } else {
                finish_found(c, self_, name, err_lo, has_challenger)
            }
        } else if kind == 2 {
            if (flags & 0x100000) != 0 {
                return finish_found(c, self_, name, err_lo, has_challenger);
            }
            call_full(
                c,
                BUDDY_MAN_ADD_ROSTER_ENTRY,
                [self_, name, 2, err, entry, 0, 0, 0],
            )?;
            if c.lw(err_lo) != 0 {
                return Ok(());
            }
            finish_found(c, self_, name, err_lo, has_challenger)
        } else {
            finish_found(c, self_, name, err_lo, has_challenger)
        }
    })
}

// --- BuddyMan_FindRosterEntryNoCase (0x2624f8). ------------------------------------------------

/// `int BuddyMan_FindRosterEntryNoCase(BuddyMan* self, char** name)` (0x2624f8): index of the
/// first roster entry whose name matches `*name` case-insensitively, or -1 (null name pointer,
/// empty roster, or no match). Loop head (event check) is 0x262540.
pub fn buddy_man_find_roster_entry_no_case(c: &mut Cpu, self_: u64, name: u64) -> R<u32> {
    if name == 0 {
        return Ok(0xffff_ffff);
    }
    // The old body leaves the incoming name register in a1 when calling GetRosterCount.
    let count = call_full(
        c,
        BUDDY_MAN_GET_ROSTER_COUNT,
        [self_, name, 0, 0, 0, 0, 0, 0],
    )?;
    if (count as i64) <= 0 {
        return Ok(0xffff_ffff);
    }
    let mut i: i32 = 0;
    loop {
        let entry = call_full(
            c,
            BUDDY_MAN_GET_ROSTER_ENTRY,
            [self_, sx(i as u32), 0, 0, 0, 0, 0, 0],
        )?;
        if entry != 0 {
            let key = c.lw(name as u32);
            let cmp = call_full(c, STR_CASE_CMP, [key, entry, 0, 0, 0, 0, 0, 0])?;
            if cmp == 0 {
                return Ok(i as u32);
            }
        }
        i = (i as u32).wrapping_add(1) as i32;
        if !((i as i64) < (count as i64)) {
            return Ok(0xffff_ffff);
        }
        if event_due(c) {
            deliver_event_here(c, FIND_LOOP_HEAD);
        }
    }
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_u32(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_buddy_man_change_roster_entry(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = buddy_man_change_roster_entry(c, arg64(c, 0), arg64(c, 1), arg64(c, 2), arg64(c, 3));
    done_void(c, ra, r);
}

fn a_buddy_man_find_roster_entry_no_case(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = buddy_man_find_roster_entry_no_case(c, arg64(c, 0), arg64(c, 1));
    done_u32(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name). The five held functions are absent
/// under Rule 4 (see the module note); their old bodies stay installed.
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0026_1ef8,
        a_buddy_man_change_roster_entry,
        "BuddyMan_ChangeRosterEntry",
    ),
    (
        0x0026_24f8,
        a_buddy_man_find_roster_entry_no_case,
        "BuddyMan_FindRosterEntryNoCase",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{fill, DATA};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n21/gates.tsv` row `tagsunk_23`).
    const GATE: u32 = DATA + 0x2a50;
    const MAGIC: u32 = 0x5e21_0036;

    const CFG_CALLS: u32 = DATA + 0x10000;
    const CFG_UNWIND: u32 = DATA + 0x10004;

    // FindRosterEntryNoCase fixture words.
    const F_CNT_COUNT: u32 = DATA + 0x10100;
    const F_CNT_ENTRY: u32 = DATA + 0x10104;
    const F_CNT_CMP: u32 = DATA + 0x10108;
    const F_COUNT_ANS: u32 = DATA + 0x10110;
    const F_ENTRIES: u32 = DATA + 0x10120;
    const F_CMPS: u32 = DATA + 0x10140;
    const F_RESULT: u32 = DATA + 0x10240;
    const F_NAME_WORD: u32 = DATA + 0x11000;
    const F_NAME_STR: u32 = DATA + 0x11100;
    const F_ENTRY_BASE: u32 = DATA + 0x13000;

    // ChangeRosterEntry fixture words.
    const C_CNT_FIND: u32 = DATA + 0x10300;
    const C_CNT_DEL: u32 = DATA + 0x10304;
    const C_CNT_ADD: u32 = DATA + 0x10308;
    const C_CNT_HAS: u32 = DATA + 0x1030c;
    const C_CNT_REM: u32 = DATA + 0x10310;
    const C_FIND_SCRIPT: u32 = DATA + 0x10340; // 8 whole-register answers
    const C_ADD_SCRIPT: u32 = DATA + 0x10380; // 8 err words
    const C_HAS_SCRIPT: u32 = DATA + 0x103a0; // 8 bool words
    const C_J_ADD_T0: u32 = DATA + 0x103c0; // 8 journaled t0 lanes
    const C_J_DEL_T0: u32 = DATA + 0x10400;
    const C_SELF: u32 = DATA + 0x12000;
    const C_ENTRY: u32 = DATA + 0x12100;
    const C_ERR: u32 = DATA + 0x12200;
    const C_NAME: u32 = DATA + 0x12300;
    const C_API: u32 = DATA + 0x12400;

    fn begin_call(c: &mut Cpu, counter: u32) -> (u32, u32) {
        let n = c.bus.read32(counter);
        c.bus.write32(counter, n.wrapping_add(1));
        let g = c.bus.read32(CFG_CALLS);
        c.bus.write32(CFG_CALLS, g.wrapping_add(1));
        (n, g + 1)
    }

    fn finish(c: &mut Cpu, v: u64) {
        c.g[V0][0] = v;
        for r in [A0, A1, A2, A3] {
            c.g[r][0] = 0;
        }
        c.pc = c.g[RA][0] as u32;
    }

    fn unwind(c: &mut Cpu, g: u32) -> bool {
        if c.bus.read32(CFG_UNWIND) == g {
            c.g[V0][0] = sx(0x1111_1111);
            for r in [A0, A1, A2, A3] {
                c.g[r][0] = 0;
            }
            c.pc = 0xdead_0000 | (g << 4);
            true
        } else {
            false
        }
    }

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident |$c:ident| $body:expr;)*) => {
            $(
                fn $name($c: &mut Cpu) {
                    if $c.bus.read32(GATE) != MAGIC {
                        return fall_back($c, prev_cell($name), ssx3_ee::$shard::$gen);
                    }
                    $body
                }
            )*

            fn arm(c: &mut Cpu) {
                $(
                    hook(
                        std::ptr::addr_of_mut!(ssx3_ee::$shard::$slot),
                        $name,
                        prev_cell($name),
                    );
                )*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_get_roster_count s07 OVERRIDE_00262598 f_00262598__generated |c| {
            let (_, g) = begin_call(c, F_CNT_COUNT);
            if unwind(c, g) { return; }
            let v = c.bus.read32(F_COUNT_ANS);
            finish(c, sx(v));
        };
        fake_get_roster_entry s07 OVERRIDE_002625C8 f_002625c8__generated |c| {
            let (n, g) = begin_call(c, F_CNT_ENTRY);
            if unwind(c, g) { return; }
            let v = if n < 8 { c.bus.read32(F_ENTRIES + 4 * n) } else { 0 };
            finish(c, sx(v));
        };
        fake_str_case_cmp s15 OVERRIDE_0041AA88 f_0041aa88__generated |c| {
            let (n, g) = begin_call(c, F_CNT_CMP);
            if unwind(c, g) { return; }
            let v = if n < 8 { c.bus.read32(F_CMPS + 4 * n) } else { 1 };
            finish(c, sx(v));
        };
        fake_buddy_api_find s14 OVERRIDE_003F14D8 f_003f14d8__generated |c| {
            let (n, g) = begin_call(c, C_CNT_FIND);
            if unwind(c, g) { return; }
            let v = if n < 8 { c.bus.read64(C_FIND_SCRIPT + 8 * n) } else { 0 };
            finish(c, v);
        };
        fake_buddy_api_del s14 OVERRIDE_003F11F8 f_003f11f8__generated |c| {
            let (n, g) = begin_call(c, C_CNT_DEL);
            if unwind(c, g) { return; }
            if n < 8 {
                c.bus.write64(C_J_DEL_T0 + 8 * n, c.g[T0][0]);
            }
            finish(c, 0);
        };
        fake_add_roster_entry s07 OVERRIDE_002620D8 f_002620d8__generated |c| {
            let (n, g) = begin_call(c, C_CNT_ADD);
            if unwind(c, g) { return; }
            if n < 8 {
                c.bus.write64(C_J_ADD_T0 + 8 * n, c.g[T0][0]);
            }
            let err_val = if n < 8 { c.bus.read32(C_ADD_SCRIPT + 4 * n) } else { 0 };
            let err_ptr = c.g[A3][0] as u32;
            c.bus.write32(err_ptr, err_val);
            finish(c, 0);
        };
        fake_has_challenger s07 OVERRIDE_00263128 f_00263128__generated |c| {
            let (n, g) = begin_call(c, C_CNT_HAS);
            if unwind(c, g) { return; }
            let v = if n < 8 { c.bus.read32(C_HAS_SCRIPT + 4 * n) } else { 0 };
            finish(c, sx(v));
        };
        fake_remove_challenger s07 OVERRIDE_00263018 f_00263018__generated |c| {
            let (_, g) = begin_call(c, C_CNT_REM);
            if unwind(c, g) { return; }
            finish(c, 0);
        };
    }

    // --- BuddyMan_ChangeRosterEntry boundary. -------------------------------------------------
    // Branches: not found with AddRosterEntry err=0/nonzero; found kind 1 (already blocked ->
    // re-add as temporary; blocked re-add success cleanup with/without challenger; failed with
    // and without challenger, direct RemoveChallenger path); kind 2 (already temporary cleanup;
    // re-add success cleanup; failed return); kind 0 (already buddy cleanup; re-add success with
    // and without old temporary flag; failed non-temporary return; failed temporary retry as
    // temporary with frame-base out-word); other kinds (3, -1, noncanonical high word); cleanup
    // with and without challenger; unwind at call indices 1..5; noncanonical whole entry pointer
    // from BuddyApi_Find forwarded to AddRosterEntry's t0 and journaled in RAM.

    fn change_fixture(c: &mut Cpu, seed: u32) {
        let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x0026_1ef8, 0);
        c.pc = 0x0026_1ef8;
        c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
        c.bus.write32(CFG_CALLS, 0);
        c.bus.write32(CFG_UNWIND, 0);
        for i in 0..(0x140u32 / 4) {
            c.bus.write32(DATA + 0x10300 + 4 * i, 0);
        }
        fill(c, &mut r, C_SELF, 0x100 / 4);
        fill(c, &mut r, C_ENTRY, 0x100 / 4);
        fill(c, &mut r, C_API, 0x20 / 4);
        for i in 0..8u32 {
            c.bus
                .write8(C_NAME + i, b'a' + ((seed as u8 + i as u8) % 26));
        }
        c.bus.write8(C_NAME + 8, 0);
        c.bus.write32(C_SELF + BUDDY_SESSION, C_API);
        let mut find_ret: u64 = C_ENTRY as u64;
        let kind: u64;
        let mut flags: u32 = 0;
        let mut has: u32 = 0;
        let add_err: u32;
        let err_init: u32;
        match seed % 19 {
            0 => {
                find_ret = 0;
                kind = 0;
                err_init = 7;
                add_err = 0;
            }
            1 => {
                find_ret = 0;
                kind = 1;
                err_init = 0;
                add_err = 5;
            }
            2 => {
                kind = 1;
                flags = 0x200;
                has = 0;
                err_init = 3;
                add_err = 0;
            }
            3 => {
                kind = 1;
                flags = 0x200;
                has = 1;
                err_init = 3;
                add_err = 9;
            }
            4 => {
                kind = 1;
                flags = 0;
                has = 0;
                err_init = 7;
                add_err = 0;
            }
            5 => {
                kind = 1;
                flags = 0;
                has = 1;
                err_init = 7;
                add_err = 0;
            }
            6 => {
                kind = 1;
                flags = 0;
                has = 0;
                err_init = 7;
                add_err = 4;
            }
            7 => {
                kind = 1;
                flags = 0;
                has = 1;
                err_init = 7;
                add_err = 4;
            }
            8 => {
                kind = 2;
                flags = 0x100000;
                has = 0;
                err_init = 6;
                add_err = 0;
            }
            9 => {
                kind = 2;
                flags = 0;
                has = 1;
                err_init = 6;
                add_err = 0;
            }
            10 => {
                kind = 2;
                flags = 0;
                has = 1;
                err_init = 6;
                add_err = 8;
            }
            11 => {
                kind = 0;
                flags = 4;
                has = 1;
                err_init = 5;
                add_err = 0;
            }
            12 => {
                kind = 0;
                flags = 0x100000;
                has = 1;
                err_init = 5;
                add_err = 0;
            }
            13 => {
                kind = 0;
                flags = 0;
                has = 1;
                err_init = 5;
                add_err = 0;
            }
            14 => {
                kind = 0;
                flags = 0;
                has = 1;
                err_init = 5;
                add_err = 8;
            }
            15 => {
                kind = 0;
                flags = 0x100000;
                has = 0;
                err_init = 5;
                add_err = 8;
            }
            16 => {
                kind = 3;
                flags = 0;
                has = 1;
                err_init = 4;
                add_err = 0;
            }
            17 => {
                kind = u64::MAX;
                flags = 0;
                has = 1;
                err_init = 4;
                add_err = 0;
            }
            _ => {
                kind = 0x1_0000_0001;
                flags = 0;
                has = 1;
                err_init = 4;
                add_err = 0;
            }
        }
        let unwind_at = match seed / 19 {
            1 => 1,
            2 => 2,
            3 => 3,
            4 => 4,
            5 => 5,
            _ => 0,
        };
        let find_val: u64 = if seed % 23 == 0 && find_ret != 0 {
            0x1234_5678_0000_0000u64 | find_ret
        } else {
            find_ret
        };
        c.bus.write64(C_FIND_SCRIPT, find_val);
        c.bus.write64(C_FIND_SCRIPT + 8, find_val);
        c.bus.write32(C_ADD_SCRIPT, add_err);
        c.bus.write32(C_ADD_SCRIPT + 4, add_err);
        c.bus.write32(C_HAS_SCRIPT, has);
        c.bus.write32(C_ENTRY + BUDDY_ENTRY_FLAGS, flags);
        c.bus.write32(C_ERR, err_init);
        c.bus.write32(CFG_UNWIND, unwind_at);
        c.g[A0][0] = sx(C_SELF);
        c.g[A1][0] = sx(C_NAME);
        c.g[A2][0] = kind;
        c.g[A3][0] = sx(C_ERR);
        arm(c);
    }

    fn old_change(c: &mut Cpu) {
        ssx3_ee::s07::f_00261ef8__generated(c);
    }

    fn new_change(c: &mut Cpu) {
        a_buddy_man_change_roster_entry(c);
    }

    #[test]
    fn buddy_man_change_roster_entry_boundary() {
        fakes::boundary(old_change, new_change, 128, &|c, seed| {
            change_fixture(c, seed)
        });
    }

    // --- BuddyMan_FindRosterEntryNoCase boundary. ----------------------------------------------
    // Branches: null name pointer; GetRosterCount zero and negative; entries returning null
    // (skipped); non-null entries with strcasecmp mismatch; match at index 0/1/4/3; mixed null and
    // non-null entries; noncanonical high words in the name pointer; unwind at call indices 1
    // (GetRosterCount), 2 (first GetRosterEntry) and 3 (first strcasecmp).

    fn find_fixture(c: &mut Cpu, seed: u32) {
        let _ = fakes::machine(c, seed, MAGIC as u64 ^ 0x0026_24f8, 0);
        c.pc = 0x0026_24f8;
        c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
        c.bus.write64(F_RESULT, 0);
        c.bus.write32(CFG_CALLS, 0);
        c.bus.write32(CFG_UNWIND, 0);
        for i in 0..(0x80u32 / 4) {
            c.bus.write32(DATA + 0x10100 + 4 * i, 0);
        }
        c.bus.write32(F_NAME_WORD, F_NAME_STR);
        c.bus.write8(F_NAME_STR, b'a');
        c.bus.write8(F_NAME_STR + 1, b'b');
        c.bus.write8(F_NAME_STR + 2, 0);
        let mut count: i32 = 0;
        let mut entries = [0u32; 8];
        let mut cmps = [0u32; 8];
        let mut unwind_at: u32 = 0;
        let mut null_name = false;
        let e = F_ENTRY_BASE;
        match seed % 12 {
            0 => {
                null_name = true;
            }
            1 => {
                count = 0;
            }
            2 => {
                count = -1;
            }
            3 => {
                count = 4;
            }
            4 => {
                count = 3;
                entries[0] = e;
                entries[1] = e + 0x10;
                entries[2] = e + 0x20;
                cmps[0] = 1;
                cmps[1] = 1;
                cmps[2] = 1;
            }
            5 => {
                count = 2;
                entries[0] = e;
                entries[1] = e + 0x10;
                cmps[0] = 1;
                cmps[1] = 0;
            }
            6 => {
                count = 4;
                entries[0] = e;
                entries[1] = e + 0x10;
                entries[2] = e + 0x20;
                entries[3] = e + 0x30;
                cmps[0] = 1;
                cmps[1] = 1;
                cmps[2] = 1;
                cmps[3] = 0;
            }
            7 => {
                count = 5;
                entries[0] = e;
                entries[2] = e + 0x10;
                entries[4] = e + 0x20;
                cmps[0] = 1;
                cmps[1] = 1;
                cmps[2] = 0;
            }
            8 => {
                count = 1;
                entries[0] = e;
                cmps[0] = 1;
            }
            9 => {
                count = 4;
                entries[0] = e;
                entries[1] = e + 0x10;
                entries[2] = e + 0x20;
                entries[3] = e + 0x30;
                cmps[0] = 1;
                unwind_at = 1;
            }
            10 => {
                count = 4;
                entries[0] = e;
                entries[1] = e + 0x10;
                entries[2] = e + 0x20;
                entries[3] = e + 0x30;
                cmps[0] = 1;
                cmps[1] = 0;
                unwind_at = 2;
            }
            _ => {
                count = 4;
                entries[0] = e;
                entries[1] = e + 0x10;
                entries[2] = e + 0x20;
                entries[3] = e + 0x30;
                cmps[0] = 1;
                cmps[1] = 0;
                unwind_at = 3;
            }
        }
        c.bus.write32(F_COUNT_ANS, count as u32);
        for i in 0..8usize {
            c.bus.write32(F_ENTRIES + 4 * i as u32, entries[i]);
            c.bus.write32(F_CMPS + 4 * i as u32, cmps[i]);
        }
        c.bus.write32(CFG_UNWIND, unwind_at);
        let name_arg: u64 = if null_name {
            0
        } else if seed % 5 == 0 {
            0xdead_beef_0000_0000u64 | F_NAME_WORD as u64
        } else {
            F_NAME_WORD as u64
        };
        c.g[A0][0] = sx(C_SELF);
        c.g[A1][0] = name_arg;
        c.g[A2][0] = 0;
        c.g[A3][0] = 0;
        arm(c);
    }

    fn old_find(c: &mut Cpu) {
        ssx3_ee::s07::f_002624f8__generated(c);
        let v = c.g[V0][0];
        c.bus.write64(F_RESULT, v);
    }

    fn new_find(c: &mut Cpu) {
        a_buddy_man_find_roster_entry_no_case(c);
        let v = c.g[V0][0];
        c.bus.write64(F_RESULT, v);
    }

    #[test]
    fn buddy_man_find_roster_entry_no_case_boundary() {
        fakes::boundary(old_find, new_find, 64, &|c, seed| find_fixture(c, seed));
    }
}
