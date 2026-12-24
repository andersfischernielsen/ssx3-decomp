//! `src/fe/fepopup.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::call::Callee;

use ssx3_ee as ee;
#[cfg(test)]
use ssx3_ee_rt::cpu::reg::*;
#[cfg(test)]
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// Callees and fixed addresses.

pub(crate) mod callee {
    use super::ee;
    use super::Callee;

    pub const C0026D4D8: Callee = Callee {
        addr: 0x0026d4d8,
        f: ee::s07::RunList_Seek,
    };

    pub const C0026DB88: Callee = Callee {
        addr: 0x0026db88,
        f: ee::s07::Replay_RestoreSnapshot,
    };

    pub const C0026E448: Callee = Callee {
        addr: 0x0026e448,
        f: ee::s07::Replay_FindSnapshot,
    };

    pub const C0026F4A0: Callee = Callee {
        addr: 0x0026f4a0,
        f: ee::s07::Replay_SetState,
    };

    pub const C002702F8: Callee = Callee {
        addr: 0x002702f8,
        f: ee::s07::Replay_SeekToSnapshot,
    };

    pub const C002703F0: Callee = Callee {
        addr: 0x002703f0,
        f: ee::s07::Replay_StepFrame,
    };
}

/// Cross-shard call targets (the generator emits `call_indirect` for them).
pub(crate) mod table {}

/// `GetHashValue32` (0x317670) and the UI object lookups, which the generator
/// emitted as cross-shard `call_indirect`s.
pub(crate) mod table_callee {}

/// Addresses the generator emitted as `call_indirect` (outside the shard's
/// own direct-call set, so no readable alias is needed here).
pub(crate) mod addr {}

// ---------------------------------------------------------------------------
// Front-end popup confirm.

// ---------------------------------------------------------------------------
// The `v24` widget-forwarding popups.

// ---------------------------------------------------------------------------
// Keyboard popup: enabled-key steppers.

// ---------------------------------------------------------------------------
// FE / UI constructors and helpers.

// ---------------------------------------------------------------------------
// Front-end keyboard.

// ---------------------------------------------------------------------------
// On-screen keyboard.

// ---------------------------------------------------------------------------
// Popup confirm.

// ---------------------------------------------------------------------------
// `cFEPopupConfirm_LayoutPostText` (0x1c7040): re-lay a confirm popup's wrapped
// message text after its text object (`+0x78`) exists: copy the popup's
// position, bump y by `+0x264`, and update the label (and its alignment when
// `+0x2cc` is set). Called with the popup and a 3-vector source.

// ---------------------------------------------------------------------------
// `cKeyboardPopup_SetStaticWideText` (0x1ccf70): cache the static wide text on
// the popup: either clone it through the popup's text object or allocate a
// private copy.

// ---------------------------------------------------------------------------
// `cFEPopupConfirm_MeasureLine` (0x001c84a8).
//
// `void cFEPopupConfirm::MeasureLine(self, TextMetrics* m, float* out, void* dst)`:
// measure one line of the popup text and scale it by the font metrics.

// ---------------------------------------------------------------------------
// `cFEPopupConfirm_MeasureLineW` (0x001c8568): the wide-string variant of
// [`fe_popup_confirm_measure_line`].

// ---------------------------------------------------------------------------
// Keyboard popup (a resumable menu cursor mover).

// ---------------------------------------------------------------------------
// Keyboard popup.

// ---------------------------------------------------------------------------
// 0x001c70f0 cFEPopupConfirm_ResizeTextWidgets
// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// Front-end popup background placement.

/// `lw_9` (sign-extended to 64 bits).
#[inline(always)]
pub(crate) fn lw_9(c: &mut Cpu, a: u32) -> u64 {
    c.lw(a)
}

/// `sw_4`.
#[inline(always)]
pub(crate) fn sw_4(c: &mut Cpu, a: u32, v: u64) {
    c.sw(a, v);
}

/// `ld`.
#[inline(always)]
pub(crate) fn ld(c: &mut Cpu, a: u32) -> u64 {
    c.ld(a)
}

// ---------------------------------------------------------------------------
// Small helpers shared by the functions below (register-level, as the
// generated code does them).

// ---------------------------------------------------------------------------
// cUIStateBuyPopup_OnWidgetCreated

