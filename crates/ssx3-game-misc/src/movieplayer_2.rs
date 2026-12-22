//! `movieplayer_2` (`misc`), native (`docs/plans/single-loop.md`, cluster n32, list
//! `list-n32-misc-movieplayer-2`): `MCManager_State1D_Check` (0x0024_02d0).
//!
//! The manager (`+0x338` periodic-check word, the save/delete flags, the card-status flags, the
//! callback words, the card pointer at `+0x434` and the message vtable at `+0x748`) stays in
//! guest RAM at its real layout through the named offsets below. Calls into code that is still
//! register-level (the four direct `MCManager` callees, the zero-argument callbacks, the card
//! object's v-table slots and the message sink's v-table slot) go through whole-64-bit call
//! lanes by address, preserving each callee's whole 64-bit `v0` for the zero tests and the final
//! return value. V-table slots are read at call time (`{ short delta; fn }`), with
//! `this = object + delta` sign-extended as the old `lh`/`addu` leaves it.
//!
//! Floats: none. Not reproduced on purpose: cycle charges, the guest stack frame and its saved
//! registers, stale argument registers for callees that ignore them (e.g. the card pointer the
//! old code leaves in `a1`/`a2`/`a3` while computing `a0 = card + delta`), and the old
//! body's scratch GPR leftovers other than `v0`. Kernel services: none. No function is held out
//! of `TYPED`.

use crate::abi::arg;
use crate::call::{call_ptr, Unwound, JOB_RA};
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

/// `MCManager_State1D_Check` (0x0024_02d0).
const ENTRY: u32 = 0x0024_02d0;
/// Direct callees of the check state: `MCManager_PollCardStatus`,
/// `MCManager_SetStateNoCard`, `MCManager_OnCardScanned`, `MCManager_ReturnToSlotState`.
const MC_MANAGER_POLL_CARD_STATUS: u32 = 0x0024_1cd8;
const MC_MANAGER_SET_STATE_NO_CARD: u32 = 0x0023_eb50;
const MC_MANAGER_ON_CARD_SCANNED: u32 = 0x0024_1fd0;
const MC_MANAGER_RETURN_TO_SLOT_STATE: u32 = 0x0024_2050;

// --- MCManager fields and v-table slots. ------------------------------------------------------

/// `MCManager` fields read by the check state.
const CHECK_CARD: u32 = 0x338;
const SAVE: u32 = 0xbc;
const DELETE: u32 = 0xc0;
const CB_LOAD_PRESSED: u32 = 0x78;
const CB_DELETE_PRESSED: u32 = 0x68;
const HOOK_6C: u32 = 0x6c;
const HOOK_A4: u32 = 0xa4;
const WORD_11C: u32 = 0x11c;
const WORD_120: u32 = 0x120;
const WORD_124: u32 = 0x124;
const CARD_STATUS: u32 = 0x43c;
const CARD_CHANGED: u32 = 0xc8;
const STATE: u32 = 0x130;
const LOAD_OK: u32 = 0xd0;
const DELETE_OK: u32 = 0xd4;
const FILE_CURSOR: u32 = 0xf8;
const CARD: u32 = 0x434;
const MSG: u32 = 0x748;
const NAME_BUFFER: u32 = 0x234;
const STATE_LOAD: u32 = 0x1d;

/// Card object v-table slots (`cPS2MemCard`).
const VT_CAN_SAVE: u32 = 0x1a8;
const VT_HAS_SLOT_NAME: u32 = 0x218;
const VT_IS_SLOT_EMPTY: u32 = 0x208;
const VT_SLOT_NAME: u32 = 0x70;

/// Message-sink v-table slot: `{ short delta; fn }` at byte offset 8.
const VT_POST_MESSAGE: u32 = 8;

// --- Helpers. ----------------------------------------------------------------------------------

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return its
/// whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    for (r, v) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(regs) {
        c.g[r][0] = v;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

/// Invoke the zero-argument callback pointer at `this + off`. The old body leaves `a0 = self`
/// (from the entry or the poll call) when it calls these; only that lane is kept.
fn callback(c: &mut Cpu, this: u32, off: u32) -> R<u64> {
    let target = c.lw(this.wrapping_add(off)) as u32;
    call_full(c, target, [sx(this), 0, 0, 0, 0, 0, 0, 0])
}

