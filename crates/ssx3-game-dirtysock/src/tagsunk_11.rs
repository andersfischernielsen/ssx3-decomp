//! `tagsunk_11` (dirtysock), native (`docs/plans/single-loop.md`, cluster n21, list
//! `list-n21-dirtysock-tagsunk-11`): the memory-card error mapper, the USB keyboard
//! destructor, the voip debug-printf stub, the lobby list clear and the two BuddyMan vector
//! inserts.
//!
//! Objects stay in guest RAM at their real addresses and layouts, reached through the named
//! field offsets below. Calls to every other function stay `gcall`s by address (same-file calls
//! included) so the call logs match the generated twins'. The two BuddyMan insert paths share
//! one typed helper; their old bodies differ only in their return addresses.
//!
//! `cVoipMan_DebugPrintfStub` spills the varargs registers into its old `0x80`-byte frame only
//! to return them to nobody; the typed body returns `a0` whole and keeps no frame. The
//! `McMapError` dispatcher's four `.rodata` jump tables (0x480fe0, 0x481020, 0x481040,
//! 0x481060) are a direct match on the mode word with the full 64-bit error-code comparisons
//! preserved.
//!
//! Floats: none. Not reproduced on purpose: cycle charges, guest stack frames and register
//! saves, the varargs stack spill, event back-edge delivery in `LobbyMan_ListClear`'s loop
//! (native code charges no cycles, so the 60 Hz boundary fixtures never make an event due),
//! and stale argument registers for callees that ignore them. Kernel services: none.

use crate::abi::set_ret;
use crate::call::Unwound;
use crate::events::{deliver_event_here, event_due};
use ssx3_ee_rt::cpu::{Cpu, reg::*};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt};

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

// --- Guest state and offsets. ------------------------------------------------------------------

/// Shared-login operation word at `gp+0x2e4`.
const GP_SHARED_LOGIN_MODE: u32 = 0x2e4;

/// `cUsbKeyboard`: the opened/active word at `+0x460`.
const USB_KEYBOARD_ACTIVE: u32 = 0x460;

/// `LobbyMan` list head pointer at `+4`; the loop back-edge head.
const LOBBY_LIST_HEAD: u32 = 0x4;
const LOBBY_LIST_CLEAR_LOOP_HEAD: u32 = 0x0026_70f0;

/// `vec`: first, last and capacity pointers; BuddyMan's insertion uses the shared `StlBlock`
/// allocation tag and flags.
const BUDDY_VEC_FIRST: u32 = 0x4;
const BUDDY_VEC_LAST: u32 = 0x8;
const BUDDY_VEC_CAP: u32 = 0xc;
const BUDDY_ALLOC_TAG: u32 = 0x0048_04a8;
const BUDDY_ALLOC_FLAGS: u32 = 0x2000_0000;

/// Full 64-bit comparisons of the memory-card error mapper (its `a1` is a whole-register copy of
/// `a0`, so noncanonical high words matter).
const NEG6: u64 = 0xffff_ffff_ffff_fffa;
const NEG5: u64 = 0xffff_ffff_ffff_fffb;
const NEG4: u64 = 0xffff_ffff_ffff_fffc;
const NEG3: u64 = 0xffff_ffff_ffff_fffd;
const NEG2: u64 = 0xffff_ffff_ffff_fffe;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

/// The low word after a signed 32-bit shift right by two and back left by two (the old bodies'
/// alignment of a `memmove` byte count).
#[inline]
fn align4_bytes(v: u32) -> u32 {
    (((v as i32) >> 2) as u32) << 2
}

/// The mode-table arms shared by modes 2 and 7.
#[inline]
fn mc_neg4_or_neg2(err: u64) -> u32 {
    if err == NEG4 {
        4
    } else if err == NEG2 {
        9
    } else {
        3
    }
}

/// Mode 4's table at 0x481020, indexed by the sign-extended low word `err + 7` in 0..6.
fn mc_table_mode4(err: u64) -> u32 {
    let idx = (err as u32).wrapping_add(7);
    if (idx as i32) < 0 || (idx as i32) >= 6 {
        return 3;
    }
    match idx {
        0 => 13,
        1 => 3,
        2 => 13,
        3 => 4,
        4 => 13,
        5 => 9,
        _ => 3,
    }
}

