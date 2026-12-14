//! `src/fe/ovstatetrophy.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::call::call_ptr;
use crate::call::guest;

use crate::call::Frame;
use crate::events::deliver_event_here;
use crate::events::event_due;

use crate::guest::Addr;

use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[
    (
        0x0020_eda0,
        c_ov_state_hud1p_draw_progress_meter,
        "cOVStateHUD1P_DrawProgressMeter",
    ),
    (
        0x0020_fb40,
        c_ov_state_hud1_p_draw_progress_meter_mp,
        "cOVStateHUD1P_DrawProgressMeterMP",
    ),
    (
        0x0021_0bd8,
        ov_screen_read_private_message_set_message_text,
        "OVScreenReadPrivateMessage_SetMessageText",
    ),
];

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

/// `void cOVStateHUD1P::DrawProgressMeter(Rider* player)` (0x20eda0,
/// `src/fe/ovstatetrophy.cpp`, asm only in the reference): the race
/// progress meter of the 1P HUD.
///
/// Skipped when the HUD is hidden (`gp-0x990`), the meter is off
/// (`gp-0x994`), there is no player or no meter definition (`gp-0x9a0`).
/// Otherwise it asks the player for its racer slot (rider vtable +0x38),
/// slews each racer's displayed position (table 0x4c8bc8, six 0x18-byte
/// entries: +0x8 course distance, +0x10 shown position, +0x14 visible)
/// toward its distance (clamped to +-2000, stepped by the `.lit4` speeds
/// `gp-0x54ec`/`gp-0x54e8`), opens a sprite batch on the renderer
/// (`gp-0x854`, vtable at +0x10d8; GS packet pointer at +0xe84), draws the
/// percentage text (`sprintf("%d%%")` + `Font_DrawTextCentered` with the
/// HUD font at `gp-0x98c`), then the bar, every racer marker that falls in
/// the visible window (player distance -5000 .. +5000), the course markers
/// listed at `gp-0x998` (count at meter def +0x8), closes the batch and
/// remembers the player slot at `self+0x34`.
///
/// The body keeps the original's block structure (each block's cycle
/// charge, the scratch registers it leaves, the `.lit4` reads through
/// `gp`), with the calls through the call protocol and the loop back edges'
/// event checks through [`event_due`]/[`deliver_event_here`].
/// Slides the float register `r` (an x of the meter's layout, in the HUD's
/// virtual screen) with the race HUD's edge (`ui::hud_slide_x`): the meter
/// draws outside the HUD element system, so `HUD_GetElemPos` never sees it.
fn slide_meter_x(c: &mut Cpu, r: usize) {
    let x = f32::from_bits(c.f[r]);
    let y = crate::ui::hud_slide_x(c, x);
    if y != x {
        c.f[r] = y.to_bits();
    }
}

