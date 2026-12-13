//! `src/fe/festateoptions.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::abi::r32;


use crate::call::call_ptr;
use crate::call::guest;

use crate::call::Callee;
use crate::call::Flow;
use crate::call::Frame;
use crate::call::Unwound;
#[cfg(test)]
use crate::difftest::fakes;

#[cfg(test)]
use crate::difftest::DATA;

use crate::events::back_edge_unwinds;
use crate::events::deliver_event_here;
use crate::events::event_due;


























use ssx3_ee as ee;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;

use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;
#[cfg(test)]
use std::ptr::addr_of_mut;
#[cfg(test)]
use std::sync::atomic::AtomicUsize;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[
    (
        0x0018_8f28,
        oc833_fe_state_options_game_init,
        "cFEStateOptionsGame_Init",
    ),
    (
        0x0018_b380,
        cfe_state_options_sound_refresh_controls,
        "cFEStateOptionsSound_RefreshControls",
    ),
    (
        0x0018_cdc0,
        oc838_options_controller_refresh_list_boxes,
        "cFEStateOptionsController_RefreshListBoxes",
    ),
    (
        0x0018_e510,
        oc841_device_select_display_status,
        "cFEStateOptionsDeviceSelect_v26",
    ),
];

// ---------------------------------------------------------------------------
// Callees and fixed addresses.

pub(crate) mod callee {



















}

/// Cross-shard direct calls the generator emitted as `call_indirect`.
pub(crate) mod addr {

}

/// `GetHashValue32` (0x317670) and the UI object lookups, which the generator
/// emitted as cross-shard `call_indirect`s.
pub(crate) mod table_callee {}

// ---------------------------------------------------------------------------
// cFEState constructors.

// ---------------------------------------------------------------------------
// Front-end state constructors.

// ---------------------------------------------------------------------------
// Small helpers.

/// A `gp`-relative global address.
#[inline(always)]
pub(crate) fn gpa(c: &Cpu, off: i32) -> u32 {
    r32(c, GP).wrapping_add(off as u32)
}

// ---------------------------------------------------------------------------
// Front-end option screens (fe/feoptions.cpp).

// ---------------------------------------------------------------------------
// Script engine teardown.

// ---------------------------------------------------------------------------
// `cFEStateOptionsController_Update` (0x18d058): update the screen, then tick
// down the two vibration timers; an expired timer clears its bit and tells
// the controller to stop vibrating that motor. The returned bits select the
// motors.

// ---------------------------------------------------------------------------
// Screen-object helpers.
//
// The front-end states look widgets up by hashed name and then call a method
// on the found object through its vtable (`lh vt+0x48` delta, `lw vt+0x4c`
// function).



// ---------------------------------------------------------------------------
// cFEStateOptionsDeviceSelect_v37 / cFEStateProfileLoad_v37.


/// `UIState` constructor (`UIState_ctor`, 0x39e2a0).
#[cfg(test)]
pub(crate) const FE_UI_STATE_CTOR: u32 = 0x0039_e2a0;

/// `UIState_ctor_2` (0x39e318), the constructor with a2 as an argument.
#[cfg(test)]
pub(crate) const FE_UI_STATE_CTOR_2: u32 = 0x0039_e318;

/// `UIState` destructor (0x39e390).
#[cfg(test)]
pub(crate) const FE_UI_STATE_DTOR: u32 = 0x0039_e390;

/// `MemCardStateBase_ctor` (0x1d53b0).
#[cfg(test)]
pub(crate) const FE_MEMCARD_STATE_CTOR: u32 = 0x001d_53b0;

/// `MemCardStateBase_dtor` (0x1d5428).
#[cfg(test)]
pub(crate) const FE_MEMCARD_STATE_DTOR: u32 = 0x001d_5428;

/// `cKeyboardPopup_SetKeyEnabled` (0x1ce3c8).
#[cfg(test)]
pub(crate) const FE_KEYBOARD_SET_KEY_ENABLED: u32 = 0x001c_e3c8;

/// `strlen` (0x416810).
#[cfg(test)]
pub(crate) const FE_STRLEN: u32 = 0x0041_6810;

/// Gate word for this module's fakes, and its magic value.
#[cfg(test)]
pub(crate) const FE_GATE: u32 = DATA + 0xf_0000;

#[cfg(test)]
pub(crate) const FE_GATE_MAGIC: u32 = 0x0509_0ce5;



#[cfg(test)]
pub(crate) static FE_PREV_UI_CTOR: AtomicUsize = AtomicUsize::new(0);

#[cfg(test)]
pub(crate) static FE_PREV_UI_CTOR_2: AtomicUsize = AtomicUsize::new(0);

#[cfg(test)]
pub(crate) static FE_PREV_UI_DTOR: AtomicUsize = AtomicUsize::new(0);

#[cfg(test)]
pub(crate) static FE_PREV_MEMCARD_CTOR: AtomicUsize = AtomicUsize::new(0);

#[cfg(test)]
pub(crate) static FE_PREV_MEMCARD_DTOR: AtomicUsize = AtomicUsize::new(0);

#[cfg(test)]
pub(crate) static FE_PREV_KEYBOARD_SET_KEY: AtomicUsize = AtomicUsize::new(0);

#[cfg(test)]
pub(crate) static FE_PREV_STRLEN: AtomicUsize = AtomicUsize::new(0);

/// Logs the call (registers, cycles, target) and returns to `ra`; with the
/// gate off, runs the body the slot held before.
#[cfg(test)]
pub(crate) fn fe_gated(c: &mut Cpu, target: u32, prev: &AtomicUsize, generated: GuestFn) {
    if c.bus.read32(FE_GATE) != FE_GATE_MAGIC {
        return fakes::fall_back(c, prev, generated);
    }
    let ra = c.g[RA][0] as u32;
    fakes::fake(c, target, ra);
}

#[cfg(test)]
pub(crate) fn fe_fake_ui_ctor(c: &mut Cpu) {
    fe_gated(
        c,
        FE_UI_STATE_CTOR,
        &FE_PREV_UI_CTOR,
        ee::s13::f_0039e2a0__generated,
    )
}

#[cfg(test)]
pub(crate) fn fe_fake_ui_ctor_2(c: &mut Cpu) {
    fe_gated(
        c,
        FE_UI_STATE_CTOR_2,
        &FE_PREV_UI_CTOR_2,
        ee::s13::f_0039e318__generated,
    )
}

#[cfg(test)]
pub(crate) fn fe_fake_ui_dtor(c: &mut Cpu) {
    fe_gated(
        c,
        FE_UI_STATE_DTOR,
        &FE_PREV_UI_DTOR,
        ee::s13::f_0039e390__generated,
    )
}

#[cfg(test)]
pub(crate) fn fe_fake_memcard_ctor(c: &mut Cpu) {
    fe_gated(
        c,
        FE_MEMCARD_STATE_CTOR,
        &FE_PREV_MEMCARD_CTOR,
        ee::s04::f_001d53b0__generated,
    )
}

#[cfg(test)]
pub(crate) fn fe_fake_memcard_dtor(c: &mut Cpu) {
    fe_gated(
        c,
        FE_MEMCARD_STATE_DTOR,
        &FE_PREV_MEMCARD_DTOR,
        ee::s04::f_001d5428__generated,
    )
}

#[cfg(test)]
pub(crate) fn fe_fake_keyboard_set_key(c: &mut Cpu) {
    fe_gated(
        c,
        FE_KEYBOARD_SET_KEY_ENABLED,
        &FE_PREV_KEYBOARD_SET_KEY,
        ee::s04::f_001ce3c8__generated,
    )
}

#[cfg(test)]
pub(crate) fn fe_fake_strlen(c: &mut Cpu) {
    fe_gated(
        c,
        FE_STRLEN,
        &FE_PREV_STRLEN,
        ee::s15::f_00416810__generated,
    )
}

/// Hooks the fakes into the override slots of their callees (once per process).
#[cfg(test)]
pub(crate) fn fe_install_fakes() {
    fakes::hook(
        addr_of_mut!(ee::s13::OVERRIDE_0039E2A0),
        fe_fake_ui_ctor,
        &FE_PREV_UI_CTOR,
    );
    fakes::hook(
        addr_of_mut!(ee::s13::OVERRIDE_0039E318),
        fe_fake_ui_ctor_2,
        &FE_PREV_UI_CTOR_2,
    );
    fakes::hook(
        addr_of_mut!(ee::s13::OVERRIDE_0039E390),
        fe_fake_ui_dtor,
        &FE_PREV_UI_DTOR,
    );
    fakes::hook(
        addr_of_mut!(ee::s04::OVERRIDE_001D53B0),
        fe_fake_memcard_ctor,
        &FE_PREV_MEMCARD_CTOR,
    );
    fakes::hook(
        addr_of_mut!(ee::s04::OVERRIDE_001D5428),
        fe_fake_memcard_dtor,
        &FE_PREV_MEMCARD_DTOR,
    );
    fakes::hook(
        addr_of_mut!(ee::s04::OVERRIDE_001CE3C8),
        fe_fake_keyboard_set_key,
        &FE_PREV_KEYBOARD_SET_KEY,
    );
    fakes::hook(
        addr_of_mut!(ee::s15::OVERRIDE_00416810),
        fe_fake_strlen,
        &FE_PREV_STRLEN,
    );
}

/// `lw off(reg)` (register `reg` holds the base).
#[inline(always)]
pub(crate) fn oc832_lw(c: &mut Cpu, reg: usize, off: u32) -> u64 {
    let a = (c.g[reg][0] as u32).wrapping_add(off);
    c.lw(a)
}

/// `lh off(reg)`.
#[inline(always)]
pub(crate) fn oc832_lh(c: &mut Cpu, reg: usize, off: u32) -> u64 {
    let a = (c.g[reg][0] as u32).wrapping_add(off);
    c.lh(a)
}

/// `sw value, off(reg)`.
#[inline(always)]
pub(crate) fn oc832_sw(c: &mut Cpu, reg: usize, off: u32, value: u64) {
    let a = (c.g[reg][0] as u32).wrapping_add(off);
    c.sw(a, value);
}

/// `lw -off(gp)`.
#[inline(always)]
pub(crate) fn oc832_gp_lw(c: &mut Cpu, off: u32) -> u64 {
    let a = (c.g[GP][0] as u32).wrapping_sub(off);
    c.lw(a)
}

/// `sw value, -off(gp)`.
#[inline(always)]
pub(crate) fn oc832_gp_sw(c: &mut Cpu, off: u32, value: u64) {
    let a = (c.g[GP][0] as u32).wrapping_sub(off);
    c.sw(a, value);
}


/// Address of the options record the three setting rows copy (`getOptions`).
#[cfg(test)]
pub(crate) const OC833_OPTIONS: u32 = 0x0053_5610;

/// `lw 0x40(s1)`, then the call `UIScreen_FindObject(screen, v0)` (the hash
/// the previous call returned) returning to `ret`.
pub(crate) fn oc833_find(c: &mut Cpu, ret: u32) -> Flow {
    c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x40));
    c.g[A1][0] = c.g[V0][0];
    call_ptr(c, 0x0039_d860, ret)
}

/// Row setup: the string-table entry of the row's slot, hashed, and its list widget found.
pub(crate) fn oc833_slot_lookup(c: &mut Cpu, ret_hash: u32, ret_find: u32) -> Flow {
    c.cycles += 13;
    c.g[V1][0] = sx((c.g[V1][0] as u32) << 2);
    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0xfd8));
    c.g[S2][0] = 0x440000;
    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
    c.g[S3][0] = 0x440000;
    c.g[A0][0] = c.lw(c.g[V1][0] as u32);
    call_ptr(c, 0x0031_7670, ret_hash)?;
    oc833_find(c, ret_find)?;
    c.g[S0][0] = c.g[V0][0];
    c.g[A0][0] = 0x460000;
    Ok(())
}

/// One `addEntryByStringID(list, hash(str), index)`: the string pointer is
/// `0x460000 - sub` in `a0`.
pub(crate) fn oc833_add_entry(c: &mut Cpu, sub: u32, idx: u64, r_hash: u32, r_add: u32) -> Flow {
    c.g[A0][0] = 0x460000;
    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(sub));
    call_ptr(c, 0x0031_7670, r_hash)?;
    c.g[A1][0] = c.g[V0][0];
    c.g[A2][0] = idx;
    c.g[A0][0] = c.g[S0][0];
    call_ptr(c, 0x0039_a568, r_add)
}

/// The inlined `getOptions()` copy (0x288 bytes from 0x535610 to `sp+0x10`)
/// in its aligned form (the source address is a constant with `& 7 == 0`, so
/// the unaligned word loop of the generated body is never taken). `regs`
/// are the registers loaded from +0/+8/+0x10/+0x18 of each 32-byte block,
/// `head` the loop head address.
pub(crate) fn oc833_copy_options(c: &mut Cpu, regs: [usize; 4], head: u32) {
    c.g[V1][0] = 0x530000;
    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x5610));
    c.g[V0][0] = c.g[V1][0] & 0x7;
    c.g[A0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x10));
    c.cycles += 1;
    c.g[V0][0] = sx((c.g[V1][0] as u32).wrapping_add(0x280));
    loop {
        c.cycles += 11;
        let v1 = c.g[V1][0] as u32;
        let a0 = c.g[A0][0] as u32;
        c.g[regs[0]][0] = c.ld(v1);
        c.g[regs[1]][0] = c.ld(v1.wrapping_add(0x8));
        c.g[regs[2]][0] = c.ld(v1.wrapping_add(0x10));
        c.g[regs[3]][0] = c.ld(v1.wrapping_add(0x18));
        c.sd(a0, c.g[regs[0]][0]);
        c.sd(a0.wrapping_add(0x8), c.g[regs[1]][0]);
        c.sd(a0.wrapping_add(0x10), c.g[regs[2]][0]);
        c.sd(a0.wrapping_add(0x18), c.g[regs[3]][0]);
        c.g[V1][0] = sx(v1.wrapping_add(0x20));
        let again = c.g[V1][0] != c.g[V0][0];
        c.g[A0][0] = sx(a0.wrapping_add(0x20));
        if !again {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, head);
        }
    }
}

/// The last 8 bytes of the options copy (unaligned form).
pub(crate) fn oc833_copy_tail(c: &mut Cpu, tail: usize) {
    let v1 = c.g[V1][0] as u32;
    let a0 = c.g[A0][0] as u32;
    c.ldl(tail, v1.wrapping_add(0x7));
    c.ldr(tail, v1);
    c.sdl(tail, a0.wrapping_add(0x7));
    c.sdr(tail, a0);
}

/// Label row: `setUnicodeStringByID(find(table[slot]), hash(string))` for the
/// two tables (`s2`/`s3` hold 0x440000).
#[allow(clippy::too_many_arguments)]
pub(crate) fn oc833_label(
    c: &mut Cpu,
    off: u32,
    base: usize,
    imm: u32,
    r1: u32,
    r2: u32,
    imm2: u32,
    r3: u32,
    r4: u32,
) -> Flow {
    c.cycles += 12;
    c.g[V0][0] = c.lb((c.g[S1][0] as u32).wrapping_add(off));
    c.g[V1][0] = sx((c.g[base][0] as u32).wrapping_add(imm));
    c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[V1][0] as u32));
    c.g[A0][0] = c.lw(c.g[V0][0] as u32);
    call_ptr(c, 0x0031_7670, r1)?;
    oc833_find(c, r2)?;
    c.g[S0][0] = c.g[V0][0];
    let missing = c.g[S0][0] == 0u64;
    c.g[V0][0] = 0x440000;
    if !missing {
        c.cycles += 5;
        c.g[A0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(imm2));
        call_ptr(c, 0x0031_7670, r3)?;
        c.g[A0][0] = c.g[S0][0];
        c.g[A1][0] = c.g[V0][0];
        call_ptr(c, 0x003a_1000, r4)?;
    }
    Ok(())
}

/// `cFEStateOptionsGame_Init(self)` (`onCreateScreen`): creates the "game
/// options" screen, hides two objects, selects menu entry 1, and fills the
/// three setting rows (language: skipped, its slot is -1; units: mph/kph
/// list; widescreen: three entries) with their list entries, current
/// selection from the options record at 0x535610, and the two label texts.
/// The row slots at `self+0x48..0x4a` are stored by the function itself and
/// re-read after the calls, so every row is ported (the language row is
/// reached only if a callee changed the slot).
pub fn oc833_fe_state_options_game_init(c: &mut Cpu) {
    if c.pc != 0x0018_8f28 {
        return oc833_fe_state_options_game_init_resume(c);
    }
    guest(c, |c| {
        c.cycles += 18;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x2f0));
        c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x2d0));
        c.g[S1][0] = c.g[A0][0];
        c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x2c0));
        c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x2b0));
        c.g[A0][0] = 0x460000;
        c.sd((c.g[SP][0] as u32).wrapping_add(0x2a0), c.g[RA][0]);
        c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x2130));
        c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x2e0));
        c.g[S0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x10));
        call_ptr(c, 0x0031_7670, 0x0018_8f54)?;
        c.g[A0][0] = c.g[S0][0];
        c.g[A2][0] = c.g[V0][0];
        c.g[A1][0] = c.g[S1][0];
        c.g[A3][0] = 0u64;
        call_ptr(c, 0x0039_7cc0, 0x0018_8f68)?;
        let none = c.g[V0][0] == 0u64;
        c.sw((c.g[S1][0] as u32).wrapping_add(0x40), c.g[V0][0]);
        if !none {
            c.cycles += 4;
            c.g[A0][0] = c.g[V0][0];
            c.g[A1][0] = 0u64;
            c.g[A2][0] = 0u64;
            call_ptr(c, 0x0039_c870, 0x0018_8f80)?;
        }
        c.cycles += 44;
        call_ptr(c, 0x0014_dc80, 0x0018_8f88)?;
        c.g[A1][0] = 0x4;
        c.g[A0][0] = c.g[V0][0];
        call_ptr(c, 0x0014_dd58, 0x0018_8f94)?;
        c.g[V1][0] = 0xffffffffffffffff;
        c.g[A1][0] = 0x2;
        c.g[V0][0] = 0x1;
        c.g[A0][0] = 0x4a0000;
        c.sb((c.g[S1][0] as u32).wrapping_add(0x48), c.g[V1][0]);
        c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x14f8));
        c.sb((c.g[S1][0] as u32).wrapping_add(0x4a), c.g[A1][0]);
        c.sb((c.g[S1][0] as u32).wrapping_add(0x49), c.g[V0][0]);
        call_ptr(c, 0x0031_7670, 0x0018_8fb8)?;
        oc833_find(c, 0x0018_8fc4)?;
        c.g[A0][0] = 0x4a0000;
        c.g[S0][0] = c.g[V0][0];
        c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x1500));
        call_ptr(c, 0x0031_7670, 0x0018_8fd4)?;
        oc833_find(c, 0x0018_8fe0)?;
        // uiObj->setVisible(0); uiObj->setStatic(1) (vtable slots 0x48 and 0x40)
        c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x8));
        c.g[A1][0] = 0u64;
        c.g[A0][0] = c.lh((c.g[V1][0] as u32).wrapping_add(0x48));
        c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x4c));
        let t = c.g[V0][0] as u32;
        c.g[A0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[A0][0] as u32));
        call_ptr(c, t, 0x0018_8ff8)?;
        c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x8));
        c.g[A1][0] = 0x1;
        c.g[A0][0] = c.lh((c.g[V1][0] as u32).wrapping_add(0x40));
        c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x44));
        let t = c.g[V0][0] as u32;
        c.g[A0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[A0][0] as u32));
        call_ptr(c, t, 0x0018_9010)?;
        c.g[A0][0] = 0x4a0000;
        c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x1398));
        call_ptr(c, 0x0031_7670, 0x0018_901c)?;
        oc833_find(c, 0x0018_9028)?;
        let none = c.g[V0][0] == 0u64;
        c.g[A0][0] = c.g[V0][0];
        if !none {
            c.cycles += 2;
            c.g[A1][0] = 0x1;
            call_ptr(c, 0x0039_b960, 0x0018_9038)?;
        }

        // Row 0: language list (slot -1 as stored above).
        c.cycles += 3;
        c.g[V1][0] = c.lb((c.g[S1][0] as u32).wrapping_add(0x48));
        let neg = (c.g[V1][0] as i64) < 0;
        c.g[V0][0] = 0x440000;
        if !neg {
            oc833_slot_lookup(c, 0x0018_9060, 0x0018_906c)?;
            if c.g[S0][0] != 0u64 {
                c.cycles += 32;
                oc833_add_entry(c, 0x2120, 0, 0x0018_9080, 0x0018_9090)?;
                oc833_add_entry(c, 0x2110, 1, 0x0018_909c, 0x0018_90ac)?;
                oc833_add_entry(c, 0x2100, 2, 0x0018_90b8, 0x0018_90c8)?;
                oc833_add_entry(c, 0x20f0, 3, 0x0018_90d4, 0x0018_90e4)?;
                oc833_copy_options(c, [A1, A2, A3, T0], 0x0018_9154);
                c.cycles += 12;
                oc833_copy_tail(c, V0);
                c.g[A1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x10));
                c.g[A0][0] = c.g[S0][0];
                c.g[A2][0] = c.g[SP][0];
                c.g[A1][0] = sx((c.g[A1][0] as u32) >> 22);
                c.g[A1][0] &= 0x7;
                call_ptr(c, 0x0039_a768, 0x0018_91a8)?;
                let missing = c.g[V0][0] == 0u64;
                c.g[A1][0] = c.lbu(c.g[SP][0] as u32);
                if !missing {
                    c.cycles += 2;
                    c.g[A0][0] = c.g[S0][0];
                    call_ptr(c, 0x0039_a7a8, 0x0018_91b8)?;
                }
            }
            oc833_label(
                c,
                0x48,
                S2,
                0xfb8,
                0x0018_91d0,
                0x0018_91dc,
                0xfc8,
                0x0018_91f0,
                0x0018_91fc,
            )?;
            oc833_label(
                c,
                0x48,
                S3,
                0xff8,
                0x0018_9214,
                0x0018_9220,
                0xfe8,
                0x0018_9234,
                0x0018_9240,
            )?;
        }

        // Row 1: units (mph / kph).
        c.cycles += 3;
        c.g[V1][0] = c.lb((c.g[S1][0] as u32).wrapping_add(0x49));
        let neg = (c.g[V1][0] as i64) < 0;
        c.g[V0][0] = 0x440000;
        if !neg {
            oc833_slot_lookup(c, 0x0018_9268, 0x0018_9274)?;
            if c.g[S0][0] != 0u64 {
                c.cycles += 18;
                oc833_add_entry(c, 0x20e0, 0, 0x0018_9288, 0x0018_9298)?;
                oc833_add_entry(c, 0x20d0, 0, 0x0018_92a4, 0x0018_92b4)?;
                oc833_copy_options(c, [T0, A1, A2, A3], 0x0018_9324);
                c.cycles += 9;
                oc833_copy_tail(c, T0);
                c.g[A1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x10));
                c.g[A0][0] = c.g[S0][0];
                c.g[A1][0] = sx((c.g[A1][0] as u32) >> 19);
                c.g[A1][0] &= 0x1;
                call_ptr(c, 0x0039_a7a8, 0x0018_9374)?;
            }
            oc833_label(
                c,
                0x49,
                S2,
                0xfb8,
                0x0018_938c,
                0x0018_9398,
                0xfcc,
                0x0018_93ac,
                0x0018_93b8,
            )?;
            oc833_label(
                c,
                0x49,
                S3,
                0xff8,
                0x0018_93d0,
                0x0018_93dc,
                0xfec,
                0x0018_93f0,
                0x0018_93fc,
            )?;
        }

        // Row 2: widescreen (off / 16:9 / animorphic).
        c.cycles += 3;
        c.g[V1][0] = c.lb((c.g[S1][0] as u32).wrapping_add(0x4a));
        let neg = (c.g[V1][0] as i64) < 0;
        c.g[V0][0] = 0x440000;
        if !neg {
            oc833_slot_lookup(c, 0x0018_9424, 0x0018_9430)?;
            if c.g[S0][0] != 0u64 {
                c.cycles += 25;
                oc833_add_entry(c, 0x20c0, 0, 0x0018_9444, 0x0018_9454)?;
                oc833_add_entry(c, 0x20b0, 0, 0x0018_9460, 0x0018_9470)?;
                oc833_add_entry(c, 0x2098, 0, 0x0018_947c, 0x0018_948c)?;
                oc833_copy_options(c, [A3, T0, A1, A2], 0x0018_94fc);
                c.cycles += 9;
                oc833_copy_tail(c, A3);
                c.g[A1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x10));
                c.g[A0][0] = c.g[S0][0];
                c.g[A1][0] = sx((c.g[A1][0] as u32) >> 20);
                c.g[A1][0] &= 0x3;
                call_ptr(c, 0x0039_a7a8, 0x0018_954c)?;
            }
            oc833_label(
                c,
                0x4a,
                S2,
                0xfb8,
                0x0018_9564,
                0x0018_9570,
                0xfd0,
                0x0018_9584,
                0x0018_9590,
            )?;
            oc833_label(
                c,
                0x4a,
                S3,
                0xff8,
                0x0018_95a8,
                0x0018_95b4,
                0xff0,
                0x0018_95c8,
                0x0018_95d4,
            )?;
        }

        c.cycles += 7;
        c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x2e0));
        c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x2d0));
        c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x2c0));
        c.lq(19, (c.g[SP][0] as u32).wrapping_add(0x2b0));
        c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x2a0));
        let t = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x2f0));
        c.pc = t;
        Ok(())
    });
}

