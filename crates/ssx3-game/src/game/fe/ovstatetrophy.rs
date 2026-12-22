//! `src/fe/ovstatetrophy.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::call::call_ptr;
use crate::call::guest;

use crate::call::Frame;

use crate::guest::Addr;

use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[(
    0x0021_0bd8,
    ov_screen_read_private_message_set_message_text,
    "OVScreenReadPrivateMessage_SetMessageText",
)];

// ---------------------------------------------------------------------------
// Callees (address + the generated shard function, which dispatches through
// its override slot). Entries for calls that the generator emitted as
// `call_indirect` are kept for reference next to the `call_ptr` sites.

#[allow(dead_code)]
pub(crate) mod callee {}

// ---------------------------------------------------------------------------
// Keyboard popup.

// ---------------------------------------------------------------------------
// Race progress and game state.

// ---------------------------------------------------------------------------
// `OVScreenReadPrivateMessage_Update` (0x210d20): run the overlay update; if
// the net object is idle, close its popups and set the message flag; when the
// screen has content, read the pending message into it.

// ---------------------------------------------------------------------------
// cKeyboardPopup_SetText (0x00001cb418).

// ---------------------------------------------------------------------------
// cOVStateHUD1P_UpdateRaceProgress (0x20ed20)

pub(crate) mod progress {}

// ---------------------------------------------------------------------------
// RaceProgress_ProjectRider.

// ---------------------------------------------------------------------------
// RaceProgress_UpdateRider.

// ---------------------------------------------------------------------------
// Race progress reset.

// ---------------------------------------------------------------------------
// Keyboard popup.

// ---------------------------------------------------------------------------
// HUD.

// ---------------------------------------------------------------- OVScreenTrophy_OnWidgetAction

// ---------------------------------------------------------------- OVScreenReadPrivateMessage_TransitionIn

// ---------------------------------------------------------------- OVScreenReadPrivateMessage_SetMessageText

/// `void OVScreenReadPrivateMessage_SetMessageText(screen, name, a)`
/// (0x210bd8). Finds the screen's text widget (`screen+0x40`, UI hash
/// `0x4717f8`), and when it exists writes the message text into its
/// scroller: a string built from the name (`0x534fb8` / `0x534fc8` prefix,
/// the `0x4a2710` separator, and the name in `s2`), added with
/// `cUITextScroll_addAsciiString`. With `a == 0` the string uses the
/// shorter prefix pair. Finishes with `func_001A83D8` (the widget's
/// layout) on the widget's fields at +0xc4..+0xc8.
pub fn ov_screen_read_private_message_set_message_text(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 20;
        let frame = Frame::open(c, 0x80);
        frame.save(c, S0, 0x70);
        frame.save(c, S1, 0x60);
        frame.save(c, S2, 0x50);
        frame.save(c, S3, 0x40);
        frame.save(c, S4, 0x30);
        frame.save(c, S5, 0x20);
        frame.save_ra(c, 0x10);
        c.g[S0][0] = c.g[A0][0];
        c.g[A0][0] = 0x470000;
        c.g[S2][0] = c.g[A1][0];
        c.g[S1][0] = c.g[A2][0];
        c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x17f8));
        call_ptr(c, 0x0031_7670, 0x0021_0c10)?;
        c.g[A0][0] = Addr(text_set_s0(c).wrapping_add(0x40)).lw(c);
        c.g[A1][0] = c.g[V0][0];
        call_ptr(c, 0x0039_d860, 0x0021_0c1c)?;
        c.g[S0][0] = c.g[V0][0];
        let no_widget = c.g[S0][0] == 0;
        c.g[V0][0] = Addr(text_set_gp(c, 0x848)).lw(c);
        'done: {
            if no_widget {
                break 'done;
            }
            'text_block: {
                'with_pair: {
                    c.cycles += 8;
                    c.g[A1][0] = 0x7;
                    c.g[S5][0] = Addr(text_set_s0(c).wrapping_add(0xc8)).lhu(c);
                    c.g[A0][0] = Addr((c.g[V0][0] as u32).wrapping_add(0x78)).lw(c);
                    c.g[S3][0] = Addr(text_set_s0(c).wrapping_add(0xc4)).lhu(c);
                    c.g[S4][0] = Addr(text_set_s0(c).wrapping_add(0xc6)).lhu(c);
                    call_ptr(c, 0x0014_dd58, 0x0021_0c40)?;
                    let no_flag = c.g[S1][0] == 0;
                    c.g[A1][0] = 0x530000;
                    if no_flag {
                        break 'with_pair;
                    }
                    c.cycles += 19;
                    c.g[A1][0] = 0x530000;
                    c.g[A0][0] = c.g[SP][0];
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x4fb8));
                    call_ptr(c, 0x0031_82d8, 0x0021_0c58)?;
                    c.g[A1][0] = 0x4a0000;
                    c.g[A0][0] = c.g[SP][0];
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x2710));
                    call_ptr(c, 0x0031_8910, 0x0021_0c68)?;
                    c.g[A0][0] = c.g[SP][0];
                    c.g[A1][0] = c.g[S2][0];
                    call_ptr(c, 0x0031_8910, 0x0021_0c74)?;
                    c.g[A1][0] = Addr(c.g[SP][0] as u32).lw(c);
                    c.g[A0][0] = c.g[S0][0];
                    call_ptr(c, 0x003a_19f8, 0x0021_0c80)?;
                    c.g[A0][0] = c.g[SP][0];
                    c.g[A1][0] = 0x2;
                    call_ptr(c, 0x0031_8260, 0x0021_0c8c)?;
                    c.g[A0][0] = c.g[S0][0];
                    break 'text_block;
                }
                // Without the flag: the short prefix.
                c.cycles += 17;
                c.g[A0][0] = c.g[SP][0];
                c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x4fc8));
                call_ptr(c, 0x0031_82d8, 0x0021_0ca0)?;
                c.g[A1][0] = 0x4a0000;
                c.g[A0][0] = c.g[SP][0];
                c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x2710));
                call_ptr(c, 0x0031_8910, 0x0021_0cb0)?;
                c.g[A0][0] = c.g[SP][0];
                c.g[A1][0] = c.g[S2][0];
                call_ptr(c, 0x0031_8910, 0x0021_0cbc)?;
                c.g[A1][0] = Addr(c.g[SP][0] as u32).lw(c);
                c.g[A0][0] = c.g[S0][0];
                call_ptr(c, 0x003a_19f8, 0x0021_0cc8)?;
                c.g[A0][0] = c.g[SP][0];
                c.g[A1][0] = 0x2;
                call_ptr(c, 0x0031_8260, 0x0021_0cd4)?;
                c.g[A0][0] = c.g[S0][0];
            }
            // Layout of the widget from its fields.
            c.cycles += 8;
            c.g[A3][0] = c.g[S5][0];
            c.g[T0][0] = c.g[S3][0];
            c.g[T1][0] = c.g[S4][0];
            c.g[A1][0] = 0x1e;
            c.g[A2][0] = 0x8;
            c.g[T2][0] = 0;
            c.g[T3][0] = 0x1;
            call_ptr(c, 0x001a_83d8, 0x0021_0cf8)?;
        }
        c.cycles += 9;
        frame.restore(c, S0, 0x70);
        frame.restore(c, S1, 0x60);
        frame.restore(c, S2, 0x50);
        frame.restore(c, S3, 0x40);
        frame.restore(c, S4, 0x30);
        frame.restore(c, S5, 0x20);
        frame.restore_ra(c, 0x10);
        frame.close(c);
        Ok(())
    })
}