// ---------------------------------------------------------------------------
// cKeyboardPopup

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    use crate::difftest::fakes;

    use crate::difftest::fakes::machine;

    use crate::difftest::fakes::FAKE;

    use crate::difftest::Rng;
    use crate::difftest::DATA;
    use crate::difftest::GAME_GP;

    use ssx3_ee as ee;

    // ------------------------------------------------------------ v24 popups

    // -----------------------------------------------------------------------
    // 0x1c8628 cFEPopupConfirm_GetWidgetSize.

    // -----------------------------------------------------------------------
    // 0x1ca528 cFEPopupConfirm_Update.

    // ------------------------------------------------------ keyboard popup

    // ------------------------------------------------------------ keyboard

    // --------------------------------------------------------- popup confirm

    // -- 0x0018eb40 FEScreenSelectProfile_OnWidgetAction ----------------

    // -- 0x001c7258 cFEPopupConfirm_LayoutBodyText ----------------------

    // -- 0x001c70f0 cFEPopupConfirm_ResizeTextWidgets -------------------

    // -------------------------------------------- cFEPopupConfirm_v07 (grow-in)

    use crate::difftest::elf_image;

    use crate::difftest::run_generated;

    use std::ptr::addr_of_mut;
    use std::sync::atomic::AtomicUsize;

    /// The gate word of this module's fakes (in each machine's own RAM); the
    /// per-callee call counters, result mailboxes and the input-event result
    /// table sit behind it.
    pub(crate) const OC930_CTRL: u32 = DATA + 0x2e_0000;

    pub(crate) const OC930_MAGIC: u32 = 0x0930_0930;

    /// Result table of the input-event vtable calls, one word per event code.
    pub(crate) const OC930_EV_RES: u32 = OC930_CTRL + 0x1000;

    /// Fake targets of the input-event vtable slots (`+ 0x10 * code`).
    pub(crate) const OC930_EV_FAKE: u32 = FAKE + 0x1000;

    pub(crate) const OC930_SELF: u32 = DATA + 0x1000;

    pub(crate) const OC930_OWNER: u32 = DATA + 0x2000;

    pub(crate) const OC930_PARENT: u32 = DATA + 0x2400;

    pub(crate) const OC930_PARENT_VT: u32 = DATA + 0x2600;

    pub(crate) const OC930_EV: u32 = DATA + 0x2800;

    pub(crate) const OC930_EV_VT: u32 = DATA + 0x2a00;

    pub(crate) const OC930_OBJ: u32 = DATA + 0x3000;

    pub(crate) const OC930_OBJ_VT: u32 = DATA + 0x3200;

    pub(crate) const OC930_SND: u32 = DATA + 0x3400;

    pub(crate) const OC930_SND_VT: u32 = DATA + 0x3600;

    pub(crate) const OC930_WORLD: u32 = DATA + 0x3800;

    pub(crate) const OC930_POPUP: u32 = DATA + 0x3a00;

    pub(crate) const OC930_SCREEN: u32 = DATA + 0x3c00;

    pub(crate) const OC930_TEXT: u32 = DATA + 0x3e00;

    pub(crate) const OC930_TEXT_VT: u32 = DATA + 0x4000;

    pub(crate) const OC930_OUT: u32 = DATA + 0x4200;

    // Fake slot indexes (the call counter / mailbox of each faked callee).
    pub(crate) const FK_MOVE_LEFT: u32 = 0;

    pub(crate) const FK_MOVE_RIGHT: u32 = 1;

    pub(crate) const FK_MOVE_UP: u32 = 2;

    pub(crate) const FK_MOVE_DOWN: u32 = 3;

    pub(crate) const FK_INSERT_CHAR: u32 = 4;

    pub(crate) const FK_HANDLE_KEY_CHAR: u32 = 5;

    pub(crate) const FK_TYPE_CURRENT_KEY: u32 = 6;

    pub(crate) const FK_REFRESH_ENTRY: u32 = 7;

    pub(crate) const FK_REFRESH_KEYS: u32 = 8;

    pub(crate) const FK_SET_KEY_ENABLED: u32 = 9;

    pub(crate) const FK_IS_KEY_ENABLED: u32 = 10;

    pub(crate) const FK_QUICK_MESSAGE: u32 = 11;

    pub(crate) const FK_HELP_CTOR: u32 = 12;

    pub(crate) const FK_HELP_BUTTON: u32 = 13;

    pub(crate) const FK_HELP_NUM_BUTTONS: u32 = 14;

    pub(crate) const FK_HELP_BODY: u32 = 15;

    pub(crate) const FK_ALLOC: u32 = 16;

    pub(crate) const FK_FIND_OBJECT: u32 = 17;

    pub(crate) const FK_CLOSE_TOP: u32 = 18;

    pub(crate) const FK_SET_ASCII: u32 = 19;

    pub(crate) const FK_PRESS_KEY: u32 = 20;

    /// A fake callee: logs the call like `fakes::fake`, then (unless it
    /// unwound) returns `mail - 1` when the fixture put `mail` (non-zero) in
    /// the mailbox of this fake for this call number (16 calls, then wraps).
    pub(crate) fn oc930_fake_call(c: &mut Cpu, addr: u32, idx: u32) {
        let ra = c.g[RA][0] as u32;
        let n = c.bus.read32(OC930_CTRL + 0x20 + 4 * idx);
        c.bus.write32(OC930_CTRL + 0x20 + 4 * idx, n + 1);
        let mail = c.bus.read32(OC930_CTRL + 0x100 + 0x40 * idx + 4 * (n & 15));
        fakes::fake(c, addr, ra);
        if c.pc == ra && mail != 0 {
            c.g[V0][0] = (mail - 1) as u64;
        }
    }

    macro_rules! oc930_fakes {
        ($(($fake:ident, $prev:ident, $slot:expr, $gen:expr, $addr:expr, $idx:expr)),* $(,)?) => {
            $(
                static $prev: AtomicUsize = AtomicUsize::new(0);
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(OC930_CTRL) != OC930_MAGIC {
                        return fakes::fall_back(c, &$prev, $gen);
                    }
                    oc930_fake_call(c, $addr, $idx);
                }
            )*
            pub(crate) fn oc930_install_fakes() {
                $( fakes::hook(addr_of_mut!($slot), $fake, &$prev); )*
            }
        };
    }

    oc930_fakes!(
        (
            oc930_fake_move_left,
            OC930_PREV_MOVE_LEFT,
            ee::s04::OVERRIDE_001CB500,
            ee::s04::f_001cb500__generated,
            0x001c_b500,
            FK_MOVE_LEFT
        ),
        (
            oc930_fake_move_right,
            OC930_PREV_MOVE_RIGHT,
            ee::s04::OVERRIDE_001CB650,
            ee::s04::f_001cb650__generated,
            0x001c_b650,
            FK_MOVE_RIGHT
        ),
        (
            oc930_fake_move_up,
            OC930_PREV_MOVE_UP,
            ee::s04::OVERRIDE_001CB7F0,
            ee::s04::f_001cb7f0__generated,
            0x001c_b7f0,
            FK_MOVE_UP
        ),
        (
            oc930_fake_move_down,
            OC930_PREV_MOVE_DOWN,
            ee::s04::OVERRIDE_001CB9B0,
            ee::s04::f_001cb9b0__generated,
            0x001c_b9b0,
            FK_MOVE_DOWN
        ),
        (
            oc930_fake_insert_char,
            OC930_PREV_INSERT_CHAR,
            ee::s04::OVERRIDE_001CC620,
            ee::s04::f_001cc620__generated,
            0x001c_c620,
            FK_INSERT_CHAR
        ),
        (
            oc930_fake_handle_key_char,
            OC930_PREV_HANDLE_KEY_CHAR,
            ee::s04::OVERRIDE_001CC6E8,
            ee::s04::f_001cc6e8__generated,
            0x001c_c6e8,
            FK_HANDLE_KEY_CHAR
        ),
        (
            oc930_fake_type_current_key,
            OC930_PREV_TYPE_CURRENT_KEY,
            ee::s04::OVERRIDE_001CC7C8,
            ee::s04::f_001cc7c8__generated,
            0x001c_c7c8,
            FK_TYPE_CURRENT_KEY
        ),
        (
            oc930_fake_refresh_entry,
            OC930_PREV_REFRESH_ENTRY,
            ee::s04::OVERRIDE_001CC848,
            ee::s04::f_001cc848__generated,
            0x001c_c848,
            FK_REFRESH_ENTRY
        ),
        (
            oc930_fake_refresh_keys,
            OC930_PREV_REFRESH_KEYS,
            ee::s04::OVERRIDE_001CD708,
            ee::s04::f_001cd708__generated,
            0x001c_d708,
            FK_REFRESH_KEYS
        ),
        (
            oc930_fake_set_key_enabled,
            OC930_PREV_SET_KEY_ENABLED,
            ee::s04::OVERRIDE_001CE3C8,
            ee::s04::f_001ce3c8__generated,
            0x001c_e3c8,
            FK_SET_KEY_ENABLED
        ),
        (
            oc930_fake_is_key_enabled,
            OC930_PREV_IS_KEY_ENABLED,
            ee::s04::OVERRIDE_001CE560,
            ee::s04::f_001ce560__generated,
            0x001c_e560,
            FK_IS_KEY_ENABLED
        ),
        (
            oc930_fake_quick_message,
            OC930_PREV_QUICK_MESSAGE,
            ee::s04::OVERRIDE_001CE5E0,
            ee::s04::f_001ce5e0__generated,
            0x001c_e5e0,
            FK_QUICK_MESSAGE
        ),
        (
            oc930_fake_help_ctor,
            OC930_PREV_HELP_CTOR,
            ee::s04::OVERRIDE_001D9D48,
            ee::s04::f_001d9d48__generated,
            0x001d_9d48,
            FK_HELP_CTOR
        ),
        (
            oc930_fake_help_button,
            OC930_PREV_HELP_BUTTON,
            ee::s04::OVERRIDE_001DA510,
            ee::s04::f_001da510__generated,
            0x001d_a510,
            FK_HELP_BUTTON
        ),
        (
            oc930_fake_help_num_buttons,
            OC930_PREV_HELP_NUM_BUTTONS,
            ee::s04::OVERRIDE_001DA528,
            ee::s04::f_001da528__generated,
            0x001d_a528,
            FK_HELP_NUM_BUTTONS
        ),
        (
            oc930_fake_help_body,
            OC930_PREV_HELP_BODY,
            ee::s04::OVERRIDE_001DA530,
            ee::s04::f_001da530__generated,
            0x001d_a530,
            FK_HELP_BODY
        ),
        (
            oc930_fake_alloc,
            OC930_PREV_ALLOC,
            ee::s10::OVERRIDE_00317D70,
            ee::s10::f_00317d70__generated,
            0x0031_7d70,
            FK_ALLOC
        ),
        (
            oc930_fake_find_object,
            OC930_PREV_FIND_OBJECT,
            ee::s13::OVERRIDE_0039D860,
            ee::s13::f_0039d860__generated,
            0x0039_d860,
            FK_FIND_OBJECT
        ),
        (
            oc930_fake_close_top,
            OC930_PREV_CLOSE_TOP,
            ee::s13::OVERRIDE_0039F190,
            ee::s13::f_0039f190__generated,
            0x0039_f190,
            FK_CLOSE_TOP
        ),
        (
            oc930_fake_set_ascii,
            OC930_PREV_SET_ASCII,
            ee::s13::OVERRIDE_003A0C70,
            ee::s13::f_003a0c70__generated,
            0x003a_0c70,
            FK_SET_ASCII
        ),
        (
            oc930_fake_press_key,
            OC930_PREV_PRESS_KEY,
            ee::s04::OVERRIDE_001CC1E0,
            ee::s04::f_001cc1e0__generated,
            0x001c_c1e0,
            FK_PRESS_KEY
        ),
    );

    /// Mailbox word of fake `idx` for call number `n`: the fake returns `value`.
    pub(crate) fn oc930_mail(c: &mut Cpu, idx: u32, n: u32, value: u32) {
        c.bus
            .write32(OC930_CTRL + 0x100 + 0x40 * idx + 4 * n, value + 1);
    }

    /// The `miss` hook: the input-event vtable slots (`OC930_EV_FAKE + 0x10 *
    /// code`) return the fixture's per-code result, everything else is the
    /// plain logging fake.
    pub(crate) fn oc930_miss(c: &mut Cpu, target: u32) {
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, target, ra);
        if c.pc == ra && (OC930_EV_FAKE..OC930_EV_FAKE + 0x400).contains(&target) {
            let code = (target - OC930_EV_FAKE) / 0x10;
            let res = c.bus.read32(OC930_EV_RES + 4 * code);
            c.g[V0][0] = res as u64;
        }
    }

    /// A vtable at `vt` whose slots `offs` hold `{delta, FAKE + 0x10 * i}`.
    pub(crate) fn oc930_vtable(c: &mut Cpu, r: &mut Rng, vt: u32, offs: &[u32]) {
        for (i, &off) in offs.iter().enumerate() {
            let delta = (r.next_u32() % 8) * 4;
            c.bus.write16(vt + off, delta as u16);
            c.bus.write32(vt + off + 4, FAKE + 0x10 * i as u32);
        }
    }

    /// A machine with the game image (jump tables, strings, constants), the
    /// fakes' gate on and the event-aware miss hook.
    pub(crate) fn oc930_machine(c: &mut Cpu, seed: u32, salt: u64, calls: u32) -> Rng {
        oc930_install_fakes();
        let r = machine(c, seed, salt, calls);
        elf_image(c);
        c.hooks.miss = oc930_miss;
        c.bus.write32(OC930_CTRL, OC930_MAGIC);
        r
    }

    /// The popup object with its owner (sound object, empty state list), the
    /// parent (vtable slot 0x98), the screen and the world flags.
    pub(crate) fn oc930_popup(c: &mut Cpu, r: &mut Rng, seed: u32, key: u32) {
        let s = OC930_SELF;
        c.bus.write32(s + 0x10, OC930_OWNER);
        c.bus.write32(s + 0x20, OC930_PARENT);
        c.bus.write32(s + 0x40, OC930_SCREEN);
        c.bus.write32(s + 0x140, key);
        c.bus.write32(OC930_PARENT + 8, OC930_PARENT_VT);
        oc930_vtable(c, r, OC930_PARENT_VT, &[0x98]);
        // The owner's state list, as `UIList_Reset` leaves it (empty).
        let l = OC930_OWNER + 0x18;
        c.bus.write32(l, l);
        c.bus.write32(l + 4, l + 0xc);
        c.bus.write32(l + 0xc, l);
        c.bus.write32(l + 0x10, l + 0xc);
        // The feedback sound object: the owner's (+0x14), or the game's own
        // at gp+0x2968 when the owner has none.
        c.bus.write32(
            OC930_OWNER + 0x14,
            if seed % 4 == 0 { 0 } else { OC930_SND },
        );
        c.bus.write32(OC930_SND, OC930_SND_VT);
        c.bus.write32(GAME_GP + 0x2968, OC930_SND_VT);
        oc930_vtable(c, r, OC930_SND_VT, &[0x10]);
        // The found key widget: vtable slot 0x58 (set colour).
        c.bus.write32(OC930_OBJ + 8, OC930_OBJ_VT);
        oc930_vtable(c, r, OC930_OBJ_VT, &[0x58]);
        c.bus.write32(OC930_WORLD + 0x84, seed % 2);
        c.bus.write32(GAME_GP.wrapping_sub(0x848), OC930_WORLD);
    }

    // ---------------------------------------------------------------------
    // cKeyboardPopup_GetKeyWidgetName
    // ---------------------------------------------------------------------

    /// The generated body takes many different paths over the fixtures.
    #[test]
    fn c_keyboard_popup_get_key_widget_name_paths() {
        oc930_paths(ee::s04::f_001cd0d8__generated, 194, 15, &|c, seed| {
            let _ = machine(c, seed, 0x1cd0d8, 0);
            elf_image(c);
            c.pc = 0x001c_d0d8;
            c.g[A0][0] = sx(OC930_SELF);
            c.g[A1][0] = (seed % 97) as u64;
            c.g[A2][0] = sx(OC930_OUT);
            c.g[A3][0] = (seed / 97) as u64;
        });
    }

    /// Distinct cycle totals of the generated body over `seeds` fixtures
    /// (no unwinds): at least `min` paths must be taken.
    pub(crate) fn oc930_paths(
        generated: fn(&mut Cpu),
        seeds: u32,
        min: usize,
        setup: &dyn Fn(&mut Cpu, u32),
    ) {
        let mut seen = std::collections::BTreeSet::new();
        for seed in 0..seeds {
            let mut c = crate::difftest::fresh();
            setup(&mut c, seed);
            let before = c.cycles;
            run_generated(&mut c, generated);
            seen.insert(c.cycles - before);
        }
        assert!(seen.len() >= min, "only {} paths: {seen:?}", seen.len());
    }

    // ---------------------------------------------------------------------
    // cKeyboardPopup_SetSpecialKeyLabel
    // ---------------------------------------------------------------------

    pub(crate) const OC930_LABEL_KEYS: [u32; 30] = [
        27, 42, 56, 70, 28, 55, 75, 0, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 83, 1, 2, 3, 14, 26, 29,
        0x54, 0x60, 76, 69, 79,
    ];

    pub(crate) fn oc930_label_fixture(c: &mut Cpu, seed: u32, calls: u32) {
        let mut r = oc930_machine(c, seed, 0x1cd9a0, calls);
        let key = OC930_LABEL_KEYS[(seed % 30) as usize];
        let enabled = (seed / 30) % 2;
        oc930_mail(c, FK_IS_KEY_ENABLED, 0, enabled);
        c.bus
            .write32(OC930_SELF + 0x43c, if (seed / 60) % 2 == 0 { 1 } else { 2 });
        c.bus.write32(OC930_TEXT + 8, OC930_TEXT_VT);
        oc930_vtable(c, &mut r, OC930_TEXT_VT, &[0x28, 0x48, 0x58]);
        c.pc = 0x001c_d9a0;
        c.g[A0][0] = sx(OC930_SELF);
        c.g[A1][0] = if seed % 47 == 3 { 0 } else { sx(OC930_TEXT) };
        c.g[A2][0] = key as u64;
    }

    #[test]
    fn c_keyboard_popup_set_special_key_label_paths() {
        oc930_paths(ee::s04::f_001cd9a0__generated, 240, 10, &|c, seed| {
            oc930_label_fixture(c, seed, 0)
        });
    }

    // ---------------------------------------------------------------------
    // cKeyboardPopup_PressKey
    // ---------------------------------------------------------------------

    pub(crate) const OC930_PRESS_KEYS: [u32; 32] = [
        27, 28, 69, 79, 42, 56, 70, 76, 83, 55, 75, 0, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 30, 1, 2,
        3, 14, 0x37, 0x46, 0x54, 0x60, 0x38,
    ];

    pub(crate) fn oc930_press_fixture(c: &mut Cpu, seed: u32, calls: u32) {
        let mut r = oc930_machine(c, seed, 0x1cc1e0, calls);
        let v = seed / 32;
        let key = OC930_PRESS_KEYS[(seed % 32) as usize];
        oc930_popup(c, &mut r, seed, key);
        let s = OC930_SELF;
        // The entry text and the cursor, selection mark and end.
        let len = (v + key) % 5;
        for i in 0..len {
            c.bus.write8(s + 0x74 + i, b'a' + i as u8);
        }
        let cursor = r.next_u32() % (len + 2);
        let mark = [cursor, cursor + 1, cursor.saturating_sub(1), 3][(r.next_u32() % 4) as usize];
        c.bus.write32(s + 0x134, cursor);
        c.bus.write32(s + 0x138, mark);
        c.bus.write32(s + 0x13c, r.next_u32() % 7);
        c.bus.write32(s + 0x60, 1 + r.next_u32() % 7);
        c.bus.write32(s + 0x64, r.next_u32() % 4);
        c.bus.write32(s + 0x68, r.next_u32() & 1);
        c.bus.write32(s + 0x6c, r.next_u32() & 1);
        c.bus.write32(s + 0x58, r.next_u32() & 1);
        c.bus.write32(s + 0x5c, r.next_u32() & 1);
        c.bus.write32(s + 0x420, r.next_u32() & 1);
        // A pending accept makes the key press itself first (key 0x46).
        c.bus.write32(s + 0x54, (v % 3 == 1) as u32);
        oc930_mail(c, FK_IS_KEY_ENABLED, 0, (v % 4 != 0) as u32);
        oc930_mail(c, FK_IS_KEY_ENABLED, 1, ((v / 2) % 2) as u32);
        oc930_mail(c, FK_FIND_OBJECT, 0, if v % 5 == 2 { 0 } else { OC930_OBJ });
        c.pc = 0x001c_c1e0;
        c.g[A0][0] = sx(s);
        c.g[A1][0] = (seed % 13 == 0) as u64;
    }

    #[test]
    fn c_keyboard_popup_press_key_paths() {
        oc930_paths(ee::s04::f_001cc1e0__generated, 320, 20, &|c, seed| {
            oc930_press_fixture(c, seed, 0)
        });
    }

    // ---------------------------------------------------------------------
    // cKeyboardPopup_HandleInput
    // ---------------------------------------------------------------------

    /// `switch` values of event 42 (a PC key): the mapped keys, the F-key
    /// range, and unmapped values (default: typed characters).
    pub(crate) const OC930_PC_KEYS: [u32; 30] = [
        8, 0xd, 0x10, 0x14, 0x1b, 0x25, 0x27, 0x26, 0x28, 9, 0x70, 0x71, 0x72, 0x73, 0x74, 0x75,
        0x76, 0x77, 0x78, 0x79, 0, 0x7a, 0x30, 0x7f, 0x41, 0x41, 0x41, 0x41, 0x41, 0x41,
    ];

    pub(crate) fn oc930_input_fixture(c: &mut Cpu, seed: u32, calls: u32) {
        let mut r = oc930_machine(c, seed, 0x1cdb98, calls);
        let scn = seed % 44;
        let v = seed / 44;
        let key = r.next_u32() % 0x54;
        oc930_popup(c, &mut r, seed, key);
        let s = OC930_SELF;
        c.bus.write32(s + 0x68, r.next_u32() & 1);
        c.bus.write32(s + 0x6c, r.next_u32() & 1);
        // The event: a vtable with one slot per event code (offset 8 * code).
        c.bus.write32(OC930_EV + 8, OC930_EV_VT);
        let codes = [8u32, 19, 20, 17, 18, 5, 7, 6, 25, 27, 41, 42, 43];
        for &code in &codes {
            let delta = (r.next_u32() % 4) * 4;
            c.bus.write16(OC930_EV_VT + 8 * code, delta as u16);
            c.bus
                .write32(OC930_EV_VT + 8 * code + 4, OC930_EV_FAKE + 0x10 * code);
        }
        let mut res = [0u32; 64];
        let mut isonflag = 0;
        match scn {
            0 => res[8] = 1,
            1 => res[19] = 1,
            2 => res[20] = 1,
            3 => res[17] = 1,
            4 => res[18] = 1,
            5 => res[5] = 1,
            6..=9 => {
                // Help: the isOn flag (gp-0x1680) and the world's +0x84 word.
                res[7] = 1;
                isonflag = (scn - 6) & 1;
                c.bus.write32(OC930_WORLD + 0x84, (scn - 6) >> 1);
            }
            10 => res[6] = 1,
            11 => res[25] = 1,
            12 => res[27] = 1,
            13 => {}
            _ => {
                res[41] = 1;
                res[42] = OC930_PC_KEYS[(scn - 14) as usize];
                res[43] = [0x41u32, 0x60, 0x1f, 0x80, 0x7e, 0x2a][((v + scn) % 6) as usize];
            }
        }
        c.bus.write32(GAME_GP.wrapping_sub(0x1680), isonflag);
        for (i, w) in res.iter().enumerate() {
            c.bus.write32(OC930_EV_RES + 4 * i as u32, *w);
        }
        // Callee results: IsKeyEnabled by call number, HandleKeyChar, the
        // help popup object, the found key widget (before / after).
        for n in 0..4 {
            oc930_mail(c, FK_IS_KEY_ENABLED, n, (v >> n) & 1);
        }
        oc930_mail(c, FK_HANDLE_KEY_CHAR, 0, (v >> 1) & 1);
        oc930_mail(c, FK_HELP_CTOR, 0, OC930_POPUP);
        oc930_mail(c, FK_FIND_OBJECT, 0, if v % 2 == 0 { OC930_OBJ } else { 0 });
        oc930_mail(c, FK_FIND_OBJECT, 1, if v % 3 == 0 { 0 } else { OC930_OBJ });
        c.pc = 0x001c_db98;
        c.g[A0][0] = sx(s);
        c.g[A1][0] = sx(OC930_EV);
    }

    #[test]
    fn c_keyboard_popup_handle_input_paths() {
        oc930_paths(ee::s04::f_001cdb98__generated, 264, 25, &|c, seed| {
            oc930_input_fixture(c, seed, 0)
        });
    }

    // -- 0x001c7388 cFEPopupConfirm_LayoutOptions ----------------------

    // -- 0x001c7c20 cFEPopupConfirm_LayoutFrame ------------------------

    // -- 0x001c8a38 cFEPopupConfirm_ResetLayout ------------------------

    // -- 0x001c9cd0 cFEPopupConfirm_AdjustDrawLayer --------------------

    // Fixture layout (clear of the test allocator's DATA+0x40000..0x80000 arena
    // and of the fakes' call log at DATA+0x100000).
}