/// Native resume of `oc833_fe_state_options_game_init` (converted from the `entries` body): any entry
/// other than 0x00188f28, after an unwound callee or event.
#[allow(
    unreachable_code,
    unused_assignments,
    unused_labels,
    unused_mut,
    unused_variables
)]
fn oc833_fe_state_options_game_init_resume(c: &mut Cpu) {
    guest(c, |c| {
        let mut pc: u32 = c.pc;
        loop {
            match pc {
                0x00188f28 => {
                    c.cycles += 18;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x2f0));
                    c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x2d0));
                    c.g[S1][0] = c.g[A0][0];
                    c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x2c0));
                    c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x2b0));
                    c.g[A0][0] = 0x460000;
                    c.sd((c.g[SP][0] as u32).wrapping_add(0x2a0), c.g[RA][0]);
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x2130));
                    c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x2e0));
                    c.g[RA][0] = sx(0x00188f54);
                    c.g[S0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x10));
                    call_ptr(c, 0x00317670, 0x00188f54)?;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[A2][0] = c.g[V0][0];
                    c.g[A1][0] = c.g[S1][0];
                    c.g[RA][0] = sx(0x00188f68);
                    c.g[A3][0] = 0u64;
                    call_ptr(c, 0x00397cc0, 0x00188f68)?;
                    let t = c.g[V0][0] == 0u64;
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x40), c.g[V0][0]);
                    if t {
                        pc = 0x00188f80;
                        continue;
                    }
                    pc = 0x00188f70;
                    continue;
                }
                0x00188f70 => {
                    c.cycles += 4;
                    c.g[A0][0] = c.g[V0][0];
                    c.g[A1][0] = 0u64;
                    c.g[RA][0] = sx(0x00188f80);
                    c.g[A2][0] = 0u64;
                    call_ptr(c, 0x0039c870, 0x00188f80)?;
                    pc = 0x00188f80;
                    continue;
                }
                0x00188f80 => {
                    c.cycles += 44;
                    c.g[RA][0] = sx(0x00188f88);
                    call_ptr(c, 0x0014dc80, 0x00188f88)?;
                    c.g[A1][0] = 0x4;
                    c.g[RA][0] = sx(0x00188f94);
                    c.g[A0][0] = c.g[V0][0];
                    call_ptr(c, 0x0014dd58, 0x00188f94)?;
                    c.g[V1][0] = 0xffffffffffffffff;
                    c.g[A1][0] = 0x2;
                    c.g[V0][0] = 0x1;
                    c.g[A0][0] = 0x4a0000;
                    c.sb((c.g[S1][0] as u32).wrapping_add(0x48), c.g[V1][0]);
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x14f8));
                    c.sb((c.g[S1][0] as u32).wrapping_add(0x4a), c.g[A1][0]);
                    c.g[RA][0] = sx(0x00188fb8);
                    c.sb((c.g[S1][0] as u32).wrapping_add(0x49), c.g[V0][0]);
                    call_ptr(c, 0x00317670, 0x00188fb8)?;
                    c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x40));
                    c.g[RA][0] = sx(0x00188fc4);
                    c.g[A1][0] = c.g[V0][0];
                    call_ptr(c, 0x0039d860, 0x00188fc4)?;
                    c.g[A0][0] = 0x4a0000;
                    c.g[S0][0] = c.g[V0][0];
                    c.g[RA][0] = sx(0x00188fd4);
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x1500));
                    call_ptr(c, 0x00317670, 0x00188fd4)?;
                    c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x40));
                    c.g[RA][0] = sx(0x00188fe0);
                    c.g[A1][0] = c.g[V0][0];
                    call_ptr(c, 0x0039d860, 0x00188fe0)?;
                    c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x8));
                    c.g[A1][0] = 0u64;
                    c.g[A0][0] = c.lh((c.g[V1][0] as u32).wrapping_add(0x48));
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x4c));
                    let t = c.g[V0][0] as u32;
                    c.g[RA][0] = sx(0x00188ff8);
                    c.g[A0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    call_ptr(c, t, 0x00188ff8)?;
                    c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x8));
                    c.g[A1][0] = 0x1;
                    c.g[A0][0] = c.lh((c.g[V1][0] as u32).wrapping_add(0x40));
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x44));
                    let t = c.g[V0][0] as u32;
                    c.g[RA][0] = sx(0x00189010);
                    c.g[A0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    call_ptr(c, t, 0x00189010)?;
                    c.g[A0][0] = 0x4a0000;
                    c.g[RA][0] = sx(0x0018901c);
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x1398));
                    call_ptr(c, 0x00317670, 0x0018901c)?;
                    c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x40));
                    c.g[RA][0] = sx(0x00189028);
                    c.g[A1][0] = c.g[V0][0];
                    call_ptr(c, 0x0039d860, 0x00189028)?;
                    let t = c.g[V0][0] == 0u64;
                    c.g[A0][0] = c.g[V0][0];
                    if t {
                        pc = 0x00189038;
                        continue;
                    }
                    pc = 0x00189030;
                    continue;
                }
                0x00189030 => {
                    c.cycles += 2;
                    c.g[RA][0] = sx(0x00189038);
                    c.g[A1][0] = 0x1;
                    call_ptr(c, 0x0039b960, 0x00189038)?;
                    pc = 0x00189038;
                    continue;
                }
                0x00189038 => {
                    c.cycles += 3;
                    c.g[V1][0] = c.lb((c.g[S1][0] as u32).wrapping_add(0x48));
                    let t = (c.g[V1][0] as i64) < 0;
                    c.g[V0][0] = 0x440000;
                    if t {
                        pc = 0x00189240;
                        continue;
                    }
                    pc = 0x00189044;
                    continue;
                }
                0x00189044 => {
                    c.cycles += 13;
                    c.g[V1][0] = sx((c.g[V1][0] as u32) << 2);
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0xfd8));
                    c.g[S2][0] = 0x440000;
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    c.g[S3][0] = 0x440000;
                    c.g[RA][0] = sx(0x00189060);
                    c.g[A0][0] = c.lw(c.g[V1][0] as u32);
                    call_ptr(c, 0x00317670, 0x00189060)?;
                    c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x40));
                    c.g[RA][0] = sx(0x0018906c);
                    c.g[A1][0] = c.g[V0][0];
                    call_ptr(c, 0x0039d860, 0x0018906c)?;
                    c.g[S0][0] = c.g[V0][0];
                    let t = c.g[S0][0] == 0u64;
                    c.g[A0][0] = 0x460000;
                    if t {
                        pc = 0x001891b8;
                        continue;
                    }
                    pc = 0x00189078;
                    continue;
                }
                0x00189078 => {
                    c.cycles += 32;
                    c.g[RA][0] = sx(0x00189080);
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x2120));
                    call_ptr(c, 0x00317670, 0x00189080)?;
                    c.g[A1][0] = c.g[V0][0];
                    c.g[A2][0] = 0u64;
                    c.g[RA][0] = sx(0x00189090);
                    c.g[A0][0] = c.g[S0][0];
                    call_ptr(c, 0x0039a568, 0x00189090)?;
                    c.g[A0][0] = 0x460000;
                    c.g[RA][0] = sx(0x0018909c);
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x2110));
                    call_ptr(c, 0x00317670, 0x0018909c)?;
                    c.g[A1][0] = c.g[V0][0];
                    c.g[A2][0] = 0x1;
                    c.g[RA][0] = sx(0x001890ac);
                    c.g[A0][0] = c.g[S0][0];
                    call_ptr(c, 0x0039a568, 0x001890ac)?;
                    c.g[A0][0] = 0x460000;
                    c.g[RA][0] = sx(0x001890b8);
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x2100));
                    call_ptr(c, 0x00317670, 0x001890b8)?;
                    c.g[A1][0] = c.g[V0][0];
                    c.g[A2][0] = 0x2;
                    c.g[RA][0] = sx(0x001890c8);
                    c.g[A0][0] = c.g[S0][0];
                    call_ptr(c, 0x0039a568, 0x001890c8)?;
                    c.g[A0][0] = 0x460000;
                    c.g[RA][0] = sx(0x001890d4);
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x20f0));
                    call_ptr(c, 0x00317670, 0x001890d4)?;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[A1][0] = c.g[V0][0];
                    c.g[RA][0] = sx(0x001890e4);
                    c.g[A2][0] = 0x3;
                    call_ptr(c, 0x0039a568, 0x001890e4)?;
                    c.g[V1][0] = 0x530000;
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x5610));
                    c.g[V0][0] = c.g[V1][0] & 0x7;
                    let t = c.g[V0][0] == 0u64;
                    c.g[A0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x10));
                    if t {
                        pc = 0x00189150;
                        continue;
                    }
                    pc = 0x001890f8;
                    continue;
                }
                0x001890f8 => {
                    c.cycles += 1;
                    c.g[V0][0] = sx((c.g[V1][0] as u32).wrapping_add(0x280));
                    pc = 0x001890fc;
                    continue;
                }
                0x001890fc => {
                    c.cycles += 19;
                    c.ldl(5, (c.g[V1][0] as u32).wrapping_add(0x7));
                    c.ldr(5, c.g[V1][0] as u32);
                    c.ldl(6, (c.g[V1][0] as u32).wrapping_add(0xf));
                    c.ldr(6, (c.g[V1][0] as u32).wrapping_add(0x8));
                    c.ldl(7, (c.g[V1][0] as u32).wrapping_add(0x17));
                    c.ldr(7, (c.g[V1][0] as u32).wrapping_add(0x10));
                    c.ldl(8, (c.g[V1][0] as u32).wrapping_add(0x1f));
                    c.ldr(8, (c.g[V1][0] as u32).wrapping_add(0x18));
                    c.sdl(5, (c.g[A0][0] as u32).wrapping_add(0x7));
                    c.sdr(5, c.g[A0][0] as u32);
                    c.sdl(6, (c.g[A0][0] as u32).wrapping_add(0xf));
                    c.sdr(6, (c.g[A0][0] as u32).wrapping_add(0x8));
                    c.sdl(7, (c.g[A0][0] as u32).wrapping_add(0x17));
                    c.sdr(7, (c.g[A0][0] as u32).wrapping_add(0x10));
                    c.sdl(8, (c.g[A0][0] as u32).wrapping_add(0x1f));
                    c.sdr(8, (c.g[A0][0] as u32).wrapping_add(0x18));
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x20));
                    let t = c.g[V1][0] != c.g[V0][0];
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x20));
                    if t {
                        if back_edge_unwinds(c, 0x001890fc) {
                            return Ok(());
                        }
                        pc = 0x001890fc;
                        continue;
                    }
                    pc = 0x00189148;
                    continue;
                }
                0x00189148 => {
                    c.cycles += 2;
                    let t = true;

                    if t {
                        pc = 0x00189180;
                        continue;
                    }
                    pc = 0x00189150;
                    continue;
                }
                0x00189150 => {
                    c.cycles += 1;
                    c.g[V0][0] = sx((c.g[V1][0] as u32).wrapping_add(0x280));
                    pc = 0x00189154;
                    continue;
                }
                0x00189154 => {
                    c.cycles += 11;
                    c.g[A1][0] = c.ld(c.g[V1][0] as u32);
                    c.g[A2][0] = c.ld((c.g[V1][0] as u32).wrapping_add(0x8));
                    c.g[A3][0] = c.ld((c.g[V1][0] as u32).wrapping_add(0x10));
                    c.g[T0][0] = c.ld((c.g[V1][0] as u32).wrapping_add(0x18));
                    c.sd(c.g[A0][0] as u32, c.g[A1][0]);
                    c.sd((c.g[A0][0] as u32).wrapping_add(0x8), c.g[A2][0]);
                    c.sd((c.g[A0][0] as u32).wrapping_add(0x10), c.g[A3][0]);
                    c.sd((c.g[A0][0] as u32).wrapping_add(0x18), c.g[T0][0]);
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x20));
                    let t = c.g[V1][0] != c.g[V0][0];
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x20));
                    if t {
                        if back_edge_unwinds(c, 0x00189154) {
                            return Ok(());
                        }
                        pc = 0x00189154;
                        continue;
                    }
                    pc = 0x00189180;
                    continue;
                }
                0x00189180 => {
                    c.cycles += 12;
                    c.ldl(2, (c.g[V1][0] as u32).wrapping_add(0x7));
                    c.ldr(2, c.g[V1][0] as u32);
                    c.sdl(2, (c.g[A0][0] as u32).wrapping_add(0x7));
                    c.sdr(2, c.g[A0][0] as u32);
                    c.g[A1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x10));
                    c.g[A0][0] = c.g[S0][0];
                    c.g[A2][0] = c.g[SP][0];
                    c.g[A1][0] = sx((c.g[A1][0] as u32) >> 22);
                    c.g[RA][0] = sx(0x001891a8);
                    c.g[A1][0] = c.g[A1][0] & 0x7;
                    call_ptr(c, 0x0039a768, 0x001891a8)?;
                    let t = c.g[V0][0] == 0u64;
                    c.g[A1][0] = c.lbu(c.g[SP][0] as u32);
                    if t {
                        pc = 0x001891b8;
                        continue;
                    }
                    pc = 0x001891b0;
                    continue;
                }
                0x001891b0 => {
                    c.cycles += 2;
                    c.g[RA][0] = sx(0x001891b8);
                    c.g[A0][0] = c.g[S0][0];
                    call_ptr(c, 0x0039a7a8, 0x001891b8)?;
                    pc = 0x001891b8;
                    continue;
                }
                0x001891b8 => {
                    c.cycles += 12;
                    c.g[V0][0] = c.lb((c.g[S1][0] as u32).wrapping_add(0x48));
                    c.g[V1][0] = sx((c.g[S2][0] as u32).wrapping_add(0xfb8));
                    c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[V1][0] as u32));
                    c.g[RA][0] = sx(0x001891d0);
                    c.g[A0][0] = c.lw(c.g[V0][0] as u32);
                    call_ptr(c, 0x00317670, 0x001891d0)?;
                    c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x40));
                    c.g[RA][0] = sx(0x001891dc);
                    c.g[A1][0] = c.g[V0][0];
                    call_ptr(c, 0x0039d860, 0x001891dc)?;
                    c.g[S0][0] = c.g[V0][0];
                    let t = c.g[S0][0] == 0u64;
                    c.g[V0][0] = 0x440000;
                    if t {
                        pc = 0x001891fc;
                        continue;
                    }
                    pc = 0x001891e8;
                    continue;
                }
                0x001891e8 => {
                    c.cycles += 5;
                    c.g[RA][0] = sx(0x001891f0);
                    c.g[A0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0xfc8));
                    call_ptr(c, 0x00317670, 0x001891f0)?;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x001891fc);
                    c.g[A1][0] = c.g[V0][0];
                    call_ptr(c, 0x003a1000, 0x001891fc)?;
                    pc = 0x001891fc;
                    continue;
                }
                0x001891fc => {
                    c.cycles += 12;
                    c.g[V0][0] = c.lb((c.g[S1][0] as u32).wrapping_add(0x48));
                    c.g[V1][0] = sx((c.g[S3][0] as u32).wrapping_add(0xff8));
                    c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[V1][0] as u32));
                    c.g[RA][0] = sx(0x00189214);
                    c.g[A0][0] = c.lw(c.g[V0][0] as u32);
                    call_ptr(c, 0x00317670, 0x00189214)?;
                    c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x40));
                    c.g[RA][0] = sx(0x00189220);
                    c.g[A1][0] = c.g[V0][0];
                    call_ptr(c, 0x0039d860, 0x00189220)?;
                    c.g[S0][0] = c.g[V0][0];
                    let t = c.g[S0][0] == 0u64;
                    c.g[V0][0] = 0x440000;
                    if t {
                        pc = 0x00189240;
                        continue;
                    }
                    pc = 0x0018922c;
                    continue;
                }
                0x0018922c => {
                    c.cycles += 5;
                    c.g[RA][0] = sx(0x00189234);
                    c.g[A0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0xfe8));
                    call_ptr(c, 0x00317670, 0x00189234)?;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x00189240);
                    c.g[A1][0] = c.g[V0][0];
                    call_ptr(c, 0x003a1000, 0x00189240)?;
                    pc = 0x00189240;
                    continue;
                }
                0x00189240 => {
                    c.cycles += 3;
                    c.g[V1][0] = c.lb((c.g[S1][0] as u32).wrapping_add(0x49));
                    let t = (c.g[V1][0] as i64) < 0;
                    c.g[V0][0] = 0x440000;
                    if t {
                        pc = 0x001893fc;
                        continue;
                    }
                    pc = 0x0018924c;
                    continue;
                }
                0x0018924c => {
                    c.cycles += 13;
                    c.g[V1][0] = sx((c.g[V1][0] as u32) << 2);
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0xfd8));
                    c.g[S2][0] = 0x440000;
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    c.g[S3][0] = 0x440000;
                    c.g[RA][0] = sx(0x00189268);
                    c.g[A0][0] = c.lw(c.g[V1][0] as u32);
                    call_ptr(c, 0x00317670, 0x00189268)?;
                    c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x40));
                    c.g[RA][0] = sx(0x00189274);
                    c.g[A1][0] = c.g[V0][0];
                    call_ptr(c, 0x0039d860, 0x00189274)?;
                    c.g[S0][0] = c.g[V0][0];
                    let t = c.g[S0][0] == 0u64;
                    c.g[A0][0] = 0x460000;
                    if t {
                        pc = 0x00189374;
                        continue;
                    }
                    pc = 0x00189280;
                    continue;
                }
                0x00189280 => {
                    c.cycles += 18;
                    c.g[RA][0] = sx(0x00189288);
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x20e0));
                    call_ptr(c, 0x00317670, 0x00189288)?;
                    c.g[A1][0] = c.g[V0][0];
                    c.g[A2][0] = 0u64;
                    c.g[RA][0] = sx(0x00189298);
                    c.g[A0][0] = c.g[S0][0];
                    call_ptr(c, 0x0039a568, 0x00189298)?;
                    c.g[A0][0] = 0x460000;
                    c.g[RA][0] = sx(0x001892a4);
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x20d0));
                    call_ptr(c, 0x00317670, 0x001892a4)?;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[A1][0] = c.g[V0][0];
                    c.g[RA][0] = sx(0x001892b4);
                    c.g[A2][0] = 0u64;
                    call_ptr(c, 0x0039a568, 0x001892b4)?;
                    c.g[V1][0] = 0x530000;
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x5610));
                    c.g[V0][0] = c.g[V1][0] & 0x7;
                    let t = c.g[V0][0] == 0u64;
                    c.g[A0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x10));
                    if t {
                        pc = 0x00189320;
                        continue;
                    }
                    pc = 0x001892c8;
                    continue;
                }
                0x001892c8 => {
                    c.cycles += 1;
                    c.g[V0][0] = sx((c.g[V1][0] as u32).wrapping_add(0x280));
                    pc = 0x001892cc;
                    continue;
                }
                0x001892cc => {
                    c.cycles += 19;
                    c.ldl(8, (c.g[V1][0] as u32).wrapping_add(0x7));
                    c.ldr(8, c.g[V1][0] as u32);
                    c.ldl(5, (c.g[V1][0] as u32).wrapping_add(0xf));
                    c.ldr(5, (c.g[V1][0] as u32).wrapping_add(0x8));
                    c.ldl(6, (c.g[V1][0] as u32).wrapping_add(0x17));
                    c.ldr(6, (c.g[V1][0] as u32).wrapping_add(0x10));
                    c.ldl(7, (c.g[V1][0] as u32).wrapping_add(0x1f));
                    c.ldr(7, (c.g[V1][0] as u32).wrapping_add(0x18));
                    c.sdl(8, (c.g[A0][0] as u32).wrapping_add(0x7));
                    c.sdr(8, c.g[A0][0] as u32);
                    c.sdl(5, (c.g[A0][0] as u32).wrapping_add(0xf));
                    c.sdr(5, (c.g[A0][0] as u32).wrapping_add(0x8));
                    c.sdl(6, (c.g[A0][0] as u32).wrapping_add(0x17));
                    c.sdr(6, (c.g[A0][0] as u32).wrapping_add(0x10));
                    c.sdl(7, (c.g[A0][0] as u32).wrapping_add(0x1f));
                    c.sdr(7, (c.g[A0][0] as u32).wrapping_add(0x18));
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x20));
                    let t = c.g[V1][0] != c.g[V0][0];
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x20));
                    if t {
                        if back_edge_unwinds(c, 0x001892cc) {
                            return Ok(());
                        }
                        pc = 0x001892cc;
                        continue;
                    }
                    pc = 0x00189318;
                    continue;
                }
                0x00189318 => {
                    c.cycles += 2;
                    let t = true;

                    if t {
                        pc = 0x00189350;
                        continue;
                    }
                    pc = 0x00189320;
                    continue;
                }
                0x00189320 => {
                    c.cycles += 1;
                    c.g[V0][0] = sx((c.g[V1][0] as u32).wrapping_add(0x280));
                    pc = 0x00189324;
                    continue;
                }
                0x00189324 => {
                    c.cycles += 11;
                    c.g[T0][0] = c.ld(c.g[V1][0] as u32);
                    c.g[A1][0] = c.ld((c.g[V1][0] as u32).wrapping_add(0x8));
                    c.g[A2][0] = c.ld((c.g[V1][0] as u32).wrapping_add(0x10));
                    c.g[A3][0] = c.ld((c.g[V1][0] as u32).wrapping_add(0x18));
                    c.sd(c.g[A0][0] as u32, c.g[T0][0]);
                    c.sd((c.g[A0][0] as u32).wrapping_add(0x8), c.g[A1][0]);
                    c.sd((c.g[A0][0] as u32).wrapping_add(0x10), c.g[A2][0]);
                    c.sd((c.g[A0][0] as u32).wrapping_add(0x18), c.g[A3][0]);
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x20));
                    let t = c.g[V1][0] != c.g[V0][0];
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x20));
                    if t {
                        if back_edge_unwinds(c, 0x00189324) {
                            return Ok(());
                        }
                        pc = 0x00189324;
                        continue;
                    }
                    pc = 0x00189350;
                    continue;
                }
                0x00189350 => {
                    c.cycles += 9;
                    c.ldl(8, (c.g[V1][0] as u32).wrapping_add(0x7));
                    c.ldr(8, c.g[V1][0] as u32);
                    c.sdl(8, (c.g[A0][0] as u32).wrapping_add(0x7));
                    c.sdr(8, c.g[A0][0] as u32);
                    c.g[A1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x10));
                    c.g[A0][0] = c.g[S0][0];
                    c.g[A1][0] = sx((c.g[A1][0] as u32) >> 19);
                    c.g[RA][0] = sx(0x00189374);
                    c.g[A1][0] = c.g[A1][0] & 0x1;
                    call_ptr(c, 0x0039a7a8, 0x00189374)?;
                    pc = 0x00189374;
                    continue;
                }
                0x00189374 => {
                    c.cycles += 12;
                    c.g[V0][0] = c.lb((c.g[S1][0] as u32).wrapping_add(0x49));
                    c.g[V1][0] = sx((c.g[S2][0] as u32).wrapping_add(0xfb8));
                    c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[V1][0] as u32));
                    c.g[RA][0] = sx(0x0018938c);
                    c.g[A0][0] = c.lw(c.g[V0][0] as u32);
                    call_ptr(c, 0x00317670, 0x0018938c)?;
                    c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x40));
                    c.g[RA][0] = sx(0x00189398);
                    c.g[A1][0] = c.g[V0][0];
                    call_ptr(c, 0x0039d860, 0x00189398)?;
                    c.g[S0][0] = c.g[V0][0];
                    let t = c.g[S0][0] == 0u64;
                    c.g[V0][0] = 0x440000;
                    if t {
                        pc = 0x001893b8;
                        continue;
                    }
                    pc = 0x001893a4;
                    continue;
                }
                0x001893a4 => {
                    c.cycles += 5;
                    c.g[RA][0] = sx(0x001893ac);
                    c.g[A0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0xfcc));
                    call_ptr(c, 0x00317670, 0x001893ac)?;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x001893b8);
                    c.g[A1][0] = c.g[V0][0];
                    call_ptr(c, 0x003a1000, 0x001893b8)?;
                    pc = 0x001893b8;
                    continue;
                }
                0x001893b8 => {
                    c.cycles += 12;
                    c.g[V0][0] = c.lb((c.g[S1][0] as u32).wrapping_add(0x49));
                    c.g[V1][0] = sx((c.g[S3][0] as u32).wrapping_add(0xff8));
                    c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[V1][0] as u32));
                    c.g[RA][0] = sx(0x001893d0);
                    c.g[A0][0] = c.lw(c.g[V0][0] as u32);
                    call_ptr(c, 0x00317670, 0x001893d0)?;
                    c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x40));
                    c.g[RA][0] = sx(0x001893dc);
                    c.g[A1][0] = c.g[V0][0];
                    call_ptr(c, 0x0039d860, 0x001893dc)?;
                    c.g[S0][0] = c.g[V0][0];
                    let t = c.g[S0][0] == 0u64;
                    c.g[V0][0] = 0x440000;
                    if t {
                        pc = 0x001893fc;
                        continue;
                    }
                    pc = 0x001893e8;
                    continue;
                }
                0x001893e8 => {
                    c.cycles += 5;
                    c.g[RA][0] = sx(0x001893f0);
                    c.g[A0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0xfec));
                    call_ptr(c, 0x00317670, 0x001893f0)?;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x001893fc);
                    c.g[A1][0] = c.g[V0][0];
                    call_ptr(c, 0x003a1000, 0x001893fc)?;
                    pc = 0x001893fc;
                    continue;
                }
                0x001893fc => {
                    c.cycles += 3;
                    c.g[V1][0] = c.lb((c.g[S1][0] as u32).wrapping_add(0x4a));
                    let t = (c.g[V1][0] as i64) < 0;
                    c.g[V0][0] = 0x440000;
                    if t {
                        pc = 0x001895d4;
                        continue;
                    }
                    pc = 0x00189408;
                    continue;
                }
                0x00189408 => {
                    c.cycles += 13;
                    c.g[V1][0] = sx((c.g[V1][0] as u32) << 2);
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0xfd8));
                    c.g[S2][0] = 0x440000;
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    c.g[S3][0] = 0x440000;
                    c.g[RA][0] = sx(0x00189424);
                    c.g[A0][0] = c.lw(c.g[V1][0] as u32);
                    call_ptr(c, 0x00317670, 0x00189424)?;
                    c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x40));
                    c.g[RA][0] = sx(0x00189430);
                    c.g[A1][0] = c.g[V0][0];
                    call_ptr(c, 0x0039d860, 0x00189430)?;
                    c.g[S0][0] = c.g[V0][0];
                    let t = c.g[S0][0] == 0u64;
                    c.g[A0][0] = 0x460000;
                    if t {
                        pc = 0x0018954c;
                        continue;
                    }
                    pc = 0x0018943c;
                    continue;
                }
                0x0018943c => {
                    c.cycles += 25;
                    c.g[RA][0] = sx(0x00189444);
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x20c0));
                    call_ptr(c, 0x00317670, 0x00189444)?;
                    c.g[A1][0] = c.g[V0][0];
                    c.g[A2][0] = 0u64;
                    c.g[RA][0] = sx(0x00189454);
                    c.g[A0][0] = c.g[S0][0];
                    call_ptr(c, 0x0039a568, 0x00189454)?;
                    c.g[A0][0] = 0x460000;
                    c.g[RA][0] = sx(0x00189460);
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x20b0));
                    call_ptr(c, 0x00317670, 0x00189460)?;
                    c.g[A1][0] = c.g[V0][0];
                    c.g[A2][0] = 0u64;
                    c.g[RA][0] = sx(0x00189470);
                    c.g[A0][0] = c.g[S0][0];
                    call_ptr(c, 0x0039a568, 0x00189470)?;
                    c.g[A0][0] = 0x460000;
                    c.g[RA][0] = sx(0x0018947c);
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x2098));
                    call_ptr(c, 0x00317670, 0x0018947c)?;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[A1][0] = c.g[V0][0];
                    c.g[RA][0] = sx(0x0018948c);
                    c.g[A2][0] = 0u64;
                    call_ptr(c, 0x0039a568, 0x0018948c)?;
                    c.g[V1][0] = 0x530000;
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x5610));
                    c.g[V0][0] = c.g[V1][0] & 0x7;
                    let t = c.g[V0][0] == 0u64;
                    c.g[A0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x10));
                    if t {
                        pc = 0x001894f8;
                        continue;
                    }
                    pc = 0x001894a0;
                    continue;
                }
                0x001894a0 => {
                    c.cycles += 1;
                    c.g[V0][0] = sx((c.g[V1][0] as u32).wrapping_add(0x280));
                    pc = 0x001894a4;
                    continue;
                }
                0x001894a4 => {
                    c.cycles += 19;
                    c.ldl(7, (c.g[V1][0] as u32).wrapping_add(0x7));
                    c.ldr(7, c.g[V1][0] as u32);
                    c.ldl(8, (c.g[V1][0] as u32).wrapping_add(0xf));
                    c.ldr(8, (c.g[V1][0] as u32).wrapping_add(0x8));
                    c.ldl(5, (c.g[V1][0] as u32).wrapping_add(0x17));
                    c.ldr(5, (c.g[V1][0] as u32).wrapping_add(0x10));
                    c.ldl(6, (c.g[V1][0] as u32).wrapping_add(0x1f));
                    c.ldr(6, (c.g[V1][0] as u32).wrapping_add(0x18));
                    c.sdl(7, (c.g[A0][0] as u32).wrapping_add(0x7));
                    c.sdr(7, c.g[A0][0] as u32);
                    c.sdl(8, (c.g[A0][0] as u32).wrapping_add(0xf));
                    c.sdr(8, (c.g[A0][0] as u32).wrapping_add(0x8));
                    c.sdl(5, (c.g[A0][0] as u32).wrapping_add(0x17));
                    c.sdr(5, (c.g[A0][0] as u32).wrapping_add(0x10));
                    c.sdl(6, (c.g[A0][0] as u32).wrapping_add(0x1f));
                    c.sdr(6, (c.g[A0][0] as u32).wrapping_add(0x18));
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x20));
                    let t = c.g[V1][0] != c.g[V0][0];
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x20));
                    if t {
                        if back_edge_unwinds(c, 0x001894a4) {
                            return Ok(());
                        }
                        pc = 0x001894a4;
                        continue;
                    }
                    pc = 0x001894f0;
                    continue;
                }
                0x001894f0 => {
                    c.cycles += 2;
                    let t = true;

                    if t {
                        pc = 0x00189528;
                        continue;
                    }
                    pc = 0x001894f8;
                    continue;
                }
                0x001894f8 => {
                    c.cycles += 1;
                    c.g[V0][0] = sx((c.g[V1][0] as u32).wrapping_add(0x280));
                    pc = 0x001894fc;
                    continue;
                }
                0x001894fc => {
                    c.cycles += 11;
                    c.g[A3][0] = c.ld(c.g[V1][0] as u32);
                    c.g[T0][0] = c.ld((c.g[V1][0] as u32).wrapping_add(0x8));
                    c.g[A1][0] = c.ld((c.g[V1][0] as u32).wrapping_add(0x10));
                    c.g[A2][0] = c.ld((c.g[V1][0] as u32).wrapping_add(0x18));
                    c.sd(c.g[A0][0] as u32, c.g[A3][0]);
                    c.sd((c.g[A0][0] as u32).wrapping_add(0x8), c.g[T0][0]);
                    c.sd((c.g[A0][0] as u32).wrapping_add(0x10), c.g[A1][0]);
                    c.sd((c.g[A0][0] as u32).wrapping_add(0x18), c.g[A2][0]);
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x20));
                    let t = c.g[V1][0] != c.g[V0][0];
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x20));
                    if t {
                        if back_edge_unwinds(c, 0x001894fc) {
                            return Ok(());
                        }
                        pc = 0x001894fc;
                        continue;
                    }
                    pc = 0x00189528;
                    continue;
                }
                0x00189528 => {
                    c.cycles += 9;
                    c.ldl(7, (c.g[V1][0] as u32).wrapping_add(0x7));
                    c.ldr(7, c.g[V1][0] as u32);
                    c.sdl(7, (c.g[A0][0] as u32).wrapping_add(0x7));
                    c.sdr(7, c.g[A0][0] as u32);
                    c.g[A1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x10));
                    c.g[A0][0] = c.g[S0][0];
                    c.g[A1][0] = sx((c.g[A1][0] as u32) >> 20);
                    c.g[RA][0] = sx(0x0018954c);
                    c.g[A1][0] = c.g[A1][0] & 0x3;
                    call_ptr(c, 0x0039a7a8, 0x0018954c)?;
                    pc = 0x0018954c;
                    continue;
                }
                0x0018954c => {
                    c.cycles += 12;
                    c.g[V0][0] = c.lb((c.g[S1][0] as u32).wrapping_add(0x4a));
                    c.g[V1][0] = sx((c.g[S2][0] as u32).wrapping_add(0xfb8));
                    c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[V1][0] as u32));
                    c.g[RA][0] = sx(0x00189564);
                    c.g[A0][0] = c.lw(c.g[V0][0] as u32);
                    call_ptr(c, 0x00317670, 0x00189564)?;
                    c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x40));
                    c.g[RA][0] = sx(0x00189570);
                    c.g[A1][0] = c.g[V0][0];
                    call_ptr(c, 0x0039d860, 0x00189570)?;
                    c.g[S0][0] = c.g[V0][0];
                    let t = c.g[S0][0] == 0u64;
                    c.g[V0][0] = 0x440000;
                    if t {
                        pc = 0x00189590;
                        continue;
                    }
                    pc = 0x0018957c;
                    continue;
                }
                0x0018957c => {
                    c.cycles += 5;
                    c.g[RA][0] = sx(0x00189584);
                    c.g[A0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0xfd0));
                    call_ptr(c, 0x00317670, 0x00189584)?;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x00189590);
                    c.g[A1][0] = c.g[V0][0];
                    call_ptr(c, 0x003a1000, 0x00189590)?;
                    pc = 0x00189590;
                    continue;
                }
                0x00189590 => {
                    c.cycles += 12;
                    c.g[V0][0] = c.lb((c.g[S1][0] as u32).wrapping_add(0x4a));
                    c.g[V1][0] = sx((c.g[S3][0] as u32).wrapping_add(0xff8));
                    c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[V1][0] as u32));
                    c.g[RA][0] = sx(0x001895a8);
                    c.g[A0][0] = c.lw(c.g[V0][0] as u32);
                    call_ptr(c, 0x00317670, 0x001895a8)?;
                    c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x40));
                    c.g[RA][0] = sx(0x001895b4);
                    c.g[A1][0] = c.g[V0][0];
                    call_ptr(c, 0x0039d860, 0x001895b4)?;
                    c.g[S0][0] = c.g[V0][0];
                    let t = c.g[S0][0] == 0u64;
                    c.g[V0][0] = 0x440000;
                    if t {
                        pc = 0x001895d4;
                        continue;
                    }
                    pc = 0x001895c0;
                    continue;
                }
                0x001895c0 => {
                    c.cycles += 5;
                    c.g[RA][0] = sx(0x001895c8);
                    c.g[A0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0xff0));
                    call_ptr(c, 0x00317670, 0x001895c8)?;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x001895d4);
                    c.g[A1][0] = c.g[V0][0];
                    call_ptr(c, 0x003a1000, 0x001895d4)?;
                    pc = 0x001895d4;
                    continue;
                }
                0x001895d4 => {
                    c.cycles += 7;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x2e0));
                    c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x2d0));
                    c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x2c0));
                    c.lq(19, (c.g[SP][0] as u32).wrapping_add(0x2b0));
                    c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x2a0));
                    let t = c.g[RA][0] as u32;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x2f0));
                    c.pc = t;
                    return Ok(());
                }
                _ => {
                    c.jump_out(pc, 0x00188f28, 0x001895f0);
                    return Ok(());
                }
            }
        }
    });
}




