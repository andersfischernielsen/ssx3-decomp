//! `uiengine_4` (ui), native (`docs/plans/single-loop.md`, cluster n28, list
//! `list-n28-ui-uiengine-4`): `UIListBox_HandleInput`.
//!
//! The list box, its input object, the screen owner and the sound listener stay in guest RAM at
//! their real layouts, reached through the named offsets below: the input vtable at `+0x8`, the
//! object vtable at `+0x8`, the flags word at `+0x14`, the screen at `+0x5c` (its owner at
//! `+0xd0`), the entry count/current bytes at `+0x318`/`+0x319`, and the state data's listener
//! override at `+0x14` (default listener `gp + 0x2968`). Calls into code that is still
//! register-level stay `call_full` calls by address with whole 64-bit argument lanes; the input
//! slots are called with only their `this` lane, the owner focus notify/move slots with
//! `(this, self, event/direction, owner)` (the old body leaves the owner pointer in `a3`), the
//! event-thread getter with `(self, event)`, the screen thread call with `(screen, event, 1)`,
//! the user-data lookup with `(self, 0/1)` and the listener slot with `(this, result)`. Every
//! virtual call re-reads the object/vtable pointer and every input slot re-reads `in+8` at its
//! original point, and the flags/count/current reads keep their order around the focus-notify
//! call so aliasing callees see the same loads and stores.
//!
//! Floats: none. Not reproduced on purpose: cycle charges, guest stack frames and saved
//! registers, and stale argument registers for callees that ignore them. Kernel services: none.
//! No function is held out.

use crate::abi::arg64;
use crate::call::{call_ptr, Unwound, VSlot, JOB_RA};
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const UI_OBJECT_GET_STATE_DATA: u32 = 0x0039_ff50;
const UI_OBJECT_GET_EVENT_THREAD: u32 = 0x0039_ff78;
const UI_OBJECT_GET_USER_DATA: u32 = 0x003a_0318;
const UI_SCREEN_START_THREAD: u32 = 0x0039_c870;

// --- Object layouts, field and slot offsets. ---------------------------------------------------

const VTABLE_PTR: u32 = 0x08;
const OBJECT_FLAGS: u32 = 0x14;
const OBJECT_SCREEN: u32 = 0x5c;
const SCREEN_OWNER: u32 = 0xd0;
const INPUT_VTABLE: u32 = 0x08;
const LIST_COUNT: u32 = 0x318;
const LIST_CURRENT: u32 = 0x319;
const STATE_LISTENER: u32 = 0x14;
const GP_LISTENER: u32 = 0x2968;

/// Input vtable slot byte offsets (`{ i16 delta; i16; u32 fn }`).
const SLOT_INPUT_17: u32 = 0x88;
const SLOT_INPUT_18: u32 = 0x90;
const SLOT_INPUT_19: u32 = 0x98;
const SLOT_INPUT_20: u32 = 0xa0;
const SLOT_INPUT_ACCEPT: u32 = 0x30;
/// Screen owner focus notify (slot 19), focus move (slot 22).
const SLOT_FOCUS_NOTIFY: u32 = 0x98;
const SLOT_FOCUS_MOVE: u32 = 0xb0;
/// Sound listener slot 2.
const SLOT_LISTENER_NOTIFY: u32 = 0x10;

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

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// Input virtual slot `off` with unary `(this = input + delta)`, re-reading the vtable pointer
/// at `input+0x8` each time as the old body does.
fn input_slot(c: &mut Cpu, input_full: u64, off: u32) -> R<u64> {
    let vt = c.lw((input_full as u32).wrapping_add(INPUT_VTABLE));
    let slot = VSlot::read(c, vt, off);
    call_full(
        c,
        slot.func as u32,
        [slot.this(input_full), 0, 0, 0, 0, 0, 0, 0],
    )
}

/// Focus notify on the screen owner: reload the screen (`self+0x5c`) and owner (`screen+0xd0`),
/// then `owner->vt[19](owner + delta, self, event, owner)`.
fn focus_notify(c: &mut Cpu, me: u32, object_full: u64, event: u64) -> R<()> {
    let screen = c.lw(me.wrapping_add(OBJECT_SCREEN));
    let owner = c.lw((screen as u32).wrapping_add(SCREEN_OWNER));
    let vt = c.lw((owner as u32).wrapping_add(VTABLE_PTR));
    let slot = VSlot::read(c, vt, SLOT_FOCUS_NOTIFY);
    call_full(
        c,
        slot.func as u32,
        [slot.this(owner), object_full, event, owner, 0, 0, 0, 0],
    )?;
    Ok(())
}

