//! Front-end overlay construction and destruction (`all_in_one_fe.cpp`).
//!
//! The UI and overlay layouts remain in guest RAM for their remaining readers.
//! Locals and constructor results are Rust values; guest frames, register saves
//! and cycle charges are not reproduced.

use crate::abi;
use crate::call::{call_ptr, Flow, Unwound, JOB_RA};
use ssx3_ee_rt::cpu::reg::{A0, A1, RA, V0};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

const UI_STATE_CTOR: u32 = 0x0039_e2a0;
const UI_STATE_DTOR: u32 = 0x0039_e390;
const OV_STATE_VTABLE: u32 = 0x0047_4e08;
const PAUSE_COMPETE_VTABLE: u32 = 0x0047_3098;
const PAUSE_BIGCHAL_VTABLE: u32 = 0x0047_2fc0;
const PAUSE_FREERIDE_VTABLE: u32 = 0x0047_2ee8;
const PAUSE_SPOKE_VTABLE: u32 = 0x0047_2e10;
const PAUSE_QUICKPLAY_VTABLE: u32 = 0x0047_2d38;
const PAUSE_ONLINE_VTABLE: u32 = 0x0047_2c60;
const STR_SP_B: u32 = 0x004a_2088;

const STATE_VTABLE: u32 = 0x08;
const STATE_DONE_TRANSITION: u32 = 0x48;
const STATE_ALLOW_PAUSE_MENU: u32 = 0x4c;
const STATE_REMOVE_PDA: u32 = 0x54;
const STATE_CHAT_BUFFER: u32 = 0x58;
const STATE_OVERLAY_ID: u32 = 0x98;
const STATE_PAUSE_THREAD: u32 = 0xc4;

const RECORD_WORD0: u32 = 0x00;
const RECORD_WORD1: u32 = 0x04;
const RECORD_WORD2: u32 = 0x08;
const RECORD_WORD3: u32 = 0x0c;
const RECORD_WORD4: u32 = 0x10;
const RECORD_WORD5: u32 = 0x14;

/// The legacy UIState interface consumes only `this` and its owner/delete flags.
/// Forward their whole registers, and leave the other incoming argument words
/// alone, as these one-call constructors and destructors do.
fn call_ui_state(c: &mut Cpu, target: u32, this: u64, owner_or_flags: u64) -> Flow {
    c.g[A0][0] = this;
    c.g[A1][0] = owner_or_flags;
    call_ptr(c, target, JOB_RA)
}

pub fn ui_icon_flags_ctor(c: &mut Cpu, flags: u64) -> u64 {
    let high_nibble = c.lbu(flags as u32) & 0xf0;
    c.sb(flags as u32, high_nibble);
    flags
}

fn overlay_dtor(c: &mut Cpu, this: u64, delete_flags: u64) -> Flow {
    c.sw(
        (this as u32).wrapping_add(STATE_VTABLE),
        OV_STATE_VTABLE as u64,
    );
    call_ui_state(c, UI_STATE_DTOR, this, delete_flags)
}

pub fn ov_state_static_init_record(c: &mut Cpu, record: u32) {
    c.sw(record.wrapping_add(RECORD_WORD5), 0);
    c.sw(record.wrapping_add(RECORD_WORD0), 1);
    c.sw(record.wrapping_add(RECORD_WORD1), 0);
    c.sw(record.wrapping_add(RECORD_WORD2), 0);
    c.sw(record.wrapping_add(RECORD_WORD3), 0);
    c.sw(record.wrapping_add(RECORD_WORD4), 0);
}

fn pause_ctor(
    c: &mut Cpu,
    this: u64,
    owner: u64,
    overlay_id: u32,
    vtable: u32,
) -> Result<u64, Unwound> {
    call_ui_state(c, UI_STATE_CTOR, this, owner)?;
    let object = this as u32;
    c.sw(object.wrapping_add(STATE_OVERLAY_ID), overlay_id as u64);
    c.sw(object.wrapping_add(STATE_DONE_TRANSITION), 0);
    c.sw(object.wrapping_add(STATE_VTABLE), OV_STATE_VTABLE as u64);
    c.sw(object.wrapping_add(STATE_ALLOW_PAUSE_MENU), 0);
    c.sw(object.wrapping_add(STATE_REMOVE_PDA), 0);
    // The base call, and the preceding stores if they alias the string, can
    // change this halfword. Keep the read immediately before the final vptr.
    let chat = c.lhu(STR_SP_B);
    c.sw(object.wrapping_add(STATE_VTABLE), vtable as u64);
    c.sh(object.wrapping_add(STATE_CHAT_BUFFER), chat);
    c.sw(object.wrapping_add(STATE_PAUSE_THREAD), 0);
    Ok(this)
}