/// `cFEStateOptionsSound_RefreshControls(self)` (0x18b380,
/// `cFEStateOptionsSound::updateWidget`): fills the sound options screen from
/// the saved options. Seven widget lookups (`Find` = 0x39d860 on
/// `self->f40` with a string hash from 0x317670):
/// - speaker mode list (4 entries: stereo, surround, mono, DTS), selecting the
///   entry of the current sound mode (`0x289dc0(0x28b180())`);
/// - SFX, speech and music volume sliders (`w+0x78 = 12`, `w+0x74` = the
///   saved volume, applied to the audio system with 0x287410 / 0x287488 /
///   0x287520);
/// - DJ speech and arcade SFX off/on lists, selecting the saved flag and
///   applying it (0x287558 / 0x2875d0);
/// - only when `D_004A1A70 == 1`: a last off/on list (option bit 18).
///
/// Each saved value is read from the stack copy of the BE option struct at
/// `0x535610` (`Cfg_18B380()` by value: a 0x288-byte inline copy per use;
/// the source address is a constant, so only the aligned `ld`/`sd` copy
/// loop runs, the `ldl`/`ldr` loop is kept for fidelity). The generated block
/// structure is kept: every copy loop, its register use and event check, and
/// every delay slot are as in the generated body.
pub fn cfe_state_options_sound_refresh_controls(c: &mut Cpu) {
    guest(c, cfe_state_options_sound_refresh_controls_body);
}