pub fn c_ov_state_hud1p_draw_progress_meter(c: &mut Cpu) {
    guest(c, |c| {
        'b_20faf8: {
            'b_20faf4: {
                c.cycles += 21;
                c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x1d0));
                c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x990));
                c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x170));
                c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x180));
                c.g[S1][0] = c.g[A0][0];
                c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x160));
                c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x150));
                c.sq(20, (c.g[SP][0] as u32).wrapping_add(0x140));
                c.sq(21, (c.g[SP][0] as u32).wrapping_add(0x130));
                c.sq(22, (c.g[SP][0] as u32).wrapping_add(0x120));
                c.sq(23, (c.g[SP][0] as u32).wrapping_add(0x110));
                c.sq(30, (c.g[SP][0] as u32).wrapping_add(0x100));
                c.sd((c.g[SP][0] as u32).wrapping_add(0xf0), c.g[RA][0]);
                c.swc1(26, (c.g[SP][0] as u32).wrapping_add(0x1c0));
                c.swc1(25, (c.g[SP][0] as u32).wrapping_add(0x1b8));
                c.swc1(24, (c.g[SP][0] as u32).wrapping_add(0x1b0));
                c.swc1(23, (c.g[SP][0] as u32).wrapping_add(0x1a8));
                c.swc1(22, (c.g[SP][0] as u32).wrapping_add(0x1a0));
                c.swc1(21, (c.g[SP][0] as u32).wrapping_add(0x198));
                let t = c.g[V0][0] != 0u64;
                c.swc1(20, (c.g[SP][0] as u32).wrapping_add(0x190));
                if t {
                    break 'b_20faf4;
                } else {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x994));
                    let t = c.g[V0][0] == 0u64;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x180));
                    if t {
                        break 'b_20faf8;
                    } else {
                        c.cycles += 2;
                        let t = c.g[A1][0] == 0u64;
                        c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x998));
                        if t {
                            break 'b_20faf8;
                        } else {
                            c.cycles += 3;
                            c.g[S7][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x9a0));
                            let t = c.g[S7][0] == 0u64;
                            c.sw((c.g[SP][0] as u32).wrapping_add(0xe0), c.g[V0][0]);
                            if t {
                                break 'b_20faf8;
                            } else {
                                c.cycles += 33;
                                c.g[V1][0] = c.lw((c.g[A1][0] as u32).wrapping_add(0x6c0));
                                c.g[S0][0] = 0x4c0000;
                                c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x6c0));
                                c.g[S5][0] = 0x4c0000;
                                c.g[A0][0] = c.lh((c.g[V1][0] as u32).wrapping_add(0x38));
                                c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x3c));
                                let t = c.g[V0][0] as u32;
                                c.g[A0][0] =
                                    sx((c.g[A1][0] as u32).wrapping_add(c.g[A0][0] as u32));
                                call_ptr(c, t, 0x0020ee34)?;
                                c.g[A0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                                c.g[S6][0] = c.g[V0][0];
                                c.g[V1][0] = 0x18;
                                c.g[V0][0] = 0x4d0000;
                                c.g[A1][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x84));
                                c.mult(0, 3, 22, 3);
                                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x7438));
                                c.g[AT][0] = 0xffffffffc4fa0000;
                                c.mtc1(1, 7);
                                c.g[A1][0] = c.lw((c.g[A1][0] as u32).wrapping_add(0xc));
                                c.g[FP][0] = sx((c.g[SP][0] as u32).wrapping_add(0xc0));
                                c.g[AT][0] = 0x44fa0000;
                                c.mtc1(1, 6);
                                c.g[A3][0] = 0x1;
                                c.sw((c.g[SP][0] as u32).wrapping_add(0xe4), c.g[A1][0]);
                                c.g[A0][0] =
                                    sx((c.g[V0][0] as u32).wrapping_add(c.g[V1][0] as u32));
                                c.g[V1][0] = c.g[A0][0];
                                c.lwc1(5, (c.g[GP][0] as u32).wrapping_sub(0x54ec));
                                c.lwc1(20, (c.g[V1][0] as u32).wrapping_add(0x8));
                                c.g[A2][0] = sx((c.g[V0][0] as u32).wrapping_add(0x10));
                                c.g[V1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0xe4));
                                c.g[A1][0] = 0u64;
                                c.lwc1(4, (c.g[A0][0] as u32).wrapping_add(0xc));
                                c.g[S3][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x78));
                                c.g[V1][0] = sx((c.g[V0][0] as u32).wrapping_add(0x14));
                                'l_20ee98: loop {
                                    'b_20eea4: {
                                        c.cycles += 3;
                                        c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x34));
                                        if c.g[V0][0] != c.g[S6][0] {
                                            c.sw(c.g[V1][0] as u32, 0u64);
                                            break 'b_20eea4;
                                        } else {
                                            break 'b_20eea4;
                                        }
                                    }
                                    'b_20ef30: {
                                        c.cycles += 3;
                                        c.g[V0][0] =
                                            ((c.g[A1][0] as i64) < (c.g[S3][0] as i64)) as u64;
                                        if c.g[V0][0] == 0u64 {
                                            c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1));
                                            break 'b_20ef30;
                                        } else {
                                            'b_20eeec: {
                                                'b_20eed4: {
                                                    c.cycles += 5;
                                                    c.lwc1(
                                                        0,
                                                        (c.g[V1][0] as u32).wrapping_sub(0x8),
                                                    );
                                                    c.sub_s(0, 0, 4);
                                                    c.c_lt_s(0, 7);
                                                    let t = !c.fcc();

                                                    if t {
                                                        break 'b_20eed4;
                                                    } else {
                                                        c.cycles += 4;
                                                        c.g[AT][0] = 0xffffffffc4fa0000;
                                                        c.mtc1(1, 0);
                                                        let t = true;
                                                        c.g[V0][0] = c.lw(c.g[V1][0] as u32);
                                                        if t {
                                                            break 'b_20eeec;
                                                        } else {
                                                            break 'b_20eed4;
                                                        }
                                                    }
                                                }
                                                c.cycles += 4;
                                                c.c_lt_s(6, 0);
                                                let t = !c.fcc();
                                                c.g[V0][0] = c.lw(c.g[V1][0] as u32);
                                                if t {
                                                    break 'b_20eeec;
                                                } else {
                                                    c.cycles += 2;
                                                    c.g[AT][0] = 0x44fa0000;
                                                    c.mtc1(1, 0);
                                                    break 'b_20eeec;
                                                }
                                            }
                                            'b_20ef28: {
                                                c.cycles += 2;
                                                if c.g[V0][0] == 0u64 {
                                                    c.swc1(0, c.g[A2][0] as u32);
                                                    break 'b_20ef28;
                                                } else {
                                                    'b_20ef24: {
                                                        'b_20ef14: {
                                                            c.cycles += 6;
                                                            c.lwc1(2, c.g[A2][0] as u32);
                                                            c.lwc1(
                                                                3,
                                                                (c.g[GP][0] as u32)
                                                                    .wrapping_sub(0x54e8),
                                                            );
                                                            c.sub_s(1, 0, 2);
                                                            c.c_lt_s(3, 1);
                                                            let t = !c.fcc();

                                                            if t {
                                                                break 'b_20ef14;
                                                            } else {
                                                                c.cycles += 2;
                                                                let t = true;
                                                                c.add_s(0, 2, 3);
                                                                if t {
                                                                    break 'b_20ef24;
                                                                } else {
                                                                    break 'b_20ef14;
                                                                }
                                                            }
                                                        }
                                                        c.cycles += 4;
                                                        c.c_lt_s(1, 5);
                                                        if c.fcc() {
                                                            c.sub_s(0, 2, 3);
                                                            break 'b_20ef24;
                                                        } else {
                                                            break 'b_20ef24;
                                                        }
                                                    }
                                                    c.cycles += 1;
                                                    c.swc1(0, c.g[A2][0] as u32);
                                                    break 'b_20ef28;
                                                }
                                            }
                                            c.cycles += 2;
                                            c.sw(c.g[V1][0] as u32, c.g[A3][0]);
                                            c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1));
                                            break 'b_20ef30;
                                        }
                                    }
                                    c.cycles += 4;
                                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x18));
                                    c.g[V0][0] = ((c.g[A1][0] as i64) < 6i64) as u64;
                                    let t = c.g[V0][0] != 0u64;
                                    c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_add(0x18));
                                    if t {
                                        if event_due(c) {
                                            deliver_event_here(c, 0x0020ee98);
                                        }
                                        continue 'l_20ee98;
                                    } else {
                                        c.cycles += 2;
                                        c.g[V0][0] = 0x3;
                                        c.g[V1][0] = 0xffffffffffffffff;
                                        'l_20ef48: loop {
                                            c.cycles += 7;
                                            c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x1));
                                            let t = c.g[V0][0] != c.g[V1][0];
                                            c.g[A0][0] = 0x80;
                                            if t {
                                                if event_due(c) {
                                                    deliver_event_here(c, 0x0020ef48);
                                                }
                                                continue 'l_20ef48;
                                            } else {
                                                c.cycles += 5;
                                                c.g[AT][0] = 0x3f800000;
                                                c.mtc1(1, 0);
                                                c.g[V1][0] = c.g[SP][0];
                                                c.g[A1][0] =
                                                    sx((c.g[SP][0] as u32).wrapping_add(0xc0));
                                                c.sw(
                                                    (c.g[V1][0] as u32).wrapping_add(0x10),
                                                    c.g[A0][0],
                                                );
                                                'l_20ef78: loop {
                                                    c.cycles += 8;
                                                    c.sw(
                                                        (c.g[V1][0] as u32).wrapping_add(0x14),
                                                        c.g[A0][0],
                                                    );
                                                    c.sw(
                                                        (c.g[V1][0] as u32).wrapping_add(0x18),
                                                        c.g[A0][0],
                                                    );
                                                    c.sw(
                                                        (c.g[V1][0] as u32).wrapping_add(0x1c),
                                                        c.g[A0][0],
                                                    );
                                                    c.swc1(
                                                        0,
                                                        (c.g[V1][0] as u32).wrapping_add(0x8),
                                                    );
                                                    c.g[V1][0] =
                                                        sx((c.g[V1][0] as u32).wrapping_add(0x30));
                                                    c.g[V0][0] = ((c.g[V1][0] as i64)
                                                        < (c.g[A1][0] as i64))
                                                        as u64;
                                                    if c.g[V0][0] != 0u64 {
                                                        c.sw(
                                                            (c.g[V1][0] as u32).wrapping_add(0x10),
                                                            c.g[A0][0],
                                                        );
                                                        if event_due(c) {
                                                            deliver_event_here(c, 0x0020ef78);
                                                        }
                                                        continue 'l_20ef78;
                                                    } else {
                                                        'b_20f114: {
                                                            c.cycles += 86;
                                                            c.g[A1][0] = c.lw((c.g[GP][0] as u32)
                                                                .wrapping_sub(0x854));
                                                            c.g[V0][0] = c.lw((c.g[A1][0] as u32)
                                                                .wrapping_add(0x10d8));
                                                            c.g[A0][0] = c.lh((c.g[V0][0] as u32)
                                                                .wrapping_add(0xf8));
                                                            c.g[V1][0] = c.lw((c.g[V0][0] as u32)
                                                                .wrapping_add(0xfc));
                                                            let t = c.g[V1][0] as u32;
                                                            c.g[A0][0] = sx((c.g[A1][0] as u32)
                                                                .wrapping_add(c.g[A0][0] as u32));
                                                            call_ptr(c, t, 0x0020efb0)?;
                                                            c.g[A0][0] = c.lw((c.g[GP][0] as u32)
                                                                .wrapping_sub(0x854));
                                                            c.g[T0][0] = 0xfffffffffe7f0000;
                                                            c.g[T0][0] = c.g[T0][0] | 0xffff;
                                                            c.g[T4][0] = 0x1000000;
                                                            c.g[V0][0] = c.lw((c.g[A0][0] as u32)
                                                                .wrapping_add(0xe84));
                                                            c.g[T1][0] = 0xffffffffffcf0000;
                                                            c.g[T1][0] = c.g[T1][0] | 0xffff;
                                                            c.g[T3][0] = 0xfffffffffff00000;
                                                            c.ldl(
                                                                5,
                                                                (c.g[V0][0] as u32)
                                                                    .wrapping_add(0x7),
                                                            );
                                                            c.ldr(5, c.g[V0][0] as u32);
                                                            c.ldl(
                                                                6,
                                                                (c.g[V0][0] as u32)
                                                                    .wrapping_add(0xf),
                                                            );
                                                            c.ldr(
                                                                6,
                                                                (c.g[V0][0] as u32)
                                                                    .wrapping_add(0x8),
                                                            );
                                                            c.g[A3][0] = c.lw((c.g[V0][0] as u32)
                                                                .wrapping_add(0x10));
                                                            c.sdl(
                                                                5,
                                                                (c.g[V0][0] as u32)
                                                                    .wrapping_add(0x1b),
                                                            );
                                                            c.sdr(
                                                                5,
                                                                (c.g[V0][0] as u32)
                                                                    .wrapping_add(0x14),
                                                            );
                                                            c.sdl(
                                                                6,
                                                                (c.g[V0][0] as u32)
                                                                    .wrapping_add(0x23),
                                                            );
                                                            c.sdr(
                                                                6,
                                                                (c.g[V0][0] as u32)
                                                                    .wrapping_add(0x1c),
                                                            );
                                                            c.sw(
                                                                (c.g[V0][0] as u32)
                                                                    .wrapping_add(0x24),
                                                                c.g[A3][0],
                                                            );
                                                            c.g[T3][0] = c.g[T3][0] | 0xfff;
                                                            c.g[T2][0] = 0x10000;
                                                            c.g[T5][0] = 0xffffffffffffff83;
                                                            c.g[V0][0] = c.lw((c.g[A0][0] as u32)
                                                                .wrapping_add(0xe84));
                                                            c.g[T2][0] = c.g[T2][0] | 0x4000;
                                                            c.g[A2][0] = c.lw((c.g[GP][0] as u32)
                                                                .wrapping_sub(0x854));
                                                            c.g[A1][0] = 0x500000;
                                                            c.g[V0][0] = sx((c.g[V0][0] as u32)
                                                                .wrapping_add(0x14));
                                                            c.g[A1][0] = sx((c.g[A1][0] as u32)
                                                                .wrapping_sub(0xe60));
                                                            c.sw(
                                                                (c.g[A0][0] as u32)
                                                                    .wrapping_add(0xe84),
                                                                c.g[V0][0],
                                                            );
                                                            c.g[V0][0] = 0x500000;
                                                            c.g[V1][0] = c.lw((c.g[A2][0] as u32)
                                                                .wrapping_add(0xe84));
                                                            c.g[T6][0] = sx((c.g[V0][0] as u32)
                                                                .wrapping_add(0x1420));
                                                            c.ldl(
                                                                4,
                                                                (c.g[T6][0] as u32)
                                                                    .wrapping_add(0x7),
                                                            );
                                                            c.ldr(4, c.g[T6][0] as u32);
                                                            c.ldl(
                                                                6,
                                                                (c.g[T6][0] as u32)
                                                                    .wrapping_add(0xf),
                                                            );
                                                            c.ldr(
                                                                6,
                                                                (c.g[T6][0] as u32)
                                                                    .wrapping_add(0x8),
                                                            );
                                                            c.g[A3][0] = c.lw((c.g[T6][0] as u32)
                                                                .wrapping_add(0x10));
                                                            c.sdl(
                                                                4,
                                                                (c.g[V1][0] as u32)
                                                                    .wrapping_add(0x7),
                                                            );
                                                            c.sdr(4, c.g[V1][0] as u32);
                                                            c.sdl(
                                                                6,
                                                                (c.g[V1][0] as u32)
                                                                    .wrapping_add(0xf),
                                                            );
                                                            c.sdr(
                                                                6,
                                                                (c.g[V1][0] as u32)
                                                                    .wrapping_add(0x8),
                                                            );
                                                            c.sw(
                                                                (c.g[V1][0] as u32)
                                                                    .wrapping_add(0x10),
                                                                c.g[A3][0],
                                                            );
                                                            c.g[A3][0] = c.lw((c.g[GP][0] as u32)
                                                                .wrapping_sub(0x854));
                                                            c.g[A0][0] = c.lw((c.g[A3][0] as u32)
                                                                .wrapping_add(0xe84));
                                                            c.g[V0][0] = c.lw((c.g[A0][0] as u32)
                                                                .wrapping_add(0x4));
                                                            c.g[V0][0] = c.g[V0][0] & c.g[T0][0];
                                                            c.g[V0][0] = c.g[V0][0] | c.g[T4][0];
                                                            c.sw(
                                                                (c.g[A0][0] as u32)
                                                                    .wrapping_add(0x4),
                                                                c.g[V0][0],
                                                            );
                                                            c.g[V1][0] = c.lw((c.g[A3][0] as u32)
                                                                .wrapping_add(0xe84));
                                                            c.g[V0][0] = c.lw((c.g[V1][0] as u32)
                                                                .wrapping_add(0x4));
                                                            c.g[V0][0] = c.g[V0][0] & c.g[T1][0];
                                                            c.sw(
                                                                (c.g[V1][0] as u32)
                                                                    .wrapping_add(0x4),
                                                                c.g[V0][0],
                                                            );
                                                            c.g[A0][0] = c.lw((c.g[A3][0] as u32)
                                                                .wrapping_add(0xe84));
                                                            c.g[V0][0] = c.lw((c.g[A0][0] as u32)
                                                                .wrapping_add(0x4));
                                                            c.g[V0][0] = c.g[V0][0] & c.g[T3][0];
                                                            c.g[V0][0] = c.g[V0][0] | c.g[T2][0];
                                                            c.sw(
                                                                (c.g[A0][0] as u32)
                                                                    .wrapping_add(0x4),
                                                                c.g[V0][0],
                                                            );
                                                            c.g[A2][0] = c.lw((c.g[A3][0] as u32)
                                                                .wrapping_add(0xe84));
                                                            c.g[V0][0] = c.lw((c.g[A2][0] as u32)
                                                                .wrapping_add(0x4));
                                                            c.g[V0][0] = c.g[V0][0] & c.g[T5][0];
                                                            c.g[V0][0] = c.g[V0][0] | 0x14;
                                                            c.sw(
                                                                (c.g[A2][0] as u32)
                                                                    .wrapping_add(0x4),
                                                                c.g[V0][0],
                                                            );
                                                            c.g[V1][0] = c.lw((c.g[A3][0] as u32)
                                                                .wrapping_add(0x10d8));
                                                            c.g[A0][0] = c.lh((c.g[V1][0] as u32)
                                                                .wrapping_add(0x110));
                                                            c.g[A2][0] = c.lw((c.g[V1][0] as u32)
                                                                .wrapping_add(0x114));
                                                            let t = c.g[A2][0] as u32;
                                                            c.g[A0][0] = sx((c.g[A3][0] as u32)
                                                                .wrapping_add(c.g[A0][0] as u32));
                                                            call_ptr(c, t, 0x0020f0b8)?;
                                                            c.g[V0][0] = 0x18;
                                                            c.lwc1(
                                                                0,
                                                                (c.g[GP][0] as u32)
                                                                    .wrapping_sub(0x54e4),
                                                            );
                                                            c.mult(0, 2, 22, 2);
                                                            c.g[A0][0] = 0x4d0000;
                                                            c.g[A0][0] = sx((c.g[A0][0] as u32)
                                                                .wrapping_sub(0x7438));
                                                            c.sub_s(25, 20, 0);
                                                            c.lwc1(
                                                                1,
                                                                (c.g[GP][0] as u32)
                                                                    .wrapping_sub(0x54e0),
                                                            );
                                                            c.lwc1(
                                                                2,
                                                                (c.g[S7][0] as u32)
                                                                    .wrapping_add(0x10),
                                                            );
                                                            c.g[V0][0] = sx((c.g[A0][0] as u32)
                                                                .wrapping_add(c.g[V0][0] as u32));
                                                            c.g[V1][0] = c.lw((c.g[GP][0] as u32)
                                                                .wrapping_add(0x1dc4));
                                                            c.lwc1(
                                                                0,
                                                                (c.g[V0][0] as u32)
                                                                    .wrapping_add(0x8),
                                                            );
                                                            c.div_s(26, 0, 2);
                                                            let t = c.g[V1][0] != 0u64;
                                                            c.add_s(24, 25, 1);
                                                            if t {
                                                                break 'b_20f114;
                                                            } else {
                                                                c.cycles += 9;
                                                                c.g[AT][0] = 0x3f800000;
                                                                c.mtc1(1, 0);
                                                                c.g[V0][0] = sx((c.g[S0][0]
                                                                    as u32)
                                                                    .wrapping_add(0x6868));
                                                                c.g[V1][0] = 0x1;
                                                                c.swc1(
                                                                    0,
                                                                    (c.g[V0][0] as u32)
                                                                        .wrapping_add(0xc),
                                                                );
                                                                c.sw(
                                                                    (c.g[GP][0] as u32)
                                                                        .wrapping_add(0x1dc4),
                                                                    c.g[V1][0],
                                                                );
                                                                c.swc1(
                                                                    0,
                                                                    (c.g[S0][0] as u32)
                                                                        .wrapping_add(0x6868),
                                                                );
                                                                c.swc1(
                                                                    0,
                                                                    (c.g[V0][0] as u32)
                                                                        .wrapping_add(0x4),
                                                                );
                                                                c.swc1(
                                                                    0,
                                                                    (c.g[V0][0] as u32)
                                                                        .wrapping_add(0x8),
                                                                );
                                                                break 'b_20f114;
                                                            }
                                                        }
                                                        'b_20f148: {
                                                            c.cycles += 3;
                                                            c.g[V0][0] = c.lw((c.g[GP][0] as u32)
                                                                .wrapping_add(0x1dc8));
                                                            let t = c.g[V0][0] != 0u64;
                                                            c.g[V0][0] = c.lw((c.g[GP][0] as u32)
                                                                .wrapping_add(0x1dd8));
                                                            if t {
                                                                break 'b_20f148;
                                                            } else {
                                                                c.cycles += 10;
                                                                c.g[V0][0] = sx((c.g[S5][0]
                                                                    as u32)
                                                                    .wrapping_add(0x6878));
                                                                c.g[AT][0] = 0x3f800000;
                                                                c.mtc1(1, 0);
                                                                c.sw(
                                                                    (c.g[V0][0] as u32)
                                                                        .wrapping_add(0xc),
                                                                    0u64,
                                                                );
                                                                c.g[V1][0] = 0x1;
                                                                c.swc1(
                                                                    0,
                                                                    (c.g[S5][0] as u32)
                                                                        .wrapping_add(0x6878),
                                                                );
                                                                c.sw(
                                                                    (c.g[GP][0] as u32)
                                                                        .wrapping_add(0x1dc8),
                                                                    c.g[V1][0],
                                                                );
                                                                c.sw(
                                                                    (c.g[V0][0] as u32)
                                                                        .wrapping_add(0x4),
                                                                    0u64,
                                                                );
                                                                c.sw(
                                                                    (c.g[V0][0] as u32)
                                                                        .wrapping_add(0x8),
                                                                    0u64,
                                                                );
                                                                c.g[V0][0] = c
                                                                    .lw((c.g[GP][0] as u32)
                                                                        .wrapping_add(0x1dd8));
                                                                break 'b_20f148;
                                                            }
                                                        }
                                                        'b_20f164: {
                                                            c.cycles += 2;
                                                            let t = c.g[V0][0] != 0u64;
                                                            c.g[V0][0] = 0x1;
                                                            if t {
                                                                break 'b_20f164;
                                                            } else {
                                                                c.cycles += 5;
                                                                c.g[AT][0] = 0x40000000;
                                                                c.mtc1(1, 0);
                                                                c.sw(
                                                                    (c.g[GP][0] as u32)
                                                                        .wrapping_add(0x1dd8),
                                                                    c.g[V0][0],
                                                                );
                                                                c.swc1(
                                                                    0,
                                                                    (c.g[GP][0] as u32)
                                                                        .wrapping_add(0x1dd4),
                                                                );
                                                                c.swc1(
                                                                    0,
                                                                    (c.g[GP][0] as u32)
                                                                        .wrapping_add(0x1dd0),
                                                                );
                                                                break 'b_20f164;
                                                            }
                                                        }
                                                        'b_20f3f0: {
                                                            c.cycles += 67;
                                                            c.g[AT][0] = 0x42c80000;
                                                            c.mtc1(1, 0);
                                                            c.g[V0][0] = 0x4d0000;
                                                            c.g[AT][0] = 0x3f000000;
                                                            c.mtc1(1, 1);
                                                            c.g[A1][0] = 0x4a0000;
                                                            c.mul_s(0, 26, 0);
                                                            c.g[A0][0] = c.g[FP][0];
                                                            c.g[A1][0] = sx((c.g[A1][0] as u32)
                                                                .wrapping_add(0x2690));
                                                            c.g[S4][0] = sx((c.g[V0][0] as u32)
                                                                .wrapping_sub(0x7368));
                                                            c.add_s(0, 0, 1);
                                                            c.cvt_w_s(1, 0);
                                                            c.mfc1(6, 1);
                                                            c.g[S2][0] = 0u64;
                                                            call_ptr(c, 0x00417828, 0x0020f1a0)?;
                                                            c.g[A0][0] = c.lw((c.g[GP][0] as u32)
                                                                .wrapping_sub(0x98c));
                                                            c.g[A3][0] = 0xfffffffffffffc1f;
                                                            c.lwc1(
                                                                2,
                                                                (c.g[GP][0] as u32)
                                                                    .wrapping_sub(0x54dc),
                                                            );
                                                            c.g[A1][0] = c.g[FP][0];
                                                            c.g[T0][0] = sx((c.g[S0][0] as u32)
                                                                .wrapping_add(0x6868));
                                                            c.ldl(
                                                                2,
                                                                (c.g[T0][0] as u32)
                                                                    .wrapping_add(0x7),
                                                            );
                                                            c.ldr(2, c.g[T0][0] as u32);
                                                            c.ldl(
                                                                3,
                                                                (c.g[T0][0] as u32)
                                                                    .wrapping_add(0xf),
                                                            );
                                                            c.ldr(
                                                                3,
                                                                (c.g[T0][0] as u32)
                                                                    .wrapping_add(0x8),
                                                            );
                                                            c.sdl(
                                                                2,
                                                                (c.g[A0][0] as u32)
                                                                    .wrapping_add(0x47),
                                                            );
                                                            c.sdr(
                                                                2,
                                                                (c.g[A0][0] as u32)
                                                                    .wrapping_add(0x40),
                                                            );
                                                            c.sdl(
                                                                3,
                                                                (c.g[A0][0] as u32)
                                                                    .wrapping_add(0x4f),
                                                            );
                                                            c.sdr(
                                                                3,
                                                                (c.g[A0][0] as u32)
                                                                    .wrapping_add(0x48),
                                                            );
                                                            c.g[V1][0] = c.lw((c.g[GP][0] as u32)
                                                                .wrapping_sub(0x98c));
                                                            c.lwc1(
                                                                0,
                                                                (c.g[V1][0] as u32)
                                                                    .wrapping_add(0x30),
                                                            );
                                                            c.lwc1(
                                                                1,
                                                                (c.g[V1][0] as u32)
                                                                    .wrapping_add(0x34),
                                                            );
                                                            c.mul_s(0, 0, 2);
                                                            c.mul_s(1, 1, 2);
                                                            c.swc1(
                                                                0,
                                                                (c.g[V1][0] as u32)
                                                                    .wrapping_add(0x38),
                                                            );
                                                            c.swc1(
                                                                1,
                                                                (c.g[V1][0] as u32)
                                                                    .wrapping_add(0x3c),
                                                            );
                                                            c.g[V0][0] = c.lw((c.g[GP][0] as u32)
                                                                .wrapping_sub(0x98c));
                                                            c.g[A2][0] = sx((c.g[S5][0] as u32)
                                                                .wrapping_add(0x6878));
                                                            c.ldl(
                                                                14,
                                                                (c.g[A2][0] as u32)
                                                                    .wrapping_add(0x7),
                                                            );
                                                            c.ldr(14, c.g[A2][0] as u32);
                                                            c.ldl(
                                                                3,
                                                                (c.g[A2][0] as u32)
                                                                    .wrapping_add(0xf),
                                                            );
                                                            c.ldr(
                                                                3,
                                                                (c.g[A2][0] as u32)
                                                                    .wrapping_add(0x8),
                                                            );
                                                            c.sdl(
                                                                14,
                                                                (c.g[V0][0] as u32)
                                                                    .wrapping_add(0x57),
                                                            );
                                                            c.sdr(
                                                                14,
                                                                (c.g[V0][0] as u32)
                                                                    .wrapping_add(0x50),
                                                            );
                                                            c.sdl(
                                                                3,
                                                                (c.g[V0][0] as u32)
                                                                    .wrapping_add(0x5f),
                                                            );
                                                            c.sdr(
                                                                3,
                                                                (c.g[V0][0] as u32)
                                                                    .wrapping_add(0x58),
                                                            );
                                                            c.g[V1][0] = c.lw((c.g[GP][0] as u32)
                                                                .wrapping_sub(0x98c));
                                                            c.ldl(
                                                                8,
                                                                (c.g[GP][0] as u32)
                                                                    .wrapping_add(0x1dd7),
                                                            );
                                                            c.ldr(
                                                                8,
                                                                (c.g[GP][0] as u32)
                                                                    .wrapping_add(0x1dd0),
                                                            );
                                                            c.sdl(
                                                                8,
                                                                (c.g[V1][0] as u32)
                                                                    .wrapping_add(0x2f),
                                                            );
                                                            c.sdr(
                                                                8,
                                                                (c.g[V1][0] as u32)
                                                                    .wrapping_add(0x28),
                                                            );
                                                            c.g[A2][0] = c.lw((c.g[GP][0] as u32)
                                                                .wrapping_sub(0x854));
                                                            c.g[A0][0] = c.lw((c.g[GP][0] as u32)
                                                                .wrapping_sub(0x98c));
                                                            c.g[V1][0] = c.lw((c.g[A2][0] as u32)
                                                                .wrapping_add(0xe84));
                                                            c.g[V0][0] = c.lw((c.g[V1][0] as u32)
                                                                .wrapping_add(0x8));
                                                            c.g[V0][0] = c.g[V0][0] & c.g[A3][0];
                                                            c.g[V0][0] = c.g[V0][0] | 0x140;
                                                            c.sw(
                                                                (c.g[V1][0] as u32)
                                                                    .wrapping_add(0x8),
                                                                c.g[V0][0],
                                                            );
                                                            c.lwc1(12, c.g[S1][0] as u32);
                                                            slide_meter_x(c, 12);
                                                            c.lwc1(
                                                                13,
                                                                (c.g[S1][0] as u32)
                                                                    .wrapping_add(0x4),
                                                            );
                                                            call_ptr(c, 0x00392908, 0x0020f254)?;
                                                            c.g[V0][0] = c.lw((c.g[GP][0] as u32)
                                                                .wrapping_sub(0x98c));
                                                            c.lwc1(
                                                                0,
                                                                (c.g[V0][0] as u32)
                                                                    .wrapping_add(0x30),
                                                            );
                                                            c.lwc1(
                                                                1,
                                                                (c.g[V0][0] as u32)
                                                                    .wrapping_add(0x34),
                                                            );
                                                            c.swc1(
                                                                0,
                                                                (c.g[V0][0] as u32)
                                                                    .wrapping_add(0x38),
                                                            );
                                                            c.swc1(
                                                                1,
                                                                (c.g[V0][0] as u32)
                                                                    .wrapping_add(0x3c),
                                                            );
                                                            let t = (c.g[S3][0] as i64) <= 0;
                                                            c.g[S0][0] = c.lw((c.g[S4][0] as u32)
                                                                .wrapping_add(0xc));
                                                            if t {
                                                                break 'b_20f3f0;
                                                            } else {
                                                                c.cycles += 6;
                                                                c.g[AT][0] = 0x3f800000;
                                                                c.mtc1(1, 20);
                                                                c.g[S5][0] = 0x4d0000;
                                                                c.g[S5][0] = sx((c.g[S5][0]
                                                                    as u32)
                                                                    .wrapping_sub(0x7438));
                                                                c.g[FP][0] = 0xfffffffffffffc1f;
                                                                c.g[V0][0] = 0x18;
                                                                'l_20f288: loop {
                                                                    'b_20f3e4: {
                                                                        'b_20f2b8: {
                                                                            c.cycles += 7;
                                                                            c.mult(0, 2, 18, 2);
                                                                            c.g[V1][0] =
                                                                                sx((c.g[S5][0]
                                                                                    as u32)
                                                                                    .wrapping_add(
                                                                                        c.g[V0][0]
                                                                                            as u32,
                                                                                    ));
                                                                            c.lwc1(
                                                                                1,
                                                                                (c.g[V1][0] as u32)
                                                                                    .wrapping_add(
                                                                                        0x8,
                                                                                    ),
                                                                            );
                                                                            c.c_le_s(25, 1);
                                                                            let t = !c.fcc();
                                                                            c.g[A1][0] = 0x4d0000;
                                                                            if t {
                                                                                break 'b_20f2b8;
                                                                            } else {
                                                                                c.cycles += 4;
                                                                                c.c_le_s(1, 24);
                                                                                if c.fcc() {
                                                                                    c.g[S2][0] = sx((c.g[S2][0] as u32).wrapping_add(0x1));
                                                                                    break 'b_20f3e4;
                                                                                } else {
                                                                                    c.cycles += 1;
                                                                                    c.g[A1][0] =
                                                                                        0x4d0000;
                                                                                    break 'b_20f2b8;
                                                                                }
                                                                            }
                                                                        }
                                                                        'b_20f30c: {
                                                                            c.cycles += 18;
                                                                            c.lwc1(
                                                                                4,
                                                                                (c.g[GP][0] as u32)
                                                                                    .wrapping_sub(
                                                                                        0x54d8,
                                                                                    ),
                                                                            );
                                                                            c.g[A1][0] =
                                                                                sx((c.g[A1][0]
                                                                                    as u32)
                                                                                    .wrapping_sub(
                                                                                        0x7428,
                                                                                    ));
                                                                            c.c_lt_s(24, 1);
                                                                            c.g[V0][0] =
                                                                                sx((c.g[V0][0]
                                                                                    as u32)
                                                                                    .wrapping_add(
                                                                                        c.g[A1][0]
                                                                                            as u32,
                                                                                    ));
                                                                            c.lwc1(
                                                                                5,
                                                                                (c.g[S0][0] as u32)
                                                                                    .wrapping_add(
                                                                                        0x18,
                                                                                    ),
                                                                            );
                                                                            c.lwc1(
                                                                                0,
                                                                                c.g[V0][0] as u32,
                                                                            );
                                                                            c.lwc1(
                                                                                3,
                                                                                (c.g[S1][0] as u32)
                                                                                    .wrapping_add(
                                                                                        0x10,
                                                                                    ),
                                                                            );
                                                                            slide_meter_x(c, 3);
                                                                            c.mov_s(8, 5);
                                                                            c.neg_s(0, 0);
                                                                            c.lwc1(
                                                                                2,
                                                                                (c.g[S4][0] as u32)
                                                                                    .wrapping_add(
                                                                                        0x4,
                                                                                    ),
                                                                            );
                                                                            c.g[AT][0] = 0x3f000000;
                                                                            c.mtc1(1, 1);
                                                                            c.lwc1(
                                                                                7,
                                                                                (c.g[S0][0] as u32)
                                                                                    .wrapping_add(
                                                                                        0xc,
                                                                                    ),
                                                                            );
                                                                            c.mul_s(0, 0, 4);
                                                                            c.lwc1(
                                                                                6,
                                                                                (c.g[S1][0] as u32)
                                                                                    .wrapping_add(
                                                                                        0xc,
                                                                                    ),
                                                                            );
                                                                            c.mul_s(2, 2, 1);
                                                                            let t = !c.fcc();
                                                                            c.add_s(4, 3, 0);
                                                                            if t {
                                                                                break 'b_20f30c;
                                                                            } else {
                                                                                c.cycles += 3;
                                                                                c.mov_s(5, 7);
                                                                                c.lwc1(6, (c.g[S1][0] as u32).wrapping_add(0x8));
                                                                                c.mov_s(7, 8);
                                                                                break 'b_20f30c;
                                                                            }
                                                                        }
                                                                        c.cycles += 54;
                                                                        c.lwc1(
                                                                            0,
                                                                            (c.g[S0][0] as u32)
                                                                                .wrapping_add(0x10),
                                                                        );
                                                                        c.sub_s(3, 4, 2);
                                                                        c.swc1(
                                                                            5,
                                                                            (c.g[SP][0] as u32)
                                                                                .wrapping_add(0x4),
                                                                        );
                                                                        c.add_s(4, 4, 2);
                                                                        c.swc1(
                                                                            0,
                                                                            c.g[SP][0] as u32,
                                                                        );
                                                                        c.g[A1][0] = 0x4;
                                                                        c.g[A2][0] = c.g[SP][0];
                                                                        c.g[A3][0] = 0u64;
                                                                        c.lwc1(
                                                                            1,
                                                                            (c.g[S0][0] as u32)
                                                                                .wrapping_add(0x14),
                                                                        );
                                                                        c.lwc1(
                                                                            2,
                                                                            (c.g[S4][0] as u32)
                                                                                .wrapping_add(0x8),
                                                                        );
                                                                        c.swc1(
                                                                            5,
                                                                            (c.g[SP][0] as u32)
                                                                                .wrapping_add(0x34),
                                                                        );
                                                                        c.swc1(
                                                                            1,
                                                                            (c.g[SP][0] as u32)
                                                                                .wrapping_add(0x30),
                                                                        );
                                                                        c.add_s(2, 6, 2);
                                                                        c.lwc1(
                                                                            0,
                                                                            (c.g[S0][0] as u32)
                                                                                .wrapping_add(0x10),
                                                                        );
                                                                        c.swc1(
                                                                            7,
                                                                            (c.g[SP][0] as u32)
                                                                                .wrapping_add(0x64),
                                                                        );
                                                                        c.swc1(
                                                                            0,
                                                                            (c.g[SP][0] as u32)
                                                                                .wrapping_add(0x60),
                                                                        );
                                                                        c.lwc1(
                                                                            1,
                                                                            (c.g[S0][0] as u32)
                                                                                .wrapping_add(0x14),
                                                                        );
                                                                        c.swc1(
                                                                            3,
                                                                            (c.g[SP][0] as u32)
                                                                                .wrapping_add(0xd0),
                                                                        );
                                                                        c.sw(
                                                                            (c.g[SP][0] as u32)
                                                                                .wrapping_add(0xd8),
                                                                            0u64,
                                                                        );
                                                                        c.swc1(
                                                                            6,
                                                                            (c.g[SP][0] as u32)
                                                                                .wrapping_add(0xd4),
                                                                        );
                                                                        c.swc1(
                                                                            20,
                                                                            (c.g[SP][0] as u32)
                                                                                .wrapping_add(0xdc),
                                                                        );
                                                                        c.swc1(
                                                                            1,
                                                                            (c.g[SP][0] as u32)
                                                                                .wrapping_add(0x90),
                                                                        );
                                                                        c.lq(
                                                                            4,
                                                                            (c.g[SP][0] as u32)
                                                                                .wrapping_add(0xd0),
                                                                        );
                                                                        c.swc1(
                                                                            4,
                                                                            (c.g[SP][0] as u32)
                                                                                .wrapping_add(0xd0),
                                                                        );
                                                                        c.sw(
                                                                            (c.g[SP][0] as u32)
                                                                                .wrapping_add(0xd8),
                                                                            0u64,
                                                                        );
                                                                        c.swc1(
                                                                            7,
                                                                            (c.g[SP][0] as u32)
                                                                                .wrapping_add(0x94),
                                                                        );
                                                                        c.lq(
                                                                            3,
                                                                            (c.g[SP][0] as u32)
                                                                                .wrapping_add(0xd0),
                                                                        );
                                                                        c.swc1(
                                                                            3,
                                                                            (c.g[SP][0] as u32)
                                                                                .wrapping_add(0xd0),
                                                                        );
                                                                        c.swc1(
                                                                            2,
                                                                            (c.g[SP][0] as u32)
                                                                                .wrapping_add(0xd4),
                                                                        );
                                                                        c.sw(
                                                                            (c.g[SP][0] as u32)
                                                                                .wrapping_add(0xd8),
                                                                            0u64,
                                                                        );
                                                                        c.sq(
                                                                            3,
                                                                            (c.g[SP][0] as u32)
                                                                                .wrapping_add(0x50),
                                                                        );
                                                                        c.lq(
                                                                            2,
                                                                            (c.g[SP][0] as u32)
                                                                                .wrapping_add(0xd0),
                                                                        );
                                                                        c.swc1(
                                                                            4,
                                                                            (c.g[SP][0] as u32)
                                                                                .wrapping_add(0xd0),
                                                                        );
                                                                        c.sq(
                                                                            2,
                                                                            (c.g[SP][0] as u32)
                                                                                .wrapping_add(0x80),
                                                                        );
                                                                        c.sq(
                                                                            4,
                                                                            (c.g[SP][0] as u32)
                                                                                .wrapping_add(0x20),
                                                                        );
                                                                        c.sw(
                                                                            (c.g[SP][0] as u32)
                                                                                .wrapping_add(0xd8),
                                                                            0u64,
                                                                        );
                                                                        c.lq(
                                                                            2,
                                                                            (c.g[SP][0] as u32)
                                                                                .wrapping_add(0xd0),
                                                                        );
                                                                        c.g[T0][0] = c.lw((c.g[GP]
                                                                            [0]
                                                                            as u32)
                                                                            .wrapping_sub(0x854));
                                                                        c.sq(
                                                                            2,
                                                                            (c.g[SP][0] as u32)
                                                                                .wrapping_add(0xb0),
                                                                        );
                                                                        c.g[A0][0] = c.lw((c.g[T0]
                                                                            [0]
                                                                            as u32)
                                                                            .wrapping_add(0xe84));
                                                                        c.g[V0][0] = c
                                                                            .lw((c.g[A0][0]
                                                                                as u32)
                                                                                .wrapping_add(0x8));
                                                                        c.g[V0][0] =
                                                                            c.g[V0][0] & c.g[FP][0];
                                                                        c.g[V0][0] =
                                                                            c.g[V0][0] | 0x140;
                                                                        c.sw(
                                                                            (c.g[A0][0] as u32)
                                                                                .wrapping_add(0x8),
                                                                            c.g[V0][0],
                                                                        );
                                                                        c.g[V1][0] = c.lw((c.g[T0]
                                                                            [0]
                                                                            as u32)
                                                                            .wrapping_add(0xe84));
                                                                        c.g[V0][0] =
                                                                            c.lw(c.g[S0][0] as u32);
                                                                        c.sh(
                                                                            (c.g[V1][0] as u32)
                                                                                .wrapping_add(0x10),
                                                                            c.g[V0][0],
                                                                        );
                                                                        c.g[T0][0] = c.lw((c.g[GP]
                                                                            [0]
                                                                            as u32)
                                                                            .wrapping_sub(0x854));
                                                                        c.g[V0][0] = c.lw((c.g[T0]
                                                                            [0]
                                                                            as u32)
                                                                            .wrapping_add(0x10d8));
                                                                        c.g[A0][0] = c.lh((c.g[V0]
                                                                            [0]
                                                                            as u32)
                                                                            .wrapping_add(0x238));
                                                                        c.g[V1][0] = c.lw((c.g[V0]
                                                                            [0]
                                                                            as u32)
                                                                            .wrapping_add(0x23c));
                                                                        let t = c.g[V1][0] as u32;
                                                                        c.g[A0][0] =
                                                                            sx((c.g[T0][0] as u32)
                                                                                .wrapping_add(
                                                                                    c.g[A0][0]
                                                                                        as u32,
                                                                                ));
                                                                        call_ptr(c, t, 0x0020f3e0)?;
                                                                        c.g[S2][0] =
                                                                            sx((c.g[S2][0] as u32)
                                                                                .wrapping_add(0x1));
                                                                        break 'b_20f3e4;
                                                                    }
                                                                    c.cycles += 3;
                                                                    c.g[V0][0] = ((c.g[S2][0]
                                                                        as i64)
                                                                        < (c.g[S3][0] as i64))
                                                                        as u64;
                                                                    let t = c.g[V0][0] != 0u64;
                                                                    c.g[V0][0] = 0x18;
                                                                    if t {
                                                                        if event_due(c) {
                                                                            deliver_event_here(
                                                                                c, 0x0020f288,
                                                                            );
                                                                        }
                                                                        continue 'l_20f288;
                                                                    } else {
                                                                        break 'b_20f3f0;
                                                                    }
                                                                }
                                                            }
                                                        }
                                                        'b_20f420: {
                                                            c.cycles += 8;
                                                            c.lwc1(
                                                                0,
                                                                (c.g[S7][0] as u32)
                                                                    .wrapping_add(0x10),
                                                            );
                                                            c.g[A2][0] = 0x4d0000;
                                                            c.g[V0][0] = sx((c.g[A2][0] as u32)
                                                                .wrapping_sub(0x73a8));
                                                            c.lwc1(
                                                                21,
                                                                (c.g[S1][0] as u32)
                                                                    .wrapping_add(0x18),
                                                            );
                                                            c.c_lt_s(0, 24);
                                                            c.g[T2][0] = c.lw((c.g[V0][0] as u32)
                                                                .wrapping_add(0xc));
                                                            let t = !c.fcc();
                                                            c.lwc1(
                                                                22,
                                                                (c.g[S1][0] as u32)
                                                                    .wrapping_add(0x14),
                                                            );
                                                            if t {
                                                                break 'b_20f420;
                                                            } else {
                                                                c.cycles += 4;
                                                                c.sub_s(0, 24, 0);
                                                                c.lwc1(
                                                                    1,
                                                                    (c.g[S1][0] as u32)
                                                                        .wrapping_add(0x1c),
                                                                );
                                                                c.mul_s(0, 0, 1);
                                                                c.add_s(22, 22, 0);
                                                                break 'b_20f420;
                                                            }
                                                        }
                                                        'b_20f444: {
                                                            c.cycles += 5;
                                                            c.mtc1(0, 23);
                                                            c.c_lt_s(25, 23);
                                                            if !c.fcc() {
                                                                c.lwc1(
                                                                    0,
                                                                    (c.g[T2][0] as u32)
                                                                        .wrapping_add(0x10),
                                                                );
                                                                break 'b_20f444;
                                                            } else {
                                                                c.cycles += 4;
                                                                c.lwc1(
                                                                    0,
                                                                    (c.g[S1][0] as u32)
                                                                        .wrapping_add(0x1c),
                                                                );
                                                                c.mul_s(0, 25, 0);
                                                                c.add_s(21, 21, 0);
                                                                c.lwc1(
                                                                    0,
                                                                    (c.g[T2][0] as u32)
                                                                        .wrapping_add(0x10),
                                                                );
                                                                break 'b_20f444;
                                                            }
                                                        }
                                                        c.cycles += 83;
                                                        c.g[T1][0] = 0xfffffffffffffc1f;
                                                        c.lwc1(
                                                            2,
                                                            (c.g[S1][0] as u32).wrapping_add(0x10),
                                                        );
                                                        slide_meter_x(c, 2);
                                                        c.g[A1][0] = 0x4;
                                                        c.swc1(0, c.g[SP][0] as u32);
                                                        c.g[A2][0] = c.g[SP][0];
                                                        c.lwc1(
                                                            1,
                                                            (c.g[GP][0] as u32)
                                                                .wrapping_sub(0x54d4),
                                                        );
                                                        c.g[A3][0] = 0u64;
                                                        c.lwc1(
                                                            0,
                                                            (c.g[T2][0] as u32).wrapping_add(0xc),
                                                        );
                                                        c.sub_s(3, 2, 1);
                                                        c.g[AT][0] = 0x3f800000;
                                                        c.mtc1(1, 20);
                                                        c.swc1(
                                                            0,
                                                            (c.g[SP][0] as u32).wrapping_add(0x4),
                                                        );
                                                        c.add_s(2, 2, 1);
                                                        c.lwc1(
                                                            0,
                                                            (c.g[T2][0] as u32).wrapping_add(0x14),
                                                        );
                                                        c.swc1(
                                                            0,
                                                            (c.g[SP][0] as u32).wrapping_add(0x30),
                                                        );
                                                        c.lwc1(
                                                            1,
                                                            (c.g[T2][0] as u32).wrapping_add(0xc),
                                                        );
                                                        c.swc1(
                                                            1,
                                                            (c.g[SP][0] as u32).wrapping_add(0x34),
                                                        );
                                                        c.lwc1(
                                                            0,
                                                            (c.g[T2][0] as u32).wrapping_add(0x10),
                                                        );
                                                        c.swc1(
                                                            0,
                                                            (c.g[SP][0] as u32).wrapping_add(0x60),
                                                        );
                                                        c.lwc1(
                                                            1,
                                                            (c.g[T2][0] as u32).wrapping_add(0x18),
                                                        );
                                                        c.swc1(
                                                            1,
                                                            (c.g[SP][0] as u32).wrapping_add(0x64),
                                                        );
                                                        c.lwc1(
                                                            0,
                                                            (c.g[T2][0] as u32).wrapping_add(0x14),
                                                        );
                                                        c.swc1(
                                                            0,
                                                            (c.g[SP][0] as u32).wrapping_add(0x90),
                                                        );
                                                        c.lwc1(
                                                            1,
                                                            (c.g[T2][0] as u32).wrapping_add(0x18),
                                                        );
                                                        c.swc1(
                                                            3,
                                                            (c.g[SP][0] as u32).wrapping_add(0xd0),
                                                        );
                                                        c.swc1(
                                                            21,
                                                            (c.g[SP][0] as u32).wrapping_add(0xd4),
                                                        );
                                                        c.swc1(
                                                            23,
                                                            (c.g[SP][0] as u32).wrapping_add(0xd8),
                                                        );
                                                        c.swc1(
                                                            20,
                                                            (c.g[SP][0] as u32).wrapping_add(0xdc),
                                                        );
                                                        c.swc1(
                                                            1,
                                                            (c.g[SP][0] as u32).wrapping_add(0x94),
                                                        );
                                                        c.lq(
                                                            2,
                                                            (c.g[SP][0] as u32).wrapping_add(0xd0),
                                                        );
                                                        c.swc1(
                                                            2,
                                                            (c.g[SP][0] as u32).wrapping_add(0xd0),
                                                        );
                                                        c.sq(
                                                            2,
                                                            (c.g[SP][0] as u32).wrapping_add(0x20),
                                                        );
                                                        c.lq(
                                                            3,
                                                            (c.g[SP][0] as u32).wrapping_add(0xd0),
                                                        );
                                                        c.swc1(
                                                            3,
                                                            (c.g[SP][0] as u32).wrapping_add(0xd0),
                                                        );
                                                        c.swc1(
                                                            22,
                                                            (c.g[SP][0] as u32).wrapping_add(0xd4),
                                                        );
                                                        c.sq(
                                                            3,
                                                            (c.g[SP][0] as u32).wrapping_add(0x50),
                                                        );
                                                        c.lq(
                                                            2,
                                                            (c.g[SP][0] as u32).wrapping_add(0xd0),
                                                        );
                                                        c.sq(
                                                            2,
                                                            (c.g[SP][0] as u32).wrapping_add(0x80),
                                                        );
                                                        c.swc1(
                                                            2,
                                                            (c.g[SP][0] as u32).wrapping_add(0xd0),
                                                        );
                                                        c.g[T0][0] = c
                                                            .lw((c.g[GP][0] as u32)
                                                                .wrapping_sub(0x854));
                                                        c.lq(
                                                            2,
                                                            (c.g[SP][0] as u32).wrapping_add(0xd0),
                                                        );
                                                        c.sq(
                                                            2,
                                                            (c.g[SP][0] as u32).wrapping_add(0xb0),
                                                        );
                                                        c.g[A0][0] = c
                                                            .lw((c.g[T0][0] as u32)
                                                                .wrapping_add(0xe84));
                                                        c.g[V0][0] = c
                                                            .lw((c.g[A0][0] as u32)
                                                                .wrapping_add(0x8));
                                                        c.g[V0][0] = c.g[V0][0] & c.g[T1][0];
                                                        c.g[V0][0] = c.g[V0][0] | 0x120;
                                                        c.sw(
                                                            (c.g[A0][0] as u32).wrapping_add(0x8),
                                                            c.g[V0][0],
                                                        );
                                                        c.g[V0][0] = c
                                                            .lw((c.g[T0][0] as u32)
                                                                .wrapping_add(0xe84));
                                                        c.g[V1][0] = c.lw(c.g[T2][0] as u32);
                                                        c.sh(
                                                            (c.g[V0][0] as u32).wrapping_add(0x10),
                                                            c.g[V1][0],
                                                        );
                                                        c.g[T0][0] = c
                                                            .lw((c.g[GP][0] as u32)
                                                                .wrapping_sub(0x854));
                                                        c.g[V0][0] = c.lw((c.g[T0][0] as u32)
                                                            .wrapping_add(0x10d8));
                                                        c.g[A0][0] = c
                                                            .lh((c.g[V0][0] as u32)
                                                                .wrapping_add(0x238));
                                                        c.g[V1][0] = c
                                                            .lw((c.g[V0][0] as u32)
                                                                .wrapping_add(0x23c));
                                                        let t = c.g[V1][0] as u32;
                                                        c.g[A0][0] = sx((c.g[T0][0] as u32)
                                                            .wrapping_add(c.g[A0][0] as u32));
                                                        call_ptr(c, t, 0x0020f524)?;
                                                        c.lwc1(
                                                            2,
                                                            (c.g[S1][0] as u32).wrapping_add(0x10),
                                                        );
                                                        slide_meter_x(c, 2);
                                                        c.sub_s(1, 22, 21);
                                                        c.lwc1(
                                                            0,
                                                            (c.g[GP][0] as u32)
                                                                .wrapping_sub(0x54d0),
                                                        );
                                                        c.g[A2][0] = 0x80;
                                                        c.swc1(
                                                            21,
                                                            (c.g[SP][0] as u32).wrapping_add(0xd4),
                                                        );
                                                        c.g[A1][0] =
                                                            sx((c.g[SP][0] as u32)
                                                                .wrapping_add(0xc0));
                                                        c.sub_s(3, 2, 0);
                                                        c.swc1(
                                                            23,
                                                            (c.g[SP][0] as u32).wrapping_add(0xd8),
                                                        );
                                                        c.swc1(
                                                            20,
                                                            (c.g[SP][0] as u32).wrapping_add(0xdc),
                                                        );
                                                        c.add_s(2, 2, 0);
                                                        c.mul_s(1, 1, 26);
                                                        c.g[A0][0] = c.g[SP][0];
                                                        c.swc1(
                                                            3,
                                                            (c.g[SP][0] as u32).wrapping_add(0xd0),
                                                        );
                                                        c.lq(
                                                            3,
                                                            (c.g[SP][0] as u32).wrapping_add(0xd0),
                                                        );
                                                        c.add_s(1, 21, 1);
                                                        c.swc1(
                                                            2,
                                                            (c.g[SP][0] as u32).wrapping_add(0xd0),
                                                        );
                                                        c.sq(
                                                            3,
                                                            (c.g[SP][0] as u32).wrapping_add(0x20),
                                                        );
                                                        c.lq(
                                                            2,
                                                            (c.g[SP][0] as u32).wrapping_add(0xd0),
                                                        );
                                                        c.swc1(
                                                            3,
                                                            (c.g[SP][0] as u32).wrapping_add(0xd0),
                                                        );
                                                        c.swc1(
                                                            1,
                                                            (c.g[SP][0] as u32).wrapping_add(0xd4),
                                                        );
                                                        c.sq(
                                                            2,
                                                            (c.g[SP][0] as u32).wrapping_add(0x50),
                                                        );
                                                        c.lq(
                                                            3,
                                                            (c.g[SP][0] as u32).wrapping_add(0xd0),
                                                        );
                                                        c.swc1(
                                                            2,
                                                            (c.g[SP][0] as u32).wrapping_add(0xd0),
                                                        );
                                                        c.sq(
                                                            3,
                                                            (c.g[SP][0] as u32).wrapping_add(0x80),
                                                        );
                                                        c.lq(
                                                            2,
                                                            (c.g[SP][0] as u32).wrapping_add(0xd0),
                                                        );
                                                        c.sq(
                                                            2,
                                                            (c.g[SP][0] as u32).wrapping_add(0xb0),
                                                        );
                                                        c.sw(
                                                            (c.g[A0][0] as u32).wrapping_add(0x10),
                                                            c.g[A2][0],
                                                        );
                                                        'l_20f590: loop {
                                                            c.cycles += 7;
                                                            c.sw(
                                                                (c.g[A0][0] as u32)
                                                                    .wrapping_add(0x14),
                                                                0u64,
                                                            );
                                                            c.sw(
                                                                (c.g[A0][0] as u32)
                                                                    .wrapping_add(0x18),
                                                                0u64,
                                                            );
                                                            c.g[A0][0] = sx((c.g[A0][0] as u32)
                                                                .wrapping_add(0x30));
                                                            c.g[V0][0] = ((c.g[A0][0] as i64)
                                                                < (c.g[A1][0] as i64))
                                                                as u64;
                                                            if c.g[V0][0] != 0u64 {
                                                                c.sw(
                                                                    (c.g[A0][0] as u32)
                                                                        .wrapping_add(0x10),
                                                                    c.g[A2][0],
                                                                );
                                                                if event_due(c) {
                                                                    deliver_event_here(
                                                                        c, 0x0020f590,
                                                                    );
                                                                }
                                                                continue 'l_20f590;
                                                            } else {
                                                                c.cycles += 23;
                                                                c.g[T0][0] = c
                                                                    .lw((c.g[GP][0] as u32)
                                                                        .wrapping_sub(0x854));
                                                                c.g[V1][0] = 0xfffffffffffffc1f;
                                                                c.g[T1][0] = 0xffffffffffffffff;
                                                                c.g[A1][0] = 0x4;
                                                                c.g[A0][0] = c
                                                                    .lw((c.g[T0][0] as u32)
                                                                        .wrapping_add(0xe84));
                                                                c.g[A2][0] = c.g[SP][0];
                                                                c.g[A3][0] = 0u64;
                                                                c.g[V0][0] = c
                                                                    .lw((c.g[A0][0] as u32)
                                                                        .wrapping_add(0x8));
                                                                c.g[V0][0] =
                                                                    c.g[V0][0] & c.g[V1][0];
                                                                c.g[V0][0] = c.g[V0][0] | 0x140;
                                                                c.sw(
                                                                    (c.g[A0][0] as u32)
                                                                        .wrapping_add(0x8),
                                                                    c.g[V0][0],
                                                                );
                                                                c.g[V1][0] = c
                                                                    .lw((c.g[T0][0] as u32)
                                                                        .wrapping_add(0xe84));
                                                                c.sh(
                                                                    (c.g[V1][0] as u32)
                                                                        .wrapping_add(0x10),
                                                                    c.g[T1][0],
                                                                );
                                                                c.g[T0][0] = c
                                                                    .lw((c.g[GP][0] as u32)
                                                                        .wrapping_sub(0x854));
                                                                c.g[V0][0] = c
                                                                    .lw((c.g[T0][0] as u32)
                                                                        .wrapping_add(0x10d8));
                                                                c.g[A0][0] = c
                                                                    .lh((c.g[V0][0] as u32)
                                                                        .wrapping_add(0x238));
                                                                c.g[V1][0] = c
                                                                    .lw((c.g[V0][0] as u32)
                                                                        .wrapping_add(0x23c));
                                                                let t = c.g[V1][0] as u32;
                                                                c.g[A0][0] = sx((c.g[T0][0]
                                                                    as u32)
                                                                    .wrapping_add(
                                                                        c.g[A0][0] as u32,
                                                                    ));
                                                                call_ptr(c, t, 0x0020f5f8)?;
                                                                c.g[A0][0] = 0x80;
                                                                c.g[A1][0] = sx((c.g[SP][0]
                                                                    as u32)
                                                                    .wrapping_add(0xc0));
                                                                c.g[V1][0] = c.g[SP][0];
                                                                c.sw(
                                                                    (c.g[V1][0] as u32)
                                                                        .wrapping_add(0x10),
                                                                    c.g[A0][0],
                                                                );
                                                                'l_20f608: loop {
                                                                    c.cycles += 7;
                                                                    c.sw(
                                                                        (c.g[V1][0] as u32)
                                                                            .wrapping_add(0x14),
                                                                        c.g[A0][0],
                                                                    );
                                                                    c.sw(
                                                                        (c.g[V1][0] as u32)
                                                                            .wrapping_add(0x18),
                                                                        c.g[A0][0],
                                                                    );
                                                                    c.g[V1][0] = sx((c.g[V1][0]
                                                                        as u32)
                                                                        .wrapping_add(0x30));
                                                                    c.g[V0][0] = ((c.g[V1][0]
                                                                        as i64)
                                                                        < (c.g[A1][0] as i64))
                                                                        as u64;
                                                                    if c.g[V0][0] != 0u64 {
                                                                        c.sw(
                                                                            (c.g[V1][0] as u32)
                                                                                .wrapping_add(0x10),
                                                                            c.g[A0][0],
                                                                        );
                                                                        if event_due(c) {
                                                                            deliver_event_here(
                                                                                c, 0x0020f608,
                                                                            );
                                                                        }
                                                                        continue 'l_20f608;
                                                                    } else {
                                                                        'b_20f8a4: {
                                                                            c.cycles += 8;
                                                                            c.lwc1(
                                                                                1,
                                                                                (c.g[S1][0] as u32)
                                                                                    .wrapping_add(
                                                                                        0x1c,
                                                                                    ),
                                                                            );
                                                                            c.g[S0][0] = 0u64;
                                                                            c.g[AT][0] = 0x41a00000;
                                                                            c.mtc1(1, 0);
                                                                            c.div_s(0, 0, 1);
                                                                            c.add_s(24, 24, 0);
                                                                            let t = (c.g[S3][0]
                                                                                as i64)
                                                                                <= 0;
                                                                            c.sub_s(23, 25, 0);
                                                                            if t {
                                                                                break 'b_20f8a4;
                                                                            } else {
                                                                                c.cycles += 9;
                                                                                c.g[V0][0] =
                                                                                    0x4d0000;
                                                                                c.g[AT][0] =
                                                                                    0x3f000000;
                                                                                c.mtc1(1, 26);
                                                                                c.g[S2][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x7438));
                                                                                c.g[AT][0] =
                                                                                    0x3f800000;
                                                                                c.mtc1(1, 22);
                                                                                c.g[S4][0] = sx((c.g[S2][0] as u32).wrapping_add(0x10));
                                                                                c.g[V0][0] = 0x18;
                                                                                'l_20f668: loop {
                                                                                    'b_20f898: {
                                                                                        c.cycles +=
                                                                                            7;
                                                                                        c.mult(
                                                                                            0, 4,
                                                                                            16, 2,
                                                                                        );
                                                                                        c.g[V1][0] = sx((c.g[S2][0] as u32).wrapping_add(c.g[A0][0] as u32));
                                                                                        c.lwc1(0, (c.g[V1][0] as u32).wrapping_add(0x8));
                                                                                        c.c_lt_s(
                                                                                            0, 23,
                                                                                        );
                                                                                        if c.fcc() {
                                                                                            c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x1));
                                                                                            break 'b_20f898;
                                                                                        } else {
                                                                                            c.cycles += 4;
                                                                                            c.c_lt_s(24, 0);
                                                                                            if c.fcc() {
c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x1));
break 'b_20f898;
} else {
'b_20f718: {
c.cycles += 10;
c.sub_s(0, 0, 25);
c.lwc1(2, (c.g[S1][0] as u32).wrapping_add(0x1c));
c.lwc1(1, (c.g[S1][0] as u32).wrapping_add(0x18));
c.g[T1][0] = 0xc;
c.lwc1(20, (c.g[S1][0] as u32).wrapping_add(0x10));
slide_meter_x(c, 20);
c.g[V0][0] = 0x1;
c.mul_s(0, 0, 2);
c.mov_s(4, 1);
let t = c.g[S6][0] == c.g[S0][0];
c.sub_s(21, 1, 0);
if t {
break 'b_20f718;
} else {
'b_20f70c: {
c.cycles += 17;
c.g[A3][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0xe4));
c.g[V0][0] = sx((c.g[S0][0] as u32) << 2);
c.g[V1][0] = sx((c.g[A0][0] as u32).wrapping_add(c.g[S4][0] as u32));
c.lwc1(1, (c.g[GP][0] as u32).wrapping_sub(0x54cc));
c.g[V0][0] = sx((c.g[A3][0] as u32).wrapping_add(c.g[V0][0] as u32));
c.lwc1(0, c.g[V1][0] as u32);
c.g[A0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x28));
c.mul_s(0, 0, 1);
c.g[A1][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x6c0));
c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x6c0));
c.g[V1][0] = c.lh((c.g[A1][0] as u32).wrapping_add(0x40));
c.sub_s(20, 20, 0);
c.g[V0][0] = c.lw((c.g[A1][0] as u32).wrapping_add(0x44));
let t = c.g[V0][0] as u32;
c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(c.g[V1][0] as u32));
call_ptr(c, t, 0x0020f6f8)?;
let t = c.g[V0][0] == 0u64;
c.g[T1][0] = 0xd;
if t {
break 'b_20f70c;
} else {
c.cycles += 3;
c.g[V0][0] = 0x3;
let t = true;
c.lwc1(4, (c.g[S1][0] as u32).wrapping_add(0x18));
if t {
break 'b_20f718;
} else {
break 'b_20f70c;
}
}
}
c.cycles += 3;
c.lwc1(4, (c.g[S1][0] as u32).wrapping_add(0x18));
c.g[T1][0] = 0xe;
c.g[V0][0] = 0x2;
break 'b_20f718;
}
}
'b_20f894: {
c.cycles += 12;
c.g[T0][0] = 0x4d0000;
c.g[V0][0] = sx((c.g[V0][0] as u32) << 4);
c.g[V1][0] = sx((c.g[T0][0] as u32).wrapping_sub(0x73a8));
c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[V1][0] as u32));
c.lwc1(0, (c.g[V0][0] as u32).wrapping_add(0x8));
c.g[T3][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0xc));
c.mul_s(2, 0, 26);
c.sub_s(6, 21, 2);
c.c_le_s(4, 6);
let t = c.fcc();
c.add_s(7, 21, 2);
if t {
break 'b_20f894;
} else {
c.cycles += 5;
c.lwc1(1, (c.g[S1][0] as u32).wrapping_add(0x14));
c.c_le_s(7, 1);
if c.fcc() {
c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x1));
break 'b_20f898;
} else {
'b_20f7bc: {
'b_20f7b8: {
'b_20f78c: {
c.cycles += 4;
c.c_lt_s(6, 1);
c.lwc1(3, (c.g[T3][0] as u32).wrapping_add(0xc));
let t = !c.fcc();
c.lwc1(5, (c.g[T3][0] as u32).wrapping_add(0x18));
if t {
break 'b_20f78c;
} else {
c.cycles += 8;
c.mov_s(6, 1);
c.sub_s(0, 3, 5);
c.sub_s(1, 7, 1);
c.add_s(2, 2, 2);
c.mul_s(0, 0, 1);
c.div_s(0, 0, 2);
let t = true;
c.add_s(3, 5, 0);
if t {
break 'b_20f7b8;
} else {
break 'b_20f78c;
}
}
}
c.cycles += 4;
c.c_lt_s(4, 7);
if !c.fcc() {
c.lwc1(0, (c.g[T3][0] as u32).wrapping_add(0x10));
break 'b_20f7bc;
} else {
c.cycles += 7;
c.sub_s(0, 5, 3);
c.mov_s(7, 4);
c.sub_s(1, 4, 6);
c.add_s(2, 2, 2);
c.mul_s(0, 0, 1);
c.div_s(0, 0, 2);
c.add_s(5, 3, 0);
break 'b_20f7b8;
}
}
c.cycles += 1;
c.lwc1(0, (c.g[T3][0] as u32).wrapping_add(0x10));
break 'b_20f7bc;
}
c.cycles += 54;
c.g[T2][0] = 0xfffffffffffffc1f;
c.swc1(3, (c.g[SP][0] as u32).wrapping_add(0x4));
c.g[T1][0] = sx((c.g[T1][0] as u32) << 5);
c.swc1(0, c.g[SP][0] as u32);
c.g[A1][0] = 0x4;
c.g[A2][0] = c.g[SP][0];
c.g[A3][0] = 0u64;
c.lwc1(0, (c.g[T3][0] as u32).wrapping_add(0x14));
c.lwc1(2, (c.g[V0][0] as u32).wrapping_add(0x4));
c.swc1(3, (c.g[SP][0] as u32).wrapping_add(0x34));
c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0x30));
c.mul_s(2, 2, 26);
c.lwc1(1, (c.g[T3][0] as u32).wrapping_add(0x10));
c.swc1(5, (c.g[SP][0] as u32).wrapping_add(0x64));
c.sub_s(3, 20, 2);
c.swc1(1, (c.g[SP][0] as u32).wrapping_add(0x60));
c.add_s(2, 20, 2);
c.lwc1(0, (c.g[T3][0] as u32).wrapping_add(0x14));
c.swc1(3, (c.g[SP][0] as u32).wrapping_add(0xd0));
c.sw((c.g[SP][0] as u32).wrapping_add(0xd8), 0u64);
c.swc1(6, (c.g[SP][0] as u32).wrapping_add(0xd4));
c.swc1(22, (c.g[SP][0] as u32).wrapping_add(0xdc));
c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0x90));
c.lq(4, (c.g[SP][0] as u32).wrapping_add(0xd0));
c.swc1(2, (c.g[SP][0] as u32).wrapping_add(0xd0));
c.sw((c.g[SP][0] as u32).wrapping_add(0xd8), 0u64);
c.swc1(5, (c.g[SP][0] as u32).wrapping_add(0x94));
c.lq(3, (c.g[SP][0] as u32).wrapping_add(0xd0));
c.swc1(3, (c.g[SP][0] as u32).wrapping_add(0xd0));
c.swc1(7, (c.g[SP][0] as u32).wrapping_add(0xd4));
c.sw((c.g[SP][0] as u32).wrapping_add(0xd8), 0u64);
c.sq(3, (c.g[SP][0] as u32).wrapping_add(0x50));
c.lq(2, (c.g[SP][0] as u32).wrapping_add(0xd0));
c.swc1(2, (c.g[SP][0] as u32).wrapping_add(0xd0));
c.sq(2, (c.g[SP][0] as u32).wrapping_add(0x80));
c.sq(4, (c.g[SP][0] as u32).wrapping_add(0x20));
c.sw((c.g[SP][0] as u32).wrapping_add(0xd8), 0u64);
c.lq(2, (c.g[SP][0] as u32).wrapping_add(0xd0));
c.g[T0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x854));
c.sq(2, (c.g[SP][0] as u32).wrapping_add(0xb0));
c.g[A0][0] = c.lw((c.g[T0][0] as u32).wrapping_add(0xe84));
c.g[V0][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x8));
c.g[V0][0] = c.g[V0][0] & c.g[T2][0];
c.g[V0][0] = c.g[V0][0] | c.g[T1][0];
c.sw((c.g[A0][0] as u32).wrapping_add(0x8), c.g[V0][0]);
c.g[V0][0] = c.lw((c.g[T0][0] as u32).wrapping_add(0xe84));
c.g[V1][0] = c.lw(c.g[T3][0] as u32);
c.sh((c.g[V0][0] as u32).wrapping_add(0x10), c.g[V1][0]);
c.g[T0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x854));
c.g[V0][0] = c.lw((c.g[T0][0] as u32).wrapping_add(0x10d8));
c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x238));
c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x23c));
let t = c.g[V1][0] as u32;
c.g[A0][0] = sx((c.g[T0][0] as u32).wrapping_add(c.g[A0][0] as u32));
call_ptr(c, t, 0x0020f894)?;
break 'b_20f894;
}
}
}
c.cycles += 1;
c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x1));
break 'b_20f898;
}
                                                                                        }
                                                                                    }
                                                                                    c.cycles += 3;
                                                                                    c.g[V0][0] = ((c
                                                                                        .g[S0][0]
                                                                                        as i64)
                                                                                        < (c.g[S3]
                                                                                            [0]
                                                                                            as i64))
                                                                                        as u64;
                                                                                    let t = c.g[V0]
                                                                                        [0]
                                                                                        != 0u64;
                                                                                    c.g[V0][0] =
                                                                                        0x18;
                                                                                    if t {
                                                                                        if event_due(
                                                                                            c,
                                                                                        ) {
                                                                                            deliver_event_here(c, 0x0020f668);
                                                                                        }
                                                                                        continue 'l_20f668;
                                                                                    } else {
                                                                                        break 'b_20f8a4;
                                                                                    }
                                                                                }
                                                                            }
                                                                        }
                                                                        'b_20facc: {
                                                                            c.cycles += 3;
                                                                            c.g[A1][0] = c.lw((c.g
                                                                                [S7][0]
                                                                                as u32)
                                                                                .wrapping_add(0x8));
                                                                            let t =
                                                                                c.g[A1][0] == 0u64;
                                                                            c.g[V1][0] = 0x530000;
                                                                            if t {
                                                                                break 'b_20facc;
                                                                            } else {
                                                                                'b_20f8d4: {
                                                                                    c.cycles += 5;
                                                                                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x8d0));
                                                                                    c.g[V0][0] = sx(
                                                                                        ((c.g[V0][0]
                                                                                            as u32)
                                                                                            as i32
                                                                                            >> 9)
                                                                                            as u32,
                                                                                    );
                                                                                    c.g[V0][0] = c
                                                                                        .g[V0][0]
                                                                                        & 0x1;
                                                                                    let t = c.g[V0]
                                                                                        [0]
                                                                                        == 0u64;
                                                                                    c.g[S3][0] =
                                                                                        0x1;
                                                                                    if t {
                                                                                        break 'b_20f8d4;
                                                                                    } else {
                                                                                        c.cycles +=
                                                                                            4;
                                                                                        c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                                                                                        c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0xc0));
                                                                                        c.g[A0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x88));
                                                                                        if c.g[A0]
                                                                                            [0]
                                                                                            != 0
                                                                                        {
                                                                                            c.g[S3][0] = 0u64;
                                                                                        }
                                                                                        break 'b_20f8d4;
                                                                                    }
                                                                                }
                                                                                c.cycles += 2;
                                                                                let t = (c.g[A1][0]
                                                                                    as i64)
                                                                                    <= 0;
                                                                                c.g[S2][0] = 0u64;
                                                                                if t {
                                                                                    break 'b_20facc;
                                                                                } else {
                                                                                    c.cycles += 9;
                                                                                    c.g[V0][0] =
                                                                                        0x4d0000;
                                                                                    c.g[AT][0] =
                                                                                        0x3f000000;
                                                                                    c.mtc1(1, 21);
                                                                                    c.g[AT][0] =
                                                                                        0x3f800000;
                                                                                    c.mtc1(1, 20);
                                                                                    c.g[S5][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x7358));
                                                                                    c.g[S0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0xe0));
                                                                                    c.g[S4][0] = 0xfffffffffffffc1f;
                                                                                    'l_20f900: loop {
                                                                                        'b_20fabc: {
                                                                                            c.cycles += 5;
                                                                                            c.lwc1(1, (c.g[S0][0] as u32).wrapping_add(0x4));
                                                                                            c.c_lt_s(1, 23);
                                                                                            if c.fcc() {
c.g[V0][0] = c.lw((c.g[S7][0] as u32).wrapping_add(0x8));
break 'b_20fabc;
} else {
c.cycles += 4;
c.c_lt_s(24, 1);
if c.fcc() {
c.g[V0][0] = c.lw((c.g[S7][0] as u32).wrapping_add(0x8));
break 'b_20fabc;
} else {
'b_20f940: {
c.cycles += 4;
c.g[V1][0] = c.lw(c.g[S0][0] as u32);
c.g[V0][0] = 0x1;
if c.g[V1][0] != c.g[V0][0] {
c.sub_s(1, 1, 25);
break 'b_20f940;
} else {
c.cycles += 2;
if c.g[S3][0] == 0u64 {
c.g[V0][0] = c.lw((c.g[S7][0] as u32).wrapping_add(0x8));
break 'b_20fabc;
} else {
c.cycles += 1;
c.sub_s(1, 1, 25);
break 'b_20f940;
}
}
}
'b_20fab8: {
c.cycles += 16;
c.lwc1(0, (c.g[S1][0] as u32).wrapping_add(0x1c));
c.g[V0][0] = sx((c.g[V1][0] as u32) << 4);
c.lwc1(4, (c.g[S1][0] as u32).wrapping_add(0x18));
c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[S5][0] as u32));
c.mul_s(1, 1, 0);
c.lwc1(7, (c.g[V0][0] as u32).wrapping_add(0x8));
c.lwc1(0, (c.g[V0][0] as u32).wrapping_add(0x4));
c.mul_s(2, 7, 21);
c.g[T1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0xc));
c.sub_s(1, 4, 1);
c.mul_s(9, 0, 21);
c.sub_s(6, 1, 2);
c.c_le_s(4, 6);
let t = c.fcc();
c.add_s(8, 1, 2);
if t {
break 'b_20fab8;
} else {
c.cycles += 5;
c.lwc1(0, (c.g[S1][0] as u32).wrapping_add(0x14));
c.c_le_s(8, 0);
if c.fcc() {
c.g[V0][0] = c.lw((c.g[S7][0] as u32).wrapping_add(0x8));
break 'b_20fabc;
} else {
'b_20f9ec: {
'b_20f9e8: {
'b_20f9c0: {
c.cycles += 4;
c.c_lt_s(6, 0);
c.lwc1(3, (c.g[T1][0] as u32).wrapping_add(0xc));
let t = !c.fcc();
c.lwc1(5, (c.g[T1][0] as u32).wrapping_add(0x18));
if t {
break 'b_20f9c0;
} else {
c.cycles += 7;
c.mov_s(6, 0);
c.sub_s(1, 3, 5);
c.sub_s(0, 8, 0);
c.mul_s(1, 1, 0);
c.div_s(1, 1, 7);
let t = true;
c.add_s(3, 5, 1);
if t {
break 'b_20f9e8;
} else {
break 'b_20f9c0;
}
}
}
c.cycles += 4;
c.c_lt_s(4, 8);
if !c.fcc() {
c.lwc1(0, (c.g[T1][0] as u32).wrapping_add(0x10));
break 'b_20f9ec;
} else {
c.cycles += 6;
c.sub_s(1, 5, 3);
c.mov_s(8, 4);
c.sub_s(0, 4, 6);
c.mul_s(1, 1, 0);
c.div_s(1, 1, 7);
c.add_s(5, 3, 1);
break 'b_20f9e8;
}
}
c.cycles += 1;
c.lwc1(0, (c.g[T1][0] as u32).wrapping_add(0x10));
break 'b_20f9ec;
}
c.cycles += 51;
c.g[A1][0] = 0x4;
c.swc1(3, (c.g[SP][0] as u32).wrapping_add(0x4));
c.g[A2][0] = c.g[SP][0];
c.swc1(0, c.g[SP][0] as u32);
c.g[A3][0] = 0u64;
c.lwc1(0, (c.g[T1][0] as u32).wrapping_add(0x14));
c.lwc1(2, (c.g[S1][0] as u32).wrapping_add(0x10));
slide_meter_x(c, 2);
c.swc1(3, (c.g[SP][0] as u32).wrapping_add(0x34));
c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0x30));
c.sub_s(3, 2, 9);
c.add_s(2, 2, 9);
c.lwc1(0, (c.g[T1][0] as u32).wrapping_add(0x10));
c.swc1(5, (c.g[SP][0] as u32).wrapping_add(0x64));
c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0x60));
c.lwc1(1, (c.g[T1][0] as u32).wrapping_add(0x14));
c.swc1(3, (c.g[SP][0] as u32).wrapping_add(0xd0));
c.sw((c.g[SP][0] as u32).wrapping_add(0xd8), 0u64);
c.swc1(6, (c.g[SP][0] as u32).wrapping_add(0xd4));
c.swc1(20, (c.g[SP][0] as u32).wrapping_add(0xdc));
c.swc1(1, (c.g[SP][0] as u32).wrapping_add(0x90));
c.lq(4, (c.g[SP][0] as u32).wrapping_add(0xd0));
c.swc1(2, (c.g[SP][0] as u32).wrapping_add(0xd0));
c.sw((c.g[SP][0] as u32).wrapping_add(0xd8), 0u64);
c.swc1(5, (c.g[SP][0] as u32).wrapping_add(0x94));
c.lq(3, (c.g[SP][0] as u32).wrapping_add(0xd0));
c.swc1(3, (c.g[SP][0] as u32).wrapping_add(0xd0));
c.swc1(8, (c.g[SP][0] as u32).wrapping_add(0xd4));
c.sw((c.g[SP][0] as u32).wrapping_add(0xd8), 0u64);
c.sq(3, (c.g[SP][0] as u32).wrapping_add(0x50));
c.lq(2, (c.g[SP][0] as u32).wrapping_add(0xd0));
c.swc1(2, (c.g[SP][0] as u32).wrapping_add(0xd0));
c.sq(2, (c.g[SP][0] as u32).wrapping_add(0x80));
c.sq(4, (c.g[SP][0] as u32).wrapping_add(0x20));
c.sw((c.g[SP][0] as u32).wrapping_add(0xd8), 0u64);
c.lq(2, (c.g[SP][0] as u32).wrapping_add(0xd0));
c.g[T0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x854));
c.sq(2, (c.g[SP][0] as u32).wrapping_add(0xb0));
c.g[A0][0] = c.lw((c.g[T0][0] as u32).wrapping_add(0xe84));
c.g[V0][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x8));
c.g[V0][0] = c.g[V0][0] & c.g[S4][0];
c.g[V0][0] = c.g[V0][0] | 0x160;
c.sw((c.g[A0][0] as u32).wrapping_add(0x8), c.g[V0][0]);
c.g[V0][0] = c.lw((c.g[T0][0] as u32).wrapping_add(0xe84));
c.g[V1][0] = c.lw(c.g[T1][0] as u32);
c.sh((c.g[V0][0] as u32).wrapping_add(0x10), c.g[V1][0]);
c.g[T0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x854));
c.g[V0][0] = c.lw((c.g[T0][0] as u32).wrapping_add(0x10d8));
c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x238));
c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x23c));
let t = c.g[V1][0] as u32;
c.g[A0][0] = sx((c.g[T0][0] as u32).wrapping_add(c.g[A0][0] as u32));
call_ptr(c, t, 0x0020fab8)?;
break 'b_20fab8;
}
}
}
c.cycles += 1;
c.g[V0][0] = c.lw((c.g[S7][0] as u32).wrapping_add(0x8));
break 'b_20fabc;
}
}
                                                                                        }
                                                                                        c.cycles +=
                                                                                            4;
                                                                                        c.g[S2][0] = sx((c.g[S2][0] as u32).wrapping_add(0x1));
                                                                                        c.g[V0][0] = ((c.g[S2][0] as i64) < (c.g[V0][0] as i64)) as u64;
                                                                                        let t = c.g
                                                                                            [V0][0]
                                                                                            != 0u64;
                                                                                        c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x8));
                                                                                        if t {
                                                                                            if event_due(c) { deliver_event_here(c, 0x0020f900); }
                                                                                            continue 'l_20f900;
                                                                                        } else {
                                                                                            break 'b_20facc;
                                                                                        }
                                                                                    }
                                                                                }
                                                                            }
                                                                        }
                                                                        c.cycles += 10;
                                                                        c.g[A0][0] = c.lw((c.g[GP]
                                                                            [0]
                                                                            as u32)
                                                                            .wrapping_sub(0x854));
                                                                        c.g[V0][0] = c.lw((c.g[A0]
                                                                            [0]
                                                                            as u32)
                                                                            .wrapping_add(0xe84));
                                                                        c.g[A1][0] = c.lw((c.g[A0]
                                                                            [0]
                                                                            as u32)
                                                                            .wrapping_add(0x10d8));
                                                                        c.g[V0][0] =
                                                                            sx((c.g[V0][0] as u32)
                                                                                .wrapping_sub(
                                                                                    0x14,
                                                                                ));
                                                                        c.sw(
                                                                            (c.g[A0][0] as u32)
                                                                                .wrapping_add(
                                                                                    0xe84,
                                                                                ),
                                                                            c.g[V0][0],
                                                                        );
                                                                        c.g[V1][0] = c.lh((c.g[A1]
                                                                            [0]
                                                                            as u32)
                                                                            .wrapping_add(0x100));
                                                                        c.g[V0][0] = c.lw((c.g[A1]
                                                                            [0]
                                                                            as u32)
                                                                            .wrapping_add(0x104));
                                                                        let t = c.g[V0][0] as u32;
                                                                        c.g[A0][0] =
                                                                            sx((c.g[A0][0] as u32)
                                                                                .wrapping_add(
                                                                                    c.g[V1][0]
                                                                                        as u32,
                                                                                ));
                                                                        call_ptr(c, t, 0x0020faf0)?;
                                                                        c.sw(
                                                                            (c.g[S1][0] as u32)
                                                                                .wrapping_add(0x34),
                                                                            c.g[S6][0],
                                                                        );
                                                                        break 'b_20faf4;
                                                                    }
                                                                }
                                                            }
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
            c.cycles += 1;
            c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x180));
            break 'b_20faf8;
        }
        c.cycles += 18;
        c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x170));
        c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x160));
        c.lq(19, (c.g[SP][0] as u32).wrapping_add(0x150));
        c.lq(20, (c.g[SP][0] as u32).wrapping_add(0x140));
        c.lq(21, (c.g[SP][0] as u32).wrapping_add(0x130));
        c.lq(22, (c.g[SP][0] as u32).wrapping_add(0x120));
        c.lq(23, (c.g[SP][0] as u32).wrapping_add(0x110));
        c.lq(30, (c.g[SP][0] as u32).wrapping_add(0x100));
        c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0xf0));
        c.lwc1(26, (c.g[SP][0] as u32).wrapping_add(0x1c0));
        c.lwc1(25, (c.g[SP][0] as u32).wrapping_add(0x1b8));
        c.lwc1(24, (c.g[SP][0] as u32).wrapping_add(0x1b0));
        c.lwc1(23, (c.g[SP][0] as u32).wrapping_add(0x1a8));
        c.lwc1(22, (c.g[SP][0] as u32).wrapping_add(0x1a0));
        c.lwc1(21, (c.g[SP][0] as u32).wrapping_add(0x198));
        c.lwc1(20, (c.g[SP][0] as u32).wrapping_add(0x190));
        let t = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x1d0));
        c.pc = t;
        return Ok(());
    })
}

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