/// Modes 5 and 14 share the table at 0x481040/0x481060, indexed by `err + 8` in 0..7.
fn mc_table_mode5_or_14(err: u64) -> u32 {
    let idx = (err as u32).wrapping_add(8);
    if (idx as i32) < 0 || (idx as i32) >= 7 {
        return 3;
    }
    match idx {
        0 => 13,
        1 => 3,
        2 => 3,
        3 => 13,
        4 => 4,
        5 => 14,
        6 => 9,
        _ => 3,
    }
}

/// Mode 6's signed comparisons.
fn mc_mode6(err: u64) -> u32 {
    if err == NEG4 {
        4
    } else if (err as i64) < -3 {
        if err == NEG5 { 13 } else { 3 }
    } else if err == NEG2 {
        9
    } else {
        3
    }
}

/// Mode 11's signed comparisons.
fn mc_mode11(err: u64) -> u32 {
    if err == NEG3 {
        14
    } else if (err as i64) < -2 {
        if err == NEG4 { 8 } else { 3 }
    } else if err == NEG2 {
        9
    } else {
        3
    }
}

/// Modes 12 and 13 share this signed comparison chain.
fn mc_mode12(err: u64) -> u32 {
    if err == NEG5 {
        5
    } else if (err as i64) < -4 {
        if err == NEG6 { 6 } else { 3 }
    } else if err == NEG4 {
        4
    } else if err == NEG2 {
        9
    } else {
        3
    }
}

// --- Functions. --------------------------------------------------------------------------------

/// `int cSharedLoginMan_McMapError(int err)` (0x266578): map a memory-card error code to a
/// result code through the four jump tables selected by `gp+0x2e4`.
pub fn c_shared_login_man_mc_map_error(c: &mut Cpu, err: u64) -> R<u32> {
    let mode = rd32(c, (c.g[GP][0] as u32).wrapping_add(GP_SHARED_LOGIN_MODE));
    let idx = mode.wrapping_sub(1);
    if idx >= 14 {
        return Ok(3);
    }
    Ok(match idx {
        0 => 3,
        1 => mc_neg4_or_neg2(err),
        2 => 3,
        3 => mc_table_mode4(err),
        4 => mc_table_mode5_or_14(err),
        5 => mc_mode6(err),
        6 => mc_neg4_or_neg2(err),
        7 => {
            if err == NEG4 {
                4
            } else if err == NEG2 {
                9
            } else {
                17
            }
        }
        8 => {
            if err == NEG2 {
                17
            } else {
                3
            }
        }
        9 => 3,
        10 => mc_mode11(err),
        11 | 12 => mc_mode12(err),
        _ => mc_table_mode5_or_14(err),
    })
}

/// `void cUsbKeyboard_dtor(cUsbKeyboard* self, int flags)` (0x266850): shut the keyboard down
/// when opened (`UsbKb_Shutdown`, then clear the word at self+0x460), and delete the object when
/// bit 0 of `flags` is set. The old body leaves `flags & 1` in `v0` when it does not delete, or
/// the delete callee's `v0` when it does.
pub fn c_usb_keyboard_dtor(c: &mut Cpu, this: u32, flags: u32) -> R<u32> {
    if rd32(c, this.wrapping_add(USB_KEYBOARD_ACTIVE)) != 0 {
        crate::buddyapi_6::call_usb_kb_shutdown(c)?;
        c.sw(this.wrapping_add(USB_KEYBOARD_ACTIVE), 0);
    }
    if flags & 1 != 0 {
        ssx3_game_mem::delete::call_builtin_delete_a(c, this)
    } else {
        Ok(flags & 1)
    }
}

/// `void* cVoipMan_DebugPrintfStub(void* self, ...)` (0x266fc0): varargs stub that returns
/// `self` unchanged; the old frame's spills are private and unread.
pub fn c_voip_man_debug_printf_stub(_c: &mut Cpu, self_: u64) -> R<u64> {
    Ok(self_)
}