/// Focus move on the screen owner: reload the screen and owner, then
/// `owner->vt[22](owner + delta, self, direction, owner)`.
fn focus_move(c: &mut Cpu, me: u32, object_full: u64, direction: u64) -> R<u64> {
    let screen = c.lw(me.wrapping_add(OBJECT_SCREEN));
    let owner = c.lw((screen as u32).wrapping_add(SCREEN_OWNER));
    let vt = c.lw((owner as u32).wrapping_add(VTABLE_PTR));
    let slot = VSlot::read(c, vt, SLOT_FOCUS_MOVE);
    call_full(
        c,
        slot.func as u32,
        [slot.this(owner), object_full, direction, owner, 0, 0, 0, 0],
    )
}

/// Sound listener slot 2: `listener->vt[2](listener + delta, result)` when non-null.
fn listener_notify(c: &mut Cpu, listener: u64, result: u64) -> R<()> {
    if listener == 0 {
        return Ok(());
    }
    let vt = c.lw(listener as u32);
    let slot = VSlot::read(c, vt, SLOT_LISTENER_NOTIFY);
    call_full(
        c,
        slot.func as u32,
        [slot.this(listener), result, 0, 0, 0, 0, 0, 0],
    )?;
    Ok(())
}

/// Up/previous case: decrement the current entry (wrapping to count-1 when flags bit 7 is set),
/// notify focus 9 when it moved, move focus in direction 0 (flags clear) or 3 (flags bit 0),
/// start the event thread for event 8 when the move reports bit 8 and the screen is non-null,
/// then compute the result (1 for move bit 0, else `GetUserData(self, 0)` for bit 4, else 0),
/// notify the listener and return 1.
fn up_case(c: &mut Cpu, me: u32, this_full: u64, listener: u64) -> R<u64> {
    let cur = c.lbu(me.wrapping_add(LIST_CURRENT));
    if cur != 0 {
        c.sb(me.wrapping_add(LIST_CURRENT), cur - 1);
        focus_notify(c, me, this_full, 9)?;
    } else {
        let flags = c.lw(me.wrapping_add(OBJECT_FLAGS));
        if (flags as u32 >> 7) & 1 != 0 {
            let count = c.lbu(me.wrapping_add(LIST_COUNT));
            c.sb(
                me.wrapping_add(LIST_CURRENT),
                sx(count.wrapping_sub(1) as u32),
            );
            focus_notify(c, me, this_full, 9)?;
        }
    }
    let flags = c.lw(me.wrapping_add(OBJECT_FLAGS));
    let direction = if (flags ^ 1) & 1 != 0 { 0 } else { 3 };
    let f = focus_move(c, me, this_full, direction)?;
    if (f & 0x100) != 0 {
        let ev = call_full(
            c,
            UI_OBJECT_GET_EVENT_THREAD,
            [this_full, 8, 0, 0, 0, 0, 0, 0],
        )?;
        if ev != 0xffff {
            let screen = c.lw(me.wrapping_add(OBJECT_SCREEN));
            if screen != 0 {
                call_full(c, UI_SCREEN_START_THREAD, [screen, ev, 1, 0, 0, 0, 0, 0])?;
            }
        }
    }
    let result = if (f & 1) != 0 {
        1
    } else if (f & 0x10) != 0 {
        call_full(c, UI_OBJECT_GET_USER_DATA, [this_full, 0, 0, 0, 0, 0, 0, 0])?
    } else {
        0
    };
    listener_notify(c, listener, result)?;
    Ok(1)
}