/// The widget event's screen (`s0` before the lookup) as an address.
pub(crate) fn text_set_s0(c: &Cpu) -> u32 {
    c.g[S0][0] as u32
}

/// `GP - off`.
pub(crate) fn text_set_gp(c: &Cpu, off: u32) -> u32 {
    (c.g[GP][0] as u32).wrapping_sub(off)
}

// ---------------------------------------------------------------- OVScreenReadPrivateMessage_OnWidgetAction

// ---------------------------------------------------------------- OVScreenProfileSavePDA_ctor

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::difftest::check;

    use crate::difftest::fill;

    use crate::difftest::DATA;
    use crate::difftest::GAME_GP;

    use ssx3_ee as ee;

    // ------------------------------------------------------------------
    // Race progress / game state.

    // ---- cAngerFX_Render (0x2d5048) ----

    // ---------------------------------------- cOVStateHUD1P_UpdateRaceProgress

    // RaceProgress_ProjectRider ------------------------------------------

    // RaceProgress_UpdateRider -------------------------------------------

    // -------------------------------------------------------- lobby pages

    #[test]
    fn ov_screen_read_private_message_set_message_text_matches() {
        check(
            ee::s05::f_00210bd8__generated,
            ov_screen_read_private_message_set_message_text,
            200,
            &|c, seed| {
                let mut r = crate::difftest::fakes::machine_rt(c, seed, 0x0021_0bd8, 3);
                let screen = DATA + 0x1000;
                c.g[A0][0] = sx(screen);
                c.g[A1][0] = sx(DATA + 0x1100);
                c.g[A2][0] = if seed % 3 == 0 { 0 } else { 1 };
                fill(c, &mut r, screen, 0x40);
                let widget = DATA + 0x1200;
                c.bus.write32(screen + 0x40, widget);
                fill(c, &mut r, widget, 0x40);
                c.bus.write32(DATA + 0x1100, 0x0043_4241);
                let world = DATA + 0x2000;
                c.bus.write32(GAME_GP.wrapping_sub(0x848), world);
                fill(c, &mut r, world, 0x40);
            },
        );
    }
}