/// `void LobbyMan_ListClear(list* self)` (0x2670c8): delete every node of the circular list
/// headed at `self+4`, then re-link the head to itself. The old body leaves the head pointer in
/// `v0`.
pub fn lobby_man_list_clear(c: &mut Cpu, this: u32) -> R<u32> {
    let head = rd32(c, this.wrapping_add(LOBBY_LIST_HEAD));
    let first = rd32(c, head);
    let mut tail_head = head;
    if first != head {
        let mut node = first;
        loop {
            let next = rd32(c, node);
            ssx3_game_mem::delete::call_builtin_delete_a(c, node)?;
            let current_head = rd32(c, this.wrapping_add(LOBBY_LIST_HEAD));
            tail_head = current_head;
            if next == current_head {
                break;
            }
            node = next;
            if event_due(c) {
                deliver_event_here(c, LOBBY_LIST_CLEAR_LOOP_HEAD);
            }
        }
    }
    c.sw(tail_head, tail_head as u64);
    let head_for_prev = rd32(c, this.wrapping_add(LOBBY_LIST_HEAD));
    c.sw(head_for_prev.wrapping_add(4), head_for_prev as u64);
    Ok(tail_head)
}

/// The pointer-vector insert shared by `BuddyMan_MessageVectorInsert` and
/// `BuddyMan_ChallengerVectorInsert`: insert `*x` at `pos`, growing (allocate, copy, free) when
/// full. Loads, calls and stores stay in the old body's order for aliasing inputs.
fn buddy_vector_insert(c: &mut Cpu, this: u32, pos: u32, xref: u32) -> R<u32> {
    let last = rd32(c, this.wrapping_add(BUDDY_VEC_LAST));
    let cap = rd32(c, this.wrapping_add(BUDDY_VEC_CAP));
    if last != cap {
        let a0 = if last == 0 {
            rd32(c, this.wrapping_add(BUDDY_VEC_LAST))
        } else {
            let prev = rd32(c, last.wrapping_sub(4));
            c.sw(last, prev as u64);
            rd32(c, this.wrapping_add(BUDDY_VEC_LAST))
        };
        let a2_raw = a0.wrapping_sub(4).wrapping_sub(pos);
        let new_last = a0.wrapping_add(4);
        let a2 = align4_bytes(a2_raw);
        c.sw(this.wrapping_add(BUDDY_VEC_LAST), new_last as u64);
        let x_val = rd32(c, xref);
        let dest = a0.wrapping_sub(a2);
        let ret = ssx3_game_sys::string::call_memmove(c, dest, pos, a2)?;
        c.sw(pos, x_val as u64);
        return Ok(ret);
    }
    let first = rd32(c, this.wrapping_add(BUDDY_VEC_FIRST));
    let count = ((last.wrapping_sub(first) as i32) >> 2) as u32;
    let mut grow = 1u32;
    if count != 0 {
        grow = count.wrapping_shl(1);
    }
    let need_grow = grow != 1;
    let alloc_size = grow.wrapping_shl(2);
    let (newbuf, newcap) = if need_grow {
        let p = ssx3_game_mem::allocate::call_operator_new_named_a(
            c,
            alloc_size,
            BUDDY_ALLOC_TAG,
            BUDDY_ALLOC_FLAGS,
            0,
        )?;
        (p, alloc_size)
    } else {
        let p = ssx3_game_mem::allocate::call_ea_mem_alloc_named_a(
            c,
            4,
            BUDDY_ALLOC_TAG,
            BUDDY_ALLOC_FLAGS,
            0,
        )?;
        (p, 4u32)
    };
    let first_after_alloc = rd32(c, this.wrapping_add(BUDDY_VEC_FIRST));
    let offset = pos.wrapping_sub(first_after_alloc);
    let prefix_a2 = align4_bytes(offset);
    let new_pos = newbuf.wrapping_add(offset);
    let _ = ssx3_game_sys::string::call_memmove(c, newbuf, first_after_alloc, prefix_a2)?;
    if new_pos != 0 {
        let x_val = rd32(c, xref);
        c.sw(new_pos, x_val as u64);
    }
    let last_after_prefix = rd32(c, this.wrapping_add(BUDDY_VEC_LAST));
    let after_pos = new_pos.wrapping_add(4);
    let tail_raw = last_after_prefix.wrapping_sub(pos);
    let new_last = after_pos.wrapping_add(tail_raw);
    let tail_a2 = align4_bytes(tail_raw);
    let _ = ssx3_game_sys::string::call_memmove(c, after_pos, pos, tail_a2)?;
    let old_first = rd32(c, this.wrapping_add(BUDDY_VEC_FIRST));
    let old_cap = rd32(c, this.wrapping_add(BUDDY_VEC_CAP));
    let cap_count = ((old_cap.wrapping_sub(old_first) as i32) >> 2) as u32;
    if old_first != 0 {
        if cap_count != 1 {
            let _ = ssx3_game_mem::delete::call_ea_mem_free_a(c, old_first)?;
        } else {
            let _ = ssx3_game_mem::delete::call_builtin_delete_a(c, old_first)?;
        }
    }
    let new_cap = newbuf.wrapping_add(newcap);
    c.sw(this.wrapping_add(BUDDY_VEC_LAST), new_last as u64);
    c.sw(this.wrapping_add(BUDDY_VEC_CAP), new_cap as u64);
    c.sw(this.wrapping_add(BUDDY_VEC_FIRST), newbuf as u64);
    Ok(new_cap)
}