#[allow(
    unused_labels,
    unused_assignments,
    unused_variables,
    unreachable_code,
    clippy::all
)]
pub(crate) fn cfe_state_options_sound_refresh_controls_body(c: &mut Cpu) -> Flow {
    ssx3_ee_rt::prof::enter(c, 0x0018b380);
    'b_18b488: {
        c.cycles += 23;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x330));
        c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x310));
        c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x320));
        c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x300));
        c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x2f0));
        c.sq(20, (c.g[SP][0] as u32).wrapping_add(0x2e0));
        c.sq(21, (c.g[SP][0] as u32).wrapping_add(0x2d0));
        c.sq(22, (c.g[SP][0] as u32).wrapping_add(0x2c0));
        c.sd((c.g[SP][0] as u32).wrapping_add(0x2b0), c.g[RA][0]);
        c.g[RA][0] = sx(0x0018b3ac);
        c.g[S1][0] = c.g[A0][0];
        call_ptr(c, 0x0014dc80, 0x0018b3ac)?;
        c.g[A0][0] = c.g[V0][0];
        c.g[RA][0] = sx(0x0018b3b8);
        c.g[A1][0] = 0x4;
        call_ptr(c, 0x0014dd58, 0x0018b3b8)?;
        c.g[A0][0] = 0x4a0000;
        c.g[RA][0] = sx(0x0018b3c4);
        c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x1568));
        call_ptr(c, 0x00317670, 0x0018b3c4)?;
        c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x40));
        c.g[RA][0] = sx(0x0018b3d0);
        c.g[A1][0] = c.g[V0][0];
        call_ptr(c, 0x0039d860, 0x0018b3d0)?;
        c.g[S0][0] = c.g[V0][0];
        if c.g[S0][0] == 0u64 {
            c.g[A0][0] = 0x4a0000;
            break 'b_18b488;
        } else {
            'b_18b484: {
                c.cycles += 40;
                c.g[RA][0] = sx(0x0018b3e4);
                c.g[A0][0] = c.g[S0][0];
                call_ptr(c, 0x0039a670, 0x0018b3e4)?;
                c.g[A0][0] = 0x460000;
                c.g[RA][0] = sx(0x0018b3f0);
                c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x2030));
                call_ptr(c, 0x00317670, 0x0018b3f0)?;
                c.g[A1][0] = c.g[V0][0];
                c.g[A2][0] = 0u64;
                c.g[RA][0] = sx(0x0018b400);
                c.g[A0][0] = c.g[S0][0];
                call_ptr(c, 0x0039a568, 0x0018b400)?;
                c.g[A0][0] = 0x460000;
                c.g[RA][0] = sx(0x0018b40c);
                c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x2018));
                call_ptr(c, 0x00317670, 0x0018b40c)?;
                c.g[A1][0] = c.g[V0][0];
                c.g[A2][0] = 0x1;
                c.g[RA][0] = sx(0x0018b41c);
                c.g[A0][0] = c.g[S0][0];
                call_ptr(c, 0x0039a568, 0x0018b41c)?;
                c.g[A0][0] = 0x460000;
                c.g[RA][0] = sx(0x0018b428);
                c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x2000));
                call_ptr(c, 0x00317670, 0x0018b428)?;
                c.g[A1][0] = c.g[V0][0];
                c.g[A2][0] = 0x2;
                c.g[RA][0] = sx(0x0018b438);
                c.g[A0][0] = c.g[S0][0];
                call_ptr(c, 0x0039a568, 0x0018b438)?;
                c.g[A0][0] = 0x460000;
                c.g[RA][0] = sx(0x0018b444);
                c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x1fe8));
                call_ptr(c, 0x00317670, 0x0018b444)?;
                c.g[A1][0] = c.g[V0][0];
                c.g[A2][0] = 0x3;
                c.g[RA][0] = sx(0x0018b454);
                c.g[A0][0] = c.g[S0][0];
                call_ptr(c, 0x0039a568, 0x0018b454)?;
                c.g[RA][0] = sx(0x0018b45c);
                call_ptr(c, 0x0028b180, 0x0018b45c)?;
                c.g[RA][0] = sx(0x0018b464);
                c.g[A0][0] = c.g[V0][0];
                call_ptr(c, 0x00289dc0, 0x0018b464)?;
                c.g[A1][0] = c.g[V0][0];
                c.g[A0][0] = c.g[S0][0];
                c.g[RA][0] = sx(0x0018b474);
                c.g[A2][0] = c.g[SP][0];
                call_ptr(c, 0x0039a768, 0x0018b474)?;
                let t = c.g[V0][0] == 0u64;
                c.g[A1][0] = c.lbu(c.g[SP][0] as u32);
                if t {
                    break 'b_18b484;
                } else {
                    c.cycles += 2;
                    c.g[RA][0] = sx(0x0018b484);
                    c.g[A0][0] = c.g[S0][0];
                    call_ptr(c, 0x0039a7a8, 0x0018b484)?;
                    break 'b_18b484;
                }
            }
            c.cycles += 1;
            c.g[A0][0] = 0x4a0000;
            break 'b_18b488;
        }
    }
    'b_18b638: {
        c.cycles += 12;
        c.g[S0][0] = 0x4a0000;
        c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x1590));
        c.g[RA][0] = sx(0x0018b498);
        c.g[S2][0] = 0x4a0000;
        call_ptr(c, 0x00317670, 0x0018b498)?;
        c.g[S3][0] = 0x4a0000;
        c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x40));
        c.g[A1][0] = c.g[V0][0];
        c.g[RA][0] = sx(0x0018b4ac);
        c.g[S6][0] = 0x4a0000;
        call_ptr(c, 0x0039d860, 0x0018b4ac)?;
        c.g[A2][0] = c.g[V0][0];
        let t = c.g[A2][0] == 0u64;
        c.g[V1][0] = 0x530000;
        if t {
            break 'b_18b638;
        } else {
            'b_18b560: {
                'b_18b530: {
                    c.cycles += 8;
                    c.g[V0][0] = 0xc;
                    c.g[A0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x10));
                    c.g[A1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x5610));
                    c.sw((c.g[A2][0] as u32).wrapping_add(0x78), c.g[V0][0]);
                    c.g[S5][0] = c.g[V1][0];
                    c.g[V0][0] = c.g[A1][0] & 0x7;
                    let t = c.g[V0][0] == 0u64;
                    c.g[S4][0] = c.g[A0][0];
                    if t {
                        break 'b_18b530;
                    } else {
                        c.cycles += 1;
                        c.g[V0][0] = sx((c.g[A1][0] as u32).wrapping_add(0x280));
                        'l_18b4dc: loop {
                            c.cycles += 19;
                            c.ldl(3, (c.g[A1][0] as u32).wrapping_add(0x7));
                            c.ldr(3, c.g[A1][0] as u32);
                            c.ldl(7, (c.g[A1][0] as u32).wrapping_add(0xf));
                            c.ldr(7, (c.g[A1][0] as u32).wrapping_add(0x8));
                            c.ldl(8, (c.g[A1][0] as u32).wrapping_add(0x17));
                            c.ldr(8, (c.g[A1][0] as u32).wrapping_add(0x10));
                            c.ldl(9, (c.g[A1][0] as u32).wrapping_add(0x1f));
                            c.ldr(9, (c.g[A1][0] as u32).wrapping_add(0x18));
                            c.sdl(3, (c.g[A0][0] as u32).wrapping_add(0x7));
                            c.sdr(3, c.g[A0][0] as u32);
                            c.sdl(7, (c.g[A0][0] as u32).wrapping_add(0xf));
                            c.sdr(7, (c.g[A0][0] as u32).wrapping_add(0x8));
                            c.sdl(8, (c.g[A0][0] as u32).wrapping_add(0x17));
                            c.sdr(8, (c.g[A0][0] as u32).wrapping_add(0x10));
                            c.sdl(9, (c.g[A0][0] as u32).wrapping_add(0x1f));
                            c.sdr(9, (c.g[A0][0] as u32).wrapping_add(0x18));
                            c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x20));
                            let t = c.g[A1][0] != c.g[V0][0];
                            c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x20));
                            if t {
                                if event_due(c) {
                                    deliver_event_here(c, 0x0018b4dc);
                                }
                                continue 'l_18b4dc;
                            } else {
                                c.cycles += 2;
                                let t = true;
                                if t {
                                    break 'b_18b560;
                                } else {
                                    break 'b_18b530;
                                }
                            }
                        }
                    }
                }
                c.cycles += 1;
                c.g[V0][0] = sx((c.g[A1][0] as u32).wrapping_add(0x280));
                'l_18b534: loop {
                    c.cycles += 11;
                    c.g[V1][0] = c.ld(c.g[A1][0] as u32);
                    c.g[A3][0] = c.ld((c.g[A1][0] as u32).wrapping_add(0x8));
                    c.g[T0][0] = c.ld((c.g[A1][0] as u32).wrapping_add(0x10));
                    c.g[T1][0] = c.ld((c.g[A1][0] as u32).wrapping_add(0x18));
                    c.sd(c.g[A0][0] as u32, c.g[V1][0]);
                    c.sd((c.g[A0][0] as u32).wrapping_add(0x8), c.g[A3][0]);
                    c.sd((c.g[A0][0] as u32).wrapping_add(0x10), c.g[T0][0]);
                    c.sd((c.g[A0][0] as u32).wrapping_add(0x18), c.g[T1][0]);
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x20));
                    let t = c.g[A1][0] != c.g[V0][0];
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x20));
                    if t {
                        if event_due(c) {
                            deliver_event_here(c, 0x0018b534);
                        }
                        continue 'l_18b534;
                    } else {
                        break 'b_18b560;
                    }
                }
            }
            'b_18b61c: {
                'b_18b5ec: {
                    c.cycles += 13;
                    c.ldl(2, (c.g[A1][0] as u32).wrapping_add(0x7));
                    c.ldr(2, c.g[A1][0] as u32);
                    c.sdl(2, (c.g[A0][0] as u32).wrapping_add(0x7));
                    c.sdr(2, c.g[A0][0] as u32);
                    c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x10));
                    c.g[V0][0] = c.g[V0][0] & 0xf;
                    c.g[RA][0] = sx(0x0018b580);
                    c.sw((c.g[A2][0] as u32).wrapping_add(0x74), c.g[V0][0]);
                    call_ptr(c, 0x0028b180, 0x0018b580)?;
                    c.g[A0][0] = c.g[V0][0];
                    c.g[V1][0] = sx((c.g[S5][0] as u32).wrapping_add(0x5610));
                    c.g[V0][0] = c.g[V1][0] & 0x7;
                    let t = c.g[V0][0] == 0u64;
                    c.g[A1][0] = c.g[S4][0];
                    if t {
                        break 'b_18b5ec;
                    } else {
                        c.cycles += 1;
                        c.g[V0][0] = sx((c.g[V1][0] as u32).wrapping_add(0x280));
                        'l_18b598: loop {
                            c.cycles += 19;
                            c.ldl(9, (c.g[V1][0] as u32).wrapping_add(0x7));
                            c.ldr(9, c.g[V1][0] as u32);
                            c.ldl(6, (c.g[V1][0] as u32).wrapping_add(0xf));
                            c.ldr(6, (c.g[V1][0] as u32).wrapping_add(0x8));
                            c.ldl(7, (c.g[V1][0] as u32).wrapping_add(0x17));
                            c.ldr(7, (c.g[V1][0] as u32).wrapping_add(0x10));
                            c.ldl(8, (c.g[V1][0] as u32).wrapping_add(0x1f));
                            c.ldr(8, (c.g[V1][0] as u32).wrapping_add(0x18));
                            c.sdl(9, (c.g[A1][0] as u32).wrapping_add(0x7));
                            c.sdr(9, c.g[A1][0] as u32);
                            c.sdl(6, (c.g[A1][0] as u32).wrapping_add(0xf));
                            c.sdr(6, (c.g[A1][0] as u32).wrapping_add(0x8));
                            c.sdl(7, (c.g[A1][0] as u32).wrapping_add(0x17));
                            c.sdr(7, (c.g[A1][0] as u32).wrapping_add(0x10));
                            c.sdl(8, (c.g[A1][0] as u32).wrapping_add(0x1f));
                            c.sdr(8, (c.g[A1][0] as u32).wrapping_add(0x18));
                            c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x20));
                            let t = c.g[V1][0] != c.g[V0][0];
                            c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x20));
                            if t {
                                if event_due(c) {
                                    deliver_event_here(c, 0x0018b598);
                                }
                                continue 'l_18b598;
                            } else {
                                c.cycles += 2;
                                let t = true;
                                if t {
                                    break 'b_18b61c;
                                } else {
                                    break 'b_18b5ec;
                                }
                            }
                        }
                    }
                }
                c.cycles += 1;
                c.g[V0][0] = sx((c.g[V1][0] as u32).wrapping_add(0x280));
                'l_18b5f0: loop {
                    c.cycles += 11;
                    c.g[T1][0] = c.ld(c.g[V1][0] as u32);
                    c.g[A2][0] = c.ld((c.g[V1][0] as u32).wrapping_add(0x8));
                    c.g[A3][0] = c.ld((c.g[V1][0] as u32).wrapping_add(0x10));
                    c.g[T0][0] = c.ld((c.g[V1][0] as u32).wrapping_add(0x18));
                    c.sd(c.g[A1][0] as u32, c.g[T1][0]);
                    c.sd((c.g[A1][0] as u32).wrapping_add(0x8), c.g[A2][0]);
                    c.sd((c.g[A1][0] as u32).wrapping_add(0x10), c.g[A3][0]);
                    c.sd((c.g[A1][0] as u32).wrapping_add(0x18), c.g[T0][0]);
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x20));
                    let t = c.g[V1][0] != c.g[V0][0];
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x20));
                    if t {
                        if event_due(c) {
                            deliver_event_here(c, 0x0018b5f0);
                        }
                        continue 'l_18b5f0;
                    } else {
                        break 'b_18b61c;
                    }
                }
            }
            c.cycles += 7;
            c.ldl(9, (c.g[V1][0] as u32).wrapping_add(0x7));
            c.ldr(9, c.g[V1][0] as u32);
            c.sdl(9, (c.g[A1][0] as u32).wrapping_add(0x7));
            c.sdr(9, c.g[A1][0] as u32);
            c.g[A1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x10));
            c.g[RA][0] = sx(0x0018b638);
            c.g[A1][0] = c.g[A1][0] & 0xf;
            call_ptr(c, 0x00287410, 0x0018b638)?;
            break 'b_18b638;
        }
    }
    'b_18b7e0: {
        c.cycles += 8;
        c.g[RA][0] = sx(0x0018b640);
        c.g[A0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x1598));
        call_ptr(c, 0x00317670, 0x0018b640)?;
        c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x40));
        c.g[RA][0] = sx(0x0018b64c);
        c.g[A1][0] = c.g[V0][0];
        call_ptr(c, 0x0039d860, 0x0018b64c)?;
        c.g[A2][0] = c.g[V0][0];
        let t = c.g[A2][0] == 0u64;
        c.g[V1][0] = 0x530000;
        if t {
            break 'b_18b7e0;
        } else {
            'b_18b700: {
                'b_18b6d0: {
                    c.cycles += 8;
                    c.g[V0][0] = 0xc;
                    c.g[A0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x10));
                    c.g[A1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x5610));
                    c.sw((c.g[A2][0] as u32).wrapping_add(0x78), c.g[V0][0]);
                    c.g[S5][0] = c.g[V1][0];
                    c.g[V0][0] = c.g[A1][0] & 0x7;
                    let t = c.g[V0][0] == 0u64;
                    c.g[S4][0] = c.g[A0][0];
                    if t {
                        break 'b_18b6d0;
                    } else {
                        c.cycles += 1;
                        c.g[V0][0] = sx((c.g[A1][0] as u32).wrapping_add(0x280));
                        'l_18b67c: loop {
                            c.cycles += 19;
                            c.ldl(8, (c.g[A1][0] as u32).wrapping_add(0x7));
                            c.ldr(8, c.g[A1][0] as u32);
                            c.ldl(9, (c.g[A1][0] as u32).wrapping_add(0xf));
                            c.ldr(9, (c.g[A1][0] as u32).wrapping_add(0x8));
                            c.ldl(3, (c.g[A1][0] as u32).wrapping_add(0x17));
                            c.ldr(3, (c.g[A1][0] as u32).wrapping_add(0x10));
                            c.ldl(7, (c.g[A1][0] as u32).wrapping_add(0x1f));
                            c.ldr(7, (c.g[A1][0] as u32).wrapping_add(0x18));
                            c.sdl(8, (c.g[A0][0] as u32).wrapping_add(0x7));
                            c.sdr(8, c.g[A0][0] as u32);
                            c.sdl(9, (c.g[A0][0] as u32).wrapping_add(0xf));
                            c.sdr(9, (c.g[A0][0] as u32).wrapping_add(0x8));
                            c.sdl(3, (c.g[A0][0] as u32).wrapping_add(0x17));
                            c.sdr(3, (c.g[A0][0] as u32).wrapping_add(0x10));
                            c.sdl(7, (c.g[A0][0] as u32).wrapping_add(0x1f));
                            c.sdr(7, (c.g[A0][0] as u32).wrapping_add(0x18));
                            c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x20));
                            let t = c.g[A1][0] != c.g[V0][0];
                            c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x20));
                            if t {
                                if event_due(c) {
                                    deliver_event_here(c, 0x0018b67c);
                                }
                                continue 'l_18b67c;
                            } else {
                                c.cycles += 2;
                                let t = true;
                                if t {
                                    break 'b_18b700;
                                } else {
                                    break 'b_18b6d0;
                                }
                            }
                        }
                    }
                }
                c.cycles += 1;
                c.g[V0][0] = sx((c.g[A1][0] as u32).wrapping_add(0x280));
                'l_18b6d4: loop {
                    c.cycles += 11;
                    c.g[T0][0] = c.ld(c.g[A1][0] as u32);
                    c.g[T1][0] = c.ld((c.g[A1][0] as u32).wrapping_add(0x8));
                    c.g[V1][0] = c.ld((c.g[A1][0] as u32).wrapping_add(0x10));
                    c.g[A3][0] = c.ld((c.g[A1][0] as u32).wrapping_add(0x18));
                    c.sd(c.g[A0][0] as u32, c.g[T0][0]);
                    c.sd((c.g[A0][0] as u32).wrapping_add(0x8), c.g[T1][0]);
                    c.sd((c.g[A0][0] as u32).wrapping_add(0x10), c.g[V1][0]);
                    c.sd((c.g[A0][0] as u32).wrapping_add(0x18), c.g[A3][0]);
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x20));
                    let t = c.g[A1][0] != c.g[V0][0];
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x20));
                    if t {
                        if event_due(c) {
                            deliver_event_here(c, 0x0018b6d4);
                        }
                        continue 'l_18b6d4;
                    } else {
                        break 'b_18b700;
                    }
                }
            }
            'b_18b7c0: {
                'b_18b790: {
                    c.cycles += 14;
                    c.ldl(8, (c.g[A1][0] as u32).wrapping_add(0x7));
                    c.ldr(8, c.g[A1][0] as u32);
                    c.sdl(8, (c.g[A0][0] as u32).wrapping_add(0x7));
                    c.sdr(8, c.g[A0][0] as u32);
                    c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x10));
                    c.g[V0][0] = sx((c.g[V0][0] as u32) >> 8);
                    c.g[V0][0] = c.g[V0][0] & 0xf;
                    c.g[RA][0] = sx(0x0018b724);
                    c.sw((c.g[A2][0] as u32).wrapping_add(0x74), c.g[V0][0]);
                    call_ptr(c, 0x0028b180, 0x0018b724)?;
                    c.g[A0][0] = c.g[V0][0];
                    c.g[V1][0] = sx((c.g[S5][0] as u32).wrapping_add(0x5610));
                    c.g[V0][0] = c.g[V1][0] & 0x7;
                    let t = c.g[V0][0] == 0u64;
                    c.g[A1][0] = c.g[S4][0];
                    if t {
                        break 'b_18b790;
                    } else {
                        c.cycles += 1;
                        c.g[V0][0] = sx((c.g[V1][0] as u32).wrapping_add(0x280));
                        'l_18b73c: loop {
                            c.cycles += 19;
                            c.ldl(6, (c.g[V1][0] as u32).wrapping_add(0x7));
                            c.ldr(6, c.g[V1][0] as u32);
                            c.ldl(7, (c.g[V1][0] as u32).wrapping_add(0xf));
                            c.ldr(7, (c.g[V1][0] as u32).wrapping_add(0x8));
                            c.ldl(8, (c.g[V1][0] as u32).wrapping_add(0x17));
                            c.ldr(8, (c.g[V1][0] as u32).wrapping_add(0x10));
                            c.ldl(9, (c.g[V1][0] as u32).wrapping_add(0x1f));
                            c.ldr(9, (c.g[V1][0] as u32).wrapping_add(0x18));
                            c.sdl(6, (c.g[A1][0] as u32).wrapping_add(0x7));
                            c.sdr(6, c.g[A1][0] as u32);
                            c.sdl(7, (c.g[A1][0] as u32).wrapping_add(0xf));
                            c.sdr(7, (c.g[A1][0] as u32).wrapping_add(0x8));
                            c.sdl(8, (c.g[A1][0] as u32).wrapping_add(0x17));
                            c.sdr(8, (c.g[A1][0] as u32).wrapping_add(0x10));
                            c.sdl(9, (c.g[A1][0] as u32).wrapping_add(0x1f));
                            c.sdr(9, (c.g[A1][0] as u32).wrapping_add(0x18));
                            c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x20));
                            let t = c.g[V1][0] != c.g[V0][0];
                            c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x20));
                            if t {
                                if event_due(c) {
                                    deliver_event_here(c, 0x0018b73c);
                                }
                                continue 'l_18b73c;
                            } else {
                                c.cycles += 2;
                                let t = true;
                                if t {
                                    break 'b_18b7c0;
                                } else {
                                    break 'b_18b790;
                                }
                            }
                        }
                    }
                }
                c.cycles += 1;
                c.g[V0][0] = sx((c.g[V1][0] as u32).wrapping_add(0x280));
                'l_18b794: loop {
                    c.cycles += 11;
                    c.g[A2][0] = c.ld(c.g[V1][0] as u32);
                    c.g[A3][0] = c.ld((c.g[V1][0] as u32).wrapping_add(0x8));
                    c.g[T0][0] = c.ld((c.g[V1][0] as u32).wrapping_add(0x10));
                    c.g[T1][0] = c.ld((c.g[V1][0] as u32).wrapping_add(0x18));
                    c.sd(c.g[A1][0] as u32, c.g[A2][0]);
                    c.sd((c.g[A1][0] as u32).wrapping_add(0x8), c.g[A3][0]);
                    c.sd((c.g[A1][0] as u32).wrapping_add(0x10), c.g[T0][0]);
                    c.sd((c.g[A1][0] as u32).wrapping_add(0x18), c.g[T1][0]);
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x20));
                    let t = c.g[V1][0] != c.g[V0][0];
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x20));
                    if t {
                        if event_due(c) {
                            deliver_event_here(c, 0x0018b794);
                        }
                        continue 'l_18b794;
                    } else {
                        break 'b_18b7c0;
                    }
                }
            }
            c.cycles += 8;
            c.ldl(2, (c.g[V1][0] as u32).wrapping_add(0x7));
            c.ldr(2, c.g[V1][0] as u32);
            c.sdl(2, (c.g[A1][0] as u32).wrapping_add(0x7));
            c.sdr(2, c.g[A1][0] as u32);
            c.g[A1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x10));
            c.g[A1][0] = sx((c.g[A1][0] as u32) >> 8);
            c.g[RA][0] = sx(0x0018b7e0);
            c.g[A1][0] = c.g[A1][0] & 0xf;
            call_ptr(c, 0x00287488, 0x0018b7e0)?;
            break 'b_18b7e0;
        }
    }
    'b_18b980: {
        c.cycles += 8;
        c.g[RA][0] = sx(0x0018b7e8);
        c.g[A0][0] = sx((c.g[S2][0] as u32).wrapping_add(0x15a0));
        call_ptr(c, 0x00317670, 0x0018b7e8)?;
        c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x40));
        c.g[RA][0] = sx(0x0018b7f4);
        c.g[A1][0] = c.g[V0][0];
        call_ptr(c, 0x0039d860, 0x0018b7f4)?;
        c.g[A2][0] = c.g[V0][0];
        let t = c.g[A2][0] == 0u64;
        c.g[V1][0] = 0x530000;
        if t {
            break 'b_18b980;
        } else {
            'b_18b8a8: {
                'b_18b878: {
                    c.cycles += 8;
                    c.g[V0][0] = 0xc;
                    c.g[A0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x10));
                    c.g[A1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x5610));
                    c.sw((c.g[A2][0] as u32).wrapping_add(0x78), c.g[V0][0]);
                    c.g[S5][0] = c.g[V1][0];
                    c.g[V0][0] = c.g[A1][0] & 0x7;
                    let t = c.g[V0][0] == 0u64;
                    c.g[S4][0] = c.g[A0][0];
                    if t {
                        break 'b_18b878;
                    } else {
                        c.cycles += 1;
                        c.g[V0][0] = sx((c.g[A1][0] as u32).wrapping_add(0x280));
                        'l_18b824: loop {
                            c.cycles += 19;
                            c.ldl(9, (c.g[A1][0] as u32).wrapping_add(0x7));
                            c.ldr(9, c.g[A1][0] as u32);
                            c.ldl(3, (c.g[A1][0] as u32).wrapping_add(0xf));
                            c.ldr(3, (c.g[A1][0] as u32).wrapping_add(0x8));
                            c.ldl(7, (c.g[A1][0] as u32).wrapping_add(0x17));
                            c.ldr(7, (c.g[A1][0] as u32).wrapping_add(0x10));
                            c.ldl(8, (c.g[A1][0] as u32).wrapping_add(0x1f));
                            c.ldr(8, (c.g[A1][0] as u32).wrapping_add(0x18));
                            c.sdl(9, (c.g[A0][0] as u32).wrapping_add(0x7));
                            c.sdr(9, c.g[A0][0] as u32);
                            c.sdl(3, (c.g[A0][0] as u32).wrapping_add(0xf));
                            c.sdr(3, (c.g[A0][0] as u32).wrapping_add(0x8));
                            c.sdl(7, (c.g[A0][0] as u32).wrapping_add(0x17));
                            c.sdr(7, (c.g[A0][0] as u32).wrapping_add(0x10));
                            c.sdl(8, (c.g[A0][0] as u32).wrapping_add(0x1f));
                            c.sdr(8, (c.g[A0][0] as u32).wrapping_add(0x18));
                            c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x20));
                            let t = c.g[A1][0] != c.g[V0][0];
                            c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x20));
                            if t {
                                if event_due(c) {
                                    deliver_event_here(c, 0x0018b824);
                                }
                                continue 'l_18b824;
                            } else {
                                c.cycles += 2;
                                let t = true;
                                if t {
                                    break 'b_18b8a8;
                                } else {
                                    break 'b_18b878;
                                }
                            }
                        }
                    }
                }
                c.cycles += 1;
                c.g[V0][0] = sx((c.g[A1][0] as u32).wrapping_add(0x280));
                'l_18b87c: loop {
                    c.cycles += 11;
                    c.g[T1][0] = c.ld(c.g[A1][0] as u32);
                    c.g[V1][0] = c.ld((c.g[A1][0] as u32).wrapping_add(0x8));
                    c.g[A3][0] = c.ld((c.g[A1][0] as u32).wrapping_add(0x10));
                    c.g[T0][0] = c.ld((c.g[A1][0] as u32).wrapping_add(0x18));
                    c.sd(c.g[A0][0] as u32, c.g[T1][0]);
                    c.sd((c.g[A0][0] as u32).wrapping_add(0x8), c.g[V1][0]);
                    c.sd((c.g[A0][0] as u32).wrapping_add(0x10), c.g[A3][0]);
                    c.sd((c.g[A0][0] as u32).wrapping_add(0x18), c.g[T0][0]);
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x20));
                    let t = c.g[A1][0] != c.g[V0][0];
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x20));
                    if t {
                        if event_due(c) {
                            deliver_event_here(c, 0x0018b87c);
                        }
                        continue 'l_18b87c;
                    } else {
                        break 'b_18b8a8;
                    }
                }
            }
            'b_18b964: {
                'b_18b934: {
                    c.cycles += 13;
                    c.ldl(9, (c.g[A1][0] as u32).wrapping_add(0x7));
                    c.ldr(9, c.g[A1][0] as u32);
                    c.sdl(9, (c.g[A0][0] as u32).wrapping_add(0x7));
                    c.sdr(9, c.g[A0][0] as u32);
                    c.g[V0][0] = c.lbu((c.g[SP][0] as u32).wrapping_add(0x10));
                    c.g[V0][0] = c.g[V0][0] >> 4;
                    c.g[RA][0] = sx(0x0018b8c8);
                    c.sw((c.g[A2][0] as u32).wrapping_add(0x74), c.g[V0][0]);
                    call_ptr(c, 0x0028b180, 0x0018b8c8)?;
                    c.g[A0][0] = c.g[V0][0];
                    c.g[V1][0] = sx((c.g[S5][0] as u32).wrapping_add(0x5610));
                    c.g[V0][0] = c.g[V1][0] & 0x7;
                    let t = c.g[V0][0] == 0u64;
                    c.g[A1][0] = c.g[S4][0];
                    if t {
                        break 'b_18b934;
                    } else {
                        c.cycles += 1;
                        c.g[V0][0] = sx((c.g[V1][0] as u32).wrapping_add(0x280));
                        'l_18b8e0: loop {
                            c.cycles += 19;
                            c.ldl(8, (c.g[V1][0] as u32).wrapping_add(0x7));
                            c.ldr(8, c.g[V1][0] as u32);
                            c.ldl(9, (c.g[V1][0] as u32).wrapping_add(0xf));
                            c.ldr(9, (c.g[V1][0] as u32).wrapping_add(0x8));
                            c.ldl(6, (c.g[V1][0] as u32).wrapping_add(0x17));
                            c.ldr(6, (c.g[V1][0] as u32).wrapping_add(0x10));
                            c.ldl(7, (c.g[V1][0] as u32).wrapping_add(0x1f));
                            c.ldr(7, (c.g[V1][0] as u32).wrapping_add(0x18));
                            c.sdl(8, (c.g[A1][0] as u32).wrapping_add(0x7));
                            c.sdr(8, c.g[A1][0] as u32);
                            c.sdl(9, (c.g[A1][0] as u32).wrapping_add(0xf));
                            c.sdr(9, (c.g[A1][0] as u32).wrapping_add(0x8));
                            c.sdl(6, (c.g[A1][0] as u32).wrapping_add(0x17));
                            c.sdr(6, (c.g[A1][0] as u32).wrapping_add(0x10));
                            c.sdl(7, (c.g[A1][0] as u32).wrapping_add(0x1f));
                            c.sdr(7, (c.g[A1][0] as u32).wrapping_add(0x18));
                            c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x20));
                            let t = c.g[V1][0] != c.g[V0][0];
                            c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x20));
                            if t {
                                if event_due(c) {
                                    deliver_event_here(c, 0x0018b8e0);
                                }
                                continue 'l_18b8e0;
                            } else {
                                c.cycles += 2;
                                let t = true;
                                if t {
                                    break 'b_18b964;
                                } else {
                                    break 'b_18b934;
                                }
                            }
                        }
                    }
                }
                c.cycles += 1;
                c.g[V0][0] = sx((c.g[V1][0] as u32).wrapping_add(0x280));
                'l_18b938: loop {
                    c.cycles += 11;
                    c.g[T0][0] = c.ld(c.g[V1][0] as u32);
                    c.g[T1][0] = c.ld((c.g[V1][0] as u32).wrapping_add(0x8));
                    c.g[A2][0] = c.ld((c.g[V1][0] as u32).wrapping_add(0x10));
                    c.g[A3][0] = c.ld((c.g[V1][0] as u32).wrapping_add(0x18));
                    c.sd(c.g[A1][0] as u32, c.g[T0][0]);
                    c.sd((c.g[A1][0] as u32).wrapping_add(0x8), c.g[T1][0]);
                    c.sd((c.g[A1][0] as u32).wrapping_add(0x10), c.g[A2][0]);
                    c.sd((c.g[A1][0] as u32).wrapping_add(0x18), c.g[A3][0]);
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x20));
                    let t = c.g[V1][0] != c.g[V0][0];
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x20));
                    if t {
                        if event_due(c) {
                            deliver_event_here(c, 0x0018b938);
                        }
                        continue 'l_18b938;
                    } else {
                        break 'b_18b964;
                    }
                }
            }
            c.cycles += 7;
            c.ldl(8, (c.g[V1][0] as u32).wrapping_add(0x7));
            c.ldr(8, c.g[V1][0] as u32);
            c.sdl(8, (c.g[A1][0] as u32).wrapping_add(0x7));
            c.sdr(8, c.g[A1][0] as u32);
            c.g[A1][0] = c.lbu((c.g[SP][0] as u32).wrapping_add(0x10));
            c.g[RA][0] = sx(0x0018b980);
            c.g[A1][0] = c.g[A1][0] >> 4;
            call_ptr(c, 0x00287520, 0x0018b980)?;
            break 'b_18b980;
        }
    }
    'b_18bb84: {
        c.cycles += 8;
        c.g[RA][0] = sx(0x0018b988);
        c.g[A0][0] = sx((c.g[S3][0] as u32).wrapping_add(0x15a8));
        call_ptr(c, 0x00317670, 0x0018b988)?;
        c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x40));
        c.g[RA][0] = sx(0x0018b994);
        c.g[A1][0] = c.g[V0][0];
        call_ptr(c, 0x0039d860, 0x0018b994)?;
        c.g[S0][0] = c.g[V0][0];
        let t = c.g[S0][0] == 0u64;
        if t {
            break 'b_18bb84;
        } else {
            'b_18ba8c: {
                'b_18ba58: {
                    c.cycles += 23;
                    c.g[RA][0] = sx(0x0018b9a8);
                    c.g[A0][0] = c.g[S0][0];
                    call_ptr(c, 0x0039a670, 0x0018b9a8)?;
                    c.g[A0][0] = 0x460000;
                    c.g[RA][0] = sx(0x0018b9b4);
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x20c0));
                    call_ptr(c, 0x00317670, 0x0018b9b4)?;
                    c.g[A1][0] = c.g[V0][0];
                    c.g[A2][0] = 0u64;
                    c.g[RA][0] = sx(0x0018b9c4);
                    c.g[A0][0] = c.g[S0][0];
                    call_ptr(c, 0x0039a568, 0x0018b9c4)?;
                    c.g[A0][0] = 0x460000;
                    c.g[RA][0] = sx(0x0018b9d0);
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x1fd8));
                    call_ptr(c, 0x00317670, 0x0018b9d0)?;
                    c.g[A1][0] = c.g[V0][0];
                    c.g[A0][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x0018b9e0);
                    c.g[A2][0] = 0x1;
                    call_ptr(c, 0x0039a568, 0x0018b9e0)?;
                    c.g[V1][0] = 0x530000;
                    c.g[A0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x10));
                    c.g[A1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x5610));
                    c.g[S5][0] = c.g[V1][0];
                    c.g[V0][0] = c.g[A1][0] & 0x7;
                    let t = c.g[V0][0] == 0u64;
                    c.g[S4][0] = c.g[A0][0];
                    if t {
                        break 'b_18ba58;
                    } else {
                        c.cycles += 2;
                        c.g[V0][0] = sx((c.g[A1][0] as u32).wrapping_add(0x280));
                        c.g[A2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x2a0));
                        'l_18ba04: loop {
                            c.cycles += 19;
                            c.ldl(7, (c.g[A1][0] as u32).wrapping_add(0x7));
                            c.ldr(7, c.g[A1][0] as u32);
                            c.ldl(8, (c.g[A1][0] as u32).wrapping_add(0xf));
                            c.ldr(8, (c.g[A1][0] as u32).wrapping_add(0x8));
                            c.ldl(9, (c.g[A1][0] as u32).wrapping_add(0x17));
                            c.ldr(9, (c.g[A1][0] as u32).wrapping_add(0x10));
                            c.ldl(3, (c.g[A1][0] as u32).wrapping_add(0x1f));
                            c.ldr(3, (c.g[A1][0] as u32).wrapping_add(0x18));
                            c.sdl(7, (c.g[A0][0] as u32).wrapping_add(0x7));
                            c.sdr(7, c.g[A0][0] as u32);
                            c.sdl(8, (c.g[A0][0] as u32).wrapping_add(0xf));
                            c.sdr(8, (c.g[A0][0] as u32).wrapping_add(0x8));
                            c.sdl(9, (c.g[A0][0] as u32).wrapping_add(0x17));
                            c.sdr(9, (c.g[A0][0] as u32).wrapping_add(0x10));
                            c.sdl(3, (c.g[A0][0] as u32).wrapping_add(0x1f));
                            c.sdr(3, (c.g[A0][0] as u32).wrapping_add(0x18));
                            c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x20));
                            let t = c.g[A1][0] != c.g[V0][0];
                            c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x20));
                            if t {
                                if event_due(c) {
                                    deliver_event_here(c, 0x0018ba04);
                                }
                                continue 'l_18ba04;
                            } else {
                                c.cycles += 2;
                                let t = true;
                                if t {
                                    break 'b_18ba8c;
                                } else {
                                    break 'b_18ba58;
                                }
                            }
                        }
                    }
                }
                c.cycles += 2;
                c.g[V0][0] = sx((c.g[A1][0] as u32).wrapping_add(0x280));
                c.g[A2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x2a0));
                'l_18ba60: loop {
                    c.cycles += 11;
                    c.g[A3][0] = c.ld(c.g[A1][0] as u32);
                    c.g[T0][0] = c.ld((c.g[A1][0] as u32).wrapping_add(0x8));
                    c.g[T1][0] = c.ld((c.g[A1][0] as u32).wrapping_add(0x10));
                    c.g[V1][0] = c.ld((c.g[A1][0] as u32).wrapping_add(0x18));
                    c.sd(c.g[A0][0] as u32, c.g[A3][0]);
                    c.sd((c.g[A0][0] as u32).wrapping_add(0x8), c.g[T0][0]);
                    c.sd((c.g[A0][0] as u32).wrapping_add(0x10), c.g[T1][0]);
                    c.sd((c.g[A0][0] as u32).wrapping_add(0x18), c.g[V1][0]);
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x20));
                    let t = c.g[A1][0] != c.g[V0][0];
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x20));
                    if t {
                        if event_due(c) {
                            deliver_event_here(c, 0x0018ba60);
                        }
                        continue 'l_18ba60;
                    } else {
                        break 'b_18ba8c;
                    }
                }
            }
            'b_18bac0: {
                c.cycles += 11;
                c.ldl(7, (c.g[A1][0] as u32).wrapping_add(0x7));
                c.ldr(7, c.g[A1][0] as u32);
                c.sdl(7, (c.g[A0][0] as u32).wrapping_add(0x7));
                c.sdr(7, c.g[A0][0] as u32);
                c.g[A1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x10));
                c.g[A0][0] = c.g[S0][0];
                c.g[A1][0] = sx((c.g[A1][0] as u32) >> 17);
                c.g[RA][0] = sx(0x0018bab0);
                c.g[A1][0] = c.g[A1][0] & 0x1;
                call_ptr(c, 0x0039a768, 0x0018bab0)?;
                let t = c.g[V0][0] == 0u64;
                c.g[A1][0] = c.lbu((c.g[SP][0] as u32).wrapping_add(0x2a0));
                if t {
                    break 'b_18bac0;
                } else {
                    c.cycles += 2;
                    c.g[RA][0] = sx(0x0018bac0);
                    c.g[A0][0] = c.g[S0][0];
                    call_ptr(c, 0x0039a7a8, 0x0018bac0)?;
                    break 'b_18bac0;
                }
            }
            'b_18bb64: {
                'b_18bb34: {
                    c.cycles += 7;
                    c.g[RA][0] = sx(0x0018bac8);
                    call_ptr(c, 0x0028b180, 0x0018bac8)?;
                    c.g[A0][0] = c.g[V0][0];
                    c.g[V1][0] = sx((c.g[S5][0] as u32).wrapping_add(0x5610));
                    c.g[V0][0] = c.g[V1][0] & 0x7;
                    let t = c.g[V0][0] == 0u64;
                    c.g[A1][0] = c.g[S4][0];
                    if t {
                        break 'b_18bb34;
                    } else {
                        c.cycles += 1;
                        c.g[V0][0] = sx((c.g[V1][0] as u32).wrapping_add(0x280));
                        'l_18bae0: loop {
                            c.cycles += 19;
                            c.ldl(6, (c.g[V1][0] as u32).wrapping_add(0x7));
                            c.ldr(6, c.g[V1][0] as u32);
                            c.ldl(7, (c.g[V1][0] as u32).wrapping_add(0xf));
                            c.ldr(7, (c.g[V1][0] as u32).wrapping_add(0x8));
                            c.ldl(8, (c.g[V1][0] as u32).wrapping_add(0x17));
                            c.ldr(8, (c.g[V1][0] as u32).wrapping_add(0x10));
                            c.ldl(9, (c.g[V1][0] as u32).wrapping_add(0x1f));
                            c.ldr(9, (c.g[V1][0] as u32).wrapping_add(0x18));
                            c.sdl(6, (c.g[A1][0] as u32).wrapping_add(0x7));
                            c.sdr(6, c.g[A1][0] as u32);
                            c.sdl(7, (c.g[A1][0] as u32).wrapping_add(0xf));
                            c.sdr(7, (c.g[A1][0] as u32).wrapping_add(0x8));
                            c.sdl(8, (c.g[A1][0] as u32).wrapping_add(0x17));
                            c.sdr(8, (c.g[A1][0] as u32).wrapping_add(0x10));
                            c.sdl(9, (c.g[A1][0] as u32).wrapping_add(0x1f));
                            c.sdr(9, (c.g[A1][0] as u32).wrapping_add(0x18));
                            c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x20));
                            let t = c.g[V1][0] != c.g[V0][0];
                            c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x20));
                            if t {
                                if event_due(c) {
                                    deliver_event_here(c, 0x0018bae0);
                                }
                                continue 'l_18bae0;
                            } else {
                                c.cycles += 2;
                                let t = true;
                                if t {
                                    break 'b_18bb64;
                                } else {
                                    break 'b_18bb34;
                                }
                            }
                        }
                    }
                }
                c.cycles += 1;
                c.g[V0][0] = sx((c.g[V1][0] as u32).wrapping_add(0x280));
                'l_18bb38: loop {
                    c.cycles += 11;
                    c.g[A2][0] = c.ld(c.g[V1][0] as u32);
                    c.g[A3][0] = c.ld((c.g[V1][0] as u32).wrapping_add(0x8));
                    c.g[T0][0] = c.ld((c.g[V1][0] as u32).wrapping_add(0x10));
                    c.g[T1][0] = c.ld((c.g[V1][0] as u32).wrapping_add(0x18));
                    c.sd(c.g[A1][0] as u32, c.g[A2][0]);
                    c.sd((c.g[A1][0] as u32).wrapping_add(0x8), c.g[A3][0]);
                    c.sd((c.g[A1][0] as u32).wrapping_add(0x10), c.g[T0][0]);
                    c.sd((c.g[A1][0] as u32).wrapping_add(0x18), c.g[T1][0]);
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x20));
                    let t = c.g[V1][0] != c.g[V0][0];
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x20));
                    if t {
                        if event_due(c) {
                            deliver_event_here(c, 0x0018bb38);
                        }
                        continue 'l_18bb38;
                    } else {
                        break 'b_18bb64;
                    }
                }
            }
            c.cycles += 8;
            c.ldl(2, (c.g[V1][0] as u32).wrapping_add(0x7));
            c.ldr(2, c.g[V1][0] as u32);
            c.sdl(2, (c.g[A1][0] as u32).wrapping_add(0x7));
            c.sdr(2, c.g[A1][0] as u32);
            c.g[A1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x10));
            c.g[A1][0] = sx(((c.g[A1][0] as u32) as i32 >> 17) as u32);
            c.g[RA][0] = sx(0x0018bb84);
            c.g[A1][0] = c.g[A1][0] & 0x1;
            call_ptr(c, 0x00287558, 0x0018bb84)?;
            break 'b_18bb84;
        }
    }
    'b_18bd84: {
        c.cycles += 8;
        c.g[RA][0] = sx(0x0018bb8c);
        c.g[A0][0] = sx((c.g[S6][0] as u32).wrapping_add(0x15b0));
        call_ptr(c, 0x00317670, 0x0018bb8c)?;
        c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x40));
        c.g[RA][0] = sx(0x0018bb98);
        c.g[A1][0] = c.g[V0][0];
        call_ptr(c, 0x0039d860, 0x0018bb98)?;
        c.g[S0][0] = c.g[V0][0];
        let t = c.g[S0][0] == 0u64;
        c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x1680));
        if t {
            break 'b_18bd84;
        } else {
            'b_18bc90: {
                'b_18bc5c: {
                    c.cycles += 23;
                    c.g[RA][0] = sx(0x0018bbac);
                    c.g[A0][0] = c.g[S0][0];
                    call_ptr(c, 0x0039a670, 0x0018bbac)?;
                    c.g[A0][0] = 0x460000;
                    c.g[RA][0] = sx(0x0018bbb8);
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x20c0));
                    call_ptr(c, 0x00317670, 0x0018bbb8)?;
                    c.g[A1][0] = c.g[V0][0];
                    c.g[A2][0] = 0u64;
                    c.g[RA][0] = sx(0x0018bbc8);
                    c.g[A0][0] = c.g[S0][0];
                    call_ptr(c, 0x0039a568, 0x0018bbc8)?;
                    c.g[A0][0] = 0x460000;
                    c.g[RA][0] = sx(0x0018bbd4);
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x1fd8));
                    call_ptr(c, 0x00317670, 0x0018bbd4)?;
                    c.g[A1][0] = c.g[V0][0];
                    c.g[A0][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x0018bbe4);
                    c.g[A2][0] = 0x1;
                    call_ptr(c, 0x0039a568, 0x0018bbe4)?;
                    c.g[V1][0] = 0x530000;
                    c.g[A0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x10));
                    c.g[A1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x5610));
                    c.g[S5][0] = c.g[V1][0];
                    c.g[V0][0] = c.g[A1][0] & 0x7;
                    let t = c.g[V0][0] == 0u64;
                    c.g[S4][0] = c.g[A0][0];
                    if t {
                        break 'b_18bc5c;
                    } else {
                        c.cycles += 2;
                        c.g[V0][0] = sx((c.g[A1][0] as u32).wrapping_add(0x280));
                        c.g[A2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x2a1));
                        'l_18bc08: loop {
                            c.cycles += 19;
                            c.ldl(9, (c.g[A1][0] as u32).wrapping_add(0x7));
                            c.ldr(9, c.g[A1][0] as u32);
                            c.ldl(3, (c.g[A1][0] as u32).wrapping_add(0xf));
                            c.ldr(3, (c.g[A1][0] as u32).wrapping_add(0x8));
                            c.ldl(7, (c.g[A1][0] as u32).wrapping_add(0x17));
                            c.ldr(7, (c.g[A1][0] as u32).wrapping_add(0x10));
                            c.ldl(8, (c.g[A1][0] as u32).wrapping_add(0x1f));
                            c.ldr(8, (c.g[A1][0] as u32).wrapping_add(0x18));
                            c.sdl(9, (c.g[A0][0] as u32).wrapping_add(0x7));
                            c.sdr(9, c.g[A0][0] as u32);
                            c.sdl(3, (c.g[A0][0] as u32).wrapping_add(0xf));
                            c.sdr(3, (c.g[A0][0] as u32).wrapping_add(0x8));
                            c.sdl(7, (c.g[A0][0] as u32).wrapping_add(0x17));
                            c.sdr(7, (c.g[A0][0] as u32).wrapping_add(0x10));
                            c.sdl(8, (c.g[A0][0] as u32).wrapping_add(0x1f));
                            c.sdr(8, (c.g[A0][0] as u32).wrapping_add(0x18));
                            c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x20));
                            let t = c.g[A1][0] != c.g[V0][0];
                            c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x20));
                            if t {
                                if event_due(c) {
                                    deliver_event_here(c, 0x0018bc08);
                                }
                                continue 'l_18bc08;
                            } else {
                                c.cycles += 2;
                                let t = true;
                                if t {
                                    break 'b_18bc90;
                                } else {
                                    break 'b_18bc5c;
                                }
                            }
                        }
                    }
                }
                c.cycles += 2;
                c.g[V0][0] = sx((c.g[A1][0] as u32).wrapping_add(0x280));
                c.g[A2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x2a1));
                'l_18bc64: loop {
                    c.cycles += 11;
                    c.g[T1][0] = c.ld(c.g[A1][0] as u32);
                    c.g[V1][0] = c.ld((c.g[A1][0] as u32).wrapping_add(0x8));
                    c.g[A3][0] = c.ld((c.g[A1][0] as u32).wrapping_add(0x10));
                    c.g[T0][0] = c.ld((c.g[A1][0] as u32).wrapping_add(0x18));
                    c.sd(c.g[A0][0] as u32, c.g[T1][0]);
                    c.sd((c.g[A0][0] as u32).wrapping_add(0x8), c.g[V1][0]);
                    c.sd((c.g[A0][0] as u32).wrapping_add(0x10), c.g[A3][0]);
                    c.sd((c.g[A0][0] as u32).wrapping_add(0x18), c.g[T0][0]);
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x20));
                    let t = c.g[A1][0] != c.g[V0][0];
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x20));
                    if t {
                        if event_due(c) {
                            deliver_event_here(c, 0x0018bc64);
                        }
                        continue 'l_18bc64;
                    } else {
                        break 'b_18bc90;
                    }
                }
            }
            'b_18bcc0: {
                c.cycles += 10;
                c.ldl(9, (c.g[A1][0] as u32).wrapping_add(0x7));
                c.ldr(9, c.g[A1][0] as u32);
                c.sdl(9, (c.g[A0][0] as u32).wrapping_add(0x7));
                c.sdr(9, c.g[A0][0] as u32);
                c.g[A1][0] = c.lhu((c.g[SP][0] as u32).wrapping_add(0x12));
                c.g[A0][0] = c.g[S0][0];
                c.g[RA][0] = sx(0x0018bcb0);
                c.g[A1][0] = c.g[A1][0] & 0x1;
                call_ptr(c, 0x0039a768, 0x0018bcb0)?;
                let t = c.g[V0][0] == 0u64;
                c.g[A1][0] = c.lbu((c.g[SP][0] as u32).wrapping_add(0x2a1));
                if t {
                    break 'b_18bcc0;
                } else {
                    c.cycles += 2;
                    c.g[RA][0] = sx(0x0018bcc0);
                    c.g[A0][0] = c.g[S0][0];
                    call_ptr(c, 0x0039a7a8, 0x0018bcc0)?;
                    break 'b_18bcc0;
                }
            }
            'b_18bd64: {
                'b_18bd34: {
                    c.cycles += 7;
                    c.g[RA][0] = sx(0x0018bcc8);
                    call_ptr(c, 0x0028b180, 0x0018bcc8)?;
                    c.g[A0][0] = c.g[V0][0];
                    c.g[V1][0] = sx((c.g[S5][0] as u32).wrapping_add(0x5610));
                    c.g[V0][0] = c.g[V1][0] & 0x7;
                    let t = c.g[V0][0] == 0u64;
                    c.g[A1][0] = c.g[S4][0];
                    if t {
                        break 'b_18bd34;
                    } else {
                        c.cycles += 1;
                        c.g[V0][0] = sx((c.g[V1][0] as u32).wrapping_add(0x280));
                        'l_18bce0: loop {
                            c.cycles += 19;
                            c.ldl(8, (c.g[V1][0] as u32).wrapping_add(0x7));
                            c.ldr(8, c.g[V1][0] as u32);
                            c.ldl(9, (c.g[V1][0] as u32).wrapping_add(0xf));
                            c.ldr(9, (c.g[V1][0] as u32).wrapping_add(0x8));
                            c.ldl(6, (c.g[V1][0] as u32).wrapping_add(0x17));
                            c.ldr(6, (c.g[V1][0] as u32).wrapping_add(0x10));
                            c.ldl(7, (c.g[V1][0] as u32).wrapping_add(0x1f));
                            c.ldr(7, (c.g[V1][0] as u32).wrapping_add(0x18));
                            c.sdl(8, (c.g[A1][0] as u32).wrapping_add(0x7));
                            c.sdr(8, c.g[A1][0] as u32);
                            c.sdl(9, (c.g[A1][0] as u32).wrapping_add(0xf));
                            c.sdr(9, (c.g[A1][0] as u32).wrapping_add(0x8));
                            c.sdl(6, (c.g[A1][0] as u32).wrapping_add(0x17));
                            c.sdr(6, (c.g[A1][0] as u32).wrapping_add(0x10));
                            c.sdl(7, (c.g[A1][0] as u32).wrapping_add(0x1f));
                            c.sdr(7, (c.g[A1][0] as u32).wrapping_add(0x18));
                            c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x20));
                            let t = c.g[V1][0] != c.g[V0][0];
                            c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x20));
                            if t {
                                if event_due(c) {
                                    deliver_event_here(c, 0x0018bce0);
                                }
                                continue 'l_18bce0;
                            } else {
                                c.cycles += 2;
                                let t = true;
                                if t {
                                    break 'b_18bd64;
                                } else {
                                    break 'b_18bd34;
                                }
                            }
                        }
                    }
                }
                c.cycles += 1;
                c.g[V0][0] = sx((c.g[V1][0] as u32).wrapping_add(0x280));
                'l_18bd38: loop {
                    c.cycles += 11;
                    c.g[T0][0] = c.ld(c.g[V1][0] as u32);
                    c.g[T1][0] = c.ld((c.g[V1][0] as u32).wrapping_add(0x8));
                    c.g[A2][0] = c.ld((c.g[V1][0] as u32).wrapping_add(0x10));
                    c.g[A3][0] = c.ld((c.g[V1][0] as u32).wrapping_add(0x18));
                    c.sd(c.g[A1][0] as u32, c.g[T0][0]);
                    c.sd((c.g[A1][0] as u32).wrapping_add(0x8), c.g[T1][0]);
                    c.sd((c.g[A1][0] as u32).wrapping_add(0x10), c.g[A2][0]);
                    c.sd((c.g[A1][0] as u32).wrapping_add(0x18), c.g[A3][0]);
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x20));
                    let t = c.g[V1][0] != c.g[V0][0];
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x20));
                    if t {
                        if event_due(c) {
                            deliver_event_here(c, 0x0018bd38);
                        }
                        continue 'l_18bd38;
                    } else {
                        break 'b_18bd64;
                    }
                }
            }
            c.cycles += 8;
            c.ldl(8, (c.g[V1][0] as u32).wrapping_add(0x7));
            c.ldr(8, c.g[V1][0] as u32);
            c.sdl(8, (c.g[A1][0] as u32).wrapping_add(0x7));
            c.sdr(8, c.g[A1][0] as u32);
            c.g[A1][0] = c.lh((c.g[SP][0] as u32).wrapping_add(0x12));
            c.g[RA][0] = sx(0x0018bd80);
            c.g[A1][0] = c.g[A1][0] & 0x1;
            call_ptr(c, 0x002875d0, 0x0018bd80)?;
            c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x1680));
            break 'b_18bd84;
        }
    }
    'b_18bed0: {
        c.cycles += 3;
        c.g[V0][0] = c.g[V0][0] ^ 0x1;
        let t = c.g[V0][0] != 0u64;
        c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x320));
        if t {
            break 'b_18bed0;
        } else {
            c.cycles += 9;
            c.g[A0][0] = 0x4a0000;
            c.g[RA][0] = sx(0x0018bd9c);
            c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x15b8));
            call_ptr(c, 0x00317670, 0x0018bd9c)?;
            c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x40));
            c.g[RA][0] = sx(0x0018bda8);
            c.g[A1][0] = c.g[V0][0];
            call_ptr(c, 0x0039d860, 0x0018bda8)?;
            c.g[S0][0] = c.g[V0][0];
            if c.g[S0][0] == 0u64 {
                c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x320));
                break 'b_18bed0;
            } else {
                'b_18be98: {
                    'b_18be64: {
                        c.cycles += 21;
                        c.g[RA][0] = sx(0x0018bdbc);
                        c.g[A0][0] = c.g[S0][0];
                        call_ptr(c, 0x0039a670, 0x0018bdbc)?;
                        c.g[A0][0] = 0x460000;
                        c.g[RA][0] = sx(0x0018bdc8);
                        c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x20c0));
                        call_ptr(c, 0x00317670, 0x0018bdc8)?;
                        c.g[A1][0] = c.g[V0][0];
                        c.g[A2][0] = 0u64;
                        c.g[RA][0] = sx(0x0018bdd8);
                        c.g[A0][0] = c.g[S0][0];
                        call_ptr(c, 0x0039a568, 0x0018bdd8)?;
                        c.g[A0][0] = 0x460000;
                        c.g[RA][0] = sx(0x0018bde4);
                        c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x1fd8));
                        call_ptr(c, 0x00317670, 0x0018bde4)?;
                        c.g[A0][0] = c.g[S0][0];
                        c.g[A1][0] = c.g[V0][0];
                        c.g[RA][0] = sx(0x0018bdf4);
                        c.g[A2][0] = 0x1;
                        call_ptr(c, 0x0039a568, 0x0018bdf4)?;
                        c.g[V1][0] = 0x530000;
                        c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x5610));
                        c.g[V0][0] = c.g[V1][0] & 0x7;
                        let t = c.g[V0][0] == 0u64;
                        c.g[A0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x10));
                        if t {
                            break 'b_18be64;
                        } else {
                            c.cycles += 2;
                            c.g[V0][0] = sx((c.g[V1][0] as u32).wrapping_add(0x280));
                            c.g[A2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x2a2));
                            'l_18be10: loop {
                                c.cycles += 19;
                                c.ldl(7, (c.g[V1][0] as u32).wrapping_add(0x7));
                                c.ldr(7, c.g[V1][0] as u32);
                                c.ldl(8, (c.g[V1][0] as u32).wrapping_add(0xf));
                                c.ldr(8, (c.g[V1][0] as u32).wrapping_add(0x8));
                                c.ldl(9, (c.g[V1][0] as u32).wrapping_add(0x17));
                                c.ldr(9, (c.g[V1][0] as u32).wrapping_add(0x10));
                                c.ldl(5, (c.g[V1][0] as u32).wrapping_add(0x1f));
                                c.ldr(5, (c.g[V1][0] as u32).wrapping_add(0x18));
                                c.sdl(7, (c.g[A0][0] as u32).wrapping_add(0x7));
                                c.sdr(7, c.g[A0][0] as u32);
                                c.sdl(8, (c.g[A0][0] as u32).wrapping_add(0xf));
                                c.sdr(8, (c.g[A0][0] as u32).wrapping_add(0x8));
                                c.sdl(9, (c.g[A0][0] as u32).wrapping_add(0x17));
                                c.sdr(9, (c.g[A0][0] as u32).wrapping_add(0x10));
                                c.sdl(5, (c.g[A0][0] as u32).wrapping_add(0x1f));
                                c.sdr(5, (c.g[A0][0] as u32).wrapping_add(0x18));
                                c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x20));
                                let t = c.g[V1][0] != c.g[V0][0];
                                c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x20));
                                if t {
                                    if event_due(c) {
                                        deliver_event_here(c, 0x0018be10);
                                    }
                                    continue 'l_18be10;
                                } else {
                                    c.cycles += 2;
                                    let t = true;
                                    if t {
                                        break 'b_18be98;
                                    } else {
                                        break 'b_18be64;
                                    }
                                }
                            }
                        }
                    }
                    c.cycles += 2;
                    c.g[V0][0] = sx((c.g[V1][0] as u32).wrapping_add(0x280));
                    c.g[A2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x2a2));
                    'l_18be6c: loop {
                        c.cycles += 11;
                        c.g[A3][0] = c.ld(c.g[V1][0] as u32);
                        c.g[T0][0] = c.ld((c.g[V1][0] as u32).wrapping_add(0x8));
                        c.g[T1][0] = c.ld((c.g[V1][0] as u32).wrapping_add(0x10));
                        c.g[A1][0] = c.ld((c.g[V1][0] as u32).wrapping_add(0x18));
                        c.sd(c.g[A0][0] as u32, c.g[A3][0]);
                        c.sd((c.g[A0][0] as u32).wrapping_add(0x8), c.g[T0][0]);
                        c.sd((c.g[A0][0] as u32).wrapping_add(0x10), c.g[T1][0]);
                        c.sd((c.g[A0][0] as u32).wrapping_add(0x18), c.g[A1][0]);
                        c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x20));
                        let t = c.g[V1][0] != c.g[V0][0];
                        c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x20));
                        if t {
                            if event_due(c) {
                                deliver_event_here(c, 0x0018be6c);
                            }
                            continue 'l_18be6c;
                        } else {
                            break 'b_18be98;
                        }
                    }
                }
                'b_18becc: {
                    c.cycles += 11;
                    c.ldl(7, (c.g[V1][0] as u32).wrapping_add(0x7));
                    c.ldr(7, c.g[V1][0] as u32);
                    c.sdl(7, (c.g[A0][0] as u32).wrapping_add(0x7));
                    c.sdr(7, c.g[A0][0] as u32);
                    c.g[A0][0] = c.g[S0][0];
                    c.g[A1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x10));
                    c.g[A1][0] = sx((c.g[A1][0] as u32) >> 18);
                    c.g[RA][0] = sx(0x0018bebc);
                    c.g[A1][0] = c.g[A1][0] & 0x1;
                    call_ptr(c, 0x0039a768, 0x0018bebc)?;
                    let t = c.g[V0][0] == 0u64;
                    c.g[A1][0] = c.lbu((c.g[SP][0] as u32).wrapping_add(0x2a2));
                    if t {
                        break 'b_18becc;
                    } else {
                        c.cycles += 2;
                        c.g[RA][0] = sx(0x0018becc);
                        c.g[A0][0] = c.g[S0][0];
                        call_ptr(c, 0x0039a7a8, 0x0018becc)?;
                        break 'b_18becc;
                    }
                }
                c.cycles += 1;
                c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x320));
                break 'b_18bed0;
            }
        }
    }
    c.cycles += 9;
    c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x310));
    c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x300));
    c.lq(19, (c.g[SP][0] as u32).wrapping_add(0x2f0));
    c.lq(20, (c.g[SP][0] as u32).wrapping_add(0x2e0));
    c.lq(21, (c.g[SP][0] as u32).wrapping_add(0x2d0));
    c.lq(22, (c.g[SP][0] as u32).wrapping_add(0x2c0));
    c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x2b0));
    let t = c.g[RA][0] as u32;
    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x330));
    c.pc = t;
    return Ok(());
}