/// Down/next case: increment the current entry (`current + 1 < count`), else wrap to 0 when flags
/// bit 7 is set, notify focus 9 when it moved, move focus in direction 1 (flags clear) or 2
/// (flags bit 0), start the event thread for event 9 when the move reports bit 8 and the screen
/// is non-null, then compute the result (1 for move bit 0, else `GetUserData(self, 0)` for bit 4,
/// else 0), notify the listener and return 1.
fn down_case(c: &mut Cpu, me: u32, this_full: u64, listener: u64) -> R<u64> {
    let cur = c.lbu(me.wrapping_add(LIST_CURRENT));
    let next = sx(cur.wrapping_add(1) as u32);
    let count = c.lbu(me.wrapping_add(LIST_COUNT));
    if (next as i64) < (count as i64) {
        c.sb(me.wrapping_add(LIST_CURRENT), next);
        focus_notify(c, me, this_full, 9)?;
    } else {
        let flags = c.lw(me.wrapping_add(OBJECT_FLAGS));
        if (flags as u32 >> 7) & 1 != 0 {
            c.sb(me.wrapping_add(LIST_CURRENT), 0);
            focus_notify(c, me, this_full, 9)?;
        }
    }
    let flags = c.lw(me.wrapping_add(OBJECT_FLAGS));
    let direction = if (flags ^ 1) & 1 != 0 { 1 } else { 2 };
    let f = focus_move(c, me, this_full, direction)?;
    if (f & 0x100) != 0 {
        let ev = call_full(
            c,
            UI_OBJECT_GET_EVENT_THREAD,
            [this_full, 9, 0, 0, 0, 0, 0, 0],
        )?;
        if ev != 0xffff {
            let screen = c.lw(me.wrapping_add(OBJECT_SCREEN));
            if screen != 0 {
                call_full(c, UI_SCREEN_START_THREAD, [screen, ev, 1, 0, 0, 0, 0, 0])?;
            }
        }
    }
    let result = if (f & 1) != 0 {
        1
    } else if (f & 0x10) != 0 {
        call_full(c, UI_OBJECT_GET_USER_DATA, [this_full, 0, 0, 0, 0, 0, 0, 0])?
    } else {
        0
    };
    listener_notify(c, listener, result)?;
    Ok(1)
}

/// Accept case: notify focus 6, move focus in direction 4, start the event thread for event 3
/// when the move reports bit 8 (with no screen null check on this path), then compute the result
/// (`GetUserData(self, 1)` for move bit 0, else `GetUserData(self, 0)` for bit 4, else 0), notify
/// the listener and return 1.
fn accept_case(c: &mut Cpu, me: u32, this_full: u64, listener: u64) -> R<u64> {
    focus_notify(c, me, this_full, 6)?;
    let f = focus_move(c, me, this_full, 4)?;
    if (f & 0x100) != 0 {
        let ev = call_full(
            c,
            UI_OBJECT_GET_EVENT_THREAD,
            [this_full, 3, 0, 0, 0, 0, 0, 0],
        )?;
        if ev != 0xffff {
            let screen = c.lw(me.wrapping_add(OBJECT_SCREEN));
            call_full(c, UI_SCREEN_START_THREAD, [screen, ev, 1, 0, 0, 0, 0, 0])?;
        }
    }
    let result = if (f & 1) != 0 {
        call_full(c, UI_OBJECT_GET_USER_DATA, [this_full, 1, 0, 0, 0, 0, 0, 0])?
    } else if (f & 0x10) != 0 {
        call_full(c, UI_OBJECT_GET_USER_DATA, [this_full, 0, 0, 0, 0, 0, 0, 0])?
    } else {
        0
    };
    listener_notify(c, listener, result)?;
    Ok(1)
}

// --- UIListBox_HandleInput (0x399970). ---------------------------------------------------------

/// `bool UIListBox_HandleInput(UIListBox* self, Input* in)` (0x399970): with no entries return 0;
/// resolve the sound listener from the state data (`+0x14`) or the default at `gp + 0x2968`; test
/// the input's virtual slots in order (up 19 then 18, down 20 then 17, accept 6) with the list
/// flags deciding which direction bit applies; return 1 when a case ran and notified the listener,
/// else 0.
pub fn ui_list_box_handle_input(c: &mut Cpu, this_full: u64, input_full: u64) -> R<u64> {
    let me = this_full as u32;
    if c.lbu(me.wrapping_add(LIST_COUNT)) == 0 {
        return Ok(0);
    }
    let default_listener = sx((c.g[GP][0] as u32).wrapping_add(GP_LISTENER));
    let state = call_full(
        c,
        UI_OBJECT_GET_STATE_DATA,
        [this_full, 0, 0, 0, 0, 0, 0, 0],
    )?;
    let override_listener = c.lw((state as u32).wrapping_add(STATE_LISTENER));
    let listener = if override_listener != 0 {
        override_listener
    } else {
        default_listener
    };
    if input_slot(c, input_full, SLOT_INPUT_19)? != 0 {
        let flags = c.lw(me.wrapping_add(OBJECT_FLAGS));
        if (flags ^ 1) & 1 != 0 {
            return up_case(c, me, this_full, listener);
        }
    }
    if input_slot(c, input_full, SLOT_INPUT_18)? != 0 {
        let flags = c.lw(me.wrapping_add(OBJECT_FLAGS));
        if (flags & 1) != 0 {
            return up_case(c, me, this_full, listener);
        }
    }
    if input_slot(c, input_full, SLOT_INPUT_20)? != 0 {
        let flags = c.lw(me.wrapping_add(OBJECT_FLAGS));
        if (flags ^ 1) & 1 != 0 {
            return down_case(c, me, this_full, listener);
        }
    }
    if input_slot(c, input_full, SLOT_INPUT_17)? != 0 {
        let flags = c.lw(me.wrapping_add(OBJECT_FLAGS));
        if (flags & 1) != 0 {
            return down_case(c, me, this_full, listener);
        }
    }
    if input_slot(c, input_full, SLOT_INPUT_ACCEPT)? != 0 {
        return accept_case(c, me, this_full, listener);
    }
    Ok(0)
}