fn ui_icon_flags_ctor_a(c: &mut Cpu) {
    let flags = abi::arg64(c, 0);
    let result = ui_icon_flags_ctor(c, flags);
    c.g[V0][0] = result;
    abi::ret(c);
}

fn ov_state_static_init_record_a(c: &mut Cpu) {
    let record = abi::arg(c, 0);
    ov_state_static_init_record(c, record);
    abi::ret(c);
}

macro_rules! overlay_destructors {
    ($($body:ident $adapter:ident;)*) => {$(
        pub fn $body(c: &mut Cpu, this: u64, delete_flags: u64) -> Flow {
            overlay_dtor(c, this, delete_flags)
        }

        fn $adapter(c: &mut Cpu) {
            let (this, delete_flags) = (abi::arg64(c, 0), abi::arg64(c, 1));
            let ra = c.g[RA][0];
            if $body(c, this, delete_flags).is_ok() {
                c.g[RA][0] = ra;
                abi::ret(c);
            }
        }
    )*};
}

overlay_destructors! {
    ov_screen_id0e_dtor ov_screen_id0e_dtor_a;
    ov_screen_yn_dialog_restart_event_dtor ov_screen_yn_dialog_restart_event_dtor_a;
    ov_screen_yn_dialog_restart_chal_dtor ov_screen_yn_dialog_restart_chal_dtor_a;
    ov_screen_yn_dialog_quit_chal_dtor ov_screen_yn_dialog_quit_chal_dtor_a;
    ov_screen_yn_dialog_quit_event_dtor ov_screen_yn_dialog_quit_event_dtor_a;
    ov_screen_yn_dialog_give_up_dtor ov_screen_yn_dialog_give_up_dtor_a;
    ov_screen_yn_dialog_save_before_quit_dtor ov_screen_yn_dialog_save_before_quit_dtor_a;
    ov_screen_pause_mode1_dtor ov_screen_pause_mode1_dtor_a;
    ov_screen_pause_mode2_dtor ov_screen_pause_mode2_dtor_a;
    ov_screen_pause_mode3_dtor ov_screen_pause_mode3_dtor_a;
    ov_screen_pause_mode4_dtor ov_screen_pause_mode4_dtor_a;
    ov_screen_pause_mode5_dtor ov_screen_pause_mode5_dtor_a;
    ov_screen_pause_mode6_dtor ov_screen_pause_mode6_dtor_a;
}

macro_rules! pause_constructors {
    ($($plain:ident $plain_adapter:ident $with_id:ident $id_adapter:ident $vtable:ident;)*) => {$(
        pub fn $plain(c: &mut Cpu, this: u64) -> Result<u64, Unwound> {
            pause_ctor(c, this, 0, 0, $vtable)
        }

        pub fn $with_id(
            c: &mut Cpu,
            this: u64,
            owner: u64,
            overlay_id: u32,
        ) -> Result<u64, Unwound> {
            pause_ctor(c, this, owner, overlay_id, $vtable)
        }

        fn $plain_adapter(c: &mut Cpu) {
            let this = abi::arg64(c, 0);
            let ra = c.g[RA][0];
            if let Ok(result) = $plain(c, this) {
                c.g[V0][0] = result;
                c.g[RA][0] = ra;
                abi::ret(c);
            }
        }

        fn $id_adapter(c: &mut Cpu) {
            let (this, owner, overlay_id) =
                (abi::arg64(c, 0), abi::arg64(c, 1), abi::arg(c, 2));
            let ra = c.g[RA][0];
            if let Ok(result) = $with_id(c, this, owner, overlay_id) {
                c.g[V0][0] = result;
                c.g[RA][0] = ra;
                abi::ret(c);
            }
        }
    )*};
}