/// `void BuddyMan_MessageVectorInsert(vec* self, void** pos, void* const& x)` (0x267128).
pub fn buddy_man_message_vector_insert(c: &mut Cpu, this: u32, pos: u32, xref: u32) -> R<u32> {
    buddy_vector_insert(c, this, pos, xref)
}

/// `void BuddyMan_ChallengerVectorInsert(vec* self, void** pos, void* const& x)` (0x2672c8).
pub fn buddy_man_challenger_vector_insert(c: &mut Cpu, this: u32, pos: u32, xref: u32) -> R<u32> {
    buddy_vector_insert(c, this, pos, xref)
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u32(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_c_shared_login_man_mc_map_error(c: &mut Cpu) {
    adapt(c, e_c_shared_login_man_mc_map_error)
}

fn e_c_shared_login_man_mc_map_error(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(c_shared_login_man_mc_map_error(c, a.d(0))?))
}

fn a_c_usb_keyboard_dtor(c: &mut Cpu) {
    adapt(c, e_c_usb_keyboard_dtor)
}

fn e_c_usb_keyboard_dtor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(c_usb_keyboard_dtor(c, a.w(0), a.w(1))?))
}

fn a_c_voip_man_debug_printf_stub(c: &mut Cpu) {
    adapt(c, e_c_voip_man_debug_printf_stub)
}

fn e_c_voip_man_debug_printf_stub(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(c_voip_man_debug_printf_stub(c, a.d(0))?))
}

fn a_lobby_man_list_clear(c: &mut Cpu) {
    adapt(c, e_lobby_man_list_clear)
}

fn e_lobby_man_list_clear(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(lobby_man_list_clear(c, a.w(0))?))
}

fn a_buddy_man_message_vector_insert(c: &mut Cpu) {
    adapt(c, e_buddy_man_message_vector_insert)
}

fn e_buddy_man_message_vector_insert(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(buddy_man_message_vector_insert(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
    )?))
}

fn a_buddy_man_challenger_vector_insert(c: &mut Cpu) {
    adapt(c, e_buddy_man_challenger_vector_insert)
}

fn e_buddy_man_challenger_vector_insert(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(buddy_man_challenger_vector_insert(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
    )?))
}