fn a_ui_list_box_handle_input(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ui_list_box_handle_input(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[(
    0x0039_9970,
    a_ui_list_box_handle_input,
    "UIListBox_HandleInput",
)];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell, Map, FAKE};
    use crate::difftest::{fill, Rng, DATA, GAME_GP};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, GP, RA, V0};
    use ssx3_ee_rt::cpu::sx;
    use std::ptr::addr_of_mut;

    /// This module's gate word and magic (`target/gate/native/n28/gates.tsv` row `uiengine_4`).
    const GATE: u32 = DATA + 0x4030;
    const MAGIC: u32 = 0x5e28_0006;

    /// Private fixture range: `DATA + 0x174_0000 .. DATA + 0x178_0000`.
    const F: u32 = DATA + 0x174_0000;
    const CFG: u32 = F;
    const RESULT: u32 = F + 0x200;
    const CFG_STATE: u32 = CFG + 0x00;
    const CFG_EVENTS: u32 = CFG + 0x08;
    const CFG_USER_DATA: u32 = CFG + 0x10;
    const CFG_FORCE: u32 = CFG + 0x30;
    const CFG_FLAGS_MUT: u32 = CFG + 0x90;
    const CFG_MUTATE: u32 = CFG + 0x98;
    const CFG_UNWIND: u32 = CFG + 0x9c;
    const CFG_CALLS: u32 = CFG + 0xa0;

    const ME: u32 = F + 0x1000;
    const SCR: u32 = F + 0x2000;
    const OWNER: u32 = F + 0x2200;
    const OWNER_VT: u32 = F + 0x2400;
    const INPUT: u32 = F + 0x3000;
    const INPUT_VT: u32 = F + 0x3200;
    const INPUT_VT2: u32 = F + 0x3400;
    const STATE: u32 = F + 0x4000;
    const LISTENER: u32 = F + 0x4200;
    const LISTENER_VT: u32 = F + 0x4400;

    /// Forced virtual answers: input slots 19/18/20/17/6, focus notify/move, listener, then the
    /// alternate vtable's slots 18/20/17/6.
    const IDX_SLOT19: u32 = 0;
    const IDX_SLOT18: u32 = 1;
    const IDX_SLOT20: u32 = 2;
    const IDX_SLOT17: u32 = 3;
    const IDX_ACCEPT: u32 = 4;
    const IDX_FOCUS_NOTIFY: u32 = 5;
    const IDX_FOCUS_MOVE: u32 = 6;
    const IDX_LISTENER: u32 = 7;
    const IDX_ALT18: u32 = 8;
    const IDX_ALT20: u32 = 9;
    const IDX_ALT17: u32 = 10;
    const IDX_ALT_ACCEPT: u32 = 11;

    fn put8(c: &mut Cpu, a: u32, v: u8) {
        c.bus.write8(a, v);
    }

    fn put16(c: &mut Cpu, a: u32, v: u16) {
        c.bus.write16(a, v);
    }

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put64(c: &mut Cpu, a: u32, v: u64) {
        c.bus.write64(a, v);
    }

    fn full64(r: &mut Rng) -> u64 {
        ((r.next_u32() as u64) << 32) | r.next_u32() as u64
    }

    fn high_bits(r: &mut Rng, seed: u32) -> u64 {
        match seed % 4 {
            0 => 0,
            1 => 0xdead_beef_0000_0000,
            2 => 0xffff_ffff_0000_0000,
            _ => full64(r) & 0xffff_ffff_0000_0000,
        }
    }

    fn delta_for(seed: u32, r: &mut Rng) -> i16 {
        let base = match seed % 5 {
            0 => 0i16,
            1 => 4,
            2 => -4,
            3 => 0x7ffc,
            _ => i16::MIN,
        };
        if seed % 7 == 6 {
            (r.next_u32() as i16) & !3
        } else {
            base
        }
    }

    fn fake_target(i: u32) -> u32 {
        FAKE + 0x10 * i
    }

    fn slot(c: &mut Cpu, vt: u32, off: u32, delta: i16, target: u32) {
        put16(c, vt + off, delta as u16);
        put32(c, vt + off + 4, target);
    }

    // --- Gated fake callees. -------------------------------------------------------------------

    fn answer(c: &mut Cpu, v: u64) {
        c.g[V0][0] = v;
        c.pc = c.g[RA][0] as u32;
    }

    fn maybe_unwind(c: &mut Cpu) -> bool {
        let target = c.bus.read32(CFG_UNWIND);
        if target == u32::MAX {
            return false;
        }
        let n = c.bus.read32(CFG_CALLS);
        c.bus.write32(CFG_CALLS, n + 1);
        if n == target {
            c.pc = 0xdead_0000 | (n << 4);
            true
        } else {
            false
        }
    }

    fn fake_get_state_data(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_get_state_data),
                ssx3_ee::s13::f_0039ff50__generated,
            );
        }
        if maybe_unwind(c) {
            return;
        }
        let value = c.bus.read64(CFG_STATE);
        answer(c, value);
    }

    fn fake_get_event_thread(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_get_event_thread),
                ssx3_ee::s13::f_0039ff78__generated,
            );
        }
        if maybe_unwind(c) {
            return;
        }
        let value = c.bus.read64(CFG_EVENTS);
        answer(c, value);
    }

    fn fake_start_thread(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_start_thread),
                ssx3_ee::s13::f_0039c870__generated,
            );
        }
        if maybe_unwind(c) {
            return;
        }
        answer(c, 0);
    }

    fn fake_get_user_data(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_get_user_data),
                ssx3_ee::s13::f_003a0318__generated,
            );
        }
        if maybe_unwind(c) {
            return;
        }
        let flag = (c.g[A1][0] as u32) & 1;
        let value = c.bus.read64(CFG_USER_DATA + 8 * flag);
        answer(c, value);
    }

    fn install_fakes() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_0039FF50),
                fake_get_state_data,
                prev_cell(fake_get_state_data),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_0039FF78),
                fake_get_event_thread,
                prev_cell(fake_get_event_thread),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_0039C870),
                fake_start_thread,
                prev_cell(fake_start_thread),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003A0318),
                fake_get_user_data,
                prev_cell(fake_get_user_data),
            );
        });
    }

    // --- Virtual slot answers and mutations. ---------------------------------------------------

    /// Forced answers for the synthetic vtable targets `FAKE + 0x10 * i`, plus the fixture's
    /// call-time mutations: focus notify rewrites the flags word, focus move zeroes the screen,
    /// and input slot 19 swaps the input vtable to its alternate table.
    fn forced_virtual(c: &mut Cpu, r: &[u64; 7]) -> Map {
        let target = r[0] as u32;
        if !(FAKE..FAKE + 0x100).contains(&target) || (target - FAKE) % 0x10 != 0 {
            return Map::Keep;
        }
        let idx = (target - FAKE) / 0x10;
        let mutate = c.bus.read32(CFG_MUTATE);
        if mutate & 1 != 0 && idx == IDX_FOCUS_NOTIFY {
            let flags = c.bus.read64(CFG_FLAGS_MUT) as u32;
            c.bus.write32(ME + OBJECT_FLAGS, flags);
        }
        if mutate & 2 != 0 && idx == IDX_FOCUS_MOVE {
            c.bus.write32(ME + OBJECT_SCREEN, 0);
        }
        if mutate & 4 != 0 && idx == IDX_SLOT19 {
            c.bus.write32(INPUT + INPUT_VTABLE, INPUT_VT2);
        }
        let answer = c.bus.read64(CFG_FORCE + 8 * idx);
        Map::AsWith(*r, answer)
    }

    const TRUTHY: [u64; 4] = [
        1,
        0x0000_0001_0000_0000,
        0xffff_ffff_0000_0000,
        0x1234_5678_9abc_def0,
    ];

    fn prepare(c: &mut Cpu, seed: u32) -> Rng {
        install_fakes();
        let r = fakes::machine(c, seed, MAGIC as u64 ^ 0x0039_9970, 0);
        c.pc = 0x0039_9970;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        for i in 0..0x100u32 {
            put32(c, CFG.wrapping_add(4 * i), 0);
        }
        put32(c, CFG_UNWIND, u32::MAX);
        put64(c, RESULT, 0);
        put64(c, RESULT + 8, 0);
        c.bus.write32(GATE, MAGIC);
        r
    }

    // --- UIListBox_HandleInput. ---------------------------------------------------------------
    // Branches reached (case = seed % 32): count 0 early return; slot 19+clear and slot 18+bit0
    // up cases with current nonzero (decrement+notify), zero without/with wrap bit 7 (count-1
    // notify), flags reload after notify changing direction; slot 20+clear and slot 17+bit0 down
    // cases with next<count increment, next>=count without/with wrap, flags reload after notify;
    // accept slot 6 with event 0xffff, real event and noncanonical low-0xffff event, screen
    // non-null and null (mutated on focus move; up/down skip the thread, accept passes 0), move
    // results 0/1/0x10/0x100/0x110/0x101/0x111 and high-only, GetUserData 0 and 1 with whole
    // results forwarded to the listener, default/override/null listener, vtable re-read on the
    // next input slot, signed deltas, and unwind at GetStateData, GetEventThread, StartThread
    // and GetUserData.

    fn old_ui_list_box_handle_input(c: &mut Cpu) {
        ssx3_ee::s13::f_00399970__generated(c);
        if c.pc < 0xdead_0000 {
            let v = c.g[V0][0];
            c.bus.write64(RESULT, v);
            c.bus.write64(RESULT + 8, c.pc as u64);
        }
    }

    fn new_ui_list_box_handle_input(c: &mut Cpu) {
        a_ui_list_box_handle_input(c);
        if c.pc < 0xdead_0000 {
            let v = c.g[V0][0];
            c.bus.write64(RESULT, v);
            c.bus.write64(RESULT + 8, c.pc as u64);
        }
    }

    #[test]
    fn ui_list_box_handle_input_boundary() {
        fakes::boundary_mapped(
            old_ui_list_box_handle_input,
            new_ui_list_box_handle_input,
            128,
            &|c, seed| {
                let mut r = prepare(c, seed);
                let case = seed % 32;
                let t = |seed: u32| TRUTHY[(seed as usize) % TRUTHY.len()];
                let z = 0u64;
                let real = 0x0000_0001_0000_1234u64 ^ ((seed as u64) << 8);
                let low_ffff = 0x0000_0001_0000_ffffu64;
                let mut count = 5u8;
                let mut current = 1u8;
                let mut flags = 0x0000_0020u32;
                let mut s19 = z;
                let mut s18 = z;
                let mut s20 = z;
                let mut s17 = z;
                let mut s6 = z;
                let mut mv = z;
                let mut ev = real;
                let mut override_listener = true;
                let mut gp_null = false;
                let mut mutate = 0u32;
                let mut flags_mut = flags;
                let mut unwind = u32::MAX;
                match case {
                    0 => {
                        count = 0;
                    }
                    1 => {
                        current = 2;
                        s19 = t(seed);
                        flags = 0x20;
                    }
                    2 => {
                        current = 0;
                        flags = 0x20;
                        s19 = t(seed);
                        mv = 0x100;
                        ev = 0xffff;
                        override_listener = true;
                    }
                    3 => {
                        count = 5;
                        current = 0;
                        flags = 0xa0;
                        s19 = t(seed);
                        mv = 0x101;
                        ev = real;
                        override_listener = true;
                    }
                    4 => {
                        current = 1;
                        flags = 0x20;
                        s19 = t(seed);
                        mv = 0x110;
                        ev = low_ffff;
                        mutate = 1;
                        flags_mut = flags | 1;
                        override_listener = true;
                    }
                    5 => {
                        current = 2;
                        flags = 0x20;
                        s19 = t(seed);
                        mv = 0x100;
                        ev = real;
                        mutate = 2;
                        override_listener = false;
                    }
                    6 => {
                        current = 3;
                        flags = 0x21;
                        s18 = t(seed);
                        mv = 1;
                        override_listener = true;
                    }
                    7 => {
                        count = 4;
                        current = 0;
                        flags = 0xa1;
                        s19 = t(seed);
                        s18 = t(seed + 1);
                        mv = 0;
                        override_listener = false;
                        gp_null = true;
                    }
                    8 => {
                        flags = 0x20;
                        s18 = t(seed);
                        s20 = t(seed + 1);
                    }
                    9 => {
                        count = 5;
                        current = 1;
                        flags = 0x20;
                        s20 = t(seed);
                        mv = 0x110;
                        ev = real;
                        override_listener = true;
                    }
                    10 => {
                        count = 3;
                        current = 2;
                        flags = 0x20;
                        s20 = t(seed);
                        mv = 1;
                        ev = 0xffff;
                        override_listener = false;
                    }
                    11 => {
                        count = 3;
                        current = 2;
                        flags = 0xa0;
                        s20 = t(seed);
                        mv = 0x100;
                        ev = 0xffff;
                        override_listener = true;
                    }
                    12 => {
                        count = 1;
                        current = 0;
                        flags = 0xa0;
                        s20 = t(seed);
                        mv = 0x101;
                        ev = real;
                        mutate = 2 | 1;
                        flags_mut = flags | 1;
                        override_listener = true;
                    }
                    13 => {
                        count = 6;
                        current = 4;
                        flags = 0x21;
                        s17 = t(seed);
                        mv = 0;
                        override_listener = true;
                    }
                    14 => {
                        count = 2;
                        current = 0;
                        flags = 0x21;
                        s20 = t(seed);
                        s17 = t(seed + 1);
                        mv = 0x110;
                        ev = real;
                        override_listener = true;
                    }
                    15 => {
                        flags = 0x20;
                        s17 = t(seed);
                        s6 = t(seed + 1);
                        mv = 0x10;
                        ev = 0xffff;
                        override_listener = false;
                    }
                    16 => {
                        flags = 0x20;
                        s6 = t(seed);
                        mv = 0x101;
                        ev = real;
                        override_listener = true;
                    }
                    17 => {
                        flags = 0x20;
                        s6 = t(seed);
                        mv = 0x110;
                        ev = 0xffff;
                        override_listener = false;
                    }
                    18 => {
                        flags = 0x20;
                        s6 = t(seed);
                        mv = 0x100;
                        ev = real;
                        mutate = 2;
                        override_listener = true;
                    }
                    19 => {
                        flags = 0x20;
                        s6 = t(seed);
                        mv = 0x11;
                        ev = 0xffff;
                        override_listener = true;
                    }
                    20 => {
                        flags = 0x20;
                    }
                    21 => {
                        flags = 0x20;
                        s6 = t(seed);
                        mv = 0x10;
                        ev = real;
                        override_listener = false;
                        gp_null = true;
                    }
                    22 => {
                        count = 5;
                        current = 2;
                        flags = 0x21;
                        s19 = 0;
                        s18 = 0;
                        mutate = 4;
                        mv = 0;
                        override_listener = false;
                    }
                    23 => {
                        count = 4;
                        current = 1;
                        flags = 0x20;
                        s19 = 0;
                        s20 = 0;
                        mutate = 4;
                        mv = 0;
                        override_listener = true;
                    }
                    24 => {
                        unwind = 0;
                        flags = 0x20;
                        s19 = t(seed);
                    }
                    25 => {
                        current = 2;
                        flags = 0x20;
                        s19 = t(seed);
                        mv = 0x100;
                        ev = real;
                        unwind = 1;
                    }
                    26 => {
                        current = 2;
                        flags = 0x20;
                        s19 = t(seed);
                        mv = 0x10;
                        unwind = 1;
                    }
                    27 => {
                        current = 2;
                        flags = 0x20;
                        s19 = t(seed);
                        mv = 0x100;
                        ev = real;
                        unwind = 2;
                    }
                    28 => {
                        count = 5;
                        current = 1;
                        flags = 0x20;
                        s20 = t(seed);
                        mv = 0x110;
                        ev = low_ffff;
                        override_listener = true;
                    }
                    29 => {
                        flags = 0x20;
                        s6 = t(seed);
                        mv = 0x110;
                        ev = real;
                        override_listener = false;
                    }
                    30 => {
                        flags = 0x20;
                        s6 = t(seed);
                        mv = 0x111;
                        ev = real;
                        override_listener = false;
                        gp_null = true;
                    }
                    _ => {
                        current = 0;
                        flags = 0x20;
                        s19 = t(seed);
                        mv = 0x110;
                        ev = real;
                        override_listener = true;
                    }
                }
                fill(c, &mut r, ME, 0x340 / 4);
                fill(c, &mut r, SCR, 0x100 / 4);
                fill(c, &mut r, OWNER, 0x40 / 4);
                fill(c, &mut r, OWNER_VT, 0x100 / 4);
                fill(c, &mut r, INPUT, 0x40 / 4);
                fill(c, &mut r, INPUT_VT, 0x100 / 4);
                fill(c, &mut r, INPUT_VT2, 0x100 / 4);
                fill(c, &mut r, STATE, 0x40 / 4);
                fill(c, &mut r, LISTENER, 0x20 / 4);
                fill(c, &mut r, LISTENER_VT, 0x40 / 4);
                slot(
                    c,
                    OWNER_VT,
                    SLOT_FOCUS_NOTIFY,
                    delta_for(seed, &mut r),
                    fake_target(IDX_FOCUS_NOTIFY),
                );
                slot(
                    c,
                    OWNER_VT,
                    SLOT_FOCUS_MOVE,
                    delta_for(seed + 1, &mut r),
                    fake_target(IDX_FOCUS_MOVE),
                );
                slot(
                    c,
                    INPUT_VT,
                    SLOT_INPUT_19,
                    delta_for(seed + 2, &mut r),
                    fake_target(IDX_SLOT19),
                );
                slot(
                    c,
                    INPUT_VT,
                    SLOT_INPUT_18,
                    delta_for(seed + 3, &mut r),
                    fake_target(IDX_SLOT18),
                );
                slot(
                    c,
                    INPUT_VT,
                    SLOT_INPUT_20,
                    delta_for(seed + 4, &mut r),
                    fake_target(IDX_SLOT20),
                );
                slot(
                    c,
                    INPUT_VT,
                    SLOT_INPUT_17,
                    delta_for(seed + 5, &mut r),
                    fake_target(IDX_SLOT17),
                );
                slot(
                    c,
                    INPUT_VT,
                    SLOT_INPUT_ACCEPT,
                    delta_for(seed + 6, &mut r),
                    fake_target(IDX_ACCEPT),
                );
                slot(
                    c,
                    INPUT_VT2,
                    SLOT_INPUT_19,
                    delta_for(seed + 7, &mut r),
                    fake_target(IDX_SLOT19),
                );
                slot(
                    c,
                    INPUT_VT2,
                    SLOT_INPUT_18,
                    delta_for(seed + 8, &mut r),
                    fake_target(IDX_ALT18),
                );
                slot(
                    c,
                    INPUT_VT2,
                    SLOT_INPUT_20,
                    delta_for(seed + 9, &mut r),
                    fake_target(IDX_ALT20),
                );
                slot(
                    c,
                    INPUT_VT2,
                    SLOT_INPUT_17,
                    delta_for(seed + 10, &mut r),
                    fake_target(IDX_ALT17),
                );
                slot(
                    c,
                    INPUT_VT2,
                    SLOT_INPUT_ACCEPT,
                    delta_for(seed + 11, &mut r),
                    fake_target(IDX_ALT_ACCEPT),
                );
                slot(
                    c,
                    LISTENER_VT,
                    SLOT_LISTENER_NOTIFY,
                    delta_for(seed + 12, &mut r),
                    fake_target(IDX_LISTENER),
                );
                put32(c, ME + OBJECT_FLAGS, flags);
                put32(c, ME + OBJECT_SCREEN, SCR);
                put8(c, ME + LIST_COUNT, count);
                put8(c, ME + LIST_CURRENT, current);
                put32(c, SCR + SCREEN_OWNER, OWNER);
                put32(c, OWNER + VTABLE_PTR, OWNER_VT);
                put32(c, INPUT + INPUT_VTABLE, INPUT_VT);
                put32(
                    c,
                    STATE + STATE_LISTENER,
                    if override_listener { LISTENER } else { 0 },
                );
                put32(c, LISTENER, LISTENER_VT);
                put32(c, GAME_GP + GP_LISTENER, LISTENER_VT);
                if gp_null {
                    c.g[GP][0] = 0xffff_d698;
                }
                put64(c, CFG_STATE, high_bits(&mut r, seed) | STATE as u64);
                put64(c, CFG_EVENTS, ev);
                put64(c, CFG_USER_DATA, 0x0000_0002_0000_0100u64 ^ (seed as u64));
                put64(
                    c,
                    CFG_USER_DATA + 8,
                    0x0000_0003_0000_0200u64 ^ (seed as u64),
                );
                let alt = if case == 22 || case == 23 {
                    t(seed + 7)
                } else {
                    0
                };
                let alt20 = if case == 23 { t(seed + 9) } else { 0 };
                let forces = [s19, s18, s20, s17, s6, 0, mv, 0, alt, alt20, 0, 0];
                for (i, v) in forces.into_iter().enumerate() {
                    put64(c, CFG_FORCE + 8 * i as u32, v);
                }
                put64(c, CFG_FLAGS_MUT, flags_mut as u64);
                put32(c, CFG_MUTATE, mutate);
                put32(c, CFG_UNWIND, unwind);
                put32(c, CFG_CALLS, 0);
                let this_full = high_bits(&mut r, seed) | ME as u64;
                let input_full = high_bits(&mut r, seed / 2 + 1) | INPUT as u64;
                c.g[A0][0] = this_full;
                c.g[A1][0] = input_full;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            forced_virtual,
            &[],
        );
    }
}