// The bodies below keep the generated block structure (labelled blocks and the
// struct-copy loops, whose unaligned halves are never taken at the fixed
// config address 0x535610).



/// `cFEStateOptionsController_ShowConfigText` (0x18cf50).
pub(crate) const OC838_SHOW_CONFIG_TEXT: Callee = Callee {
    addr: 0x0018_cf50,
    f: ee::s02::f_0018cf50,
};

/// `lw off(reg)` / `lh off(reg)` with the register's low 32 bits.
macro_rules! lwr {
    ($c:expr, $reg:expr, $off:expr) => {{
        let base = $c.g[$reg][0] as u32;
        $c.lw(base.wrapping_add($off))
    }};
}

/// `sx(base + off)` (`addiu`).
pub(crate) fn add_at(base: u64, off: u32) -> u64 {
    sx((base as u32).wrapping_add(off))
}

/// `GetHashValue32(a0 + add)` then `UIScreen_FindObject(self->mpScreen, hash)`
/// (screen at `s1 + 0x40`); the object lands in `s0`. True when it exists.
pub(crate) fn oc838_find_widget(
    c: &mut Cpu,
    pre: u64,
    add: u32,
    ret_hash: u32,
    ret_find: u32,
) -> Result<bool, Unwound> {
    c.cycles += pre;
    c.g[A0][0] = add_at(c.g[A0][0], add);
    call_ptr(c, 0x0031_7670, ret_hash)?;
    c.g[A0][0] = lwr!(c, S1, 0x40);
    c.g[A1][0] = c.g[V0][0];
    call_ptr(c, 0x0039_d860, ret_find)?;
    c.g[S0][0] = c.g[V0][0];
    Ok(c.g[S0][0] != 0)
}