/// Call slot `slot` of the card object's v-table (`obj = *(this + CARD)`, `vt = *obj`,
/// `this = obj + lh(vt + slot)`) with explicit `a1`/`a2` argument lanes.
fn card_call(c: &mut Cpu, this: u32, slot: u32, a1: u64, a2: u64) -> R<u64> {
    let card = c.lw(this.wrapping_add(CARD)) as u32;
    let vt = c.lw(card) as u32;
    let delta = c.lh(vt.wrapping_add(slot)) as u32;
    let target = c.lw(vt.wrapping_add(slot.wrapping_add(4))) as u32;
    let object = sx(card.wrapping_add(delta));
    call_full(c, target, [object, a1, a2, 0, 0, 0, 0, 0])
}

/// Post `code` to the manager's message sink: read `*(this + MSG)` as the v-table, take the
/// slot-8 receiver `this + delta` and call its function with `(receiver, code)`.
fn post_message(c: &mut Cpu, this: u32, code: u32) -> R<u64> {
    let vt = c.lw(this.wrapping_add(MSG)) as u32;
    let delta = c.lh(vt.wrapping_add(VT_POST_MESSAGE)) as u32;
    let target = c.lw(vt.wrapping_add(VT_POST_MESSAGE + 4)) as u32;
    let receiver = sx(this.wrapping_add(delta));
    call_full(c, target, [receiver, u64::from(code), 0, 0, 0, 0, 0, 0])
}

// --- MCManager_State1D_Check (0x0024_02d0). ---------------------------------------------------