/// The replacements of this unit: (address, adapter, name).
/// cUsbKeyboard_dtor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_c_usb_keyboard_dtor(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00266850;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_c_usb_keyboard_dtor)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = c_usb_keyboard_dtor(c, x0, x1);
        done_u32(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0026_6578,
        a_c_shared_login_man_mc_map_error,
        "cSharedLoginMan_McMapError",
    ),
    (0x0026_6850, a_c_usb_keyboard_dtor, "cUsbKeyboard_dtor"),
    (
        0x0026_6fc0,
        a_c_voip_man_debug_printf_stub,
        "cVoipMan_DebugPrintfStub",
    ),
    (0x0026_70c8, a_lobby_man_list_clear, "LobbyMan_ListClear"),
    (
        0x0026_7128,
        a_buddy_man_message_vector_insert,
        "BuddyMan_MessageVectorInsert",
    ),
    (
        0x0026_72c8,
        a_buddy_man_challenger_vector_insert,
        "BuddyMan_ChallengerVectorInsert",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng, elf_image, fill};
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n21/gates.tsv` row `tagsunk_11`).
    const GATE: u32 = DATA + 0x2980;
    const MAGIC: u32 = 0x5e21_0029;

    // Result, config and fixture objects: DATA + 0x10000 .. 0x40000.
    const RESULT: u32 = DATA + 0x10000;
    const CFG: u32 = DATA + 0x10100;
    const CFG_ALLOC: u32 = 0x00;
    const CFG_MEM_RET: u32 = 0x04;
    const CFG_FREE_RET: u32 = 0x08;
    const CFG_DELETE_RET: u32 = 0x0c;

    const KB: u32 = DATA + 0x20000;
    const SELF: u32 = DATA + 0x21000;
    const HEAD: u32 = DATA + 0x22000;
    const NODE_BASE: u32 = DATA + 0x23000;
    const VEC: u32 = DATA + 0x24000;
    const BUF: u32 = DATA + 0x25000;
    const XREF: u32 = DATA + 0x26000;
    const NEWBUF: u32 = DATA + 0x27000;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn answer(c: &mut Cpu, v: u32) {
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write64(RESULT, 0);
        for i in 0..0x20u32 {
            c.bus.write32(CFG.wrapping_add(4 * i), 0);
        }
        r
    }

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident |$c:ident| $body:expr;)*) => {
            $(
                fn $name($c: &mut Cpu) {
                    if $c.bus.read32(GATE) != MAGIC {
                        return fall_back($c);
                    }
                    $body
                }
            )*

            fn arm(c: &mut Cpu) {
                $(
                    hook(
                        ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)),
                        $name);
                )*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_shutdown s14 OVERRIDE_003F62F8 f_003f62f8__generated |c| {
            answer(c, 0);
        };
        fake_builtin_delete s10 OVERRIDE_00317E50 f_00317e50__generated |c| {
            let v = c.bus.read32(CFG + CFG_DELETE_RET);
            answer(c, v);
        };
        fake_ea_mem_free s10 OVERRIDE_00317E98 f_00317e98__generated |c| {
            let v = c.bus.read32(CFG + CFG_FREE_RET);
            answer(c, v);
        };
        fake_ea_mem_alloc_named s10 OVERRIDE_00317D70 f_00317d70__generated |c| {
            let v = c.bus.read32(CFG + CFG_ALLOC);
            answer(c, v);
        };
        fake_operator_new_named s10 OVERRIDE_00317E30 f_00317e30__generated |c| {
            let v = c.bus.read32(CFG + CFG_ALLOC);
            answer(c, v);
        };
        fake_mem_move s15 OVERRIDE_0041610C f_0041610c__generated |c| {
            let v = c.bus.read32(CFG + CFG_MEM_RET);
            answer(c, v);
        };
    }

    macro_rules! v0_pair {
        ($new:ident, $newf:path) => {
            fn $new(c: &mut Cpu) {
                ($newf)(c);
                c.bus.write64(RESULT, c.g[V0][0]);
            }
        };
    }

    // --- cSharedLoginMan_McMapError. -----------------------------------------------------------
    // Branches: modes 0..15 (0 and 15 default to 3; every mode arm and all four jump-table
    // dispatch paths); errors -9..2 sign-extended plus noncanonical high words for low words
    // -4 and -2, so the full 64-bit equalities and signed comparisons in modes 6/11/12 differ
    // from a low-word-only match. The .rodata tables come from the game image.

    v0_pair!(new_mc_map, a_c_shared_login_man_mc_map_error);

    #[test]
    fn c_shared_login_man_mc_map_error_boundary() {
        const ERRORS: [u64; 16] = [
            0xffff_ffff_ffff_fff7, // -9
            0xffff_ffff_ffff_fff8, // -8
            0xffff_ffff_ffff_fff9, // -7
            0xffff_ffff_ffff_fffa, // -6
            0xffff_ffff_ffff_fffb, // -5
            0xffff_ffff_ffff_fffc, // -4
            0xffff_ffff_ffff_fffd, // -3
            0xffff_ffff_ffff_fffe, // -2
            0xffff_ffff_ffff_ffff, // -1
            0,
            1,
            2,
            0x0000_0000_ffff_fffc,
            0x0000_0000_ffff_fffe,
            0x0000_0001_ffff_fffc,
            0x8000_0000_0000_0000,
        ];
        fakes::boundary_mapped(
            new_mc_map,
            256,
            &|c, seed| {
                let _r = prepare(c, seed, 0x0026_6578);
                elf_image(c);
                c.pc = 0x0026_6578;
                let mode = seed % 16;
                c.bus
                    .write32(GAME_GP.wrapping_add(GP_SHARED_LOGIN_MODE), mode);
                c.g[A0][0] = ERRORS[((seed / 16) % ERRORS.len() as u32) as usize];
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- cUsbKeyboard_dtor. --------------------------------------------------------------------
    // Branches: the active word zero, one, 0xffffffff and 0x80000000 (shutdown and clear or not);
    // flags low bit clear/set with other bits set, and the delete callee's signed/unsigned v0.
    // When delete is not called the old body leaves flags & 1 in v0.

    v0_pair!(new_usb_dtor, a_c_usb_keyboard_dtor);

    #[test]
    fn c_usb_keyboard_dtor_boundary() {
        fakes::boundary(new_usb_dtor, 120, &|c, seed| {
            let mut r = prepare(c, seed, 0x0026_6850);
            fill(c, &mut r, KB, 0x480 / 4);
            let active = match seed % 8 {
                0 => 0u32,
                1 => 1,
                2 => 0xffff_ffff,
                3 => 0x8000_0000,
                4 => 0,
                5 => 0x0000_0001,
                6 => 0x7fff_ffff,
                _ => r.next_u32() | 1,
            };
            put32(c, KB + USB_KEYBOARD_ACTIVE, active);
            let flags = match seed % 8 {
                0 => 0u32,
                1 => 1,
                2 => 2,
                3 => 3,
                4 => 0xffff_fffe,
                5 => 0xffff_ffff,
                6 => 0x8000_0001,
                _ => r.next_u32(),
            };
            let del_ret = match (seed / 8) % 4 {
                0 => 0u32,
                1 => 0x1234_5678,
                2 => 0x8000_0001,
                _ => r.next_u32(),
            };
            put32(c, CFG + CFG_DELETE_RET, del_ret);
            c.g[A0][0] = sx(KB);
            c.g[A1][0] = flags as u64;
            c.g[A2][0] = 0;
            c.g[A3][0] = 0;
            arm(c);
        });
    }

    // --- cVoipMan_DebugPrintfStub. -------------------------------------------------------------
    // Leaf: no calls; returns a0 whole (including zero, all-ones, noncanonical high words and
    // random full 64-bit values). The old frame spills are private to its stack window.

    v0_pair!(new_voip_stub, a_c_voip_man_debug_printf_stub);

    #[test]
    fn c_voip_man_debug_printf_stub_boundary() {
        fakes::boundary_mapped(
            new_voip_stub,
            80,
            &|c, seed| {
                let _r = prepare(c, seed, 0x0026_6fc0);
                c.g[A0][0] = match seed % 8 {
                    0 => 0,
                    1 => u64::MAX,
                    2 => 0x0000_0001_0000_0000,
                    3 => 0x8000_0000_0000_0001,
                    4 => 0xdead_beef_1234_5678,
                    _ => c.g[A0][0],
                };
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- LobbyMan_ListClear. -------------------------------------------------------------------
    // Branches: empty list (head->next == head; no delete), lists of 1..5 nodes (each node's
    // next read before delete, head reloaded after each call, tail writes both head links).
    // The event back-edge is not triggered by the 60 Hz boundary cycles.

    v0_pair!(new_list_clear, a_lobby_man_list_clear);

    #[test]
    fn lobby_man_list_clear_boundary() {
        fakes::boundary(new_list_clear, 120, &|c, seed| {
            let mut r = prepare(c, seed, 0x0026_70c8);
            fill(c, &mut r, SELF, 0x20 / 4);
            fill(c, &mut r, HEAD, 0x10 / 4);
            let nodes = 6u32;
            for i in 0..nodes {
                fill(c, &mut r, NODE_BASE + 0x100 * i, 0x10 / 4);
            }
            put32(c, SELF + LOBBY_LIST_HEAD, HEAD);
            let n = seed % 6;
            if n == 0 {
                put32(c, HEAD, HEAD);
                put32(c, HEAD + 4, HEAD);
            } else {
                let first = NODE_BASE;
                put32(c, HEAD, first);
                put32(c, HEAD + 4, NODE_BASE + 0x100 * (n - 1));
                for i in 0..n {
                    let node = NODE_BASE + 0x100 * i;
                    let next = if i + 1 < n {
                        NODE_BASE + 0x100 * (i + 1)
                    } else {
                        HEAD
                    };
                    let prev = if i == 0 {
                        HEAD
                    } else {
                        NODE_BASE + 0x100 * (i - 1)
                    };
                    put32(c, node, next);
                    put32(c, node + 4, prev);
                }
            }
            c.g[A0][0] = sx(SELF);
            c.g[A1][0] = 0;
            c.g[A2][0] = 0;
            c.g[A3][0] = 0;
            arm(c);
        });
    }

    // --- BuddyMan vector inserts. --------------------------------------------------------------
    // Each fixture covers all branches of the shared helper: not-full with last != 0 and
    // last == 0; not-full mid and beginning; full count 0 (EA_MemAllocNamed special case), count
    // 1 (delete old), count 2 (free old), first == 0 with count 0 and count 2 (free skipped);
    // full with new insertion pointer summing to zero (store skipped). Allocation results and
    // memmove/delete/free answers are scripted in CFG. Both old and typed leave the last
    // callee's v0 in the not-full path and the new capacity in the full path.

    fn buddy_fixture(c: &mut Cpu, seed: u32, entry: u32) {
        let mut r = prepare(c, seed, entry);
        fill(c, &mut r, VEC, 0x20 / 4);
        fill(c, &mut r, BUF, 0x40 / 4);
        fill(c, &mut r, NEWBUF, 0x40 / 4);
        fill(c, &mut r, XREF, 0x10 / 4);
        put32(
            c,
            CFG + CFG_MEM_RET,
            match seed % 4 {
                0 => 0x8000_0001,
                1 => 0,
                2 => 0x1234_5678,
                _ => 0xffff_fffe,
            },
        );
        put32(c, CFG + CFG_FREE_RET, 0x1111_1111);
        put32(c, CFG + CFG_DELETE_RET, 0x2222_2222);
        let case = seed % 9;
        let (first, last, cap, pos) = match case {
            0 => (BUF, BUF + 12, BUF + 16, BUF + 4),
            1 => (BUF, BUF + 4, BUF + 16, BUF),
            2 => (BUF, 0, BUF + 16, BUF + 4),
            3 => (BUF, BUF + 4, BUF + 4, BUF),
            4 => (BUF, BUF + 8, BUF + 8, BUF + 4),
            5 => (BUF, BUF, BUF, BUF),
            6 => (0, 0, 0, 0),
            7 => (BUF, BUF + 4, BUF + 4, BUF + 4),
            _ => (0, 8, 8, 0),
        };
        let alloc = if case == 7 {
            0u32.wrapping_sub(4)
        } else {
            NEWBUF
        };
        put32(c, CFG + CFG_ALLOC, alloc);
        put32(c, VEC + BUDDY_VEC_FIRST, first);
        put32(c, VEC + BUDDY_VEC_LAST, last);
        put32(c, VEC + BUDDY_VEC_CAP, cap);
        c.g[A0][0] = sx(VEC);
        c.g[A1][0] = sx(pos);
        c.g[A2][0] = sx(XREF);
        c.g[A3][0] = 0;
        arm(c);
    }

    v0_pair!(new_message_insert, a_buddy_man_message_vector_insert);

    #[test]
    fn buddy_man_message_vector_insert_boundary() {
        fakes::boundary(new_message_insert, 180, &|c, seed| {
            buddy_fixture(c, seed, 0x0026_7128)
        });
    }

    v0_pair!(new_challenger_insert, a_buddy_man_challenger_vector_insert);

    #[test]
    fn buddy_man_challenger_vector_insert_boundary() {
        fakes::boundary(new_challenger_insert, 180, &|c, seed| {
            buddy_fixture(c, seed, 0x0026_72c8)
        });
    }
}