/// `void cFEStateOptionsController_RefreshListBoxes(self)` (0x18cdc0): set
/// each of the four list boxes' current entry from the player interface:
/// "1lb"/"2lb" the dual-shock flag of pad 0/1, "3lb"/"4lb" the controller
/// mapping of pad 0/1 (and the config text for pad 0's mapping).
pub fn oc838_options_controller_refresh_list_boxes(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 20;
        let frame = Frame::open(c, 0x50);
        frame.save(c, S1, 0x30);
        frame.save(c, S0, 0x40);
        frame.save(c, S2, 0x20);
        frame.save_ra(c, 0x10);
        c.g[S1][0] = c.g[A0][0];
        call_ptr(c, 0x0014_dc80, 0x0018_cddc)?;
        c.g[A0][0] = c.g[V0][0];
        c.g[A1][0] = 1;
        call_ptr(c, 0x0014_dd58, 0x0018_cde8)?;
        c.g[A0][0] = 0x4a_0000;
        c.g[S2][0] = c.g[V0][0];
        // "1lb"
        if oc838_find_widget(c, 0, 0x1568, 0x0018_cdf8, 0x0018_ce04)? {
            c.cycles += 11;
            c.g[A0][0] = c.g[S2][0];
            c.g[A1][0] = 0;
            call_ptr(c, 0x0014_74e8, 0x0018_ce1c)?;
            oc838_set_current_entry(c, 0, 0x0018_ce2c, 0x0018_ce38)?;
        }
        c.g[A0][0] = 0x4a_0000;
        // "2lb"
        if oc838_find_widget(c, 8, 0x1570, 0x0018_ce44, 0x0018_ce50)? {
            c.cycles += 11;
            c.g[A0][0] = c.g[S2][0];
            c.g[A1][0] = 1;
            call_ptr(c, 0x0014_74e8, 0x0018_ce68)?;
            oc838_set_current_entry(c, 1, 0x0018_ce78, 0x0018_ce84)?;
        }
        c.g[A0][0] = 0x4a_0000;
        // "3lb"
        if oc838_find_widget(c, 8, 0x15c8, 0x0018_ce90, 0x0018_ce9c)? {
            c.cycles += 17;
            c.g[A0][0] = c.g[S2][0];
            c.g[A1][0] = 0;
            call_ptr(c, 0x0014_7618, 0x0018_ceb4)?;
            oc838_set_current_entry(c, 2, 0x0018_cec4, 0x0018_ced0)?;
            c.g[A0][0] = c.g[S2][0];
            c.g[A1][0] = 0;
            call_ptr(c, 0x0014_7618, 0x0018_cedc)?;
            c.g[A1][0] = (c.g[V0][0] < 1) as u64;
            c.g[A0][0] = c.g[S1][0];
            OC838_SHOW_CONFIG_TEXT.call(c, 0x0018_cee8)?;
        }
        c.g[A0][0] = 0x4a_0000;
        // "4lb"
        if oc838_find_widget(c, 8, 0x1578, 0x0018_cef4, 0x0018_cf00)? {
            c.cycles += 11;
            c.g[A0][0] = c.g[S2][0];
            c.g[A1][0] = 1;
            call_ptr(c, 0x0014_7618, 0x0018_cf18)?;
            oc838_set_current_entry(c, 3, 0x0018_cf28, 0x0018_cf34)?;
        }
        frame.restore(c, S0, 0x40);
        c.cycles += 5;
        frame.restore(c, S1, 0x30);
        frame.restore(c, S2, 0x20);
        frame.restore_ra(c, 0x10);
        frame.close(c);
        Ok(())
    })
}

/// `ListBox_GetEntryByData(s0, a1 = v0, &vals[i])` then
/// `ListBox_SetCurrentEntryByIndex(s0, vals[i])`; `vals` is the four bytes at
/// the stack pointer.
pub(crate) fn oc838_set_current_entry(c: &mut Cpu, index: u32, ret_get: u32, ret_set: u32) -> Flow {
    c.g[A1][0] = c.g[V0][0];
    c.g[A0][0] = c.g[S0][0];
    c.g[A2][0] = c.g[SP][0] | index as u64;
    call_ptr(c, 0x0039_a768, ret_get)?;
    let slot = (c.g[SP][0] as u32).wrapping_add(index);
    c.g[A1][0] = c.lbu(slot);
    c.g[A0][0] = c.g[S0][0];
    call_ptr(c, 0x0039_a7a8, ret_set)
}






/// Virtual call `obj->vtable[slot]()` the way gcc 2.9x emits it: `a0 =
/// lh(vt + doff)` (the `this` delta), `fr = lw(vt + foff)` (the method), `ra`,
/// `a0 = obj + a0`, `jalr`. `obj` and `vt` are register numbers.
#[allow(clippy::too_many_arguments)]
pub(crate) fn oc841_vcall(
    c: &mut Cpu,
    obj: usize,
    vt: usize,
    doff: u32,
    fr: usize,
    foff: u32,
    ret: u32,
) -> Flow {
    c.g[A0][0] = c.lh((c.g[vt][0] as u32).wrapping_add(doff));
    c.g[fr][0] = c.lw((c.g[vt][0] as u32).wrapping_add(foff));
    let t = c.g[fr][0] as u32;
    c.g[RA][0] = sx(ret);
    c.g[A0][0] = sx((c.g[obj][0] as u32).wrapping_add(c.g[A0][0] as u32));
    call_ptr(c, t, ret)
}

/// `0x460000 - off`: the address of a string literal (`lui` + `addiu`).
pub(crate) fn oc841_str(off: u32) -> u64 {
    sx(0x0046_0000u32.wrapping_sub(off))
}

/// Shared tail of the per-slot loop: call the text's method (`v1`, `this =
/// s0 + a0`) and count the slot (`s4 += 1`).
pub(crate) fn oc841_slot_tail(c: &mut Cpu) -> Flow {
    c.cycles += 4;
    let t = c.g[V1][0] as u32;
    c.g[RA][0] = sx(0x0018_e86c);
    c.g[A0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[A0][0] as u32));
    call_ptr(c, t, 0x0018_e86c)?;
    c.g[S4][0] = sx((c.g[S4][0] as u32).wrapping_add(1));
    Ok(())
}

/// The slot is neither the save target nor a blank one: grey it out or leave it
/// live depending on the device (the `DEVI 54` / `66` branches).
pub(crate) fn oc841_slot_device_flags(c: &mut Cpu) -> Flow {
    c.cycles += 8;
    c.g[A1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x428));
    c.g[V1][0] = c.lw(c.g[A2][0] as u32);
    oc841_vcall(c, A2, V1, 0x1b0, V0, 0x1b4, 0x0018_e7f4)?;
    let t = c.g[V0][0] == 0;
    c.g[A1][0] = c.g[S3][0];
    if t {
        c.cycles += 13;
        c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(8));
        c.g[A1][0] = 1;
        c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0xc8));
        c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0xcc));
        let t = c.g[V1][0] as u32;
        c.g[RA][0] = sx(0x0018_e88c);
        c.g[A0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[A0][0] as u32));
        call_ptr(c, t, 0x0018_e88c)?;
        c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(8));
        c.g[A1][0] = 1;
        c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x40));
        c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x44));
        let t = c.g[V1][0] as u32;
        c.g[RA][0] = sx(0x0018_e8a4);
        c.g[A0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[A0][0] as u32));
        call_ptr(c, t, 0x0018_e8a4)?;
        c.g[S4][0] = sx((c.g[S4][0] as u32).wrapping_add(1));
        return Ok(());
    }
    'b_85c: {
        c.cycles += 8;
        c.g[A2][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x434));
        c.g[V1][0] = c.lw(c.g[A2][0] as u32);
        oc841_vcall(c, A2, V1, 0x210, V0, 0x214, 0x0018_e814)?;
        let t = c.g[V0][0] == 0;
        c.g[A1][0] = 1;
        if !t {
            c.cycles += 8;
            c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(8));
            c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x40));
            c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x44));
            let t = c.g[V1][0] as u32;
            c.g[RA][0] = sx(0x0018_e830);
            c.g[A0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[A0][0] as u32));
            call_ptr(c, t, 0x0018_e830)?;
            c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(8));
            c.g[A1][0] = 1;
            break 'b_85c;
        }
        c.cycles += 8;
        c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(8));
        c.g[A1][0] = 0;
        c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x40));
        c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x44));
        let t = c.g[V1][0] as u32;
        c.g[RA][0] = sx(0x0018_e854);
        c.g[A0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[A0][0] as u32));
        call_ptr(c, t, 0x0018_e854)?;
        c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(8));
        c.g[A1][0] = 0;
    }
    c.cycles += 2;
    c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0xc8));
    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0xcc));
    oc841_slot_tail(c)
}

/// One slot's text object (`s0`) is set up: the device texts, then static /
/// static-colour flags. Ends with `s4 += 1` on every path.
pub(crate) fn oc841_slot_flags(c: &mut Cpu) -> Flow {
    c.g[A2][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x434));
    c.g[A1][0] = c.g[S3][0];
    c.g[V1][0] = c.lw(c.g[A2][0] as u32);
    oc841_vcall(c, A2, V1, 0x218, V0, 0x21c, 0x0018_e6e8)?;
    let mut to_static = c.g[V0][0] != 0;
    c.g[A2][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x434));
    if !to_static {
        c.cycles += 8;
        c.g[A1][0] = c.g[S3][0];
        c.g[V1][0] = c.lw(c.g[A2][0] as u32);
        oc841_vcall(c, A2, V1, 0x210, V0, 0x214, 0x0018_e708)?;
        if c.g[V0][0] != 0 {
            c.g[A2][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x434));
            to_static = true;
        } else {
            c.cycles += 8;
            c.g[A1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x434));
            c.g[V1][0] = c.lw(c.g[A1][0] as u32);
            oc841_vcall(c, A1, V1, 0x1b8, V0, 0x1bc, 0x0018_e728)?;
            if c.g[V0][0] == 0 {
                c.g[A2][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x434));
                to_static = true;
            }
        }
    }
    if to_static {
        return oc841_slot_device_flags(c);
    }
    // Blank slot of a writable card: type 1 (all slots) greys it, otherwise
    // only the first one stays live.
    c.cycles += 3;
    c.g[V0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x1bc));
    let t = c.g[V0][0] != c.g[S7][0];
    c.g[A1][0] = 1;
    if !t {
        c.cycles += 10;
        c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(8));
        c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0xc8));
        c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0xcc));
        let t = c.g[V1][0] as u32;
        c.g[RA][0] = sx(0x0018_e750);
        c.g[A0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[A0][0] as u32));
        call_ptr(c, t, 0x0018_e750)?;
        c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(8));
        c.g[A1][0] = 1;
        c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x40));
        c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x44));
        return oc841_slot_tail(c);
    }
    c.cycles += 2;
    if c.g[FP][0] != 0 {
        c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(8));
    } else {
        c.cycles += 3;
        c.g[V0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x22c));
        let t = c.g[V0][0] == 0;
        c.g[A1][0] = 0;
        if !t {
            c.cycles += 14;
            c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(8));
            c.g[FP][0] = 1;
            c.g[A0][0] = c.lh((c.g[V1][0] as u32).wrapping_add(0x40));
            c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x44));
            let t = c.g[V0][0] as u32;
            c.g[RA][0] = sx(0x0018_e790);
            c.g[A0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[A0][0] as u32));
            call_ptr(c, t, 0x0018_e790)?;
            c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(8));
            c.g[A1][0] = 0;
            c.g[A0][0] = c.lh((c.g[V1][0] as u32).wrapping_add(0xc8));
            c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0xcc));
            let t = c.g[V0][0] as u32;
            c.g[RA][0] = sx(0x0018_e7a8);
            c.g[A0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[A0][0] as u32));
            call_ptr(c, t, 0x0018_e7a8)?;
            c.g[S4][0] = sx((c.g[S4][0] as u32).wrapping_add(1));
            return Ok(());
        }
        c.cycles += 1;
        c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(8));
    }
    c.cycles += 10;
    c.g[A1][0] = 1;
    c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0xc8));
    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0xcc));
    let t = c.g[V1][0] as u32;
    c.g[RA][0] = sx(0x0018_e7c8);
    c.g[A0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[A0][0] as u32));
    call_ptr(c, t, 0x0018_e7c8)?;
    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(8));
    c.g[A1][0] = 1;
    c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x40));
    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x44));
    oc841_slot_tail(c)
}

/// An arrow text: `FindObject(screen, StrHash(name)).setVisible(vis)`
/// (virtual `+0x48`); `rets` are the three return addresses.
pub(crate) fn oc841_arrow(c: &mut Cpu, name_off: u32, rets: [u32; 3], vis: u64) -> Flow {
    c.g[A0][0] = oc841_str(name_off);
    call_ptr(c, 0x0031_7670, rets[0])?;
    c.g[A0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x40));
    c.g[A1][0] = c.g[V0][0];
    call_ptr(c, 0x0039_d860, rets[1])?;
    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(8));
    c.g[A1][0] = vis;
    oc841_vcall(c, V0, V1, 0x48, A2, 0x4c, rets[2])
}