pause_constructors! {
    ov_screen_pause_mode1_ctor ov_screen_pause_mode1_ctor_a
        ov_screen_pause_mode1_ctor_2 ov_screen_pause_mode1_ctor_2_a PAUSE_COMPETE_VTABLE;
    ov_screen_pause_mode2_ctor ov_screen_pause_mode2_ctor_a
        ov_screen_pause_mode2_ctor_2 ov_screen_pause_mode2_ctor_2_a PAUSE_BIGCHAL_VTABLE;
    ov_screen_pause_mode3_ctor ov_screen_pause_mode3_ctor_a
        ov_screen_pause_mode3_ctor_2 ov_screen_pause_mode3_ctor_2_a PAUSE_FREERIDE_VTABLE;
    ov_screen_pause_mode4_ctor ov_screen_pause_mode4_ctor_a
        ov_screen_pause_mode4_ctor_2 ov_screen_pause_mode4_ctor_2_a PAUSE_SPOKE_VTABLE;
    ov_screen_pause_mode5_ctor ov_screen_pause_mode5_ctor_a
        ov_screen_pause_mode5_ctor_2 ov_screen_pause_mode5_ctor_2_a PAUSE_QUICKPLAY_VTABLE;
    ov_screen_pause_mode6_ctor ov_screen_pause_mode6_ctor_a
        ov_screen_pause_mode6_ctor_2 ov_screen_pause_mode6_ctor_2_a PAUSE_ONLINE_VTABLE;
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0021_ccc8, ui_icon_flags_ctor_a, "UIIconFlags_ctor"),
    (0x0021_c848, ov_screen_id0e_dtor_a, "OVScreenId0E_dtor"),
    (
        0x0021_c900,
        ov_screen_yn_dialog_restart_event_dtor_a,
        "OVScreenYNDialogRestartEvent_dtor",
    ),
    (
        0x0021_c9c0,
        ov_screen_yn_dialog_restart_chal_dtor_a,
        "OVScreenYNDialogRestartChal_dtor",
    ),
    (
        0x0021_c9e8,
        ov_screen_yn_dialog_quit_chal_dtor_a,
        "OVScreenYNDialogQuitChal_dtor",
    ),
    (
        0x0021_ca10,
        ov_screen_yn_dialog_quit_event_dtor_a,
        "OVScreenYNDialogQuitEvent_dtor",
    ),
    (
        0x0021_ca38,
        ov_screen_yn_dialog_give_up_dtor_a,
        "OVScreenYNDialogGiveUp_dtor",
    ),
    (
        0x0021_ca60,
        ov_screen_yn_dialog_save_before_quit_dtor_a,
        "OVScreenYNDialogSaveBeforeQuit_dtor",
    ),
    (
        0x0021_cb70,
        ov_state_static_init_record_a,
        "OVStateStatic_InitRecord",
    ),
    (
        0x0022_15f0,
        ov_screen_pause_mode1_ctor_a,
        "OVScreenPauseMode1_ctor",
    ),
    (
        0x0022_1658,
        ov_screen_pause_mode1_ctor_2_a,
        "OVScreenPauseMode1_ctor_2",
    ),
    (
        0x0022_16c8,
        ov_screen_pause_mode1_dtor_a,
        "OVScreenPauseMode1_dtor",
    ),
    (
        0x0022_16f0,
        ov_screen_pause_mode2_ctor_a,
        "OVScreenPauseMode2_ctor",
    ),
    (
        0x0022_1758,
        ov_screen_pause_mode2_ctor_2_a,
        "OVScreenPauseMode2_ctor_2",
    ),
    (
        0x0022_17c8,
        ov_screen_pause_mode2_dtor_a,
        "OVScreenPauseMode2_dtor",
    ),
    (
        0x0022_17f0,
        ov_screen_pause_mode3_ctor_a,
        "OVScreenPauseMode3_ctor",
    ),
    (
        0x0022_1858,
        ov_screen_pause_mode3_ctor_2_a,
        "OVScreenPauseMode3_ctor_2",
    ),
    (
        0x0022_18c8,
        ov_screen_pause_mode3_dtor_a,
        "OVScreenPauseMode3_dtor",
    ),
    (
        0x0022_18f0,
        ov_screen_pause_mode4_ctor_a,
        "OVScreenPauseMode4_ctor",
    ),
    (
        0x0022_1958,
        ov_screen_pause_mode4_ctor_2_a,
        "OVScreenPauseMode4_ctor_2",
    ),
    (
        0x0022_19c8,
        ov_screen_pause_mode4_dtor_a,
        "OVScreenPauseMode4_dtor",
    ),
    (
        0x0022_19f0,
        ov_screen_pause_mode5_ctor_a,
        "OVScreenPauseMode5_ctor",
    ),
    (
        0x0022_1a58,
        ov_screen_pause_mode5_ctor_2_a,
        "OVScreenPauseMode5_ctor_2",
    ),
    (
        0x0022_1ac8,
        ov_screen_pause_mode5_dtor_a,
        "OVScreenPauseMode5_dtor",
    ),
    (
        0x0022_1af0,
        ov_screen_pause_mode6_ctor_a,
        "OVScreenPauseMode6_ctor",
    ),
    (
        0x0022_1b58,
        ov_screen_pause_mode6_ctor_2_a,
        "OVScreenPauseMode6_ctor_2",
    ),
    (
        0x0022_1bc8,
        ov_screen_pause_mode6_dtor_a,
        "OVScreenPauseMode6_dtor",
    ),
];