/// `void cOVStateHUD1P::DrawProgressMeterMP(cRider* rider, int right)` (0x0020fb40):
/// the multiplayer course-progress strip of the 1P HUD. Draws a vertical
/// meter (`this` = `a0`: X/Y/W/H at +0x20..+0x2c, pixels per course unit at
/// +0x30, last drawn rider index at +0x34; `a1` the rider, `a2` which side)
/// with one icon per racer (own, human, AI: draw prims 12/13/14) and per
/// course marker, fading at both ends. Early outs: HUD-off flag (gp-0x990),
/// no radar header, no rider. The racers' relative positions are rate-limited
/// towards their targets (`limitStep`, 46.296 per call, clamp +-2000) and
/// kept in the six-entry table at 0x4c8bc8. Every register, cycle and call is
/// kept as in the generated body (the body is its straight conversion with
/// the calls through `call_ptr` and the loop event checks).
pub fn c_ov_state_hud1_p_draw_progress_meter_mp(c: &mut Cpu) {
    guest(c, |c| {
        'b_210558: {
            'b_210554: {
                c.cycles += 25;
                c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x1d0));
                c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x990));
                c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x150));
                c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x140));
                c.g[S2][0] = c.g[A0][0];
                c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x170));
                c.g[S3][0] = c.g[A2][0];
                c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x160));
                c.sq(20, (c.g[SP][0] as u32).wrapping_add(0x130));
                c.sq(21, (c.g[SP][0] as u32).wrapping_add(0x120));
                c.sq(22, (c.g[SP][0] as u32).wrapping_add(0x110));
                c.sq(23, (c.g[SP][0] as u32).wrapping_add(0x100));
                c.sq(30, (c.g[SP][0] as u32).wrapping_add(0xf0));
                c.sd((c.g[SP][0] as u32).wrapping_add(0xe0), c.g[RA][0]);
                c.swc1(29, (c.g[SP][0] as u32).wrapping_add(0x1c8));
                c.swc1(28, (c.g[SP][0] as u32).wrapping_add(0x1c0));
                c.swc1(27, (c.g[SP][0] as u32).wrapping_add(0x1b8));
                c.swc1(26, (c.g[SP][0] as u32).wrapping_add(0x1b0));
                c.swc1(25, (c.g[SP][0] as u32).wrapping_add(0x1a8));
                c.swc1(24, (c.g[SP][0] as u32).wrapping_add(0x1a0));
                c.swc1(23, (c.g[SP][0] as u32).wrapping_add(0x198));
                c.swc1(22, (c.g[SP][0] as u32).wrapping_add(0x190));
                c.swc1(21, (c.g[SP][0] as u32).wrapping_add(0x188));
                let t = c.g[V0][0] != 0u64;
                c.swc1(20, (c.g[SP][0] as u32).wrapping_add(0x180));
                if t {
                    break 'b_210554;
                } else {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x994));
                    let t = c.g[V0][0] == 0u64;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x170));
                    if t {
                        break 'b_210558;
                    } else {
                        c.cycles += 2;
                        let t = c.g[A1][0] == 0u64;
                        c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x998));
                        if t {
                            break 'b_210558;
                        } else {
                            c.cycles += 3;
                            c.g[S7][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x9a0));
                            let t = c.g[S7][0] == 0u64;
                            c.sw((c.g[SP][0] as u32).wrapping_add(0xd0), c.g[V0][0]);
                            if t {
                                break 'b_210558;
                            } else {
                                c.cycles += 29;
                                c.g[V1][0] = c.lw((c.g[A1][0] as u32).wrapping_add(0x6c0));
                                c.g[FP][0] = 0x4d0000;
                                c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x6c0));
                                c.g[A0][0] = c.lh((c.g[V1][0] as u32).wrapping_add(0x38));
                                c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x3c));
                                let t = c.g[V0][0] as u32;
                                c.g[RA][0] = sx(0x0020fbe0);
                                c.g[A0][0] =
                                    sx((c.g[A1][0] as u32).wrapping_add(c.g[A0][0] as u32));
                                call_ptr(c, t, 0x0020fbe0)?;
                                c.g[S5][0] = c.g[V0][0];
                                c.g[A0][0] = 0x18;
                                c.g[V1][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                                c.mult(0, 4, 21, 4);
                                c.g[V0][0] = 0x4d0000;
                                c.g[AT][0] = 0xffffffffc4fa0000;
                                c.mtc1(1, 7);
                                c.g[A1][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x84));
                                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x7438));
                                c.g[A3][0] = sx((c.g[V0][0] as u32).wrapping_add(0x10));
                                c.g[A2][0] = sx((c.g[V0][0] as u32).wrapping_add(0x14));
                                c.g[V1][0] =
                                    sx((c.g[V0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                                c.g[S6][0] = c.lw((c.g[A1][0] as u32).wrapping_add(0xc));
                                c.g[V0][0] = c.g[V1][0];
                                c.g[AT][0] = 0x44fa0000;
                                c.mtc1(1, 6);
                                c.lwc1(5, (c.g[GP][0] as u32).wrapping_sub(0x54c8));
                                c.g[T1][0] = 0x1;
                                c.lwc1(4, (c.g[V1][0] as u32).wrapping_add(0xc));
                                c.g[T0][0] = 0u64;
                                c.g[S4][0] = c.lw((c.g[S6][0] as u32).wrapping_add(0x78));
                                c.lwc1(22, (c.g[V0][0] as u32).wrapping_add(0x8));
                                'l_20fc38: loop {
                                    'b_20fc44: {
                                        c.cycles += 3;
                                        c.g[V0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x34));
                                        if c.g[V0][0] != c.g[S5][0] {
                                            c.sw(c.g[A2][0] as u32, 0u64);
                                            break 'b_20fc44;
                                        } else {
                                            break 'b_20fc44;
                                        }
                                    }
                                    'b_20fcd0: {
                                        c.cycles += 3;
                                        c.g[V0][0] =
                                            ((c.g[T0][0] as i64) < (c.g[S4][0] as i64)) as u64;
                                        if c.g[V0][0] == 0u64 {
                                            c.g[T0][0] = sx((c.g[T0][0] as u32).wrapping_add(0x1));
                                            break 'b_20fcd0;
                                        } else {
                                            'b_20fc8c: {
                                                'b_20fc74: {
                                                    c.cycles += 5;
                                                    c.lwc1(
                                                        0,
                                                        (c.g[A2][0] as u32).wrapping_sub(0x8),
                                                    );
                                                    c.sub_s(0, 0, 4);
                                                    c.c_lt_s(0, 7);
                                                    let t = !c.fcc();

                                                    if t {
                                                        break 'b_20fc74;
                                                    } else {
                                                        c.cycles += 4;
                                                        c.g[AT][0] = 0xffffffffc4fa0000;
                                                        c.mtc1(1, 0);
                                                        let t = true;
                                                        c.g[V0][0] = c.lw(c.g[A2][0] as u32);
                                                        if t {
                                                            break 'b_20fc8c;
                                                        } else {
                                                            break 'b_20fc74;
                                                        }
                                                    }
                                                }
                                                c.cycles += 4;
                                                c.c_lt_s(6, 0);
                                                let t = !c.fcc();
                                                c.g[V0][0] = c.lw(c.g[A2][0] as u32);
                                                if t {
                                                    break 'b_20fc8c;
                                                } else {
                                                    c.cycles += 2;
                                                    c.g[AT][0] = 0x44fa0000;
                                                    c.mtc1(1, 0);
                                                    break 'b_20fc8c;
                                                }
                                            }
                                            'b_20fcc8: {
                                                c.cycles += 2;
                                                if c.g[V0][0] == 0u64 {
                                                    c.swc1(0, c.g[A3][0] as u32);
                                                    break 'b_20fcc8;
                                                } else {
                                                    'b_20fcc4: {
                                                        'b_20fcb4: {
                                                            c.cycles += 6;
                                                            c.lwc1(2, c.g[A3][0] as u32);
                                                            c.lwc1(
                                                                3,
                                                                (c.g[GP][0] as u32)
                                                                    .wrapping_sub(0x54c4),
                                                            );
                                                            c.sub_s(1, 0, 2);
                                                            c.c_lt_s(3, 1);
                                                            let t = !c.fcc();

                                                            if t {
                                                                break 'b_20fcb4;
                                                            } else {
                                                                c.cycles += 2;
                                                                let t = true;
                                                                c.add_s(0, 2, 3);
                                                                if t {
                                                                    break 'b_20fcc4;
                                                                } else {
                                                                    break 'b_20fcb4;
                                                                }
                                                            }
                                                        }
                                                        c.cycles += 4;
                                                        c.c_lt_s(1, 5);
                                                        if c.fcc() {
                                                            c.sub_s(0, 2, 3);
                                                            break 'b_20fcc4;
                                                        } else {
                                                            break 'b_20fcc4;
                                                        }
                                                    }
                                                    c.cycles += 1;
                                                    c.swc1(0, c.g[A3][0] as u32);
                                                    break 'b_20fcc8;
                                                }
                                            }
                                            c.cycles += 2;
                                            c.sw(c.g[A2][0] as u32, c.g[T1][0]);
                                            c.g[T0][0] = sx((c.g[T0][0] as u32).wrapping_add(0x1));
                                            break 'b_20fcd0;
                                        }
                                    }
                                    c.cycles += 4;
                                    c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_add(0x18));
                                    c.g[V0][0] = ((c.g[T0][0] as i64) < 6i64) as u64;
                                    let t = c.g[V0][0] != 0u64;
                                    c.g[A3][0] = sx((c.g[A3][0] as u32).wrapping_add(0x18));
                                    if t {
                                        if event_due(c) {
                                            deliver_event_here(c, 0x0020fc38);
                                        }
                                        continue 'l_20fc38;
                                    } else {
                                        c.cycles += 2;
                                        c.g[V0][0] = 0x3;
                                        c.g[V1][0] = 0xffffffffffffffff;
                                        'l_20fce8: loop {
                                            c.cycles += 7;
                                            c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x1));
                                            let t = c.g[V0][0] != c.g[V1][0];
                                            c.g[A0][0] = 0x80;
                                            if t {
                                                if event_due(c) {
                                                    deliver_event_here(c, 0x0020fce8);
                                                }
                                                continue 'l_20fce8;
                                            } else {
                                                c.cycles += 5;
                                                c.g[AT][0] = 0x3f800000;
                                                c.mtc1(1, 0);
                                                c.g[V1][0] = c.g[SP][0];
                                                c.g[A1][0] =
                                                    sx((c.g[SP][0] as u32).wrapping_add(0xc0));
                                                c.sw(
                                                    (c.g[V1][0] as u32).wrapping_add(0x10),
                                                    c.g[A0][0],
                                                );
                                                'l_20fd18: loop {
                                                    c.cycles += 8;
                                                    c.sw(
                                                        (c.g[V1][0] as u32).wrapping_add(0x14),
                                                        c.g[A0][0],
                                                    );
                                                    c.sw(
                                                        (c.g[V1][0] as u32).wrapping_add(0x18),
                                                        c.g[A0][0],
                                                    );
                                                    c.sw(
                                                        (c.g[V1][0] as u32).wrapping_add(0x1c),
                                                        c.g[A0][0],
                                                    );
                                                    c.swc1(
                                                        0,
                                                        (c.g[V1][0] as u32).wrapping_add(0x8),
                                                    );
                                                    c.g[V1][0] =
                                                        sx((c.g[V1][0] as u32).wrapping_add(0x30));
                                                    c.g[V0][0] = ((c.g[V1][0] as i64)
                                                        < (c.g[A1][0] as i64))
                                                        as u64;
                                                    if c.g[V0][0] != 0u64 {
                                                        c.sw(
                                                            (c.g[V1][0] as u32).wrapping_add(0x10),
                                                            c.g[A0][0],
                                                        );
                                                        if event_due(c) {
                                                            deliver_event_here(c, 0x0020fd18);
                                                        }
                                                        continue 'l_20fd18;
                                                    } else {
                                                        'b_20fd48: {
                                                            c.cycles += 2;
                                                            let t = c.g[S3][0] != 0u64;
                                                            c.lwc1(
                                                                21,
                                                                (c.g[S2][0] as u32)
                                                                    .wrapping_add(0x20),
                                                            );
                                                            if t {
                                                                break 'b_20fd48;
                                                            } else {
                                                                c.cycles += 2;
                                                                c.lwc1(
                                                                    0,
                                                                    (c.g[S2][0] as u32)
                                                                        .wrapping_add(0x28),
                                                                );
                                                                c.add_s(21, 21, 0);
                                                                break 'b_20fd48;
                                                            }
                                                        }
                                                        'b_210240: {
                                                            c.cycles += 146;
                                                            c.g[A1][0] = c.lw((c.g[GP][0] as u32)
                                                                .wrapping_sub(0x854));
                                                            c.g[S0][0] = 0u64;
                                                            c.g[AT][0] = 0x3f800000;
                                                            c.mtc1(1, 20);
                                                            c.g[V0][0] = c.lw((c.g[A1][0] as u32)
                                                                .wrapping_add(0x10d8));
                                                            c.g[A0][0] = c.lh((c.g[V0][0] as u32)
                                                                .wrapping_add(0xf8));
                                                            c.g[V1][0] = c.lw((c.g[V0][0] as u32)
                                                                .wrapping_add(0xfc));
                                                            let t = c.g[V1][0] as u32;
                                                            c.g[RA][0] = sx(0x0020fd6c);
                                                            c.g[A0][0] = sx((c.g[A1][0] as u32)
                                                                .wrapping_add(c.g[A0][0] as u32));
                                                            call_ptr(c, t, 0x0020fd6c)?;
                                                            c.g[A0][0] = c.lw((c.g[GP][0] as u32)
                                                                .wrapping_sub(0x854));
                                                            c.g[T0][0] = 0xfffffffffe7f0000;
                                                            c.g[T0][0] = c.g[T0][0] | 0xffff;
                                                            c.g[T4][0] = 0x1000000;
                                                            c.g[V0][0] = c.lw((c.g[A0][0] as u32)
                                                                .wrapping_add(0xe84));
                                                            c.g[T1][0] = 0xffffffffffcf0000;
                                                            c.g[T1][0] = c.g[T1][0] | 0xffff;
                                                            c.g[T3][0] = 0xfffffffffff00000;
                                                            c.ldl(
                                                                3,
                                                                (c.g[V0][0] as u32)
                                                                    .wrapping_add(0x7),
                                                            );
                                                            c.ldr(3, c.g[V0][0] as u32);
                                                            c.ldl(
                                                                5,
                                                                (c.g[V0][0] as u32)
                                                                    .wrapping_add(0xf),
                                                            );
                                                            c.ldr(
                                                                5,
                                                                (c.g[V0][0] as u32)
                                                                    .wrapping_add(0x8),
                                                            );
                                                            c.g[A2][0] = c.lw((c.g[V0][0] as u32)
                                                                .wrapping_add(0x10));
                                                            c.sdl(
                                                                3,
                                                                (c.g[V0][0] as u32)
                                                                    .wrapping_add(0x1b),
                                                            );
                                                            c.sdr(
                                                                3,
                                                                (c.g[V0][0] as u32)
                                                                    .wrapping_add(0x14),
                                                            );
                                                            c.sdl(
                                                                5,
                                                                (c.g[V0][0] as u32)
                                                                    .wrapping_add(0x23),
                                                            );
                                                            c.sdr(
                                                                5,
                                                                (c.g[V0][0] as u32)
                                                                    .wrapping_add(0x1c),
                                                            );
                                                            c.sw(
                                                                (c.g[V0][0] as u32)
                                                                    .wrapping_add(0x24),
                                                                c.g[A2][0],
                                                            );
                                                            c.g[T3][0] = c.g[T3][0] | 0xfff;
                                                            c.g[T2][0] = 0x10000;
                                                            c.g[T5][0] = 0xffffffffffffff83;
                                                            c.g[V0][0] = c.lw((c.g[A0][0] as u32)
                                                                .wrapping_add(0xe84));
                                                            c.g[T2][0] = c.g[T2][0] | 0x4000;
                                                            c.g[A2][0] = c.lw((c.g[GP][0] as u32)
                                                                .wrapping_sub(0x854));
                                                            c.g[A1][0] = 0x500000;
                                                            c.g[V0][0] = sx((c.g[V0][0] as u32)
                                                                .wrapping_add(0x14));
                                                            c.g[A1][0] = sx((c.g[A1][0] as u32)
                                                                .wrapping_sub(0xe60));
                                                            c.sw(
                                                                (c.g[A0][0] as u32)
                                                                    .wrapping_add(0xe84),
                                                                c.g[V0][0],
                                                            );
                                                            c.g[V0][0] = 0x500000;
                                                            c.g[V1][0] = c.lw((c.g[A2][0] as u32)
                                                                .wrapping_add(0xe84));
                                                            c.g[A3][0] = sx((c.g[V0][0] as u32)
                                                                .wrapping_add(0x1420));
                                                            c.ldl(
                                                                14,
                                                                (c.g[A3][0] as u32)
                                                                    .wrapping_add(0x7),
                                                            );
                                                            c.ldr(14, c.g[A3][0] as u32);
                                                            c.ldl(
                                                                4,
                                                                (c.g[A3][0] as u32)
                                                                    .wrapping_add(0xf),
                                                            );
                                                            c.ldr(
                                                                4,
                                                                (c.g[A3][0] as u32)
                                                                    .wrapping_add(0x8),
                                                            );
                                                            c.g[A2][0] = c.lw((c.g[A3][0] as u32)
                                                                .wrapping_add(0x10));
                                                            c.sdl(
                                                                14,
                                                                (c.g[V1][0] as u32)
                                                                    .wrapping_add(0x7),
                                                            );
                                                            c.sdr(14, c.g[V1][0] as u32);
                                                            c.sdl(
                                                                4,
                                                                (c.g[V1][0] as u32)
                                                                    .wrapping_add(0xf),
                                                            );
                                                            c.sdr(
                                                                4,
                                                                (c.g[V1][0] as u32)
                                                                    .wrapping_add(0x8),
                                                            );
                                                            c.sw(
                                                                (c.g[V1][0] as u32)
                                                                    .wrapping_add(0x10),
                                                                c.g[A2][0],
                                                            );
                                                            c.g[A3][0] = c.lw((c.g[GP][0] as u32)
                                                                .wrapping_sub(0x854));
                                                            c.g[A0][0] = c.lw((c.g[A3][0] as u32)
                                                                .wrapping_add(0xe84));
                                                            c.g[V0][0] = c.lw((c.g[A0][0] as u32)
                                                                .wrapping_add(0x4));
                                                            c.g[V0][0] = c.g[V0][0] & c.g[T0][0];
                                                            c.g[V0][0] = c.g[V0][0] | c.g[T4][0];
                                                            c.sw(
                                                                (c.g[A0][0] as u32)
                                                                    .wrapping_add(0x4),
                                                                c.g[V0][0],
                                                            );
                                                            c.g[V1][0] = c.lw((c.g[A3][0] as u32)
                                                                .wrapping_add(0xe84));
                                                            c.g[V0][0] = c.lw((c.g[V1][0] as u32)
                                                                .wrapping_add(0x4));
                                                            c.g[V0][0] = c.g[V0][0] & c.g[T1][0];
                                                            c.sw(
                                                                (c.g[V1][0] as u32)
                                                                    .wrapping_add(0x4),
                                                                c.g[V0][0],
                                                            );
                                                            c.g[A0][0] = c.lw((c.g[A3][0] as u32)
                                                                .wrapping_add(0xe84));
                                                            c.g[V0][0] = c.lw((c.g[A0][0] as u32)
                                                                .wrapping_add(0x4));
                                                            c.g[V0][0] = c.g[V0][0] & c.g[T3][0];
                                                            c.g[V0][0] = c.g[V0][0] | c.g[T2][0];
                                                            c.sw(
                                                                (c.g[A0][0] as u32)
                                                                    .wrapping_add(0x4),
                                                                c.g[V0][0],
                                                            );
                                                            c.g[A2][0] = c.lw((c.g[A3][0] as u32)
                                                                .wrapping_add(0xe84));
                                                            c.g[V0][0] = c.lw((c.g[A2][0] as u32)
                                                                .wrapping_add(0x4));
                                                            c.g[V0][0] = c.g[V0][0] & c.g[T5][0];
                                                            c.g[V0][0] = c.g[V0][0] | 0x14;
                                                            c.sw(
                                                                (c.g[A2][0] as u32)
                                                                    .wrapping_add(0x4),
                                                                c.g[V0][0],
                                                            );
                                                            c.g[V1][0] = c.lw((c.g[A3][0] as u32)
                                                                .wrapping_add(0x10d8));
                                                            c.g[A0][0] = c.lh((c.g[V1][0] as u32)
                                                                .wrapping_add(0x110));
                                                            c.g[V0][0] = c.lw((c.g[V1][0] as u32)
                                                                .wrapping_add(0x114));
                                                            let t = c.g[V0][0] as u32;
                                                            c.g[RA][0] = sx(0x0020fe74);
                                                            c.g[A0][0] = sx((c.g[A3][0] as u32)
                                                                .wrapping_add(c.g[A0][0] as u32));
                                                            call_ptr(c, t, 0x0020fe74)?;
                                                            c.g[V0][0] = sx((c.g[FP][0] as u32)
                                                                .wrapping_sub(0x73a8));
                                                            c.lwc1(
                                                                27,
                                                                (c.g[S2][0] as u32)
                                                                    .wrapping_add(0x24),
                                                            );
                                                            c.g[T0][0] = c.lw((c.g[V0][0] as u32)
                                                                .wrapping_add(0xc));
                                                            c.g[T2][0] = 0xfffffffffffffc1f;
                                                            c.lwc1(
                                                                0,
                                                                (c.g[S2][0] as u32)
                                                                    .wrapping_add(0x2c),
                                                            );
                                                            c.g[A1][0] = 0x4;
                                                            c.lwc1(
                                                                1,
                                                                (c.g[T0][0] as u32)
                                                                    .wrapping_add(0x10),
                                                            );
                                                            c.g[A2][0] = c.g[SP][0];
                                                            c.add_s(23, 27, 0);
                                                            c.lwc1(
                                                                4,
                                                                (c.g[GP][0] as u32)
                                                                    .wrapping_sub(0x54c0),
                                                            );
                                                            c.swc1(1, c.g[SP][0] as u32);
                                                            c.g[A3][0] = 0u64;
                                                            c.lwc1(
                                                                0,
                                                                (c.g[GP][0] as u32)
                                                                    .wrapping_sub(0x54bc),
                                                            );
                                                            c.sub_s(5, 21, 4);
                                                            c.lwc1(
                                                                3,
                                                                (c.g[T0][0] as u32)
                                                                    .wrapping_add(0xc),
                                                            );
                                                            c.add_s(4, 21, 4);
                                                            c.sub_s(26, 22, 0);
                                                            c.lwc1(
                                                                2,
                                                                (c.g[GP][0] as u32)
                                                                    .wrapping_sub(0x54b8),
                                                            );
                                                            c.swc1(
                                                                3,
                                                                (c.g[SP][0] as u32)
                                                                    .wrapping_add(0x4),
                                                            );
                                                            c.lwc1(
                                                                1,
                                                                (c.g[T0][0] as u32)
                                                                    .wrapping_add(0x14),
                                                            );
                                                            c.add_s(29, 26, 2);
                                                            c.swc1(
                                                                1,
                                                                (c.g[SP][0] as u32)
                                                                    .wrapping_add(0x30),
                                                            );
                                                            c.lwc1(
                                                                0,
                                                                (c.g[T0][0] as u32)
                                                                    .wrapping_add(0xc),
                                                            );
                                                            c.swc1(
                                                                0,
                                                                (c.g[SP][0] as u32)
                                                                    .wrapping_add(0x34),
                                                            );
                                                            c.lwc1(
                                                                1,
                                                                (c.g[T0][0] as u32)
                                                                    .wrapping_add(0x10),
                                                            );
                                                            c.swc1(
                                                                1,
                                                                (c.g[SP][0] as u32)
                                                                    .wrapping_add(0x60),
                                                            );
                                                            c.lwc1(
                                                                0,
                                                                (c.g[T0][0] as u32)
                                                                    .wrapping_add(0x18),
                                                            );
                                                            c.swc1(
                                                                0,
                                                                (c.g[SP][0] as u32)
                                                                    .wrapping_add(0x64),
                                                            );
                                                            c.lwc1(
                                                                1,
                                                                (c.g[T0][0] as u32)
                                                                    .wrapping_add(0x14),
                                                            );
                                                            c.swc1(
                                                                1,
                                                                (c.g[SP][0] as u32)
                                                                    .wrapping_add(0x90),
                                                            );
                                                            c.lwc1(
                                                                0,
                                                                (c.g[T0][0] as u32)
                                                                    .wrapping_add(0x18),
                                                            );
                                                            c.swc1(
                                                                5,
                                                                (c.g[SP][0] as u32)
                                                                    .wrapping_add(0xc0),
                                                            );
                                                            c.swc1(
                                                                23,
                                                                (c.g[SP][0] as u32)
                                                                    .wrapping_add(0xc4),
                                                            );
                                                            c.sw(
                                                                (c.g[SP][0] as u32)
                                                                    .wrapping_add(0xc8),
                                                                0u64,
                                                            );
                                                            c.swc1(
                                                                20,
                                                                (c.g[SP][0] as u32)
                                                                    .wrapping_add(0xcc),
                                                            );
                                                            c.swc1(
                                                                0,
                                                                (c.g[SP][0] as u32)
                                                                    .wrapping_add(0x94),
                                                            );
                                                            c.lq(
                                                                3,
                                                                (c.g[SP][0] as u32)
                                                                    .wrapping_add(0xc0),
                                                            );
                                                            c.swc1(
                                                                4,
                                                                (c.g[SP][0] as u32)
                                                                    .wrapping_add(0xc0),
                                                            );
                                                            c.sw(
                                                                (c.g[SP][0] as u32)
                                                                    .wrapping_add(0xc8),
                                                                0u64,
                                                            );
                                                            c.sq(
                                                                3,
                                                                (c.g[SP][0] as u32)
                                                                    .wrapping_add(0x20),
                                                            );
                                                            c.lq(
                                                                2,
                                                                (c.g[SP][0] as u32)
                                                                    .wrapping_add(0xc0),
                                                            );
                                                            c.swc1(
                                                                5,
                                                                (c.g[SP][0] as u32)
                                                                    .wrapping_add(0xc0),
                                                            );
                                                            c.sq(
                                                                2,
                                                                (c.g[SP][0] as u32)
                                                                    .wrapping_add(0x50),
                                                            );
                                                            c.swc1(
                                                                27,
                                                                (c.g[SP][0] as u32)
                                                                    .wrapping_add(0xc4),
                                                            );
                                                            c.sw(
                                                                (c.g[SP][0] as u32)
                                                                    .wrapping_add(0xc8),
                                                                0u64,
                                                            );
                                                            c.lq(
                                                                3,
                                                                (c.g[SP][0] as u32)
                                                                    .wrapping_add(0xc0),
                                                            );
                                                            c.g[T1][0] = c.lw((c.g[GP][0] as u32)
                                                                .wrapping_sub(0x854));
                                                            c.swc1(
                                                                4,
                                                                (c.g[SP][0] as u32)
                                                                    .wrapping_add(0xc0),
                                                            );
                                                            c.sw(
                                                                (c.g[SP][0] as u32)
                                                                    .wrapping_add(0xc8),
                                                                0u64,
                                                            );
                                                            c.sq(
                                                                3,
                                                                (c.g[SP][0] as u32)
                                                                    .wrapping_add(0x80),
                                                            );
                                                            c.lq(
                                                                2,
                                                                (c.g[SP][0] as u32)
                                                                    .wrapping_add(0xc0),
                                                            );
                                                            c.sq(
                                                                2,
                                                                (c.g[SP][0] as u32)
                                                                    .wrapping_add(0xb0),
                                                            );
                                                            c.g[A0][0] = c.lw((c.g[T1][0] as u32)
                                                                .wrapping_add(0xe84));
                                                            c.g[V0][0] = c.lw((c.g[A0][0] as u32)
                                                                .wrapping_add(0x8));
                                                            c.g[V0][0] = c.g[V0][0] & c.g[T2][0];
                                                            c.g[V0][0] = c.g[V0][0] | 0x120;
                                                            c.sw(
                                                                (c.g[A0][0] as u32)
                                                                    .wrapping_add(0x8),
                                                                c.g[V0][0],
                                                            );
                                                            c.g[V1][0] = c.lw(c.g[T0][0] as u32);
                                                            c.g[V0][0] = c.lw((c.g[T1][0] as u32)
                                                                .wrapping_add(0xe84));
                                                            c.sh(
                                                                (c.g[V0][0] as u32)
                                                                    .wrapping_add(0x10),
                                                                c.g[V1][0],
                                                            );
                                                            c.g[T0][0] = c.lw((c.g[GP][0] as u32)
                                                                .wrapping_sub(0x854));
                                                            c.g[V0][0] = c.lw((c.g[T0][0] as u32)
                                                                .wrapping_add(0x10d8));
                                                            c.g[A0][0] = c.lh((c.g[V0][0] as u32)
                                                                .wrapping_add(0x238));
                                                            c.g[V1][0] = c.lw((c.g[V0][0] as u32)
                                                                .wrapping_add(0x23c));
                                                            let t = c.g[V1][0] as u32;
                                                            c.g[RA][0] = sx(0x0020ff7c);
                                                            c.g[A0][0] = sx((c.g[T0][0] as u32)
                                                                .wrapping_add(c.g[A0][0] as u32));
                                                            call_ptr(c, t, 0x0020ff7c)?;
                                                            c.g[AT][0] = 0x42700000;
                                                            c.mtc1(1, 0);
                                                            c.sub_s(25, 23, 0);
                                                            let t = (c.g[S4][0] as i64) <= 0;
                                                            c.add_s(24, 27, 0);
                                                            if t {
                                                                break 'b_210240;
                                                            } else {
                                                                c.cycles += 4;
                                                                c.lwc1(
                                                                    28,
                                                                    (c.g[GP][0] as u32)
                                                                        .wrapping_sub(0x54b4),
                                                                );
                                                                c.mov_s(22, 20);
                                                                c.g[V1][0] = 0x4d0000;
                                                                'l_20ffa0: loop {
                                                                    'b_210234: {
                                                                        'b_210230: {
                                                                            c.cycles += 9;
                                                                            c.g[V0][0] = 0x18;
                                                                            c.g[V1][0] =
                                                                                sx((c.g[V1][0]
                                                                                    as u32)
                                                                                    .wrapping_sub(
                                                                                        0x7430,
                                                                                    ));
                                                                            c.lo[0] = c.g[V1][0];
                                                                            c.madd(0, 2, 16, 2);
                                                                            c.lwc1(
                                                                                0,
                                                                                c.g[V0][0] as u32,
                                                                            );
                                                                            c.c_lt_s(0, 26);
                                                                            let t = c.fcc();
                                                                            c.g[S1][0] =
                                                                                sx((c.g[S0][0]
                                                                                    as u32)
                                                                                    .wrapping_add(
                                                                                        0x1,
                                                                                    ));
                                                                            if t {
                                                                                break 'b_210230;
                                                                            } else {
                                                                                c.cycles += 4;
                                                                                c.c_lt_s(29, 0);
                                                                                if c.fcc() {
                                                                                    c.g[S0][0] =
                                                                                        c.g[S1][0];
                                                                                    break 'b_210234;
                                                                                } else {
                                                                                    'b_21002c: {
                                                                                        c.cycles +=
                                                                                            7;
                                                                                        c.sub_s(
                                                                                            0, 0,
                                                                                            26,
                                                                                        );
                                                                                        c.lwc1(1, (c.g[S2][0] as u32).wrapping_add(0x30));
                                                                                        c.g[A0]
                                                                                            [0] =
                                                                                            0xc;
                                                                                        c.g[V1]
                                                                                            [0] =
                                                                                            0x8;
                                                                                        c.mul_s(
                                                                                            0, 0, 1,
                                                                                        );
                                                                                        let t = c.g[S5][0] == c.g[S0][0];
                                                                                        c.sub_s(
                                                                                            20, 23,
                                                                                            0,
                                                                                        );
                                                                                        if t {
                                                                                            break 'b_21002c;
                                                                                        } else {
                                                                                            'b_210024: {
                                                                                                c.cycles += 11;
                                                                                                c.g[V0][0] = sx((c.g[S0][0] as u32) << 2);
                                                                                                c.g[V0][0] = sx((c.g[S6][0] as u32).wrapping_add(c.g[V0][0] as u32));
                                                                                                c.g[A0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x28));
                                                                                                c.g[V1][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x6c0));
                                                                                                c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x6c0));
                                                                                                c.g[A1][0] = c.lh((c.g[V1][0] as u32).wrapping_add(0x40));
                                                                                                c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x44));
                                                                                                let t = c.g[V0][0] as u32;
                                                                                                c.g[RA][0] = sx(0x00210014);
                                                                                                c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(c.g[A1][0] as u32));
                                                                                                call_ptr(c, t, 0x00210014)?;
                                                                                                let t = c.g[V0][0] == 0u64;
                                                                                                c.g[A0][0] = 0xd;
                                                                                                if t
                                                                                                {
                                                                                                    break 'b_210024;
                                                                                                } else {
                                                                                                    c.cycles += 2;
                                                                                                    let t = true;
                                                                                                    c.g[V1][0] = 0xa;
                                                                                                    if t {
break 'b_21002c;
} else {
break 'b_210024;
}
                                                                                                }
                                                                                            }
                                                                                            c.cycles += 2;
                                                                                            c.g[A0][0] = 0xe;
                                                                                            c.g[V1][0] = 0x9;
                                                                                            break 'b_21002c;
                                                                                        }
                                                                                    }
                                                                                    c.cycles += 14;
                                                                                    c.g[V1][0] = sx(
                                                                                        (c.g[V1][0]
                                                                                            as u32)
                                                                                            << 4,
                                                                                    );
                                                                                    c.g[V0][0] = sx((c.g[FP][0] as u32).wrapping_sub(0x73a8));
                                                                                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                                                                                    c.g[AT][0] =
                                                                                        0x3f000000;
                                                                                    c.mtc1(1, 1);
                                                                                    c.lwc1(0, (c.g[V1][0] as u32).wrapping_add(0x8));
                                                                                    c.g[S1][0] = sx((c.g[S0][0] as u32).wrapping_add(0x1));
                                                                                    c.g[T1][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0xc));
                                                                                    c.mul_s(
                                                                                        0, 0, 1,
                                                                                    );
                                                                                    c.sub_s(
                                                                                        4, 20, 0,
                                                                                    );
                                                                                    c.c_le_s(4, 27);
                                                                                    let t = c.fcc();
                                                                                    c.add_s(
                                                                                        5, 20, 0,
                                                                                    );
                                                                                    if t {
                                                                                        break 'b_210230;
                                                                                    } else {
                                                                                        c.cycles +=
                                                                                            4;
                                                                                        c.c_le_s(
                                                                                            23, 5,
                                                                                        );
                                                                                        if c.fcc() {
                                                                                            c.g[S0][0] = c.g[S1][0];
                                                                                            break 'b_210234;
                                                                                        } else {
                                                                                            'b_2100a8: {
                                                                                                'b_2100a0: {
                                                                                                    'b_210090: {
                                                                                                        c.cycles += 5;
                                                                                                        c.c_lt_s(4, 24);
                                                                                                        c.g[AT][0] = 0x3f800000;
                                                                                                        c.mtc1(1, 1);
                                                                                                        let t = !c.fcc();

                                                                                                        if t {
break 'b_210090;
} else {
c.cycles += 2;
let t = true;
c.sub_s(0, 24, 4);
if t {
break 'b_2100a0;
} else {
break 'b_210090;
}
}
                                                                                                    }
                                                                                                    c.cycles += 3;
                                                                                                    c.c_lt_s(25, 5);
                                                                                                    let t = !c.fcc();

                                                                                                    if t {
break 'b_2100a8;
} else {
c.cycles += 1;
c.sub_s(0, 5, 25);
break 'b_2100a0;
}
                                                                                                }
                                                                                                c.cycles += 2;
                                                                                                c.mul_s(0, 0, 28);
                                                                                                c.sub_s(1, 1, 0);
                                                                                                break 'b_2100a8;
                                                                                            }
                                                                                            'b_2100bc: {
                                                                                                c.cycles += 5;
                                                                                                c.mtc1(0, 0);
                                                                                                c.c_lt_s(1, 0);
                                                                                                if c.fcc() {
c.mov_s(1, 0);
break 'b_2100bc;
} else {
break 'b_2100bc;
}
                                                                                            }
                                                                                            'b_2100d4: {
                                                                                                c.cycles += 4;
                                                                                                c.lwc1(2, (c.g[T1][0] as u32).wrapping_add(0x10));
                                                                                                c.lwc1(3, (c.g[T1][0] as u32).wrapping_add(0x14));
                                                                                                let t = c.g[S3][0] != 0u64;
                                                                                                c.mov_s(0, 2);
                                                                                                if t
                                                                                                {
                                                                                                    break 'b_2100d4;
                                                                                                } else {
                                                                                                    c.cycles += 2;
                                                                                                    c.mov_s(2, 3);
                                                                                                    c.mov_s(3, 0);
                                                                                                    break 'b_2100d4;
                                                                                                }
                                                                                            }
                                                                                            c.cycles += 9;
                                                                                            c.g[AT][0] = 0x43000000;
                                                                                            c.mtc1(
                                                                                                1,
                                                                                                0,
                                                                                            );
                                                                                            c.g[T2][0] = sx((c.g[A0][0] as u32) << 5);
                                                                                            c.g[S1][0] = sx((c.g[S0][0] as u32).wrapping_add(0x1));
                                                                                            c.g[A0][0] = 0x3;
                                                                                            c.mul_s(0, 1, 0);
                                                                                            c.g[V0][0] = sx((c.g[SP][0] as u32).wrapping_add(0xac));
                                                                                            c.cvt_w_s(1, 0);
                                                                                            c.mfc1(
                                                                                                5,
                                                                                                1,
                                                                                            );
                                                                                            'l_2100f8: loop {
                                                                                                c.cycles += 7;
                                                                                                c.sw(c.g[V0][0] as u32, c.g[A1][0]);
                                                                                                c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x1));
                                                                                                let t = (c.g[A0][0] as i64) >= 0;
                                                                                                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x30));
                                                                                                if t
                                                                                                {
                                                                                                    if event_due(c) { deliver_event_here(c, 0x002100f8); }
                                                                                                    continue 'l_2100f8;
                                                                                                } else {
                                                                                                    'b_2101d4: {
                                                                                                        'b_210190: {
                                                                                                            c.cycles += 13;
                                                                                                            c.swc1(2, c.g[SP][0] as u32);
                                                                                                            c.lwc1(0, (c.g[T1][0] as u32).wrapping_add(0xc));
                                                                                                            c.swc1(3, (c.g[SP][0] as u32).wrapping_add(0x30));
                                                                                                            c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0x4));
                                                                                                            c.lwc1(1, (c.g[T1][0] as u32).wrapping_add(0xc));
                                                                                                            c.swc1(2, (c.g[SP][0] as u32).wrapping_add(0x60));
                                                                                                            c.swc1(1, (c.g[SP][0] as u32).wrapping_add(0x34));
                                                                                                            c.lwc1(2, (c.g[T1][0] as u32).wrapping_add(0x18));
                                                                                                            c.swc1(3, (c.g[SP][0] as u32).wrapping_add(0x90));
                                                                                                            c.swc1(2, (c.g[SP][0] as u32).wrapping_add(0x64));
                                                                                                            c.lwc1(0, (c.g[T1][0] as u32).wrapping_add(0x18));
                                                                                                            let t = c.g[S3][0] == 0u64;
                                                                                                            c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0x94));
                                                                                                            if t {
break 'b_210190;
} else {
c.cycles += 18;
c.lwc1(0, (c.g[V1][0] as u32).wrapping_add(0x4));
c.swc1(21, (c.g[SP][0] as u32).wrapping_add(0xc0));
c.sw((c.g[SP][0] as u32).wrapping_add(0xc8), 0u64);
c.add_s(0, 21, 0);
c.swc1(4, (c.g[SP][0] as u32).wrapping_add(0xc4));
c.swc1(22, (c.g[SP][0] as u32).wrapping_add(0xcc));
c.lq(2, (c.g[SP][0] as u32).wrapping_add(0xc0));
c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0xc0));
c.sw((c.g[SP][0] as u32).wrapping_add(0xc8), 0u64);
c.sq(2, (c.g[SP][0] as u32).wrapping_add(0x20));
c.lq(3, (c.g[SP][0] as u32).wrapping_add(0xc0));
c.swc1(21, (c.g[SP][0] as u32).wrapping_add(0xc0));
c.sw((c.g[SP][0] as u32).wrapping_add(0xc8), 0u64);
c.swc1(5, (c.g[SP][0] as u32).wrapping_add(0xc4));
c.sq(3, (c.g[SP][0] as u32).wrapping_add(0x50));
c.lq(4, (c.g[SP][0] as u32).wrapping_add(0xc0));
let t = true;
c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0xc0));
if t {
break 'b_2101d4;
} else {
break 'b_210190;
}
}
                                                                                                        }
                                                                                                        c.cycles += 17;
                                                                                                        c.lwc1(0, (c.g[V1][0] as u32).wrapping_add(0x4));
                                                                                                        c.sw((c.g[SP][0] as u32).wrapping_add(0xc8), 0u64);
                                                                                                        c.sub_s(0, 21, 0);
                                                                                                        c.swc1(4, (c.g[SP][0] as u32).wrapping_add(0xc4));
                                                                                                        c.swc1(22, (c.g[SP][0] as u32).wrapping_add(0xcc));
                                                                                                        c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0xc0));
                                                                                                        c.lq(2, (c.g[SP][0] as u32).wrapping_add(0xc0));
                                                                                                        c.swc1(21, (c.g[SP][0] as u32).wrapping_add(0xc0));
                                                                                                        c.sw((c.g[SP][0] as u32).wrapping_add(0xc8), 0u64);
                                                                                                        c.sq(2, (c.g[SP][0] as u32).wrapping_add(0x20));
                                                                                                        c.lq(3, (c.g[SP][0] as u32).wrapping_add(0xc0));
                                                                                                        c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0xc0));
                                                                                                        c.sw((c.g[SP][0] as u32).wrapping_add(0xc8), 0u64);
                                                                                                        c.swc1(5, (c.g[SP][0] as u32).wrapping_add(0xc4));
                                                                                                        c.sq(3, (c.g[SP][0] as u32).wrapping_add(0x50));
                                                                                                        c.lq(4, (c.g[SP][0] as u32).wrapping_add(0xc0));
                                                                                                        c.swc1(21, (c.g[SP][0] as u32).wrapping_add(0xc0));
                                                                                                        break 'b_2101d4;
                                                                                                    }
                                                                                                    c.cycles += 23;
                                                                                                    c.sw((c.g[SP][0] as u32).wrapping_add(0xc8), 0u64);
                                                                                                    c.sq(4, (c.g[SP][0] as u32).wrapping_add(0x80));
                                                                                                    c.lq(2, (c.g[SP][0] as u32).wrapping_add(0xc0));
                                                                                                    c.sq(2, (c.g[SP][0] as u32).wrapping_add(0xb0));
                                                                                                    c.g[T0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x854));
                                                                                                    c.g[V1][0] = 0xfffffffffffffc1f;
                                                                                                    c.g[A1][0] = 0x4;
                                                                                                    c.g[A2][0] = c.g[SP][0];
                                                                                                    c.g[A0][0] = c.lw((c.g[T0][0] as u32).wrapping_add(0xe84));
                                                                                                    c.g[A3][0] = 0u64;
                                                                                                    c.g[V0][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x8));
                                                                                                    c.g[V0][0] = c.g[V0][0] & c.g[V1][0];
                                                                                                    c.g[V0][0] = c.g[V0][0] | c.g[T2][0];
                                                                                                    c.sw((c.g[A0][0] as u32).wrapping_add(0x8), c.g[V0][0]);
                                                                                                    c.g[V0][0] = c.lw((c.g[T0][0] as u32).wrapping_add(0xe84));
                                                                                                    c.g[V1][0] = c.lw(c.g[T1][0] as u32);
                                                                                                    c.sh((c.g[V0][0] as u32).wrapping_add(0x10), c.g[V1][0]);
                                                                                                    c.g[T0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x854));
                                                                                                    c.g[V0][0] = c.lw((c.g[T0][0] as u32).wrapping_add(0x10d8));
                                                                                                    c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x238));
                                                                                                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x23c));
                                                                                                    let t = c.g[V1][0] as u32;
                                                                                                    c.g[RA][0] = sx(0x00210230);
                                                                                                    c.g[A0][0] = sx((c.g[T0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                                                                                                    call_ptr(c, t, 0x00210230)?;
                                                                                                    break 'b_210230;
                                                                                                }
                                                                                            }
                                                                                        }
                                                                                    }
                                                                                }
                                                                            }
                                                                        }
                                                                        c.cycles += 1;
                                                                        c.g[S0][0] = c.g[S1][0];
                                                                        break 'b_210234;
                                                                    }
                                                                    c.cycles += 3;
                                                                    c.g[V0][0] = ((c.g[S0][0]
                                                                        as i64)
                                                                        < (c.g[S4][0] as i64))
                                                                        as u64;
                                                                    let t = c.g[V0][0] != 0u64;
                                                                    c.g[V1][0] = 0x4d0000;
                                                                    if t {
                                                                        if event_due(c) {
                                                                            deliver_event_here(
                                                                                c, 0x0020ffa0,
                                                                            );
                                                                        }
                                                                        continue 'l_20ffa0;
                                                                    } else {
                                                                        break 'b_210240;
                                                                    }
                                                                }
                                                            }
                                                        }
                                                        c.cycles += 4;
                                                        c.g[A0][0] = 0x80;
                                                        c.g[V1][0] = 0x3;
                                                        c.g[V0][0] =
                                                            sx((c.g[SP][0] as u32)
                                                                .wrapping_add(0xac));
                                                        'l_210250: loop {
                                                            c.cycles += 7;
                                                            c.sw(c.g[V0][0] as u32, c.g[A0][0]);
                                                            c.g[V1][0] = sx((c.g[V1][0] as u32)
                                                                .wrapping_sub(0x1));
                                                            let t = (c.g[V1][0] as i64) >= 0;
                                                            c.g[V0][0] = sx((c.g[V0][0] as u32)
                                                                .wrapping_sub(0x30));
                                                            if t {
                                                                if event_due(c) {
                                                                    deliver_event_here(
                                                                        c, 0x00210250,
                                                                    );
                                                                }
                                                                continue 'l_210250;
                                                            } else {
                                                                'b_21052c: {
                                                                    c.cycles += 3;
                                                                    c.g[A1][0] = c
                                                                        .lw((c.g[S7][0] as u32)
                                                                            .wrapping_add(0x8));
                                                                    let t = c.g[A1][0] == 0u64;
                                                                    c.g[V1][0] = 0x530000;
                                                                    if t {
                                                                        break 'b_21052c;
                                                                    } else {
                                                                        'b_21029c: {
                                                                            c.cycles += 5;
                                                                            c.g[V0][0] = c.lw((c.g
                                                                                [V1][0]
                                                                                as u32)
                                                                                .wrapping_add(
                                                                                    0x8d0,
                                                                                ));
                                                                            c.g[V0][0] = sx(((c.g
                                                                                [V0][0]
                                                                                as u32)
                                                                                as i32
                                                                                >> 9)
                                                                                as u32);
                                                                            c.g[V0][0] =
                                                                                c.g[V0][0] & 0x1;
                                                                            let t =
                                                                                c.g[V0][0] == 0u64;
                                                                            c.g[S1][0] = 0x1;
                                                                            if t {
                                                                                break 'b_21029c;
                                                                            } else {
                                                                                c.cycles += 4;
                                                                                c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                                                                                c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0xc0));
                                                                                c.g[A0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x88));
                                                                                if c.g[A0][0] != 0 {
                                                                                    c.g[S1][0] =
                                                                                        0u64;
                                                                                }
                                                                                break 'b_21029c;
                                                                            }
                                                                        }
                                                                        c.cycles += 2;
                                                                        let t = (c.g[A1][0] as i64)
                                                                            <= 0;
                                                                        c.g[A0][0] = 0u64;
                                                                        if t {
                                                                            break 'b_21052c;
                                                                        } else {
                                                                            c.cycles += 9;
                                                                            c.g[V0][0] = 0x4d0000;
                                                                            c.g[AT][0] = 0x3f000000;
                                                                            c.mtc1(1, 22);
                                                                            c.lwc1(
                                                                                28,
                                                                                (c.g[GP][0] as u32)
                                                                                    .wrapping_sub(
                                                                                        0x54b0,
                                                                                    ),
                                                                            );
                                                                            c.g[S4][0] =
                                                                                sx((c.g[V0][0]
                                                                                    as u32)
                                                                                    .wrapping_sub(
                                                                                        0x7358,
                                                                                    ));
                                                                            c.g[AT][0] = 0x3f800000;
                                                                            c.mtc1(1, 20);
                                                                            c.g[V1][0] = c.lw((c.g
                                                                                [SP][0]
                                                                                as u32)
                                                                                .wrapping_add(
                                                                                    0xd0,
                                                                                ));
                                                                            'l_2102c8: loop {
                                                                                'b_21051c: {
                                                                                    'b_210518: {
                                                                                        c.cycles +=
                                                                                            7;
                                                                                        c.g[V0][0] = sx((c.g[A0][0] as u32) << 3);
                                                                                        c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[V1][0] as u32));
                                                                                        c.lwc1(1, (c.g[V0][0] as u32).wrapping_add(0x4));
                                                                                        c.c_lt_s(
                                                                                            1, 26,
                                                                                        );
                                                                                        let t =
                                                                                            c.fcc();
                                                                                        c.g[S0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x1));
                                                                                        if t {
                                                                                            break 'b_210518;
                                                                                        } else {
                                                                                            c.cycles += 4;
                                                                                            c.c_lt_s(29, 1);
                                                                                            if c.fcc() {
c.g[V0][0] = c.lw((c.g[S7][0] as u32).wrapping_add(0x8));
break 'b_21051c;
} else {
'b_210310: {
c.cycles += 4;
c.g[V1][0] = c.lw(c.g[V0][0] as u32);
c.g[V0][0] = 0x1;
if c.g[V1][0] != c.g[V0][0] {
c.sub_s(1, 1, 26);
break 'b_210310;
} else {
c.cycles += 2;
if c.g[S1][0] == 0u64 {
c.g[V0][0] = c.lw((c.g[S7][0] as u32).wrapping_add(0x8));
break 'b_21051c;
} else {
c.cycles += 1;
c.sub_s(1, 1, 26);
break 'b_210310;
}
}
}
c.cycles += 16;
c.lwc1(0, (c.g[S2][0] as u32).wrapping_add(0x30));
c.g[V0][0] = sx((c.g[V1][0] as u32) << 4);
c.g[S0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x1));
c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[S4][0] as u32));
c.mul_s(1, 1, 0);
c.lwc1(2, (c.g[V0][0] as u32).wrapping_add(0x4));
c.lwc1(0, (c.g[V0][0] as u32).wrapping_add(0x8));
c.g[T1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0xc));
c.mul_s(7, 2, 22);
c.mul_s(0, 0, 22);
c.sub_s(1, 23, 1);
c.sub_s(5, 1, 0);
c.c_le_s(5, 27);
let t = c.fcc();
c.add_s(6, 1, 0);
if t {
break 'b_210518;
} else {
c.cycles += 4;
c.c_le_s(23, 6);
if c.fcc() {
c.g[V0][0] = c.lw((c.g[S7][0] as u32).wrapping_add(0x8));
break 'b_21051c;
} else {
'b_210394: {
'b_21038c: {
'b_21037c: {
c.cycles += 5;
c.c_lt_s(5, 24);
c.g[AT][0] = 0x3f800000;
c.mtc1(1, 2);
let t = !c.fcc();

if t {
break 'b_21037c;
} else {
c.cycles += 2;
let t = true;
c.sub_s(0, 24, 5);
if t {
break 'b_21038c;
} else {
break 'b_21037c;
}
}
}
c.cycles += 3;
c.c_lt_s(25, 6);
let t = !c.fcc();

if t {
break 'b_210394;
} else {
c.cycles += 1;
c.sub_s(0, 6, 25);
break 'b_21038c;
}
}
c.cycles += 2;
c.mul_s(0, 0, 28);
c.sub_s(2, 2, 0);
break 'b_210394;
}
'b_2103a8: {
c.cycles += 5;
c.mtc1(0, 0);
c.c_lt_s(2, 0);
if c.fcc() {
c.mov_s(2, 0);
break 'b_2103a8;
} else {
break 'b_2103a8;
}
}
'b_2103c8: {
'b_2103c0: {
c.cycles += 3;
c.lwc1(3, (c.g[T1][0] as u32).wrapping_add(0x10));
let t = c.g[S3][0] == 0u64;
c.lwc1(4, (c.g[T1][0] as u32).wrapping_add(0x14));
if t {
break 'b_2103c0;
} else {
c.cycles += 3;
c.add_s(0, 3, 4);
let t = true;
c.mul_s(3, 0, 22);
if t {
break 'b_2103c8;
} else {
break 'b_2103c0;
}
}
}
c.cycles += 2;
c.add_s(0, 3, 4);
c.mul_s(4, 0, 22);
break 'b_2103c8;
}
c.cycles += 20;
c.swc1(3, c.g[SP][0] as u32);
c.g[S0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x1));
c.g[AT][0] = 0x43000000;
c.mtc1(1, 0);
c.g[V1][0] = 0x3;
c.lwc1(1, (c.g[T1][0] as u32).wrapping_add(0xc));
c.g[V0][0] = sx((c.g[SP][0] as u32).wrapping_add(0xac));
c.swc1(4, (c.g[SP][0] as u32).wrapping_add(0x30));
c.mul_s(0, 2, 0);
c.swc1(1, (c.g[SP][0] as u32).wrapping_add(0x4));
c.lwc1(2, (c.g[T1][0] as u32).wrapping_add(0xc));
c.cvt_w_s(1, 0);
c.mfc1(4, 1);
c.swc1(3, (c.g[SP][0] as u32).wrapping_add(0x60));
c.swc1(2, (c.g[SP][0] as u32).wrapping_add(0x34));
c.lwc1(1, (c.g[T1][0] as u32).wrapping_add(0x18));
c.swc1(4, (c.g[SP][0] as u32).wrapping_add(0x90));
c.swc1(1, (c.g[SP][0] as u32).wrapping_add(0x64));
c.lwc1(0, (c.g[T1][0] as u32).wrapping_add(0x18));
c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0x94));
'l_210418: loop {
c.cycles += 7;
c.sw(c.g[V0][0] as u32, c.g[A0][0]);
c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_sub(0x1));
let t = (c.g[V1][0] as i64) >= 0;
c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x30));
if t {
if event_due(c) { deliver_event_here(c, 0x00210418); } continue 'l_210418;
} else {
'b_2104bc: {
'b_210480: {
c.cycles += 2;
if c.g[S3][0] == 0u64 {
c.sub_s(0, 21, 7);
break 'b_210480;
} else {
c.cycles += 17;
c.swc1(21, (c.g[SP][0] as u32).wrapping_add(0xc0));
c.add_s(0, 21, 7);
c.sw((c.g[SP][0] as u32).wrapping_add(0xc8), 0u64);
c.swc1(5, (c.g[SP][0] as u32).wrapping_add(0xc4));
c.swc1(20, (c.g[SP][0] as u32).wrapping_add(0xcc));
c.lq(2, (c.g[SP][0] as u32).wrapping_add(0xc0));
c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0xc0));
c.sw((c.g[SP][0] as u32).wrapping_add(0xc8), 0u64);
c.sq(2, (c.g[SP][0] as u32).wrapping_add(0x20));
c.lq(3, (c.g[SP][0] as u32).wrapping_add(0xc0));
c.swc1(21, (c.g[SP][0] as u32).wrapping_add(0xc0));
c.sw((c.g[SP][0] as u32).wrapping_add(0xc8), 0u64);
c.swc1(6, (c.g[SP][0] as u32).wrapping_add(0xc4));
c.sq(3, (c.g[SP][0] as u32).wrapping_add(0x50));
c.lq(4, (c.g[SP][0] as u32).wrapping_add(0xc0));
let t = true;
c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0xc0));
if t {
break 'b_2104bc;
} else {
break 'b_210480;
}
}
}
c.cycles += 15;
c.sw((c.g[SP][0] as u32).wrapping_add(0xc8), 0u64);
c.swc1(5, (c.g[SP][0] as u32).wrapping_add(0xc4));
c.swc1(20, (c.g[SP][0] as u32).wrapping_add(0xcc));
c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0xc0));
c.lq(2, (c.g[SP][0] as u32).wrapping_add(0xc0));
c.swc1(21, (c.g[SP][0] as u32).wrapping_add(0xc0));
c.sw((c.g[SP][0] as u32).wrapping_add(0xc8), 0u64);
c.sq(2, (c.g[SP][0] as u32).wrapping_add(0x20));
c.lq(3, (c.g[SP][0] as u32).wrapping_add(0xc0));
c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0xc0));
c.sw((c.g[SP][0] as u32).wrapping_add(0xc8), 0u64);
c.swc1(6, (c.g[SP][0] as u32).wrapping_add(0xc4));
c.sq(3, (c.g[SP][0] as u32).wrapping_add(0x50));
c.lq(4, (c.g[SP][0] as u32).wrapping_add(0xc0));
c.swc1(21, (c.g[SP][0] as u32).wrapping_add(0xc0));
break 'b_2104bc;
}
c.cycles += 23;
c.sw((c.g[SP][0] as u32).wrapping_add(0xc8), 0u64);
c.sq(4, (c.g[SP][0] as u32).wrapping_add(0x80));
c.lq(2, (c.g[SP][0] as u32).wrapping_add(0xc0));
c.sq(2, (c.g[SP][0] as u32).wrapping_add(0xb0));
c.g[T0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x854));
c.g[V1][0] = 0xfffffffffffffc1f;
c.g[A1][0] = 0x4;
c.g[A2][0] = c.g[SP][0];
c.g[A0][0] = c.lw((c.g[T0][0] as u32).wrapping_add(0xe84));
c.g[A3][0] = 0u64;
c.g[V0][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x8));
c.g[V0][0] = c.g[V0][0] & c.g[V1][0];
c.g[V0][0] = c.g[V0][0] | 0x160;
c.sw((c.g[A0][0] as u32).wrapping_add(0x8), c.g[V0][0]);
c.g[V0][0] = c.lw((c.g[T0][0] as u32).wrapping_add(0xe84));
c.g[V1][0] = c.lw(c.g[T1][0] as u32);
c.sh((c.g[V0][0] as u32).wrapping_add(0x10), c.g[V1][0]);
c.g[T0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x854));
c.g[V0][0] = c.lw((c.g[T0][0] as u32).wrapping_add(0x10d8));
c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x238));
c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x23c));
let t = c.g[V1][0] as u32;
c.g[RA][0] = sx(0x00210518);
c.g[A0][0] = sx((c.g[T0][0] as u32).wrapping_add(c.g[A0][0] as u32));
call_ptr(c, t, 0x00210518)?;
break 'b_210518;
}
}
}
}
}
                                                                                        }
                                                                                    }
                                                                                    c.cycles += 1;
                                                                                    c.g[V0][0] = c.lw((c.g[S7][0] as u32).wrapping_add(0x8));
                                                                                    break 'b_21051c;
                                                                                }
                                                                                c.cycles += 4;
                                                                                c.g[A0][0] =
                                                                                    c.g[S0][0];
                                                                                c.g[V0][0] = ((c.g
                                                                                    [A0][0]
                                                                                    as i64)
                                                                                    < (c.g[V0][0]
                                                                                        as i64))
                                                                                    as u64;
                                                                                let t = c.g[V0][0]
                                                                                    != 0u64;
                                                                                c.g[V1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0xd0));
                                                                                if t {
                                                                                    if event_due(c)
                                                                                    {
                                                                                        deliver_event_here(c, 0x002102c8);
                                                                                    }
                                                                                    continue 'l_2102c8;
                                                                                } else {
                                                                                    break 'b_21052c;
                                                                                }
                                                                            }
                                                                        }
                                                                    }
                                                                }
                                                                c.cycles += 10;
                                                                c.g[A0][0] = c
                                                                    .lw((c.g[GP][0] as u32)
                                                                        .wrapping_sub(0x854));
                                                                c.g[V0][0] = c
                                                                    .lw((c.g[A0][0] as u32)
                                                                        .wrapping_add(0xe84));
                                                                c.g[A1][0] = c
                                                                    .lw((c.g[A0][0] as u32)
                                                                        .wrapping_add(0x10d8));
                                                                c.g[V0][0] = sx((c.g[V0][0]
                                                                    as u32)
                                                                    .wrapping_sub(0x14));
                                                                c.sw(
                                                                    (c.g[A0][0] as u32)
                                                                        .wrapping_add(0xe84),
                                                                    c.g[V0][0],
                                                                );
                                                                c.g[V1][0] = c
                                                                    .lh((c.g[A1][0] as u32)
                                                                        .wrapping_add(0x100));
                                                                c.g[V0][0] = c
                                                                    .lw((c.g[A1][0] as u32)
                                                                        .wrapping_add(0x104));
                                                                let t = c.g[V0][0] as u32;
                                                                c.g[RA][0] = sx(0x00210550);
                                                                c.g[A0][0] = sx((c.g[A0][0]
                                                                    as u32)
                                                                    .wrapping_add(
                                                                        c.g[V1][0] as u32,
                                                                    ));
                                                                call_ptr(c, t, 0x00210550)?;
                                                                c.sw(
                                                                    (c.g[S2][0] as u32)
                                                                        .wrapping_add(0x34),
                                                                    c.g[S5][0],
                                                                );
                                                                break 'b_210554;
                                                            }
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
            c.cycles += 1;
            c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x170));
            break 'b_210558;
        }
        c.cycles += 21;
        c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x160));
        c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x150));
        c.lq(19, (c.g[SP][0] as u32).wrapping_add(0x140));
        c.lq(20, (c.g[SP][0] as u32).wrapping_add(0x130));
        c.lq(21, (c.g[SP][0] as u32).wrapping_add(0x120));
        c.lq(22, (c.g[SP][0] as u32).wrapping_add(0x110));
        c.lq(23, (c.g[SP][0] as u32).wrapping_add(0x100));
        c.lq(30, (c.g[SP][0] as u32).wrapping_add(0xf0));
        c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0xe0));
        c.lwc1(29, (c.g[SP][0] as u32).wrapping_add(0x1c8));
        c.lwc1(28, (c.g[SP][0] as u32).wrapping_add(0x1c0));
        c.lwc1(27, (c.g[SP][0] as u32).wrapping_add(0x1b8));
        c.lwc1(26, (c.g[SP][0] as u32).wrapping_add(0x1b0));
        c.lwc1(25, (c.g[SP][0] as u32).wrapping_add(0x1a8));
        c.lwc1(24, (c.g[SP][0] as u32).wrapping_add(0x1a0));
        c.lwc1(23, (c.g[SP][0] as u32).wrapping_add(0x198));
        c.lwc1(22, (c.g[SP][0] as u32).wrapping_add(0x190));
        c.lwc1(21, (c.g[SP][0] as u32).wrapping_add(0x188));
        c.lwc1(20, (c.g[SP][0] as u32).wrapping_add(0x180));
        let t = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x1d0));
        c.pc = t;
        return Ok(());
    });
}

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

    use crate::difftest::fakes::covered;
    use crate::difftest::fakes::machine;
    use crate::difftest::fakes::vtable;

    use crate::difftest::fakes::LOG_RESULTS;
    use crate::difftest::fill;

    use crate::difftest::Rng;
    use crate::difftest::DATA;
    use crate::difftest::GAME_GP;

    pub(crate) use crate::game::fe::feasyncfile::tests::gp_at;

    use ssx3_ee as ee;

    // ------------------------------------------------------------------
    // Race progress / game state.

    pub(crate) use crate::game::ai::rider::tests::meter;

    pub(crate) fn draw_progress_meter_setup(c: &mut Cpu, seed: u32) {
        use meter::*;
        crate::difftest::elf_image(c);
        let mut r = machine(c, seed, 0x0020_eda0, 24);
        // Early outs: HUD hidden, meter off, no player, no meter definition.
        let early = seed % 10;
        c.bus.write32(gp_at(-0x990), (early == 0) as u32);
        c.bus.write32(gp_at(-0x994), (early != 1) as u32);
        c.bus.write32(gp_at(-0x998), MARKERS);
        c.bus
            .write32(gp_at(-0x9a0), if early == 2 { 0 } else { METER });
        c.bus.write32(gp_at(-0x98c), FONT);
        c.bus.write32(gp_at(-0x848), WORLD);
        c.bus.write32(gp_at(-0x854), RENDERER);
        for off in [0x1dc4, 0x1dc8, 0x1dd8] {
            c.bus.write32(gp_at(off), r.next_u32() & 1);
        }
        c.g[A0][0] = HUD as u64;
        c.g[A1][0] = if early == 3 { 0 } else { PLAYER as u64 };
        fill(c, &mut r, HUD, 0x10);
        for i in 0..8 {
            c.bus.write32(HUD + 4 * i, r.f32(400.0));
        }
        c.bus.write32(HUD + 0x34, r.next_u32() % 4);
        // Rider vtable: slot 0x38 (the player's racer slot, a fake).
        let vt = vtable(c, &mut r, &[0x38, 0x40]);
        c.bus.write32(PLAYER + 0x6c0, vt);
        // Slot 0x40 (asked of every other racer) is a real 0/1 function.
        c.bus
            .write32(vt + 0x44, if seed % 3 == 0 { RET1 } else { RET0 });
        let slot = r.next_u32() % 6;
        c.bus.write32(LOG_RESULTS, slot);
        // World -> race manager -> race; mode flag (+0x88).
        c.bus.write32(WORLD + 0x84, RACE_MAN);
        c.bus.write32(WORLD + 0xc0, MODE);
        c.bus.write32(MODE + 0x88, r.next_u32() & 1);
        c.bus.write32(RACE_MAN + 0xc, RACE);
        c.bus.write32(RACE + 0x78, r.next_u32() % 8);
        for i in 0..8 {
            let racer = RACERS + 0x800 * i;
            c.bus.write32(RACE + 0x28 + 4 * i, racer);
            c.bus.write32(racer + 0x6c0, vt);
        }
        // Racer progress: distances around the player's so some fall
        // inside the +-5000 window and some outside.
        for i in 0..6 {
            let e = PROGRESS + 0x18 * i;
            for w in 0..5 {
                c.bus.write32(e + 4 * w, r.f32(9000.0));
            }
            c.bus.write32(e + 0x14, r.next_u32() & 1);
        }
        // Style table entries {f32, f32, f32, ptr}; the pointed-to records
        // hold a colour word and a few floats.
        for i in 0..10 {
            let e = STYLE_TABLE + 0x10 * i;
            for w in 0..3 {
                c.bus.write32(e + 4 * w, r.f32(300.0));
            }
            let rec = STYLES + 0x40 * i;
            c.bus.write32(e + 0xc, rec);
            c.bus.write32(rec, r.next_u32());
            for w in 1..8 {
                c.bus.write32(rec + 4 * w, r.f32(300.0));
            }
        }
        for w in 0..8 {
            c.bus.write32(VECS + 4 * w, r.f32(2.0));
        }
        c.bus.write32(FLAGS, r.next_u32());
        // Meter definition: +0x8 marker count, +0x10 course length.
        fill(c, &mut r, METER, 8);
        c.bus.write32(METER + 0x8, r.next_u32() % 4);
        c.bus.write32(
            METER + 0x10,
            (5000.0 + (r.next_u32() % 20000) as f32).to_bits(),
        );
        for i in 0..4 {
            c.bus.write32(MARKERS + 8 * i, r.next_u32() % 3);
            c.bus.write32(MARKERS + 8 * i + 4, r.f32(9000.0));
        }
        // Renderer: vtable slots begin/state/draw/end, GS packet buffer.
        let rvt = vtable(c, &mut r, &[0xf8, 0x100, 0x110, 0x238]);
        c.bus.write32(RENDERER + 0x10d8, rvt);
        c.bus.write32(RENDERER + 0xe84, PACKET);
        fill(c, &mut r, PACKET, 0x10);
        c.pc = 0x0020_eda0;
    }

    /// Every early out, and the full meter with 0..7 racers, markers in and
    /// out of the window, and unwinds at the renderer calls.
    #[test]
    fn c_ov_state_hud1p_draw_progress_meter_matches() {
        covered(
            ee::s05::f_0020eda0__generated,
            c_ov_state_hud1p_draw_progress_meter,
            200,
            &draw_progress_meter_setup,
        );
    }

    // ---- cAngerFX_Render (0x2d5048) ----

    /// Guest functions that just return 0 / 1 (`GameProcess_v09`,
    /// `WorldObj_v16`), for vtable slots whose result picks a branch.
    pub(crate) const RET0: u32 = 0x0036_0758;

    pub(crate) const RET1: u32 = 0x0036_0910;

    // ---------------------------------------- cOVStateHUD1P_UpdateRaceProgress

    use crate::difftest::fakes::FAKE;

    // RaceProgress_ProjectRider ------------------------------------------

    // RaceProgress_UpdateRider -------------------------------------------

    // -------------------------------------------------------- lobby pages

    /// A float word for `HUDMeter_SetRect`'s inputs: edge cases and ordinary values.
    pub(crate) fn oc770_float(r: &mut Rng) -> u32 {
        if r.next_u32() % 3 == 0 {
            r.edge_f32()
        } else {
            r.f32(300.0)
        }
    }

    use crate::difftest::elf_image;
    use crate::difftest::fakes::check_reaching;

    pub(crate) fn oc981_w(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    /// Fill a row of random floats at `a` (`n` words, range +-`range`).
    pub(crate) fn oc981_floats(
        c: &mut Cpu,
        r: &mut crate::difftest::Rng,
        a: u32,
        n: u32,
        range: f32,
    ) {
        for k in 0..n {
            let v = r.f32(range);
            c.bus.write32(a + 4 * k, v);
        }
    }

    /// `cOVStateHUD1P::DrawProgressMeterMP`: early outs (HUD off, no radar
    /// header, no rider, no course), own rider index 0 (the real leaf at
    /// 0x1406c0) or 1..5 (forced fake result), racers of both kinds (human
    /// or AI through the vtable at +0x44: fake or the leaf), 0..6 racers
    /// near and far from the meter range, 0..6 course markers of types 0..3
    /// (type 1 hidden in timed events), both sides, the fade at either end
    /// and the clipped icons. The renderer's vtable slots are fakes, the draw
    /// state stack and the rate-limit table are real memory.
    #[test]
    fn c_ov_state_hud1_p_draw_progress_meter_mp_matches() {
        check_reaching(
            ee::s05::f_0020fb40__generated,
            c_ov_state_hud1_p_draw_progress_meter_mp,
            300,
            &[
                0x0020_fbe0,
                0x0020_fd6c,
                0x0020_fe74,
                0x0020_ff7c,
                0x0021_0014,
                0x0021_0230,
                0x0021_0518,
                0x0021_0550,
            ],
            &|c, seed| {
                let mut r = machine(c, seed, 0x20fb40, 24);
                elf_image(c);
                c.pc = 0x0020_fb40;
                let gp = GAME_GP;
                let this = DATA + 0x9000;
                let rider = DATA + 0x1000;
                let world = DATA + 0x100;
                let race = DATA + 0x200;
                let list = DATA + 0x300;
                let my_vt = DATA + 0x8800;
                let course = DATA + 0xb800;
                let markers = DATA + 0xb000;
                let renderer = DATA + 0xc000;
                let rvt = DATA + 0xd000;
                let table = 0x004c_8bc8u32;
                let icons = 0x004c_8c58u32;
                // Early-out flags.
                oc981_w(c, gp - 0x990, (seed % 11 == 0) as u32);
                oc981_w(c, gp - 0x994, (seed % 13 != 0) as u32);
                oc981_w(c, gp - 0x998, markers);
                oc981_w(c, gp - 0x9a0, if seed % 19 == 0 { 0 } else { course });
                oc981_w(c, gp - 0x848, world);
                oc981_w(c, gp - 0x854, renderer);
                c.g[A0][0] = sx(this);
                c.g[A1][0] = if seed % 17 == 0 { 0 } else { sx(rider) };
                c.g[A2][0] = (seed % 2) as u64;
                // The player's rider: getAIIndex (vtable +0x38/+0x3c).
                oc981_w(c, rider + 0x6c0, my_vt);
                c.bus
                    .write16(my_vt + 0x38, ((r.next_u32() % 16) * 4) as u16);
                let me = if seed % 7 == 0 { 0 } else { 1 + seed % 5 };
                if me == 0 {
                    oc981_w(c, my_vt + 0x3c, 0x0014_06c0);
                } else {
                    oc981_w(c, my_vt + 0x3c, FAKE);
                    oc981_w(c, LOG_RESULTS, me);
                }
                // The world: race object, rider list, racer count.
                let n = r.next_u32() % 7;
                oc981_w(c, world + 0x84, race);
                oc981_w(c, race + 0xc, list);
                oc981_w(c, list + 0x78, n);
                oc981_w(c, world + 0xc0, DATA + 0x400);
                oc981_w(c, DATA + 0x400 + 0x88, (r.next_u32() % 2) as u32);
                oc981_w(
                    c,
                    0x0053_08d0,
                    if r.next_u32() % 3 == 0 { 0 } else { 1 << 9 },
                );
                for i in 0..6u32 {
                    let rd = DATA + 0x2000 + 0x800 * i;
                    let vt = DATA + 0x8000 + 0x100 * i;
                    oc981_w(c, list + 0x28 + 4 * i, rd);
                    oc981_w(c, rd + 0x6c0, vt);
                    c.bus.write16(vt + 0x40, ((r.next_u32() % 16) * 4) as u16);
                    // isHuman: pointer (fake) or 0 (the leaf).
                    let f = if r.next_u32() % 2 == 0 {
                        FAKE + 0x10
                    } else {
                        0x0014_06c0
                    };
                    oc981_w(c, vt + 0x44, f);
                }
                // The meter's geometry and last rider index.
                let top = 50.0 + (r.next_u32() % 100) as f32;
                let height = 150.0 + (r.next_u32() % 100) as f32;
                oc981_w(c, this + 0x20, ((r.next_u32() % 400) as f32).to_bits());
                oc981_w(c, this + 0x24, top.to_bits());
                oc981_w(
                    c,
                    this + 0x28,
                    (20.0f32 + (r.next_u32() % 20) as f32).to_bits(),
                );
                oc981_w(c, this + 0x2c, height.to_bits());
                let scale = height / 10000.0 * (0.7 + (r.next_u32() % 7) as f32 * 0.1);
                oc981_w(c, this + 0x30, scale.to_bits());
                oc981_w(c, this + 0x34, if r.next_u32() % 3 == 0 { me } else { 9 });
                // Racer table: dist +8, pos +0xc, rel +0x10, relValid +0x14.
                let my_dist = 3000.0f32 + (r.next_u32() % 4000) as f32;
                let my_pos = (r.next_u32() % 4000) as f32;
                for i in 0..6u32 {
                    let row = table + 0x18 * i;
                    let (dist, pos) = if i == me {
                        (my_dist, my_pos)
                    } else {
                        let a = r.f32(6000.0);
                        let b = r.f32(3000.0);
                        (my_dist + f32::from_bits(a), my_pos + f32::from_bits(b))
                    };
                    oc981_w(c, row + 8, dist.to_bits());
                    oc981_w(c, row + 0xc, pos.to_bits());
                    oc981_floats(c, &mut r, row + 0x10, 1, 2500.0);
                    oc981_w(c, row + 0x14, (r.next_u32() % 2) as u32);
                }
                // Icon table: w +4, h +8, texture +0xc (handle, then uv rect).
                for k in 0..11u32 {
                    let row = icons + 0x10 * k;
                    let tex = DATA + 0xa000 + 0x40 * k;
                    oc981_w(c, row + 4, (4.0f32 + (r.next_u32() % 20) as f32).to_bits());
                    oc981_w(c, row + 8, (4.0f32 + (r.next_u32() % 20) as f32).to_bits());
                    oc981_w(c, row + 0xc, tex);
                    oc981_w(c, tex, r.next_u32() % 64);
                    oc981_floats(c, &mut r, tex + 4, 7, 64.0);
                }
                // Course markers: type +0, dist +4.
                oc981_w(c, course + 8, r.next_u32() % 7);
                for i in 0..6u32 {
                    let m = markers + 8 * i;
                    oc981_w(c, m, r.next_u32() % 4);
                    let d = my_dist + f32::from_bits(r.f32(6000.0));
                    oc981_w(c, m + 4, d.to_bits());
                }
                // The renderer: draw-state stack and the vtable of fakes.
                oc981_w(c, renderer + 0xe84, DATA + 0xc800);
                oc981_w(c, DATA + 0xc800 + 4, r.next_u32());
                oc981_w(c, DATA + 0xc800 + 8, r.next_u32());
                oc981_w(c, renderer + 0x10d8, rvt);
                for (i, off) in [0xf8u32, 0x110, 0x238, 0x100].into_iter().enumerate() {
                    c.bus.write16(rvt + off, ((r.next_u32() % 16) * 4) as u16);
                    oc981_w(c, rvt + off + 4, FAKE + 0x20 + 0x10 * i as u32);
                }
            },
        );
    }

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