/// `void MCManager_State1D_Check(MCManager *self)` (0x0024_02d0): the card check of state 0x1d.
/// Nothing while the periodic card poll (`+0x338`) runs. Otherwise it reads the save/delete flags
/// and `+0x78` callback for `quit`, remembers the flags at `+0x43c`, calls
/// `MCManager_PollCardStatus`, and reacts to the new status: no-card exit via
/// `MCManager_SetStateNoCard`, posts `0x27`/5/`0x17`, a rescan via `MCManager_OnCardScanned`, or
/// a changed-card return via `MCManager_ReturnToSlotState` and post `0x31`. It then runs the
/// `+0xa4` hook, leaves unless the state is still `0x1d`, and handles load pressed (`0x1f`, `0x24`,
/// `0x25` or the `0x208` empty-slot test), delete pressed (`0x18`) and the `+0x6c` hook (post 1).
/// Returns the old body's final whole 64-bit `v0`.
pub fn mc_manager_state1d_check(c: &mut Cpu, this: u32) -> R<u64> {
    let checking = c.lw(this.wrapping_add(CHECK_CARD));
    if checking != 0 {
        return Ok(checking);
    }

    let mut quit = c.lw(this.wrapping_add(SAVE)) != 0;
    if !quit {
        if c.lw(this.wrapping_add(DELETE)) != 0 {
            quit = true;
        } else {
            quit = callback(c, this, CB_LOAD_PRESSED)? != 0;
        }
    }
    let held = c.lw(this.wrapping_add(CARD_STATUS));

    let ready = call_full(
        c,
        MC_MANAGER_POLL_CARD_STATUS,
        [sx(this), 0, 0, 0, 0, 0, 0, 0],
    )?;
    let post_poll_load = callback(c, this, CB_LOAD_PRESSED)?;

    if post_poll_load == 0 && ready != 0 {
        let status = c.lw(this.wrapping_add(CARD_STATUS));
        if status & 8 != 0 {
            let mut no_card = c.lw(this.wrapping_add(WORD_124)) != 0;
            if !no_card {
                no_card = callback(c, this, CB_LOAD_PRESSED)? != 0;
            }
            if !no_card {
                no_card = callback(c, this, CB_DELETE_PRESSED)? != 0;
            }
            if !no_card {
                no_card = quit;
            }
            if no_card {
                return call_full(
                    c,
                    MC_MANAGER_SET_STATE_NO_CARD,
                    [sx(this), 0, 0, 0, 0, 0, 0, 0],
                );
            }
        } else {
            if c.lw(this.wrapping_add(WORD_120)) != 0 && status & 0x10 != 0 {
                return post_message(c, this, 0x27);
            }
            if status & 1 != 0 {
                return post_message(c, this, 5);
            }
            if c.lw(this.wrapping_add(WORD_11C)) != 0 && status & 4 != 0 {
                return post_message(c, this, 0x17);
            }
        }

        // The old body reloads `+0x43c` after these checks before rescanning.
        let current = c.lw(this.wrapping_add(CARD_STATUS));
        let mut rescan = false;
        if current & 8 == 0 {
            rescan = held & 8 != 0;
        }
        if !rescan {
            let flags_set = current != 0;
            let rel = held & !4u64;
            if !flags_set && rel != 0 {
                rescan = true;
            }
        }
        if rescan {
            return call_full(
                c,
                MC_MANAGER_ON_CARD_SCANNED,
                [sx(this), 0, 0, 0, 0, 0, 0, 0],
            );
        }
    }

    if !quit {
        if c.lw(this.wrapping_add(CARD_CHANGED)) != 0 {
            c.sw(this.wrapping_add(CARD_CHANGED), 0);
            let _ = call_full(
                c,
                MC_MANAGER_RETURN_TO_SLOT_STATE,
                [sx(this), 0, 0, 0, 0, 0, 0, 0],
            )?;
        }
        if c.lw(this.wrapping_add(CARD_STATUS)) & 8 != 0 {
            return post_message(c, this, 0x31);
        }
    }

    let _ = callback(c, this, HOOK_A4)?;
    let state_diff = c.lw(this.wrapping_add(STATE)) ^ u64::from(STATE_LOAD);
    if state_diff != 0 {
        return Ok(state_diff);
    }

    if callback(c, this, CB_LOAD_PRESSED)? != 0 {
        if c.lw(this.wrapping_add(LOAD_OK)) != 0 {
            return post_message(c, this, 0x1f);
        }
        if card_call(c, this, VT_CAN_SAVE, 0, 0)? == 0 {
            return post_message(c, this, 0x24);
        }
        let cursor = c.lw(this.wrapping_add(FILE_CURSOR));
        if card_call(c, this, VT_HAS_SLOT_NAME, cursor, 0)? == 0 {
            return post_message(c, this, 0x25);
        }
        let cursor = c.lw(this.wrapping_add(FILE_CURSOR));
        let empty = card_call(c, this, VT_IS_SLOT_EMPTY, cursor, 0)?;
        if empty == 0 {
            return Ok(empty);
        }
        return post_message(c, this, 0x25);
    }

    if callback(c, this, CB_DELETE_PRESSED)? != 0 {
        if c.lw(this.wrapping_add(DELETE_OK)) == 0 {
            return Ok(0);
        }
        let cursor = c.lw(this.wrapping_add(FILE_CURSOR));
        let _ = card_call(
            c,
            this,
            VT_SLOT_NAME,
            cursor,
            sx(this.wrapping_add(NAME_BUFFER)),
        )?;
        return post_message(c, this, 0x18);
    }

    let hook = callback(c, this, HOOK_6C)?;
    if hook != 0 {
        return post_message(c, this, 1);
    }
    Ok(hook)
}

// --- Register adapter. -------------------------------------------------------------------------