/// `cFEStateOptionsDeviceSelect::displayStatus(self)` (0x18e510): the memory
/// card device picker. Keeps the screen state in step with the card (no cards:
/// the no-cards callback; otherwise state 3), then fills the device name text,
/// the four "memory card N" slot texts (live or greyed per slot) and the two
/// arrows; finally greys the slots again unless the screen state is 3.
pub fn oc841_device_select_display_status(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 23;
        let frame = Frame::open(c, 0x770);
        frame.save(c, S2, 0x740);
        c.g[S2][0] = c.g[A0][0];
        frame.save(c, S1, 0x750);
        c.g[A0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
        frame.save(c, S0, 0x760);
        frame.save(c, S3, 0x730);
        frame.save(c, S4, 0x720);
        frame.save(c, S5, 0x710);
        frame.save(c, S6, 0x700);
        frame.save(c, S7, 0x6f0);
        frame.save(c, FP, 0x6e0);
        frame.save_ra(c, 0x6d0);
        call_ptr(c, 0x0022_7f80, 0x0018_e54c)?;
        c.g[V1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(8));
        c.g[S1][0] = c.g[V0][0];
        oc841_vcall(c, S2, V1, 0x150, V0, 0x154, 0x0018_e564)?;
        if c.g[V0][0] == 0 {
            c.g[V1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(8));
        } else {
            c.cycles += 8;
            c.g[A1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x434));
            c.g[V1][0] = c.lw(c.g[A1][0] as u32);
            oc841_vcall(c, A1, V1, 0x1a8, V0, 0x1ac, 0x0018_e584)?;
            if c.g[V0][0] != 0 {
                c.g[V1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x214));
                c.cycles += 3;
                c.g[V0][0] = 3;
                let same = c.g[V1][0] == c.g[V0][0];
                c.g[A1][0] = 3;
                if !same {
                    c.cycles += 5;
                    c.g[V0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(8));
                    oc841_vcall(c, S2, V0, 0x118, V1, 0x11c, 0x0018_e5bc)?;
                }
                c.cycles += 1;
                c.g[V1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(8));
            } else {
                c.cycles += 4;
                call_ptr(c, 0x001d_8240, 0x0018_e594)?;
                c.g[V1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(8));
            }
        }
        // Second displayFileOK: the real work.
        c.cycles += 6;
        oc841_vcall(c, S2, V1, 0x150, V0, 0x154, 0x0018_e5d0)?;
        let skip = c.g[V0][0] == 0;
        c.g[FP][0] = 0;
        if skip {
            c.cycles += 1;
            c.g[V1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x214));
        } else {
            c.cycles += 40;
            c.g[V0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(8));
            c.g[S4][0] = 1;
            c.g[S7][0] = 1;
            c.g[S3][0] = 0;
            oc841_vcall(c, S2, V0, 0x158, V1, 0x15c, 0x0018_e5f8)?;
            c.g[A1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x428));
            c.g[A2][0] = c.g[SP][0];
            c.g[A3][0] = 0x320;
            c.g[A0][0] = c.g[S1][0];
            call_ptr(c, 0x0024_1710, 0x0018_e60c)?;
            c.g[A0][0] = oc841_str(0x1e18);
            call_ptr(c, 0x0031_7670, 0x0018_e618)?;
            c.g[A0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x40));
            c.g[A1][0] = c.g[V0][0];
            call_ptr(c, 0x0039_d860, 0x0018_e624)?;
            c.g[A0][0] = c.g[V0][0];
            c.g[A1][0] = c.g[SP][0];
            call_ptr(c, 0x003a_0d00, 0x0018_e630)?;
            c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x428));
            c.g[A0][0] = oc841_str(0x1e28);
            c.sw((c.g[S2][0] as u32).wrapping_add(0x21c), c.g[V0][0]);
            call_ptr(c, 0x0031_7670, 0x0018_e644)?;
            c.g[A0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x40));
            c.g[A1][0] = c.g[V0][0];
            call_ptr(c, 0x0039_d860, 0x0018_e650)?;
            c.g[S0][0] = c.g[V0][0];
            c.g[A1][0] = 0;
            c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(8));
            oc841_vcall(c, S0, V0, 0x48, V1, 0x4c, 0x0018_e66c)?;
            c.g[S6][0] = sx((c.g[SP][0] as u32).wrapping_add(0x690));
            c.g[S5][0] = sx((c.g[SP][0] as u32).wrapping_add(0x640));
            c.g[V0][0] = 0x0046_0000;
            // The four "memory card N" slot texts.
            'l_18e678: loop {
                c.cycles += 30;
                c.g[A2][0] = c.g[S4][0];
                c.g[A1][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x1df0));
                c.g[A0][0] = c.g[S6][0];
                call_ptr(c, 0x0041_7828, 0x0018_e688)?;
                c.g[A0][0] = c.g[S6][0];
                call_ptr(c, 0x0031_7670, 0x0018_e690)?;
                c.g[A0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x40));
                c.g[A1][0] = c.g[V0][0];
                call_ptr(c, 0x0039_d860, 0x0018_e69c)?;
                c.g[A3][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x434));
                c.g[S0][0] = c.g[V0][0];
                c.g[A2][0] = c.g[S5][0];
                c.g[A1][0] = c.g[S3][0];
                c.g[V0][0] = c.lw(c.g[A3][0] as u32);
                oc841_vcall(c, A3, V0, 0x70, V1, 0x74, 0x0018_e6c0)?;
                c.g[A0][0] = c.g[S0][0];
                c.g[A1][0] = c.g[S5][0];
                call_ptr(c, 0x003a_0e90, 0x0018_e6cc)?;
                oc841_slot_flags(c)?;
                c.cycles += 3;
                c.g[V0][0] = ((c.g[S4][0] as i64) < 5) as u64;
                let done = c.g[V0][0] == 0;
                c.g[S3][0] = sx((c.g[S3][0] as u32).wrapping_add(1));
                if !done {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x1bc));
                    let again = c.g[V0][0] == c.g[S7][0];
                    c.g[V0][0] = 0x0046_0000;
                    if again {
                        if event_due(c) {
                            deliver_event_here(c, 0x0018_e678);
                        }
                        continue 'l_18e678;
                    }
                    c.cycles += 3;
                    c.g[V0][0] = ((c.g[S4][0] as i64) < 2) as u64;
                    let again = c.g[V0][0] != 0;
                    c.g[V0][0] = 0x0046_0000;
                    if again {
                        if event_due(c) {
                            deliver_event_here(c, 0x0018_e678);
                        }
                        continue 'l_18e678;
                    }
                }
                break;
            }
            // Left arrow: shown when a next device exists.
            c.cycles += 8;
            c.g[A2][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x428));
            c.g[A0][0] = c.g[S2][0];
            c.g[A1][0] = c.g[S1][0];
            c.g[A3][0] = 1;
            call_ptr(c, 0x001d_97e0, 0x0018_e8e0)?;
            c.g[V1][0] = u64::MAX;
            let found = c.g[V0][0] != c.g[V1][0];
            c.g[V0][0] = 0x0046_0000;
            if found {
                c.cycles += 12;
                oc841_arrow(c, 0x1de0, [0x0018_e928, 0x0018_e934, 0x0018_e94c], 1)?;
            } else {
                c.cycles += 13;
                oc841_arrow(c, 0x1de0, [0x0018_e8f4, 0x0018_e900, 0x0018_e918], 0)?;
            }
            c.g[A1][0] = c.g[S1][0];
            // Right arrow.
            c.cycles += 7;
            c.g[A0][0] = c.g[S2][0];
            c.g[A2][0] = c.lw((c.g[A1][0] as u32).wrapping_add(0x428));
            c.g[A3][0] = 0;
            call_ptr(c, 0x001d_97e0, 0x0018_e960)?;
            c.g[V1][0] = u64::MAX;
            let found = c.g[V0][0] != c.g[V1][0];
            c.g[V0][0] = 0x0046_0000;
            if found {
                c.cycles += 11;
                oc841_arrow(c, 0x1dd0, [0x0018_e9a8, 0x0018_e9b4, 0x0018_e9cc], 1)?;
                c.cycles += 1;
                c.g[V1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x214));
            } else {
                c.cycles += 13;
                oc841_arrow(c, 0x1dd0, [0x0018_e974, 0x0018_e980, 0x0018_e998], 0)?;
                c.g[V1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x214));
            }
        }
        // Not in state 3: grey every slot text again.
        c.cycles += 3;
        c.g[V0][0] = 3;
        let same = c.g[V1][0] == c.g[V0][0];
        c.g[S1][0] = 1;
        if same {
            c.cycles += 1;
            frame.restore(c, S0, 0x760);
        } else {
            c.cycles += 3;
            c.g[S3][0] = sx((c.g[SP][0] as u32).wrapping_add(0x640));
            c.g[S4][0] = 1;
            c.g[V0][0] = 0x0046_0000;
            loop {
                c.cycles += 26;
                c.g[A2][0] = c.g[S1][0];
                c.g[A1][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x1df0));
                c.g[A0][0] = c.g[S3][0];
                call_ptr(c, 0x0041_7828, 0x0018_e9f8)?;
                c.g[S1][0] = sx((c.g[S1][0] as u32).wrapping_add(1));
                c.g[A0][0] = c.g[S3][0];
                call_ptr(c, 0x0031_7670, 0x0018_ea04)?;
                c.g[A0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x40));
                c.g[A1][0] = c.g[V0][0];
                call_ptr(c, 0x0039_d860, 0x0018_ea10)?;
                c.g[S0][0] = c.g[V0][0];
                c.g[A1][0] = 0;
                c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(8));
                oc841_vcall(c, S0, V0, 0xc8, V1, 0xcc, 0x0018_ea2c)?;
                c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(8));
                c.g[A1][0] = 1;
                oc841_vcall(c, S0, V0, 0x40, V1, 0x44, 0x0018_ea44)?;
                c.g[V0][0] = ((c.g[S1][0] as i64) < 5) as u64;
                if c.g[V0][0] == 0 {
                    frame.restore(c, S0, 0x760);
                    break;
                }
                c.cycles += 3;
                c.g[V0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x1bc));
                let again = c.g[V0][0] == c.g[S4][0];
                c.g[V0][0] = 0x0046_0000;
                if again {
                    if event_due(c) {
                        deliver_event_here(c, 0x0018_e9e8);
                    }
                    continue;
                }
                c.cycles += 3;
                c.g[V0][0] = ((c.g[S1][0] as i64) < 2) as u64;
                let again = c.g[V0][0] != 0;
                c.g[V0][0] = 0x0046_0000;
                if again {
                    if event_due(c) {
                        deliver_event_here(c, 0x0018_e9e8);
                    }
                    continue;
                }
                c.cycles += 1;
                frame.restore(c, S0, 0x760);
                break;
            }
        }
        c.cycles += 11;
        frame.restore(c, S1, 0x750);
        frame.restore(c, S2, 0x740);
        frame.restore(c, S3, 0x730);
        frame.restore(c, S4, 0x720);
        frame.restore(c, S5, 0x710);
        frame.restore(c, S6, 0x700);
        frame.restore(c, S7, 0x6f0);
        frame.restore(c, FP, 0x6e0);
        frame.restore_ra(c, 0x6d0);
        frame.close(c);
        Ok(())
    })
}