#[cfg(test)]
#[cfg(feature = "ee-reference")]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{self, Rng, DATA};
    use ssx3_ee_rt::cpu::reg::{A2, A3, T0, T1, T2, T3};
    use std::ptr::addr_of_mut;
    use std::sync::atomic::AtomicUsize;

    const GATE: u32 = DATA + 0x3f000;
    const MAGIC: u32 = 0x6e11_0001;
    const RESULT: u32 = DATA + 0x10000;
    const UI_ARGUMENTS: u32 = DATA + 0x10010;
    const OBSERVED_VTABLE: u32 = DATA + 0x10020;
    const UNWIND: u32 = DATA + 0x10024;
    const CHAT_AFTER_CALL: u32 = DATA + 0x10028;
    const CALLEE_RESULT: u32 = DATA + 0x10030;
    const THIS: u32 = DATA + 0x11000;
    const RECORD: u32 = DATA + 0x13000;
    const SEEDS: u32 = 48;

    static PREV_UI_CTOR: AtomicUsize = AtomicUsize::new(0);
    static PREV_UI_DTOR: AtomicUsize = AtomicUsize::new(0);

    fn finish_ui_call(c: &mut Cpu, target: u32) {
        let this = c.g[A0][0];
        let owner_or_flags = c.g[A1][0];
        c.bus.write64(UI_ARGUMENTS, this);
        c.bus.write64(UI_ARGUMENTS + 8, owner_or_flags);
        // Keep the supplied-argument call journal intact, including a2/a3.
        // These base functions consume no t0-t3 or floating-point arguments.
        fakes::fake_call(c, target);
        let result = c.bus.read64(CALLEE_RESULT);
        c.g[V0][0] = result;
        for (i, reg) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().enumerate() {
            c.g[reg][0] = fakes::mix(result ^ i as u64);
        }
        if c.bus.read32(UNWIND) != 0 {
            c.pc = 0xdead_1100;
        }
    }

    fn fake_ui_ctor(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, &PREV_UI_CTOR, ssx3_ee::s13::f_0039e2a0__generated);
        }
        let this = c.g[A0][0] as u32;
        let chat = c.bus.read16(CHAT_AFTER_CALL);
        c.bus.write16(STR_SP_B, chat);
        c.bus.write32(this + STATE_VTABLE, 0x00ab_cdef);
        c.bus.write32(this + STATE_DONE_TRANSITION, 0x1122_3344);
        c.bus.write32(this + STATE_ALLOW_PAUSE_MENU, 0x5566_7788);
        c.bus.write32(this + STATE_REMOVE_PDA, 0x99aa_bbcc);
        c.bus.write32(this + STATE_PAUSE_THREAD, 0xddee_ff00);
        finish_ui_call(c, UI_STATE_CTOR);
    }

    fn fake_ui_dtor(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, &PREV_UI_DTOR, ssx3_ee::s13::f_0039e390__generated);
        }
        let this = c.g[A0][0] as u32;
        let vtable = c.bus.read32(this + STATE_VTABLE);
        c.bus.write32(OBSERVED_VTABLE, vtable);
        // The base is allowed to replace the vptr; the derived destructor must
        // install its base table before this call, never again after it.
        c.bus.write32(this + STATE_VTABLE, 0x0049_4cc0);
        finish_ui_call(c, UI_STATE_DTOR);
    }

    fn install_fakes() {
        hook(
            addr_of_mut!(ssx3_ee::s13::OVERRIDE_0039E2A0),
            fake_ui_ctor,
            &PREV_UI_CTOR,
        );
        hook(
            addr_of_mut!(ssx3_ee::s13::OVERRIDE_0039E390),
            fake_ui_dtor,
            &PREV_UI_DTOR,
        );
    }

    fn fill(c: &mut Cpu, r: &mut Rng, at: u32, bytes: u32) {
        for offset in (0..bytes).step_by(4) {
            c.bus.write32(at + offset, r.next_u32());
        }
    }

    fn pointer(r: &mut Rng, low: u32, seed: u32) -> u64 {
        let upper = match seed % 4 {
            0 => 0,
            1 => u32::MAX,
            _ => r.next_u32(),
        };
        (upper as u64) << 32 | low as u64
    }

    fn ui_setup(c: &mut Cpu, seed: u32, entry: u32) {
        let mut r = fakes::machine(c, seed, (MAGIC as u64) << 32 ^ entry as u64, 0);
        c.pc = entry;
        c.bus.write32(GATE, MAGIC);
        fill(c, &mut r, THIS, 0x1000);
        let this = THIS + 0x100 * (seed % 8);
        c.g[A0][0] = pointer(&mut r, this, seed);
        c.g[A1][0] = match seed % 6 {
            0 => 0,
            1 => 1,
            2 => 2,
            3 => 3,
            4 => u64::MAX,
            _ => (r.next_u32() as u64) << 32 | r.next_u32() as u64,
        };
        // Include nonzero overlay ids and wide input words. The saved id must
        // survive the base call's clobbers, but only its low word is stored.
        c.g[A2][0] = (r.next_u32() as u64) << 32 | r.next_u32() as u64;
        c.g[A3][0] = (r.next_u32() as u64) << 32 | r.next_u32() as u64;
        c.bus.write16(STR_SP_B, seed as u16);
        c.bus
            .write16(CHAT_AFTER_CALL, 0xf000 | (r.next_u32() as u16 & 0x0fff));
        c.bus.write32(UNWIND, u32::from(seed % 6 == 0));
        c.bus
            .write64(CALLEE_RESULT, 0xa5a5_0000_0000_0000 | r.next_u32() as u64);
        c.bus.write64(RESULT, 0xcccc_dddd_eeee_ffff);
    }

    fn store_result(c: &mut Cpu, f: GuestFn) {
        f(c);
        if c.pc == difftest::RA {
            c.bus.write64(RESULT, c.g[V0][0]);
        }
    }

    // Leaf: every high/low-nibble combination, unaligned byte addresses, and
    // whole-pointer results (including noncanonical upper words).
    #[test]
    fn ui_icon_flags_ctor_boundary() {
        fn old(c: &mut Cpu) {
            store_result(c, ssx3_ee::s05::f_0021ccc8__generated);
        }
        fn native(c: &mut Cpu) {
            store_result(c, ui_icon_flags_ctor_a);
        }
        fakes::boundary_mapped(
            old,
            native,
            256,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64, 0);
                c.pc = 0x0021_ccc8;
                fill(c, &mut r, THIS, 0x100);
                let flags = THIS + (seed % 16);
                c.bus.write8(flags, seed as u8);
                c.g[A0][0] = pointer(&mut r, flags, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // Leaf: randomized records and surrounding sentinels. This void function's
    // incidental v0 = 1 is not an output.
    #[test]
    fn ov_state_static_init_record_boundary() {
        fakes::boundary_mapped(
            ssx3_ee::s05::f_0021cb70__generated,
            ov_state_static_init_record_a,
            SEEDS,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x0021_cb70, 0);
                c.pc = 0x0021_cb70;
                fill(c, &mut r, RECORD, 0x100);
                let record = RECORD + 4 * (seed % 16);
                c.g[A0][0] = pointer(&mut r, record, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    macro_rules! dtor_tests {
        ($($test:ident $adapter:ident $entry:literal $old:ident;)*) => {$(
            #[test]
            fn $test() {
                install_fakes();
                fakes::boundary(
                    ssx3_ee::s05::$old,
                    $adapter,
                    SEEDS,
                    &|c, seed| ui_setup(c, seed, $entry),
                );
            }
        )*};
    }

    // Every destructor: vptr installation before the base call, unchanged
    // whole-pointer/delete-flags arguments, base mutations, return and unwind.
    dtor_tests! {
        ov_screen_id0e_dtor_boundary ov_screen_id0e_dtor_a
            0x0021_c848 f_0021c848__generated;
        ov_screen_yn_dialog_restart_event_dtor_boundary ov_screen_yn_dialog_restart_event_dtor_a
            0x0021_c900 f_0021c900__generated;
        ov_screen_yn_dialog_restart_chal_dtor_boundary ov_screen_yn_dialog_restart_chal_dtor_a
            0x0021_c9c0 f_0021c9c0__generated;
        ov_screen_yn_dialog_quit_chal_dtor_boundary ov_screen_yn_dialog_quit_chal_dtor_a
            0x0021_c9e8 f_0021c9e8__generated;
        ov_screen_yn_dialog_quit_event_dtor_boundary ov_screen_yn_dialog_quit_event_dtor_a
            0x0021_ca10 f_0021ca10__generated;
        ov_screen_yn_dialog_give_up_dtor_boundary ov_screen_yn_dialog_give_up_dtor_a
            0x0021_ca38 f_0021ca38__generated;
        ov_screen_yn_dialog_save_before_quit_dtor_boundary ov_screen_yn_dialog_save_before_quit_dtor_a
            0x0021_ca60 f_0021ca60__generated;
        ov_screen_pause_mode1_dtor_boundary ov_screen_pause_mode1_dtor_a
            0x0022_16c8 f_002216c8__generated;
        ov_screen_pause_mode2_dtor_boundary ov_screen_pause_mode2_dtor_a
            0x0022_17c8 f_002217c8__generated;
        ov_screen_pause_mode3_dtor_boundary ov_screen_pause_mode3_dtor_a
            0x0022_18c8 f_002218c8__generated;
        ov_screen_pause_mode4_dtor_boundary ov_screen_pause_mode4_dtor_a
            0x0022_19c8 f_002219c8__generated;
        ov_screen_pause_mode5_dtor_boundary ov_screen_pause_mode5_dtor_a
            0x0022_1ac8 f_00221ac8__generated;
        ov_screen_pause_mode6_dtor_boundary ov_screen_pause_mode6_dtor_a
            0x0022_1bc8 f_00221bc8__generated;
    }

    macro_rules! ctor_tests {
        ($($test:ident $adapter:ident $entry:literal $old:ident;)*) => {$(
            #[test]
            fn $test() {
                fn old(c: &mut Cpu) {
                    store_result(c, ssx3_ee::s05::$old);
                }
                fn native(c: &mut Cpu) {
                    store_result(c, $adapter);
                }
                install_fakes();
                fakes::boundary(
                    old,
                    native,
                    SEEDS,
                    &|c, seed| ui_setup(c, seed, $entry),
                );
            }
        )*};
    }

    // Every constructor: return and base-call unwind; randomized initial fields;
    // plain owner/id zero vs explicit owner/id; wide this and owner; the base
    // changes the source halfword and clobbers every caller-saved argument.
    ctor_tests! {
        ov_screen_pause_mode1_ctor_boundary ov_screen_pause_mode1_ctor_a
            0x0022_15f0 f_002215f0__generated;
        ov_screen_pause_mode1_ctor_2_boundary ov_screen_pause_mode1_ctor_2_a
            0x0022_1658 f_00221658__generated;
        ov_screen_pause_mode2_ctor_boundary ov_screen_pause_mode2_ctor_a
            0x0022_16f0 f_002216f0__generated;
        ov_screen_pause_mode2_ctor_2_boundary ov_screen_pause_mode2_ctor_2_a
            0x0022_1758 f_00221758__generated;
        ov_screen_pause_mode3_ctor_boundary ov_screen_pause_mode3_ctor_a
            0x0022_17f0 f_002217f0__generated;
        ov_screen_pause_mode3_ctor_2_boundary ov_screen_pause_mode3_ctor_2_a
            0x0022_1858 f_00221858__generated;
        ov_screen_pause_mode4_ctor_boundary ov_screen_pause_mode4_ctor_a
            0x0022_18f0 f_002218f0__generated;
        ov_screen_pause_mode4_ctor_2_boundary ov_screen_pause_mode4_ctor_2_a
            0x0022_1958 f_00221958__generated;
        ov_screen_pause_mode5_ctor_boundary ov_screen_pause_mode5_ctor_a
            0x0022_19f0 f_002219f0__generated;
        ov_screen_pause_mode5_ctor_2_boundary ov_screen_pause_mode5_ctor_2_a
            0x0022_1a58 f_00221a58__generated;
        ov_screen_pause_mode6_ctor_boundary ov_screen_pause_mode6_ctor_a
            0x0022_1af0 f_00221af0__generated;
        ov_screen_pause_mode6_ctor_2_boundary ov_screen_pause_mode6_ctor_2_a
            0x0022_1b58 f_00221b58__generated;
    }
}