fn a_mc_manager_state1d_check(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let this = arg(c, 0);
    if let Ok(v) = mc_manager_state1d_check(c, this) {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] =
    &[(ENTRY, a_mc_manager_state1d_check, "MCManager_State1D_Check")];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{Rng, DATA};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, T1, T2, T3, V0};
    use std::ptr::addr_of_mut;
    use std::sync::Once;

    /// This module's gate word and magic (`target/gate/native/n32/gates.tsv` row `movieplayer_2`).
    const GATE: u32 = DATA + 0x4af0;
    const MAGIC: u32 = 0x5e32_0040;

    /// Private fixture range: `DATA + 0x174_0000 .. DATA + 0x178_0000`.
    const F: u32 = DATA + 0x174_0000;
    const RESULT: u32 = F;
    const RESULT_PC: u32 = F + 8;
    const CFG_UNWIND_AT: u32 = F + 0x10;
    const CFG_TRUE_KIND: u32 = F + 0x14;
    const CFG_CALL_INDEX: u32 = F + 0x18;
    const CFG_POLL_STATUS: u32 = F + 0x1c;
    const SCRIPTS: u32 = F + 0x40;
    const COUNTERS: u32 = F + 0x100;

    const MGR: u32 = F + 0x1000;
    const CARD_OBJ: u32 = F + 0x2000;
    const CARD_VT: u32 = F + 0x2200;
    const MSG_VT: u32 = F + 0x2800;

    const UNWOUND_PC: u32 = 0xdead_0000;
    const VARIANTS: u32 = 12;

    /// The actual implementations the fixture's callback/function pointers name (so the call
    /// arguments are auditable against real callee bodies).
    const TARGET_POLL: u32 = 0x0024_1cd8;
    const TARGET_NO_CARD: u32 = 0x0023_eb50;
    const TARGET_SCANNED: u32 = 0x0024_1fd0;
    const TARGET_RETURN_SLOT: u32 = 0x0024_2050;
    const TARGET_CB_LOAD: u32 = 0x0024_4860; // MCManager_NullCallback
    const TARGET_CB_DELETE: u32 = 0x0024_4868; // MCManager_NullCallbackRet0
    const TARGET_CB_6C: u32 = 0x0024_4870; // MCManager_NullCallbackRet1
    const TARGET_HOOK_A4: u32 = 0x0024_4878; // MCManager_NullChunkCallback
    const TARGET_SINK: u32 = 0x0023_cf38; // MCManager_v01 (message slot 8)
    const TARGET_CARD_SAVE: u32 = 0x002d_3810; // cPS2MemCard_v53 (slot 0x1a8)
    const TARGET_CARD_NAME: u32 = 0x002c_5528; // cPS2MemCard_HasSlotName (slot 0x218)
    const TARGET_CARD_EMPTY: u32 = 0x002c_5588; // cPS2MemCard_IsSlotEmpty (slot 0x208)
    const TARGET_CARD_TEXT: u32 = 0x002c_6128; // cPS2MemCard_GetStatusString (slot 0x70)

    const SLOT_POLL: u32 = 0;
    const SLOT_NO_CARD: u32 = 1;
    const SLOT_SCANNED: u32 = 2;
    const SLOT_RETURN_SLOT: u32 = 3;
    const SLOT_CB_LOAD: u32 = 4;
    const SLOT_CB_DELETE: u32 = 5;
    const SLOT_CB_6C: u32 = 6;
    const SLOT_HOOK_A4: u32 = 7;
    const SLOT_SINK: u32 = 8;
    const SLOT_CARD_SAVE: u32 = 9;
    const SLOT_CARD_NAME: u32 = 10;
    const SLOT_CARD_EMPTY: u32 = 11;
    const SLOT_CARD_TEXT: u32 = 12;
    const SLOT_COUNT: u32 = 13;

    // --- Gated fakes. -------------------------------------------------------------------------

    fn gated_answer(c: &mut Cpu, target: u32, slot: u32) {
        fakes::fake_call(c, target);
        let n = c.bus.read32(COUNTERS + 4 * slot);
        c.bus.write32(COUNTERS + 4 * slot, n.wrapping_add(1));
        let bits = c.bus.read32(SCRIPTS + 8 * slot);
        let bit = (bits >> (n & 31)) & 1;
        let answer = if bit != 0 {
            if c.bus.read32(CFG_TRUE_KIND) == 0 {
                0x0000_0000_8000_0000u64 | (u64::from(target & 0x00ff_ffff) << 4) | 1
            } else {
                // A nonzero answer with a zero low word: the old body tests the whole lane.
                0x0000_0001_0000_0000u64
            }
        } else {
            0
        };
        c.g[V0][0] = answer;
        let idx = c.bus.read32(CFG_CALL_INDEX);
        c.bus.write32(CFG_CALL_INDEX, idx.wrapping_add(1));
        if idx == c.bus.read32(CFG_UNWIND_AT) {
            c.pc = UNWOUND_PC;
        }
    }

    macro_rules! gated_fake {
        ($name:ident, $module:ident, $gen:ident, $target:expr, $slot:expr) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c, prev_cell($name), ssx3_ee::$module::$gen);
                }
                gated_answer(c, $target, $slot);
            }
        };
    }

    gated_fake!(
        fake_no_card,
        s06,
        f_0023eb50__generated,
        TARGET_NO_CARD,
        SLOT_NO_CARD
    );
    gated_fake!(
        fake_scanned,
        s06,
        f_00241fd0__generated,
        TARGET_SCANNED,
        SLOT_SCANNED
    );
    gated_fake!(
        fake_return_slot,
        s06,
        f_00242050__generated,
        TARGET_RETURN_SLOT,
        SLOT_RETURN_SLOT
    );
    gated_fake!(
        fake_cb_load,
        s06,
        f_00244860__generated,
        TARGET_CB_LOAD,
        SLOT_CB_LOAD
    );
    gated_fake!(
        fake_cb_delete,
        s06,
        f_00244868__generated,
        TARGET_CB_DELETE,
        SLOT_CB_DELETE
    );
    gated_fake!(
        fake_cb_6c,
        s06,
        f_00244870__generated,
        TARGET_CB_6C,
        SLOT_CB_6C
    );
    gated_fake!(
        fake_hook_a4,
        s06,
        f_00244878__generated,
        TARGET_HOOK_A4,
        SLOT_HOOK_A4
    );
    gated_fake!(
        fake_sink,
        s06,
        f_0023cf38__generated,
        TARGET_SINK,
        SLOT_SINK
    );
    gated_fake!(
        fake_card_save,
        s09,
        f_002d3810__generated,
        TARGET_CARD_SAVE,
        SLOT_CARD_SAVE
    );
    gated_fake!(
        fake_card_name,
        s08,
        f_002c5528__generated,
        TARGET_CARD_NAME,
        SLOT_CARD_NAME
    );
    gated_fake!(
        fake_card_empty,
        s08,
        f_002c5588__generated,
        TARGET_CARD_EMPTY,
        SLOT_CARD_EMPTY
    );
    gated_fake!(
        fake_card_text,
        s08,
        f_002c6128__generated,
        TARGET_CARD_TEXT,
        SLOT_CARD_TEXT
    );

    /// The poll fake also writes the scripted new status to `self + 0x43c`, the only manager
    /// effect of `MCManager_PollCardStatus` that this state reads after the call.
    fn fake_poll(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(fake_poll), ssx3_ee::s06::f_00241cd8__generated);
        }
        let mgr = c.g[A0][0] as u32;
        let status = c.bus.read32(CFG_POLL_STATUS);
        c.sw(mgr.wrapping_add(CARD_STATUS), u64::from(status));
        gated_answer(c, TARGET_POLL, SLOT_POLL);
    }

    fn arm(c: &mut Cpu) {
        static ONCE: Once = Once::new();
        ONCE.call_once(|| {
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_00241CD8),
                fake_poll,
                prev_cell(fake_poll),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_0023EB50),
                fake_no_card,
                prev_cell(fake_no_card),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_00241FD0),
                fake_scanned,
                prev_cell(fake_scanned),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_00242050),
                fake_return_slot,
                prev_cell(fake_return_slot),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_00244860),
                fake_cb_load,
                prev_cell(fake_cb_load),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_00244868),
                fake_cb_delete,
                prev_cell(fake_cb_delete),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_00244870),
                fake_cb_6c,
                prev_cell(fake_cb_6c),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_00244878),
                fake_hook_a4,
                prev_cell(fake_hook_a4),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_0023CF38),
                fake_sink,
                prev_cell(fake_sink),
            );
            hook(
                addr_of_mut!(ssx3_ee::s09::OVERRIDE_002D3810),
                fake_card_save,
                prev_cell(fake_card_save),
            );
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002C5528),
                fake_card_name,
                prev_cell(fake_card_name),
            );
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002C5588),
                fake_card_empty,
                prev_cell(fake_card_empty),
            );
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002C6128),
                fake_card_text,
                prev_cell(fake_card_text),
            );
        });
        c.bus.write32(GATE, MAGIC);
    }

    // --- Fixture cases. -----------------------------------------------------------------------

    #[derive(Clone, Copy)]
    struct Case {
        check: u32,
        save: u32,
        del: u32,
        /// Per-call answer bits for the `+0x78`, `+0x68` and `+0x6c` callbacks.
        cb78: u32,
        cb68: u32,
        cb6c: u32,
        /// `+0x43c` before the poll (`held`) and the poll fake's new value.
        held: u32,
        polled: u32,
        /// `MCManager_PollCardStatus`'s ready answer bit.
        ready: u32,
        w120: u32,
        w124: u32,
        w11c: u32,
        changed: u32,
        state: u32,
        d0: u32,
        d4: u32,
        /// Per-call answer bits for card slots 0x1a8, 0x218 and 0x208.
        s1a8: u32,
        s218: u32,
        s208: u32,
    }

    const BASE: Case = Case {
        check: 0,
        save: 0,
        del: 0,
        cb78: 0,
        cb68: 0,
        cb6c: 0,
        held: 0,
        polled: 0,
        ready: 1,
        w120: 0,
        w124: 0,
        w11c: 0,
        changed: 0,
        state: STATE_LOAD,
        d0: 0,
        d4: 0,
        s1a8: 0,
        s218: 0,
        s208: 0,
    };

    /// Every arm, by `seed % CASES.len()`.
    const CASES: [Case; 29] = [
        // 0: periodic card poll running.
        Case {
            check: 0x8000_0001,
            ..BASE
        },
        // 1: save quit, changed card skipped, state already moved on.
        Case {
            save: 1,
            changed: 1,
            state: 0x8000_1234,
            ..BASE
        },
        // 2: delete quit, load allowed -> post 0x1f.
        Case {
            del: 1,
            cb78: 0b10,
            d0: 1,
            ..BASE
        },
        // 3: first +0x78 call quits, delete pressed with allowed delete -> 0x70, post 0x18.
        Case {
            cb78: 0b001,
            cb68: 1,
            d4: 1,
            ..BASE
        },
        // 4: delete pressed, delete not allowed -> no slot call, return 0.
        Case {
            save: 1,
            cb68: 1,
            ..BASE
        },
        // 5: +0x6c hook fires -> post 1.
        Case {
            save: 1,
            cb6c: 1,
            ..BASE
        },
        // 6: nothing pressed, no changes -> return 0.
        Case { ..BASE },
        // 7: poll not ready -> card block skipped; then baseline.
        Case { ready: 0, ..BASE },
        // 8: post-poll +0x78 true skips card block even with ready.
        Case {
            save: 1,
            cb78: 0b1,
            ..BASE
        },
        // 9: flag 8, +0x124 -> no-card exit.
        Case {
            held: 0,
            polled: 8,
            w124: 1,
            ..BASE
        },
        // 10: flag 8, +0x124 clear, +0x78 in no-card check true -> no-card exit.
        Case {
            polled: 8,
            cb78: 0b100,
            ..BASE
        },
        // 11: flag 8, +0x78 quiet, +0x68 pressed -> no-card exit.
        Case {
            polled: 8,
            cb68: 1,
            ..BASE
        },
        // 12: flag 8, +0x78/+0x68 quiet, quit true -> no-card exit.
        Case {
            save: 1,
            polled: 8,
            ..BASE
        },
        // 13: flag 8 fallthrough, rescan skipped, status flag 8 -> post 0x31.
        Case { polled: 8, ..BASE },
        // 14: same with +0xc8 set -> clear + ReturnToSlotState, then post 0x31.
        Case {
            polled: 8,
            changed: 1,
            ..BASE
        },
        // 15: +0x120 and flag 0x10 -> post 0x27.
        Case {
            polled: 0x10,
            w120: 1,
            ..BASE
        },
        // 16: +0x120 set but flag 0x10 clear -> no post; baseline rest.
        Case { w120: 1, ..BASE },
        // 17: flag 1 -> post 5.
        Case { polled: 1, ..BASE },
        // 18: +0x11c and flag 4 -> post 0x17.
        Case {
            polled: 4,
            w11c: 1,
            ..BASE
        },
        // 19: +0x11c set but flag 4 clear -> no post; baseline rest.
        Case { w11c: 1, ..BASE },
        // 20: flag 8 went away (held 8, current 0x12) -> rescan.
        Case {
            held: 8,
            polled: 0x12,
            ..BASE
        },
        // 21: flags dropped to 0 from held 2 -> rescan.
        Case {
            held: 2,
            polled: 0,
            ..BASE
        },
        // 22: held only flag 4, dropped to 0 -> masked rel is 0, no rescan.
        Case {
            held: 4,
            polled: 0,
            state: 0x55,
            ..BASE
        },
        // 23: current nonzero (0x10), held bit 8 clear -> no rescan despite bit 4.
        Case {
            held: 0,
            polled: 0x10,
            ..BASE
        },
        // 24: card changed, status flag 8 clear -> clear + ReturnToSlotState, continue.
        Case { changed: 1, ..BASE },
        // 25: load pressed, load not ok, card slot 0x1a8 false -> post 0x24.
        Case {
            save: 1,
            cb78: 0b10,
            s1a8: 0,
            ..BASE
        },
        // 26: slot 0x1a8 true, slot 0x218 false -> post 0x25.
        Case {
            save: 1,
            cb78: 0b10,
            s1a8: 1,
            s218: 0,
            ..BASE
        },
        // 27: all three card checks pass, slot 0x208 false -> return 0.
        Case {
            save: 1,
            cb78: 0b10,
            s1a8: 1,
            s218: 1,
            s208: 0,
            ..BASE
        },
        // 28: all three card checks pass, slot 0x208 true -> post 0x25.
        Case {
            save: 1,
            cb78: 0b10,
            s1a8: 1,
            s218: 1,
            s208: 1,
            ..BASE
        },
    ];

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn high_bits(r: &mut Rng, seed: u32) -> u64 {
        match seed % 4 {
            0 => 0,
            1 => 0xdead_beef_0000_0000,
            2 => 0xffff_ffff_0000_0000,
            _ => (r.next_u32() as u64) << 32,
        }
    }

    fn fixture(c: &mut Cpu, seed: u32) {
        let n = CASES.len() as u32;
        let case = CASES[(seed % n) as usize];
        let variant = (seed / n) % VARIANTS;
        let (delta_idx, true_kind, unwind_at) = if variant < 8 {
            (variant % 4, variant / 4, u32::MAX)
        } else {
            (variant - 8, 0, variant - 8)
        };
        let delta: i16 = [0i16, 8, -8, 0x10][delta_idx as usize];
        let msg_delta: i16 = [0i16, 8, -8, 0x10][delta_idx as usize];
        let cursor = match delta_idx {
            0 => 2u32,
            1 => 0x7fff_ffff,
            2 => 0x8000_0000,
            _ => (seed >> 3) | 0x4000_0000,
        };

        let mut r = fakes::machine(c, seed, MAGIC as u64 ^ u64::from(ENTRY), 0);
        arm(c);
        c.pc = ENTRY;
        c.bus.write64(RESULT, 0);
        c.bus.write64(RESULT_PC, 0);

        for off in (0..0x800).step_by(4) {
            put32(c, MGR + off, 0);
        }
        for i in 0..0x220u32 / 4 {
            put32(c, CARD_VT + 4 * i, 0);
        }
        for i in 0..4u32 {
            put32(c, MSG_VT + 4 * i, 0);
        }

        put32(c, CARD_OBJ, CARD_VT);
        for (off, target) in [
            (VT_CAN_SAVE, TARGET_CARD_SAVE),
            (VT_HAS_SLOT_NAME, TARGET_CARD_NAME),
            (VT_IS_SLOT_EMPTY, TARGET_CARD_EMPTY),
            (VT_SLOT_NAME, TARGET_CARD_TEXT),
        ] {
            c.bus.write16(CARD_VT + off, delta as u16);
            put32(c, CARD_VT + off + 4, target);
        }
        c.bus.write16(MSG_VT + VT_POST_MESSAGE, msg_delta as u16);
        put32(c, MSG_VT + VT_POST_MESSAGE + 4, TARGET_SINK);

        put32(c, MGR + CARD, CARD_OBJ);
        put32(c, MGR + MSG, MSG_VT);
        put32(c, MGR + CB_LOAD_PRESSED, TARGET_CB_LOAD);
        put32(c, MGR + CB_DELETE_PRESSED, TARGET_CB_DELETE);
        put32(c, MGR + HOOK_6C, TARGET_CB_6C);
        put32(c, MGR + HOOK_A4, TARGET_HOOK_A4);
        put32(c, MGR + CHECK_CARD, case.check);
        put32(c, MGR + SAVE, case.save);
        put32(c, MGR + DELETE, case.del);
        put32(c, MGR + CARD_STATUS, case.held);
        put32(c, MGR + WORD_124, case.w124);
        put32(c, MGR + WORD_120, case.w120);
        put32(c, MGR + WORD_11C, case.w11c);
        put32(c, MGR + CARD_CHANGED, case.changed);
        put32(c, MGR + STATE, case.state);
        put32(c, MGR + LOAD_OK, case.d0);
        put32(c, MGR + DELETE_OK, case.d4);
        put32(c, MGR + FILE_CURSOR, cursor);

        let mut scripts = [0u32; SLOT_COUNT as usize];
        scripts[SLOT_POLL as usize] = case.ready;
        scripts[SLOT_NO_CARD as usize] = 1;
        scripts[SLOT_SCANNED as usize] = 1;
        scripts[SLOT_RETURN_SLOT as usize] = 1;
        scripts[SLOT_CB_LOAD as usize] = case.cb78;
        scripts[SLOT_CB_DELETE as usize] = case.cb68;
        scripts[SLOT_CB_6C as usize] = case.cb6c;
        scripts[SLOT_HOOK_A4 as usize] = 0;
        scripts[SLOT_SINK as usize] = 1;
        scripts[SLOT_CARD_SAVE as usize] = case.s1a8;
        scripts[SLOT_CARD_NAME as usize] = case.s218;
        scripts[SLOT_CARD_EMPTY as usize] = case.s208;
        scripts[SLOT_CARD_TEXT as usize] = 0;
        for k in 0..SLOT_COUNT {
            put32(c, SCRIPTS + 8 * k, scripts[k as usize]);
            put32(c, COUNTERS + 4 * k, 0);
        }

        put32(c, CFG_UNWIND_AT, unwind_at);
        put32(c, CFG_TRUE_KIND, true_kind);
        put32(c, CFG_CALL_INDEX, 0);
        put32(c, CFG_POLL_STATUS, case.polled);

        c.g[A0][0] = high_bits(&mut r, seed) | u64::from(MGR);
        c.g[A1][0] = 0;
        c.g[A2][0] = 0;
        c.g[A3][0] = 0;
        c.g[T0][0] = 0;
        c.g[T1][0] = 0;
        c.g[T2][0] = 0;
        c.g[T3][0] = 0;
        c.g[RA][0] =
            high_bits(&mut r, seed / 2 + 1) | u64::from(0x0040_0000u32.wrapping_add(8 * seed));
    }

    fn old_state1d_check(c: &mut Cpu) {
        ssx3_ee::s06::f_002402d0__generated(c);
        let v = c.g[V0][0];
        let pc = c.pc as u64;
        c.bus.write64(RESULT, v);
        c.bus.write64(RESULT_PC, pc);
    }

    fn new_state1d_check(c: &mut Cpu) {
        a_mc_manager_state1d_check(c);
        let v = c.g[V0][0];
        let pc = c.pc as u64;
        c.bus.write64(RESULT, v);
        c.bus.write64(RESULT_PC, pc);
    }

    /// Boundary test. Branches reached: periodic check return; save, delete and pre-poll `+0x78`
    /// quit paths; poll not ready; post-poll `+0x78` skip; flag 8 no-card exit by `+0x124`,
    /// `+0x78`, `+0x68` and `quit`; flag 8 fallthrough to post `0x31` and changed-card
    /// `ReturnToSlotState` + post `0x31`; posts `0x27` (with `+0x120` condition false), `5`,
    /// `0x17` (with `+0x11c` condition false); rescan by flag 8 disappearing and by flags dropping
    /// to zero, and the masked `held & ~4` zero case; changed-card clear + `ReturnToSlotState`
    /// with status clear; `+0xa4` hook and state-move return; load pressed posts `0x1f`, `0x24`,
    /// `0x25` (slot `0x218` false and slot `0x208` true) and slot `0x208` false return; delete
    /// pressed `DeleteOk` false return, slot `0x70` + post `0x18`; `+0x6c` post 1 and quiet return.
    /// Variants vary v-table deltas, high-word-only nonzero call results, and unwinds at call
    /// indices 0..=3. Not reached: none (the old body has no other branches).
    #[test]
    fn mc_manager_state1d_check_boundary() {
        fakes::boundary(
            old_state1d_check,
            new_state1d_check,
            (CASES.len() as u32) * VARIANTS,
            &|c, seed| fixture(c, seed),
        );
    }
}