#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::difftest::check;

    use crate::difftest::fakes::machine;

    use crate::difftest::fakes::FAKE;

    use crate::difftest::fill;

    use crate::difftest::scramble;
    use crate::difftest::Rng;
    use crate::difftest::DATA;
    use crate::difftest::GAME_GP;










    pub(crate) use crate::game::scripter::ssxscriptengine::tests::belib_2 as belib;

    use ssx3_ee as ee;

    // -----------------------------------------------------------------------
    // cFEState constructors.


    // --------------------------------------------------------- state ctors

    /// Scratch objects, tables and hit records.
    pub(crate) const AUX: u32 = DATA + 0x1000;

    pub(crate) fn rng(seed: u32, salt: u64) -> Rng {
        Rng(0x9e37_79b9_7f4a_7c15 ^ ((seed as u64) << 8) ^ salt)
    }

    /// Scrambled registers (so incidental leftovers are compared) and the
    /// game's `gp`.
    pub(crate) fn setup(c: &mut Cpu, seed: u32, salt: u64) -> Rng {
        let mut r = rng(seed, salt);
        scramble(c, &mut r);
        c.g[GP][0] = GAME_GP as u64;
        r
    }

    // ------------------------------------------------------------------
    // Front-end option screens.

    // ---------------------------------------------------------- FE state screens

    // ------------------------------------------------------- device select












    use crate::difftest::fakes;


    use crate::game::fe::feasyncfile::tests::run_8;




    use crate::game::main::loadscreens::tests::oc736_fake_call;
    use crate::game::main::loadscreens::tests::oc736_force_zero;

    use std::sync::atomic::AtomicUsize;

    /// The gate word of the fakes (a machine without it runs the real callees).
    pub(crate) const OC832_CTRL: u32 = DATA + 0x30_0000;

    pub(crate) const OC832_MAGIC: u32 = 0x4f43_8320;

    /// Per-callee forced results: one word per fake at `OC832_FORCE + (addr & 0xffffc)`.
    pub(crate) const OC832_FORCE: u32 = DATA + 0x30_1000;

    pub(crate) const OC832_OBJ: u32 = DATA + 0x8_0000;

    pub(crate) const OC832_WIDGET: u32 = DATA + 0x8_1000;

    pub(crate) const OC832_ENGINE: u32 = DATA + 0x8_2000;


    pub(crate) const OC832_VT: u32 = DATA + 0x8_4000;




    pub(crate) const OC832_WORLD: u32 = DATA + 0x8_8000;


    pub(crate) fn oc832_w(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }


    /// The fake callee: logs like `fakes::fake_call`, then returns the forced
    /// result of its mailbox (0 = the fake's pointer) unless it unwound.
    pub(crate) fn oc832_fake_call(c: &mut Cpu, addr: u32) {
        let ra = c.g[RA][0] as u32;
        let mail = c.bus.read32(OC832_FORCE + (addr & 0xf_fffc));
        fakes::fake_call(c, addr);
        if c.pc == ra && mail != 0 {
            c.g[V0][0] = if mail == 1 { 0 } else { (mail - 3) as u64 };
        }
    }

    macro_rules! oc832_fakes {
        ($(($fake:ident, $prev:ident, $slot:expr, $gen:expr, $addr:expr)),* $(,)?) => {
            $(
                static $prev: AtomicUsize = AtomicUsize::new(0);
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(OC832_CTRL) != OC832_MAGIC {
                        return fakes::fall_back(c, &$prev, $gen);
                    }
                    oc832_fake_call(c, $addr);
                }
            )*
            fn oc832_install_fakes() {
                use std::ptr::addr_of_mut;
                $( fakes::hook(addr_of_mut!($slot), $fake, &$prev); )*
            }
        };
    }

    oc832_fakes!(
        (
            oc832_fake_1d8700,
            OC832_PREV_1D8700,
            ee::s04::OVERRIDE_001D8700,
            ee::s04::f_001d8700__generated,
            0x001d_8700
        ),
        (
            oc832_fake_227f80,
            OC832_PREV_227F80,
            ee::s05::OVERRIDE_00227F80,
            ee::s05::f_00227f80__generated,
            0x0022_7f80
        ),
        (
            oc832_fake_23fb18,
            OC832_PREV_23FB18,
            ee::s06::OVERRIDE_0023FB18,
            ee::s06::f_0023fb18__generated,
            0x0023_fb18
        ),
        (
            oc832_fake_23fae0,
            OC832_PREV_23FAE0,
            ee::s06::OVERRIDE_0023FAE0,
            ee::s06::f_0023fae0__generated,
            0x0023_fae0
        ),
        (
            oc832_fake_1877b0,
            OC832_PREV_1877B0,
            ee::s02::OVERRIDE_001877B0,
            ee::s02::f_001877b0__generated,
            0x0018_77b0
        ),
        (
            oc832_fake_187318,
            OC832_PREV_187318,
            ee::s02::OVERRIDE_00187318,
            ee::s02::f_00187318__generated,
            0x0018_7318
        ),
        (
            oc832_fake_187270,
            OC832_PREV_187270,
            ee::s02::OVERRIDE_00187270,
            ee::s02::f_00187270__generated,
            0x0018_7270
        ),
        (
            oc832_fake_23d618,
            OC832_PREV_23D618,
            ee::s06::OVERRIDE_0023D618,
            ee::s06::f_0023d618__generated,
            0x0023_d618
        ),
        (
            oc832_fake_14dc80,
            OC832_PREV_14DC80,
            ee::s01::OVERRIDE_0014DC80,
            ee::s01::f_0014dc80__generated,
            0x0014_dc80
        ),
        (
            oc832_fake_14dd58,
            OC832_PREV_14DD58,
            ee::s01::OVERRIDE_0014DD58,
            ee::s01::f_0014dd58__generated,
            0x0014_dd58
        ),
        (
            oc832_fake_152948,
            OC832_PREV_152948,
            ee::s01::OVERRIDE_00152948,
            ee::s01::f_00152948__generated,
            0x0015_2948
        ),
        (
            oc832_fake_23caa0,
            OC832_PREV_23CAA0,
            ee::s06::OVERRIDE_0023CAA0,
            ee::s06::f_0023caa0__generated,
            0x0023_caa0
        ),
        (
            oc832_fake_23c8f0,
            OC832_PREV_23C8F0,
            ee::s06::OVERRIDE_0023C8F0,
            ee::s06::f_0023c8f0__generated,
            0x0023_c8f0
        ),
        (
            oc832_fake_317670,
            OC832_PREV_317670,
            ee::s10::OVERRIDE_00317670,
            ee::s10::f_00317670__generated,
            0x0031_7670
        ),
        (
            oc832_fake_39d860,
            OC832_PREV_39D860,
            ee::s13::OVERRIDE_0039D860,
            ee::s13::f_0039d860__generated,
            0x0039_d860
        ),
        (
            oc832_fake_397140,
            OC832_PREV_397140,
            ee::s13::OVERRIDE_00397140,
            ee::s13::f_00397140__generated,
            0x0039_7140
        ),
        (
            oc832_fake_39fcc8,
            OC832_PREV_39FCC8,
            ee::s13::OVERRIDE_0039FCC8,
            ee::s13::f_0039fcc8__generated,
            0x0039_fcc8
        ),
        (
            oc832_fake_1d9308,
            OC832_PREV_1D9308,
            ee::s04::OVERRIDE_001D9308,
            ee::s04::f_001d9308__generated,
            0x001d_9308
        ),
        (
            oc832_fake_39e318,
            OC832_PREV_39E318,
            ee::s13::OVERRIDE_0039E318,
            ee::s13::f_0039e318__generated,
            0x0039_e318
        ),
        (
            oc832_fake_397cc0,
            OC832_PREV_397CC0,
            ee::s13::OVERRIDE_00397CC0,
            ee::s13::f_00397cc0__generated,
            0x0039_7cc0
        ),
        (
            oc832_fake_39c870,
            OC832_PREV_39C870,
            ee::s13::OVERRIDE_0039C870,
            ee::s13::f_0039c870__generated,
            0x0039_c870
        ),
        (
            oc832_fake_1cb418,
            OC832_PREV_1CB418,
            ee::s04::OVERRIDE_001CB418,
            ee::s04::f_001cb418__generated,
            0x001c_b418
        ),
        (
            oc832_fake_1ccf00,
            OC832_PREV_1CCF00,
            ee::s04::OVERRIDE_001CCF00,
            ee::s04::f_001ccf00__generated,
            0x001c_cf00
        ),
        (
            oc832_fake_1ce3c8,
            OC832_PREV_1CE3C8,
            ee::s04::OVERRIDE_001CE3C8,
            ee::s04::f_001ce3c8__generated,
            0x001c_e3c8
        ),
        (
            oc832_fake_188e58,
            OC832_PREV_188E58,
            ee::s02::OVERRIDE_00188E58,
            ee::s02::f_00188e58__generated,
            0x0018_8e58
        ),
        (
            oc832_fake_39f400,
            OC832_PREV_39F400,
            ee::s13::OVERRIDE_0039F400,
            ee::s13::f_0039f400__generated,
            0x0039_f400
        ),
        (
            oc832_fake_317d70,
            OC832_PREV_317D70,
            ee::s10::OVERRIDE_00317D70,
            ee::s10::f_00317d70__generated,
            0x0031_7d70
        ),
        (
            oc832_fake_39c778,
            OC832_PREV_39C778,
            ee::s13::OVERRIDE_0039C778,
            ee::s13::f_0039c778__generated,
            0x0039_c778
        ),
        (
            oc832_fake_3180b8,
            OC832_PREV_3180B8,
            ee::s10::OVERRIDE_003180B8,
            ee::s10::f_003180b8__generated,
            0x0031_80b8
        ),
        (
            oc832_fake_4166f4,
            OC832_PREV_4166F4,
            ee::s15::OVERRIDE_004166F4,
            ee::s15::f_004166f4__generated,
            0x0041_66f4
        ),
        (
            oc832_fake_2c2868,
            OC832_PREV_2C2868,
            ee::s08::OVERRIDE_002C2868,
            ee::s08::f_002c2868__generated,
            0x002c_2868
        ),
        (
            oc832_fake_158618,
            OC832_PREV_158618,
            ee::s01::OVERRIDE_00158618,
            ee::s01::f_00158618__generated,
            0x0015_8618
        ),
    );

    /// Scrambled machine with the fakes' gate and the world at `gp-0x848`.
    pub(crate) fn oc832_machine(c: &mut Cpu, seed: u32, salt: u64, calls: u32) {
        oc832_install_fakes();
        let _ = machine(c, seed, salt, calls);
        c.bus.write32(OC832_CTRL, OC832_MAGIC);
        oc832_w(c, GAME_GP.wrapping_sub(0x848), OC832_WORLD);
    }



    /// Gate word and magic of this module's fakes (clear of the fake log at
    /// DATA+0x100000).
    pub(crate) const OC833_CTRL: u32 = DATA + 0x2f_1000;

    pub(crate) const OC833_MAGIC: u32 = 0x4f43_3833;

    /// Slot bytes (`self+0x48..0x4a`) the string-hash fake stores, one word.
    pub(crate) const OC833_SLOTS: u32 = DATA + 0x2f_1010;

    /// Count of `UIScreen_FindObject` calls and the results table (16 words).
    pub(crate) const OC833_FINDN: u32 = DATA + 0x2f_1020;

    pub(crate) const OC833_FIND: u32 = DATA + 0x2f_1040;

    /// Bit i set: the i-th `UIListBox_FindItemByValue` call answers 0.
    pub(crate) const OC833_MISS: u32 = DATA + 0x2f_1030;

    /// The standard fake, then the answers this test steers: the slot bytes
    /// (after each string hash, so the function's own stores are replaced
    /// before its re-reads), the found widgets, the list item lookup.
    pub(crate) fn oc833_fake_call(c: &mut Cpu, addr: u32) {
        let ra = c.g[RA][0] as u32;
        let n = c.bus.read32(fakes::LOG_COUNT);
        fakes::fake_call(c, addr);
        if c.pc != ra {
            return;
        }
        match addr {
            0x0031_7670 => {
                let s1 = c.g[S1][0] as u32;
                let w = c.bus.read32(OC833_SLOTS);
                if w != 0 {
                    for i in 0..3u32 {
                        let b = (w >> (8 * i)) as u8;
                        c.bus.write8(s1.wrapping_add(0x48 + i), b);
                    }
                }
            }
            0x0039_d860 => {
                let k = c.bus.read32(OC833_FINDN);
                c.bus.write32(OC833_FINDN, k + 1);
                c.g[V0][0] = c.bus.read32(OC833_FIND + 4 * (k % 16)) as u64;
            }
            0x0039_a768 => {
                if c.bus.read32(OC833_MISS) >> (n % 32) & 1 != 0 {
                    c.g[V0][0] = 0;
                }
            }
            _ => {}
        }
    }

    macro_rules! oc833_fakes {
        ($(($fake:ident, $prev:ident, $slot:expr, $gen:expr, $addr:expr)),* $(,)?) => {
            $(
                static $prev: AtomicUsize = AtomicUsize::new(0);
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(OC833_CTRL) != OC833_MAGIC {
                        return fakes::fall_back(c, &$prev, $gen);
                    }
                    oc833_fake_call(c, $addr);
                }
            )*
            pub(crate) fn oc833_install_fakes() {
                use std::ptr::addr_of_mut;
                $( fakes::hook(addr_of_mut!($slot), $fake, &$prev); )*
            }
        };
    }

    oc833_fakes!(
        (
            oc833_fake_317670,
            OC833_PREV_317670,
            ee::s10::OVERRIDE_00317670,
            ee::s10::f_00317670__generated,
            0x0031_7670
        ),
        (
            oc833_fake_397cc0,
            OC833_PREV_397CC0,
            ee::s13::OVERRIDE_00397CC0,
            ee::s13::f_00397cc0__generated,
            0x0039_7cc0
        ),
        (
            oc833_fake_39c870,
            OC833_PREV_39C870,
            ee::s13::OVERRIDE_0039C870,
            ee::s13::f_0039c870__generated,
            0x0039_c870
        ),
        (
            oc833_fake_14dc80,
            OC833_PREV_14DC80,
            ee::s01::OVERRIDE_0014DC80,
            ee::s01::f_0014dc80__generated,
            0x0014_dc80
        ),
        (
            oc833_fake_14dd58,
            OC833_PREV_14DD58,
            ee::s01::OVERRIDE_0014DD58,
            ee::s01::f_0014dd58__generated,
            0x0014_dd58
        ),
        (
            oc833_fake_39d860,
            OC833_PREV_39D860,
            ee::s13::OVERRIDE_0039D860,
            ee::s13::f_0039d860__generated,
            0x0039_d860
        ),
        (
            oc833_fake_39b960,
            OC833_PREV_39B960,
            ee::s13::OVERRIDE_0039B960,
            ee::s13::f_0039b960__generated,
            0x0039_b960
        ),
        (
            oc833_fake_39a768,
            OC833_PREV_39A768,
            ee::s13::OVERRIDE_0039A768,
            ee::s13::f_0039a768__generated,
            0x0039_a768
        ),
        (
            oc833_fake_39a7a8,
            OC833_PREV_39A7A8,
            ee::s13::OVERRIDE_0039A7A8,
            ee::s13::f_0039a7a8__generated,
            0x0039_a7a8
        ),
        (
            oc833_fake_39a568,
            OC833_PREV_39A568,
            ee::s13::OVERRIDE_0039A568,
            ee::s13::f_0039a568__generated,
            0x0039_a568
        ),
        (
            oc833_fake_3a1000,
            OC833_PREV_3A1000,
            ee::s13::OVERRIDE_003A1000,
            ee::s13::f_003a1000__generated,
            0x003a_1000
        ),
    );

    /// `cFEStateOptionsGame_Init`: screen created or not, the object and
    /// widget lookups finding or missing widgets, the row slots as the
    /// function stores them or replaced (so the language row and every
    /// negative-slot skip run), list-item lookup hits and misses, and callee
    /// unwinds at random calls. The options record holds random data.
    #[test]
    fn fe_state_options_game_init_matches() {
        oc833_install_fakes();
        check(
            ee::s02::f_00188f28__generated,
            oc833_fe_state_options_game_init,
            400,
            &|c, seed| {
                let mut r = machine(c, seed, 0x8331, 60);
                c.bus.write32(OC833_CTRL, OC833_MAGIC);
                let slots = match seed % 8 {
                    0..=3 => 0,
                    4 => 0x0001_0200,
                    5 => 0x00ff_ff01,
                    6 => 0x0002_0100,
                    _ => 0x00ff_0201,
                };
                c.bus.write32(OC833_SLOTS, slots);
                c.bus.write32(OC833_MISS, r.next_u32());
                let obj = fakes::ptr(&mut r);
                let vt = fakes::vtable(c, &mut r, &[0x48, 0x40]);
                c.bus.write32(obj + 8, vt);
                c.bus.write32(OC833_FIND, obj);
                for k in 1..16u32 {
                    let v = if (seed >> (k % 5 + 3)) & 1 == 1 && k % 3 == 0 {
                        0
                    } else {
                        fakes::ptr(&mut r)
                    };
                    c.bus.write32(OC833_FIND + 4 * k, v);
                }
                for i in 0..(0x290 / 8) {
                    c.bus.write64(
                        OC833_OPTIONS + 8 * i,
                        ((r.next_u32() as u64) << 32) | r.next_u32() as u64,
                    );
                }
                let this = DATA + 0x30_0000 + (r.next_u32() & 0xf_fff0);
                c.g[A0][0] = sx(this);
                c.g[RA][0] = sx(0x0020_0000 + 0x10 * seed);
                c.pc = 0x0018_8f28;
            },
        );
    }





    // Fixture objects, in DATA+0x200000 and up: clear of the fake log
    // (DATA+0x100000) and of the pointers the fakes return (DATA..DATA+0x40000).




    /// Gate word of the fakes (own area, clear of the fake log at DATA+0x100000).
    pub(crate) const OC836_CTRL: u32 = DATA + 0x2a_0000;

    pub(crate) const OC836_MAGIC: u32 = 0x4f43_3836;

    /// Call counter and "absent" bit mask of the `Find` fake (0x39d860).
    pub(crate) const OC836_FIND_N: u32 = OC836_CTRL + 4;

    pub(crate) const OC836_FIND_MASK: u32 = OC836_CTRL + 8;

    /// Same for the `getEntryByData` fake (0x39a768).
    pub(crate) const OC836_ENTRY_N: u32 = OC836_CTRL + 0xc;

    pub(crate) const OC836_ENTRY_MASK: u32 = OC836_CTRL + 0x10;

    /// The screen object (`self`), the BE option struct (`Cfg_18B380()` source)
    /// and the `D_004A1A70` flag (read as `gp - 0x1680`).
    pub(crate) const OC836_SELF: u32 = DATA + 0x2a_1000;

    pub(crate) const OC836_BEOPT: u32 = 0x0053_5610;

    pub(crate) const OC836_FLAG: u32 = GAME_GP - 0x1680;

    /// Logs the call like `fakes::fake_call`; then the `Find` and
    /// `getEntryByData` fakes answer 0 on the calls whose bit is set in their
    /// mask (the other calls keep the fake's pointer).
    pub(crate) fn oc836_fake_call(c: &mut Cpu, addr: u32) {
        let ra = c.g[RA][0] as u32;
        fakes::fake_call(c, addr);
        if c.pc != ra {
            return;
        }
        let (n_at, mask_at) = match addr {
            0x0039_d860 => (OC836_FIND_N, OC836_FIND_MASK),
            0x0039_a768 => (OC836_ENTRY_N, OC836_ENTRY_MASK),
            _ => return,
        };
        let n = c.bus.read32(n_at);
        c.bus.write32(n_at, n + 1);
        if (c.bus.read32(mask_at) >> (n % 32)) & 1 != 0 {
            c.g[V0][0] = 0;
        }
    }

    macro_rules! oc836_fakes {
        ($(($fake:ident, $prev:ident, $slot:expr, $gen:expr, $addr:expr)),* $(,)?) => {
            $(
                static $prev: AtomicUsize = AtomicUsize::new(0);
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(OC836_CTRL) != OC836_MAGIC {
                        return fakes::fall_back(c, &$prev, $gen);
                    }
                    oc836_fake_call(c, $addr);
                }
            )*
            fn oc836_install_fakes() {
                use std::ptr::addr_of_mut;
                $( fakes::hook(addr_of_mut!($slot), $fake, &$prev); )*
            }
        };
    }

    oc836_fakes!(
        (
            oc836_fake_14dc80,
            OC836_PREV_14DC80,
            ee::s01::OVERRIDE_0014DC80,
            ee::s01::f_0014dc80__generated,
            0x0014_dc80
        ),
        (
            oc836_fake_14dd58,
            OC836_PREV_14DD58,
            ee::s01::OVERRIDE_0014DD58,
            ee::s01::f_0014dd58__generated,
            0x0014_dd58
        ),
        (
            oc836_fake_317670,
            OC836_PREV_317670,
            ee::s10::OVERRIDE_00317670,
            ee::s10::f_00317670__generated,
            0x0031_7670
        ),
        (
            oc836_fake_39d860,
            OC836_PREV_39D860,
            ee::s13::OVERRIDE_0039D860,
            ee::s13::f_0039d860__generated,
            0x0039_d860
        ),
        (
            oc836_fake_39a670,
            OC836_PREV_39A670,
            ee::s13::OVERRIDE_0039A670,
            ee::s13::f_0039a670__generated,
            0x0039_a670
        ),
        (
            oc836_fake_39a568,
            OC836_PREV_39A568,
            ee::s13::OVERRIDE_0039A568,
            ee::s13::f_0039a568__generated,
            0x0039_a568
        ),
        (
            oc836_fake_28b180,
            OC836_PREV_28B180,
            ee::s07::OVERRIDE_0028B180,
            ee::s07::f_0028b180__generated,
            0x0028_b180
        ),
        (
            oc836_fake_39a768,
            OC836_PREV_39A768,
            ee::s13::OVERRIDE_0039A768,
            ee::s13::f_0039a768__generated,
            0x0039_a768
        ),
        (
            oc836_fake_39a7a8,
            OC836_PREV_39A7A8,
            ee::s13::OVERRIDE_0039A7A8,
            ee::s13::f_0039a7a8__generated,
            0x0039_a7a8
        ),
        (
            oc836_fake_287410,
            OC836_PREV_287410,
            ee::s07::OVERRIDE_00287410,
            ee::s07::f_00287410__generated,
            0x0028_7410
        ),
        (
            oc836_fake_287488,
            OC836_PREV_287488,
            ee::s07::OVERRIDE_00287488,
            ee::s07::f_00287488__generated,
            0x0028_7488
        ),
        (
            oc836_fake_287520,
            OC836_PREV_287520,
            ee::s07::OVERRIDE_00287520,
            ee::s07::f_00287520__generated,
            0x0028_7520
        ),
        (
            oc836_fake_287558,
            OC836_PREV_287558,
            ee::s07::OVERRIDE_00287558,
            ee::s07::f_00287558__generated,
            0x0028_7558
        ),
        (
            oc836_fake_2875d0,
            OC836_PREV_2875D0,
            ee::s07::OVERRIDE_002875D0,
            ee::s07::f_002875d0__generated,
            0x0028_75d0
        ),
    );

    /// `cFEStateOptionsSound_RefreshControls`: widgets present or absent per
    /// section (bit mask over the seven `Find` calls), entries found or not
    /// (mask over the four `getEntryByData` calls), the optional seventh list
    /// on or off (`D_004A1A70`), random option struct, and unwinds in the
    /// callees. The 0x289dc0 / 0x289d60 sound-mode getters run for real on
    /// the audio object the fake returns.
    #[test]
    fn cfe_state_options_sound_refresh_controls_matches() {
        oc836_install_fakes();
        check(
            ee::s02::f_0018b380__generated,
            cfe_state_options_sound_refresh_controls,
            400,
            &|c, seed| {
                let mut r = machine(c, seed, 0x18b380, 55);
                c.bus.write32(OC836_CTRL, OC836_MAGIC);
                c.bus.write32(OC836_FIND_N, 0);
                c.bus.write32(OC836_ENTRY_N, 0);
                // Mostly present widgets, a few seeds with absent ones.
                let absent = match seed % 4 {
                    0 => 0,
                    1 => r.next_u32() & r.next_u32(),
                    2 => r.next_u32(),
                    _ => 0x7f & r.next_u32(),
                };
                c.bus.write32(OC836_FIND_MASK, absent);
                c.bus.write32(OC836_ENTRY_MASK, r.next_u32());
                c.bus.write32(OC836_FLAG, if seed % 3 == 0 { 0 } else { 1 });
                fill(c, &mut r, OC836_BEOPT, 0xa2);
                for i in 0..0x300u32 {
                    c.bus
                        .write32(crate::difftest::SP - 4 * (i + 1), r.next_u32());
                }
                fill(c, &mut r, OC836_SELF, 0x20);
                c.g[A0][0] = sx(OC836_SELF);
                c.pc = 0x0018_b380;
            },
        );
    }






























    /// The gate word of this module's callee fakes (clear of the fake log at
    /// `DATA + 0x100000` and of the loadscreens fakes' gate).
    pub(crate) const CTRL_2: u32 = DATA + 0x2a_0000;

    pub(crate) const MAGIC_2: u32 = 0x4f43_3838;

    macro_rules! oc838_fakes {
        ($(($fake:ident, $prev:ident, $slot:expr, $gen:expr, $addr:expr)),* $(,)?) => {
            $(
                static $prev: AtomicUsize = AtomicUsize::new(0);
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(CTRL_2) != MAGIC_2 {
                        return fakes::fall_back(c, &$prev, $gen);
                    }
                    oc736_fake_call(c, $addr);
                }
            )*
            fn oc838_install_fakes() {
                use std::ptr::addr_of_mut;
                $( fakes::hook(addr_of_mut!($slot), $fake, &$prev); )*
            }
        };
    }

    oc838_fakes!(
        (
            oc838_fk_14dc80,
            OC838_PREV_14DC80,
            ee::s01::OVERRIDE_0014DC80,
            ee::s01::f_0014dc80__generated,
            0x0014_dc80
        ),
        (
            oc838_fk_14dd58,
            OC838_PREV_14DD58,
            ee::s01::OVERRIDE_0014DD58,
            ee::s01::f_0014dd58__generated,
            0x0014_dd58
        ),
        (
            oc838_fk_147618,
            OC838_PREV_147618,
            ee::s01::OVERRIDE_00147618,
            ee::s01::f_00147618__generated,
            0x0014_7618
        ),
        (
            oc838_fk_1474e8,
            OC838_PREV_1474E8,
            ee::s01::OVERRIDE_001474E8,
            ee::s01::f_001474e8__generated,
            0x0014_74e8
        ),
        (
            oc838_fk_145bd8,
            OC838_PREV_145BD8,
            ee::s01::OVERRIDE_00145BD8,
            ee::s01::f_00145bd8__generated,
            0x0014_5bd8
        ),
        (
            oc838_fk_397cc0,
            OC838_PREV_397CC0,
            ee::s13::OVERRIDE_00397CC0,
            ee::s13::f_00397cc0__generated,
            0x0039_7cc0
        ),
        (
            oc838_fk_39c870,
            OC838_PREV_39C870,
            ee::s13::OVERRIDE_0039C870,
            ee::s13::f_0039c870__generated,
            0x0039_c870
        ),
        (
            oc838_fk_39a568,
            OC838_PREV_39A568,
            ee::s13::OVERRIDE_0039A568,
            ee::s13::f_0039a568__generated,
            0x0039_a568
        ),
        (
            oc838_fk_39a768,
            OC838_PREV_39A768,
            ee::s13::OVERRIDE_0039A768,
            ee::s13::f_0039a768__generated,
            0x0039_a768
        ),
        (
            oc838_fk_39a7a8,
            OC838_PREV_39A7A8,
            ee::s13::OVERRIDE_0039A7A8,
            ee::s13::f_0039a7a8__generated,
            0x0039_a7a8
        ),
        (
            oc838_fk_39b960,
            OC838_PREV_39B960,
            ee::s13::OVERRIDE_0039B960,
            ee::s13::f_0039b960__generated,
            0x0039_b960
        ),
    );

    pub(crate) static OC838_PREV_39D860: AtomicUsize = AtomicUsize::new(0);

    /// Gated fake of `UIScreen_FindObject` (0x39d860): logs the call like the
    /// other fakes, then returns the fixture screen's object whose hash
    /// (`+0x38`) equals `a1`, or 0 (the real loop runs away on test data).
    pub(crate) fn oc838_fk_39d860(c: &mut Cpu) {
        if c.bus.read32(CTRL_2) != MAGIC_2 {
            return fakes::fall_back(c, &OC838_PREV_39D860, ee::s13::f_0039d860__generated);
        }
        let screen = c.g[A0][0] as u32;
        let hash = c.g[A1][0] as u32;
        let ra = c.g[RA][0] as u32;
        let count = c.bus.read32(screen.wrapping_add(0x3c)).min(16);
        let array = c.bus.read32(screen.wrapping_add(0x38));
        let mut found = 0u32;
        for i in 0..count {
            let obj = c.bus.read32(array.wrapping_add(4 * i));
            if obj != 0 && c.bus.read32(obj.wrapping_add(0x38)) == hash {
                found = obj;
                break;
            }
        }
        fakes::fake_call(c, 0x0039_d860);
        if c.pc == ra {
            c.g[V0][0] = found as u64;
        }
    }

    /// The screen of the controller / HUD under test.
    pub(crate) const SCR: u32 = DATA + 0x4_0000;

    /// The state object under test.
    pub(crate) const THIS: u32 = DATA + 0x100;



    /// The four list box names, and the names `ShowConfigText` looks up.
    pub(crate) const LB_NAMES: [u32; 4] = [0x004a_1568, 0x004a_1570, 0x004a_15c8, 0x004a_1578];

    pub(crate) const CFG_NAMES: [u32; 4] = [0x004a_15bc, 0x004a_15c0, 0x0045_e0a0, 0x0045_e0b0];

    pub(crate) fn str_hash_3(c: &mut Cpu, s: u32) -> u32 {
        run_8(c, 0x0031_7670, ee::s10::f_00317670, &[s as u64]) as u32
    }

    /// Machine with the callee fakes gated on, and the fixture's per-call
    /// unwind index.
    pub(crate) fn fixture_2(c: &mut Cpu, seed: u32, salt: u64, calls: u32) -> Rng {
        oc838_install_fakes();
        fakes::hook(
            std::ptr::addr_of_mut!(ee::s13::OVERRIDE_0039D860),
            oc838_fk_39d860,
            &OC838_PREV_39D860,
        );
        let r = machine(c, seed, salt, calls);
        c.bus.write32(CTRL_2, MAGIC_2);
        r
    }

    /// A screen at `SCR` with one object per hash (count at `+0x3c`, pointer
    /// array at `+0x38`, hash at `object + 0x38`), all sharing one vtable whose
    /// methods at `+0x4c`, `+0xbc` and `+0x74` are `fns` (deltas 0).
    pub(crate) fn screen(c: &mut Cpu, hashes: &[u32], fns: [u32; 3]) {
        let array = SCR + 0x100;
        let vt = SCR + 0x1000;
        c.bus.write32(SCR + 0x3c, hashes.len() as u32);
        c.bus.write32(SCR + 0x38, array);
        for (i, &h) in hashes.iter().enumerate() {
            let obj = SCR + 0x200 + 0x100 * i as u32;
            c.bus.write32(array + 4 * i as u32, obj);
            c.bus.write32(obj + 0x38, h);
            c.bus.write32(obj + 8, vt);
            c.bus.write32(obj + 0x14, 0x5);
            c.bus.write8(obj + 0x95, i as u8);
        }
        for (off, f) in [(0x4cu32, fns[0]), (0xbc, fns[1]), (0x74, fns[2])] {
            c.bus.write16(vt + off - 4, 0);
            c.bus.write32(vt + off, f);
        }
        c.bus.write16(vt + 0x70, 0);
    }

    /// The names of `mask`'s set bits, hashed by the real hash function.
    pub(crate) fn present(c: &mut Cpu, names: &[u32], mask: u32) -> Vec<u32> {
        let mut v = Vec::new();
        for (i, &n) in names.iter().enumerate() {
            if mask >> i & 1 != 0 {
                v.push(str_hash_3(c, n));
            }
        }
        v
    }

    /// `gp-0x1b34` / `gp-0x1b30`: the pointers to the picture names.
    pub(crate) fn config_names(c: &mut Cpu) {
        c.bus.write32(GAME_GP.wrapping_sub(0x1b34), CFG_NAMES[0]);
        c.bus.write32(GAME_GP.wrapping_sub(0x1b30), CFG_NAMES[1]);
    }



    /// `cFEStateOptionsController_RefreshListBoxes`: each subset of the four
    /// list boxes present, the pad mapping zero or not.
    #[test]
    fn options_controller_refresh_list_boxes_matches() {
        check(
            ee::s02::f_0018cdc0__generated,
            oc838_options_controller_refresh_list_boxes,
            160,
            &|c, seed| {
                let _r = fixture_2(c, seed, 0x18cdc0, 10);
                if seed % 3 == 1 {
                    oc736_force_zero(c, 0x0014_7618);
                }
                config_names(c);
                let mut hashes = present(c, &LB_NAMES, seed);
                hashes.extend(present(c, &CFG_NAMES, seed >> 4));
                screen(c, &hashes, [FAKE + 0x10, FAKE + 0x20, FAKE + 0x30]);
                c.bus.write32(THIS + 0x40, SCR);
                c.pc = 0x0018_cdc0;
                c.g[A0][0] = THIS as u64;
            },
        );
    }























    // Fixture layout (above the area the fakes' result pointers cover).










    /// Gate word and magic of this module's fakes; the seed word and the two
    /// "no next device" flags (left, right) follow it.
    pub(crate) const OC841_CTRL: u32 = DATA + 0x2e_0000;

    pub(crate) const OC841_MAGIC: u32 = 0x4f43_3834;

    /// The screen, the memory card manager, the card object and one text.
    pub(crate) const OC841_SELF: u32 = DATA + 0x1000;

    pub(crate) const OC841_MC: u32 = DATA + 0x2000;

    pub(crate) const OC841_CARD: u32 = DATA + 0x3000;

    pub(crate) const OC841_TEXT: u32 = DATA + 0x4000;

    pub(crate) const OC841_VT_SELF: u32 = DATA + 0x5000;

    pub(crate) const OC841_VT_CARD: u32 = DATA + 0x6000;

    pub(crate) const OC841_VT_TEXT: u32 = DATA + 0x7000;

    macro_rules! oc841_fakes {
        ($(($fake:ident, $prev:ident, $slot:expr, $gen:expr, $addr:expr, $post:expr)),* $(,)?) => {
            $(
                static $prev: AtomicUsize = AtomicUsize::new(0);
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(OC841_CTRL) != OC841_MAGIC {
                        return fakes::fall_back(c, &$prev, $gen);
                    }
                    let a3 = c.g[A3][0];
                    let ra = c.g[RA][0] as u32;
                    fakes::fake_call(c, $addr);
                    if c.pc == ra {
                        let post: fn(&mut Cpu, u64) = $post;
                        post(c, a3);
                    }
                }
            )*
            pub(crate) fn oc841_install_fakes() {
                use std::ptr::addr_of_mut;
                $( fakes::hook(addr_of_mut!($slot), $fake, &$prev); )*
            }
        };
    }

    pub(crate) fn oc841_none(_: &mut Cpu, _: u64) {}

    pub(crate) fn oc841_post_mc(c: &mut Cpu, _: u64) {
        c.g[V0][0] = OC841_MC as u64;
    }

    pub(crate) fn oc841_post_text(c: &mut Cpu, _: u64) {
        c.g[V0][0] = OC841_TEXT as u64;
    }

    /// `checkNextAvailableDevice(.., a3)`: -1 (none) when the seed says so.
    pub(crate) fn oc841_post_next(c: &mut Cpu, a3: u64) {
        if c.bus.read32(OC841_CTRL + 8 + 4 * (a3 as u32 & 1)) != 0 {
            c.g[V0][0] = u64::MAX;
        }
    }

    oc841_fakes!(
        (
            oc841_fake_227f80,
            OC841_PREV_227F80,
            ee::s05::OVERRIDE_00227F80,
            ee::s05::f_00227f80__generated,
            0x0022_7f80,
            oc841_post_mc
        ),
        (
            oc841_fake_1d8240,
            OC841_PREV_1D8240,
            ee::s04::OVERRIDE_001D8240,
            ee::s04::f_001d8240__generated,
            0x001d_8240,
            oc841_none
        ),
        (
            oc841_fake_241710,
            OC841_PREV_241710,
            ee::s06::OVERRIDE_00241710,
            ee::s06::f_00241710__generated,
            0x0024_1710,
            oc841_none
        ),
        (
            oc841_fake_317670,
            OC841_PREV_317670,
            ee::s10::OVERRIDE_00317670,
            ee::s10::f_00317670__generated,
            0x0031_7670,
            oc841_none
        ),
        (
            oc841_fake_39d860,
            OC841_PREV_39D860,
            ee::s13::OVERRIDE_0039D860,
            ee::s13::f_0039d860__generated,
            0x0039_d860,
            oc841_post_text
        ),
        (
            oc841_fake_3a0d00,
            OC841_PREV_3A0D00,
            ee::s13::OVERRIDE_003A0D00,
            ee::s13::f_003a0d00__generated,
            0x003a_0d00,
            oc841_none
        ),
        (
            oc841_fake_417828,
            OC841_PREV_417828,
            ee::s15::OVERRIDE_00417828,
            ee::s15::f_00417828__generated,
            0x0041_7828,
            oc841_none
        ),
        (
            oc841_fake_3a0e90,
            OC841_PREV_3A0E90,
            ee::s13::OVERRIDE_003A0E90,
            ee::s13::f_003a0e90__generated,
            0x003a_0e90,
            oc841_none
        ),
        (
            oc841_fake_1d97e0,
            OC841_PREV_1D97E0,
            ee::s04::OVERRIDE_001D97E0,
            ee::s04::f_001d97e0__generated,
            0x001d_97e0,
            oc841_post_next
        ),
    );

    /// Virtual methods (fake addresses): the answers of the "is it so"
    /// methods come from a hash of the call, so each seed walks other branches.
    pub(crate) const OC841_DISPLAY_FILE_OK: u32 = fakes::FAKE + 0x10;

    pub(crate) const OC841_IS_AVAILABLE: u32 = fakes::FAKE + 0x40;

    pub(crate) fn oc841_miss(c: &mut Cpu, target: u32) {
        let n = c.bus.read32(fakes::LOG_COUNT) as u64;
        let seed = c.bus.read32(OC841_CTRL + 4) as u64;
        let h = fakes::mix(target as u64 ^ c.g[A1][0] << 8 ^ seed << 32 ^ n << 20);
        fakes::fake_call(c, target);
        let mostly = target == OC841_DISPLAY_FILE_OK || target == OC841_IS_AVAILABLE;
        let yes = if mostly { h & 7 != 0 } else { h & 1 != 0 };
        c.g[V0][0] = yes as u64;
    }

    pub(crate) fn oc841_slot(c: &mut Cpu, r: &mut crate::difftest::Rng, vt: u32, off: u32, k: u32) {
        let delta = (r.next_u32() % 8) * 4;
        c.bus.write16(vt + off, delta as u16);
        c.bus.write32(vt + off + 4, fakes::FAKE + 0x10 * k);
    }

    /// Reference: `cFEStateOptionsDeviceSelect::displayStatus`: both
    /// `displayFileOK` answers, a card present or not, screen state 3 or not,
    /// screen types 1 / 0 / 2 (all four slots or just the first), the slot
    /// flag branches (device flags and save screen), arrows with and without a
    /// next device, and callee unwinds at random calls.
    #[test]
    fn device_select_display_status_matches() {
        oc841_install_fakes();
        check(
            |c| {
                c.pc = 0x0018_e510;
                ee::s02::f_0018e510__generated(c)
            },
            oc841_device_select_display_status,
            600,
            &|c, seed| {
                let mut r = machine(c, seed, 0x8410, 40);
                c.hooks.miss = oc841_miss;
                c.bus.write32(OC841_CTRL, OC841_MAGIC);
                c.bus.write32(OC841_CTRL + 4, r.next_u32());
                c.bus.write32(OC841_CTRL + 8, r.next_u32() & 1);
                c.bus.write32(OC841_CTRL + 12, r.next_u32() & 1);
                c.bus.write32(OC841_SELF + 8, OC841_VT_SELF);
                c.bus.write32(OC841_SELF + 0x40, DATA + 0x8000);
                c.bus
                    .write32(OC841_SELF + 0x1bc, [1, 1, 0, 2][(seed % 4) as usize]);
                c.bus
                    .write32(OC841_SELF + 0x214, [3, 0, 1, 3, 2][(seed / 4 % 5) as usize]);
                c.bus.write32(OC841_SELF + 0x22c, r.next_u32() & 1);
                c.bus.write32(OC841_MC + 0x428, r.next_u32() % 4);
                c.bus.write32(OC841_MC + 0x434, OC841_CARD);
                c.bus.write32(OC841_CARD, OC841_VT_CARD);
                c.bus.write32(OC841_TEXT + 8, OC841_VT_TEXT);
                for (off, k) in [(0x118, 0), (0x150, 1), (0x158, 2)] {
                    oc841_slot(c, &mut r, OC841_VT_SELF, off, k);
                }
                for (off, k) in [
                    (0x70, 3),
                    (0x1a8, 4),
                    (0x1b0, 5),
                    (0x1b8, 6),
                    (0x210, 7),
                    (0x218, 8),
                ] {
                    oc841_slot(c, &mut r, OC841_VT_CARD, off, k);
                }
                for (off, k) in [(0x40, 9), (0x48, 10), (0xc8, 11)] {
                    oc841_slot(c, &mut r, OC841_VT_TEXT, off, k);
                }
                c.g[A0][0] = sx(OC841_SELF);
                c.g[RA][0] = sx(0x0020_0000 + 0x10 * seed);
                c.pc = 0x0018_e510;
            },
        );
    }
}
