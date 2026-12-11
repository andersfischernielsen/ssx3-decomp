//! `src/fe/festateloadscreen.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::call::call_ptr;
use crate::call::guest;

use crate::call::Callee;
use crate::call::Flow;
use crate::call::Frame;

use crate::events::deliver_event_here;
use crate::events::event_due;

pub(crate) use crate::game::fe::feasyncfile::gp as gp_3;
pub(crate) use crate::game::fe::feasyncfile::lh_r;
pub(crate) use crate::game::fe::feasyncfile::low_2;

pub(crate) use crate::game::fe::feasyncfile::lw_r;
pub(crate) use crate::game::fe::feasyncfile::p_6 as p_2;

pub(crate) use crate::game::fe::festateloadhint::oc1009_base_minus;
pub(crate) use crate::game::fe::festateloadhint::oc1009_ea;
pub(crate) use crate::game::fe::festateloadhint::oc1009_gp_minus;

use crate::guest::Addr;
use ssx3_ee as ee;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::vu0::Src;
use ssx3_ee_rt::vu0::W;
use ssx3_ee_rt::vu0::Y;
use ssx3_ee_rt::vu0::Z;
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[
    (0x0023_3930, cfe_load_screen_unload, "cFELoadScreen_Unload"),
    (
        0x0023_3cd8,
        game_state_finish_update,
        "GameStateFinish_Update",
    ),
    (
        0x0023_43b0,
        game_state_pre_race_load_update,
        "GameStatePreRaceLoad_Update",
    ),
    (0x0023_3438, fe_load_screen_load, "cFELoadScreen_Load"),
    (
        0x0023_3640,
        fe_load_screen_load_pictures,
        "cFELoadScreen_LoadPictures",
    ),
];

// ---------------------------------------------------------------------------
// Callees the generator emitted as direct calls (the readable alias, which
// dispatches through the override slot) and as cross-shard `call_indirect`s.

pub(crate) mod callee {

    pub(crate) use crate::game::fe::feasyncfile::callee::APP_MODULE_RENDER_FADE;
}

// ---------------------------------------------------------------------------
// Game-state constructors. Each installs two vtables back to back (only the
// second survives at the same slot), clears the global game-state pointer at
// `gp-0x488`, and fills a small set of state words.

// ---------------------------------------------------------------------------
// Screen rendering.

/// The shared body of the three `Render` methods (0x232da8, 0x233390,
/// 0x2339f8): look up the app module (`gp-0x854`), call its `canRender` slot
/// (`vtable[0x88]/[0x8c]`); unless it says no, draw the fade
/// (`AppModule_RenderFade`), optionally refresh the widget (`0x397df8`), then
/// call the module's `render` slot (`vtable[0xa0]/[0xa4]`) and return 1.
pub(crate) fn render_screen(c: &mut Cpu, rets: [u32; 4]) -> Flow {
    c.cycles += 12;
    let frame = Frame::open(c, 0x20);
    c.g[A1][0] = lw_r(c, GP, 0u32.wrapping_sub(0x854));
    frame.save(c, S0, 0x10);
    frame.save_ra(c, 0);
    c.g[S0][0] = c.g[A0][0];
    c.g[V1][0] = lw_r(c, A1, 0x10d8);
    c.g[A0][0] = lh_r(c, V1, 0x88);
    c.g[V0][0] = lw_r(c, V1, 0x8c);
    let target = low_2(c, V0);
    c.g[RA][0] = sx(rets[0]);
    c.g[A0][0] = sx(low_2(c, A1).wrapping_add(low_2(c, A0)));
    call_ptr(c, target, rets[0])?;
    let hidden = c.g[V0][0] == 0;
    c.g[V0][0] = 0;
    if hidden {
        c.cycles += 4;
        frame.restore(c, S0, 0x10);
        frame.restore_ra(c, 0);
        frame.close(c);
        return Ok(());
    }
    c.cycles += 4;
    c.g[RA][0] = sx(rets[1]);
    c.g[A0][0] = c.g[S0][0];
    callee::APP_MODULE_RENDER_FADE.call(c, rets[1])?;
    let faded = c.g[V0][0] != 0;
    c.g[A1][0] = lw_r(c, GP, 0u32.wrapping_sub(0x854));
    if !faded {
        c.cycles += 3;
        c.g[RA][0] = sx(rets[2]);
        c.g[A0][0] = lw_r(c, S0, 0xc);
        call_ptr(c, 0x0039_7df8, rets[2])?;
        c.g[A1][0] = lw_r(c, GP, 0u32.wrapping_sub(0x854));
    }
    c.cycles += 6;
    c.g[V0][0] = lw_r(c, A1, 0x10d8);
    c.g[A0][0] = lh_r(c, V0, 0xa0);
    c.g[V1][0] = lw_r(c, V0, 0xa4);
    let target = low_2(c, V1);
    c.g[RA][0] = sx(rets[3]);
    c.g[A0][0] = sx(low_2(c, A1).wrapping_add(low_2(c, A0)));
    call_ptr(c, target, rets[3])?;
    c.g[V0][0] = 0x1;
    c.cycles += 4;
    frame.restore(c, S0, 0x10);
    frame.restore_ra(c, 0);
    frame.close(c);
    Ok(())
}

// ---------------------------------------------------------------------------
// Game state.

// ---------------------------------------------------------------------------
// `GameStateFinish_Exit` (0x234008): restore the default camera on every
// rider, then arm the script engine's skip delay/list and set the finish
// state.

// ---------------------------------------------------------------------------
// Load screen, avalanche init, menu cursor, transition and standings helpers.

/// `void cFELoadScreen_Unload(cFELoadScreen *self)` (0x233930): destroy the
/// screen's UI objects, release the load-screen graphics and the meter.
pub fn cfe_load_screen_unload(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 14;
        let frame = Frame::open(c, 0x30);
        c.g[A1][0] = Addr(gp_3(c, -0x854)).lw(c);
        frame.save(c, S0, 0x20);
        frame.save(c, S1, 0x10);
        c.g[S0][0] = c.g[A0][0];
        frame.save_ra(c, 0);
        c.g[V0][0] = Addr(p_2(c.g[A1][0], 0x10d8)).lw(c);
        c.g[A0][0] = Addr(p_2(c.g[V0][0], 0x98)).lh(c);
        c.g[V1][0] = Addr(p_2(c.g[V0][0], 0x9c)).lw(c);
        let first = c.g[V1][0] as u32;
        c.g[A0][0] = sx((c.g[A1][0] as u32).wrapping_add(c.g[A0][0] as u32));
        call_ptr(c, first, 0x0023_395c)?;
        c.g[A1][0] = Addr(p_2(c.g[S0][0], 0x18)).lw(c);
        let none = (c.g[A1][0] as i64) < 0;
        c.g[A2][0] = Addr(gp_3(c, -0x854)).lw(c);
        if !none {
            c.cycles += 5;
            c.g[V0][0] = Addr(p_2(c.g[A2][0], 0x10d8)).lw(c);
            c.g[A0][0] = Addr(p_2(c.g[V0][0], 0x190)).lh(c);
            c.g[V1][0] = Addr(p_2(c.g[V0][0], 0x194)).lw(c);
            let target = c.g[V1][0] as u32;
            c.g[A0][0] = sx((c.g[A2][0] as u32).wrapping_add(c.g[A0][0] as u32));
            call_ptr(c, target, 0x0023_397c)?;
        }
        c.cycles += 3;
        c.g[A0][0] = Addr(p_2(c.g[S0][0], 0xc)).lw(c);
        if c.g[A0][0] != 0 {
            c.cycles += 3;
            c.g[A1][0] = 0x3;
            call_ptr(c, 0x0039_7b70, 0x0023_3990)?;
        }
        c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x10));
        c.cycles += 1;
        c.g[S1][0] = 1;
        loop {
            c.cycles += 3;
            c.g[A1][0] = Addr(c.g[S0][0] as u32).lw(c);
            let none = c.g[A1][0] == 0;
            c.g[A2][0] = Addr(gp_3(c, -0x854)).lw(c);
            if !none {
                c.cycles += 5;
                c.g[V0][0] = Addr(p_2(c.g[A2][0], 0x10d8)).lw(c);
                c.g[A0][0] = Addr(p_2(c.g[V0][0], 0x190)).lh(c);
                c.g[V1][0] = Addr(p_2(c.g[V0][0], 0x194)).lw(c);
                let target = c.g[V1][0] as u32;
                c.g[A0][0] = sx((c.g[A2][0] as u32).wrapping_add(c.g[A0][0] as u32));
                call_ptr(c, target, 0x0023_39b8)?;
            }
            c.cycles += 3;
            c.g[S1][0] = sx((c.g[S1][0] as u32).wrapping_sub(1));
            let more = (c.g[S1][0] as i64) >= 0;
            c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x4));
            if !more {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, 0x0023_3998);
            }
        }
        c.cycles += 13;
        c.g[A0][0] = Addr(gp_3(c, -0x854)).lw(c);
        call_ptr(c, 0x0036_a020, 0x0023_39cc)?;
        call_ptr(c, 0x0028_b180, 0x0023_39d4)?;
        c.g[AT][0] = 0x3f80_0000;
        c.mtc1(1, 12);
        c.g[A0][0] = c.g[V0][0];
        call_ptr(c, 0x0028_fa98, 0x0023_39e4)?;
        frame.restore(c, S0, 0x20);
        frame.restore(c, S1, 0x10);
        frame.restore_ra(c, 0);
        frame.close(c);
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// GameState_SaveState (0x233af0)
// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// GameStatePreRaceLoad_SaveState (0x234990).

// ------------------------------------------------ GameStateFinish_SaveState

/// `GameStateFinish_Update` (0x00233cd8): Per-frame update of the Finish state: counts down the finish-overlay timer (and closes the overlay), then by state 0 (wait until every rider is clear, reset and queue the end-event script list, decay aggression), 1 (wait for the script list, hide the load indicator) or 2 (go to the next game state in mode 4). `(self)`.
#[allow(
    unused_labels,
    unused_assignments,
    unused_variables,
    unreachable_code,
    unused_mut
)]
pub fn game_state_finish_update(c: &mut Cpu) {
    guest(c, |c| {
        'b_233db0: {
            'b_233dac: {
                c.cycles += 18;
                c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x80));
                c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x30));
                c.g[S3][0] = c.g[A0][0];
                c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x60));
                c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x50));
                c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x40));
                c.sq(20, (c.g[SP][0] as u32).wrapping_add(0x20));
                c.sq(21, (c.g[SP][0] as u32).wrapping_add(0x10));
                c.sd(c.g[SP][0] as u32, c.g[RA][0]);
                c.swc1(21, (c.g[SP][0] as u32).wrapping_add(0x78));
                c.swc1(20, (c.g[SP][0] as u32).wrapping_add(0x70));
                call_ptr(c, 0x0014dc80, 0x00233d08)?; // call_indirect
                c.g[A0][0] = c.g[V0][0];
                c.g[A1][0] = 0u64;
                call_ptr(c, 0x0014dd58, 0x00233d14)?; // call_indirect
                c.g[V0][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0x14));
                let t = c.g[V0][0] == 0u64;
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x1));
                if t {
                    break 'b_233dac;
                } else {
                    c.cycles += 2;
                    let t = c.g[V0][0] != 0u64;
                    c.sw((c.g[S3][0] as u32).wrapping_add(0x14), c.g[V0][0]);
                    if t {
                        break 'b_233dac;
                    } else {
                        'b_233d44: {
                            c.cycles += 6;
                            c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                            c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x84));
                            c.g[A0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x28));
                            c.g[A0][0] = c.lw(c.g[A0][0] as u32);
                            let t = c.g[A0][0] == 0u64;
                            c.g[A1][0] = 0u64;
                            if t {
                                break 'b_233d44;
                            } else {
                                c.cycles += 1;
                                c.g[A1][0] = ((c.g[A0][0] as i64) < 10i64) as u64;
                                break 'b_233d44;
                            }
                        }
                        c.cycles += 2;
                        if c.g[A1][0] != 0u64 {
                            c.g[S0][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0x10));
                            break 'b_233db0;
                        } else {
                            c.cycles += 6;
                            call_ptr(c, 0x0020cc60, 0x00233d54)?; // call_indirect
                            c.g[V1][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0x10));
                            c.g[V0][0] = 0x2;
                            let t = c.g[V1][0] == c.g[V0][0];
                            c.g[V1][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                            if t {
                                break 'b_233dac;
                            } else {
                                c.cycles += 12;
                                c.g[A0][0] = 0x480000;
                                c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x3ff0));
                                c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x84));
                                c.g[S0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x48));
                                c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x18));
                                call_ptr(c, 0x00317670, 0x00233d7c)?; // call_indirect
                                c.g[A0][0] = c.g[S0][0];
                                c.g[A1][0] = c.g[V0][0];
                                call_ptr(c, 0x0039f9d8, 0x00233d88)?; // call_indirect
                                c.g[A3][0] = c.g[V0][0];
                                let t = c.g[A3][0] == 0u64;
                                c.g[A1][0] = 0u64;
                                if t {
                                    break 'b_233dac;
                                } else {
                                    c.cycles += 6;
                                    c.g[V1][0] = c.lw((c.g[A3][0] as u32).wrapping_add(0x8));
                                    c.g[A2][0] = 0u64;
                                    c.g[A0][0] = c.lh((c.g[V1][0] as u32).wrapping_add(0xc0));
                                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0xc4));
                                    let t = c.g[V0][0] as u32;
                                    c.g[A0][0] =
                                        sx((c.g[A3][0] as u32).wrapping_add(c.g[A0][0] as u32));
                                    call_ptr(c, t, 0x00233dac)?; // call_indirect
                                    break 'b_233dac;
                                }
                            }
                        }
                    }
                }
            }
            c.cycles += 1;
            c.g[S0][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0x10));
            break 'b_233db0;
        }
        'b_233fe4: {
            'b_233fe0: {
                'b_233fdc: {
                    'b_233fb0: {
                        'b_233f34: {
                            c.cycles += 3;
                            c.g[V0][0] = 0x1;
                            let t = c.g[S0][0] == c.g[V0][0];
                            c.g[V0][0] = ((c.g[S0][0] as i64) < 2i64) as u64;
                            if t {
                                break 'b_233f34;
                            } else {
                                'b_233de4: {
                                    'b_233dd4: {
                                        c.cycles += 2;
                                        if c.g[V0][0] == 0u64 {
                                            c.g[V0][0] = 0x2;
                                            break 'b_233dd4;
                                        } else {
                                            c.cycles += 2;
                                            let t = c.g[S0][0] == 0u64;
                                            c.g[V1][0] =
                                                c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                                            if t {
                                                break 'b_233de4;
                                            } else {
                                                c.cycles += 2;
                                                let t = true;
                                                c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x60));
                                                if t {
                                                    break 'b_233fe0;
                                                } else {
                                                    break 'b_233dd4;
                                                }
                                            }
                                        }
                                    }
                                    c.cycles += 2;
                                    let t = c.g[S0][0] == c.g[V0][0];
                                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x60));
                                    if t {
                                        break 'b_233fb0;
                                    } else {
                                        c.cycles += 2;
                                        let t = true;
                                        c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x50));
                                        if t {
                                            break 'b_233fe4;
                                        } else {
                                            break 'b_233de4;
                                        }
                                    }
                                }
                                'b_233e98: {
                                    c.cycles += 7;
                                    c.g[V0][0] = 0x530000;
                                    c.g[A0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x66a8));
                                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x84));
                                    c.g[S5][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0xc0));
                                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0xc));
                                    let t = c.g[A0][0] != 0u64;
                                    c.g[S1][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x7c));
                                    if t {
                                        break 'b_233e98;
                                    } else {
                                        c.cycles += 3;
                                        c.g[V0][0] =
                                            ((c.g[S0][0] as i64) < (c.g[S1][0] as i64)) as u64;
                                        let t = c.g[V0][0] == 0u64;
                                        c.g[S2][0] = 0u64;
                                        if t {
                                            break 'b_233e98;
                                        } else {
                                            c.cycles += 5;
                                            c.lwc1(21, (c.g[GP][0] as u32).wrapping_sub(0x5174));
                                            c.g[S0][0] = sx((c.g[V1][0] as u32).wrapping_add(0x40));
                                            c.lwc1(20, (c.g[GP][0] as u32).wrapping_add(0x1e70));
                                            c.g[S4][0] = 0x1;
                                            'l_233e20: loop {
                                                'b_233e38: {
                                                    c.cycles += 3;
                                                    c.g[V0][0] = c
                                                        .lw((c.g[GP][0] as u32)
                                                            .wrapping_add(0x1e74));
                                                    if c.g[V0][0] != 0u64 {
                                                        c.g[V0][0] = c.lw(c.g[S0][0] as u32);
                                                        break 'b_233e38;
                                                    } else {
                                                        c.cycles += 3;
                                                        c.swc1(
                                                            21,
                                                            (c.g[GP][0] as u32)
                                                                .wrapping_add(0x1e70),
                                                        );
                                                        c.sw(
                                                            (c.g[GP][0] as u32)
                                                                .wrapping_add(0x1e74),
                                                            c.g[S4][0],
                                                        );
                                                        c.g[V0][0] = c.lw(c.g[S0][0] as u32);
                                                        break 'b_233e38;
                                                    }
                                                }
                                                c.cycles += 21;
                                                c.g[A0][0] =
                                                    c.lw((c.g[V0][0] as u32).wrapping_add(0x18));
                                                c.g[V1][0] =
                                                    c.lw((c.g[A0][0] as u32).wrapping_add(0x6c0));
                                                c.g[A0][0] =
                                                    sx((c.g[A0][0] as u32).wrapping_add(0x6c0));
                                                c.g[A1][0] =
                                                    c.lh((c.g[V1][0] as u32).wrapping_add(0x10));
                                                c.g[V0][0] =
                                                    c.lw((c.g[V1][0] as u32).wrapping_add(0x14));
                                                let t = c.g[V0][0] as u32;
                                                c.g[A0][0] = sx((c.g[A0][0] as u32)
                                                    .wrapping_add(c.g[A1][0] as u32));
                                                call_ptr(c, t, 0x00233e54)?; // call_indirect
                                                c.lqc2(3, c.g[V0][0] as u32);
                                                c.vu0().add(0b1000, 6, 0, Src::Bc(0, W));
                                                c.vu0().mul(0b1111, 4, 3, Src::Vec(3));
                                                c.vu0().adda(0b1000, 4, Src::Bc(4, Y));
                                                c.vu0().madda(0b1000, 6, Src::Bc(4, Z));
                                                c.vu0().madd(0b1000, 4, 6, Src::Bc(4, W));
                                                c.vu0().sqrt(4, 0);
                                                c.vu0().waitq();
                                                c.cfc2(3, 22);
                                                c.mtc1(3, 0);
                                                c.c_lt_s(20, 0);
                                                let t = c.fcc();
                                                c.g[S2][0] =
                                                    sx((c.g[S2][0] as u32).wrapping_add(0x1));
                                                if t {
                                                    break 'b_233fdc;
                                                } else {
                                                    c.cycles += 3;
                                                    c.g[V0][0] = ((c.g[S2][0] as i64)
                                                        < (c.g[S1][0] as i64))
                                                        as u64;
                                                    let t = c.g[V0][0] != 0u64;
                                                    c.g[S0][0] =
                                                        sx((c.g[S0][0] as u32).wrapping_add(0x4));
                                                    if t {
                                                        if event_due(c) {
                                                            deliver_event_here(c, 0x00233e20);
                                                        }
                                                        continue 'l_233e20;
                                                    } else {
                                                        break 'b_233e98;
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                                'b_233ec8: {
                                    c.cycles += 7;
                                    c.g[V1][0] = 0x530000;
                                    c.g[S0][0] = c.g[V1][0];
                                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x5bc8));
                                    c.g[V0][0] = c.lb((c.g[V1][0] as u32).wrapping_add(0x48));
                                    c.g[V0][0] = c.g[V0][0] ^ 0x4;
                                    let t = c.g[V0][0] == 0u64;
                                    c.g[A0][0] = 0u64;
                                    if t {
                                        break 'b_233ec8;
                                    } else {
                                        c.cycles += 3;
                                        c.g[V0][0] = c.lw((c.g[S5][0] as u32).wrapping_add(0x98));
                                        let t = c.g[V0][0] == 0u64;

                                        if t {
                                            break 'b_233ec8;
                                        } else {
                                            c.cycles += 2;
                                            c.g[V0][0] =
                                                c.lw((c.g[S5][0] as u32).wrapping_add(0x9c));
                                            c.g[A0][0] = (c.g[V0][0] < 0x1u64) as u64;
                                            break 'b_233ec8;
                                        }
                                    }
                                }
                                c.cycles += 2;
                                if c.g[A0][0] != 0u64 {
                                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x60));
                                    break 'b_233fe0;
                                } else {
                                    'b_233f08: {
                                        c.cycles += 13;
                                        c.g[A0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x84c));
                                        c.g[A1][0] = 0u64;
                                        call_ptr(c, 0x002790a0, 0x00233edc)?; // call_indirect
                                        c.g[A0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x84c));
                                        call_ptr(c, 0x0027ac60, 0x00233ee4)?; // call_indirect
                                        c.g[A0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x84c));
                                        c.g[A1][0] = 0u64;
                                        call_ptr(c, 0x00278f38, 0x00233ef0)?; // call_indirect
                                        c.g[A0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x84c));
                                        c.g[A1][0] = 0u64;
                                        call_ptr(c, 0x00279248, 0x00233efc)?; // call_indirect
                                        let t = (c.g[V0][0] as i64) <= 0;
                                        c.g[V0][0] = 0xc;
                                        if t {
                                            break 'b_233f08;
                                        } else {
                                            c.cycles += 1;
                                            c.sw(c.g[S3][0] as u32, c.g[V0][0]);
                                            break 'b_233f08;
                                        }
                                    }
                                    'b_233f2c: {
                                        c.cycles += 4;
                                        c.g[V0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x5bc8));
                                        c.g[V1][0] = c.lb((c.g[V0][0] as u32).wrapping_add(0x48));
                                        let t = c.g[V1][0] != 0u64;
                                        c.g[V0][0] = 0x1;
                                        if t {
                                            break 'b_233f2c;
                                        } else {
                                            c.cycles += 5;
                                            call_ptr(c, 0x00155a50, 0x00233f20)?; // call_indirect
                                            c.g[A0][0] = c.g[V0][0];
                                            call_ptr(c, 0x00155e58, 0x00233f28)?; // call_indirect
                                            c.g[V0][0] = 0x1;
                                            break 'b_233f2c;
                                        }
                                    }
                                    c.cycles += 2;
                                    let t = true;
                                    c.sw((c.g[S3][0] as u32).wrapping_add(0x10), c.g[V0][0]);
                                    if t {
                                        break 'b_233fdc;
                                    } else {
                                        break 'b_233f34;
                                    }
                                }
                            }
                        }
                        c.cycles += 5;
                        c.g[A0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x84c));
                        c.g[A1][0] = 0u64;
                        call_ptr(c, 0x002791d8, 0x00233f40)?; // call_indirect
                        let t = c.g[V0][0] == c.g[S0][0];
                        c.g[V1][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                        if t {
                            break 'b_233fdc;
                        } else {
                            'b_233f90: {
                                c.cycles += 12;
                                c.g[A0][0] = 0x480000;
                                c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x3ff0));
                                c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x84));
                                c.g[S0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x48));
                                c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x18));
                                call_ptr(c, 0x00317670, 0x00233f60)?; // call_indirect
                                c.g[A0][0] = c.g[S0][0];
                                c.g[A1][0] = c.g[V0][0];
                                call_ptr(c, 0x0039f9d8, 0x00233f6c)?; // call_indirect
                                c.g[A3][0] = c.g[V0][0];
                                let t = c.g[A3][0] == 0u64;
                                c.g[A1][0] = 0x1;
                                if t {
                                    break 'b_233f90;
                                } else {
                                    c.cycles += 6;
                                    c.g[V1][0] = c.lw((c.g[A3][0] as u32).wrapping_add(0x8));
                                    c.g[A2][0] = 0u64;
                                    c.g[A0][0] = c.lh((c.g[V1][0] as u32).wrapping_add(0xc0));
                                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0xc4));
                                    let t = c.g[V0][0] as u32;
                                    c.g[A0][0] =
                                        sx((c.g[A3][0] as u32).wrapping_add(c.g[A0][0] as u32));
                                    call_ptr(c, t, 0x00233f90)?; // call_indirect
                                    break 'b_233f90;
                                }
                            }
                            c.cycles += 8;
                            c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                            c.g[A1][0] = 0x4;
                            c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x84));
                            c.g[A0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x94));
                            call_ptr(c, 0x001f36d8, 0x00233fa4)?; // call_indirect
                            c.g[V0][0] = 0x2;
                            let t = true;
                            c.sw((c.g[S3][0] as u32).wrapping_add(0x10), c.g[V0][0]);
                            if t {
                                break 'b_233fdc;
                            } else {
                                break 'b_233fb0;
                            }
                        }
                    }
                    c.cycles += 5;
                    c.g[V0][0] = 0x530000;
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x5bc8));
                    c.g[V1][0] = c.lb((c.g[V0][0] as u32).wrapping_add(0x49));
                    let t = c.g[V1][0] != 0u64;
                    c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x50));
                    if t {
                        break 'b_233fe4;
                    } else {
                        c.cycles += 4;
                        c.g[V1][0] = c.lb((c.g[V0][0] as u32).wrapping_add(0x48));
                        c.g[V0][0] = 0x4;
                        let t = c.g[V1][0] != c.g[V0][0];

                        if t {
                            break 'b_233fe4;
                        } else {
                            c.cycles += 2;
                            c.g[A0][0] = c.g[S3][0];
                            call_ptr(c, 0x00233aa0, 0x00233fdc)?; // GameState_GotoNext
                            break 'b_233fdc;
                        }
                    }
                }
                c.cycles += 1;
                c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x60));
                break 'b_233fe0;
            }
            c.cycles += 1;
            c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x50));
            break 'b_233fe4;
        }
        c.cycles += 9;
        c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x40));
        c.lq(19, (c.g[SP][0] as u32).wrapping_add(0x30));
        c.lq(20, (c.g[SP][0] as u32).wrapping_add(0x20));
        c.lq(21, (c.g[SP][0] as u32).wrapping_add(0x10));
        c.g[RA][0] = c.ld(c.g[SP][0] as u32);
        c.lwc1(21, (c.g[SP][0] as u32).wrapping_add(0x78));
        c.lwc1(20, (c.g[SP][0] as u32).wrapping_add(0x70));
        let t = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x80));
        c.pc = t;
        Ok(())
    })
}

/// `GameStatePreRaceLoad_Update` (0x002343b0): Per-frame update of the PreRaceLoad (event start) state: a state switch (0..4, jump table in the image) that waits for the intro script list, sets up or purges the AI riders and actors, loads the riders and goes to the next state. Resumes through the generated `__entries`. `(self)`.
#[allow(
    unused_labels,
    unused_assignments,
    unused_variables,
    unreachable_code,
    unused_mut
)]
pub fn game_state_pre_race_load_update(c: &mut Cpu) {
    guest(c, |c| {
        if c.pc != 0x002343b0 {
            game_state_pre_race_load_update_resume(c);
            return Ok(());
        }
        'l_2343b0: loop {
            'b_234454: {
                'b_234414: {
                    c.cycles += 9;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x30));
                    c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x10));
                    c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x20));
                    c.g[S1][0] = c.g[A0][0];
                    c.sd(c.g[SP][0] as u32, c.g[RA][0]);
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x1c));
                    c.g[V0][0] = ((c.g[V0][0] as i64) < 3i64) as u64;
                    let t = c.g[V0][0] == 0u64;
                    c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                    if t {
                        break 'b_234414;
                    } else {
                        c.cycles += 10;
                        c.g[A1][0] = 0x2;
                        c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x84));
                        c.g[A0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x94));
                        call_ptr(c, 0x001f36c0, 0x002343e4)?; // call_indirect
                        c.g[A0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x84c));
                        c.g[A1][0] = 0u64;
                        call_ptr(c, 0x00279220, 0x002343f0)?; // call_indirect
                        c.g[V1][0] = 0x4;
                        if c.g[V0][0] != c.g[V1][0] {
                            c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x1c));
                            break 'b_234454;
                        } else {
                            c.cycles += 6;
                            c.g[A0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x84c));
                            c.g[A1][0] = 0u64;
                            c.g[A2][0] = 0x1;
                            call_ptr(c, 0x00279040, 0x0023440c)?; // call_indirect
                            let t = true;
                            c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x1c));
                            if t {
                                break 'b_234454;
                            } else {
                                break 'b_234414;
                            }
                        }
                    }
                }
                'b_234440: {
                    c.cycles += 6;
                    c.g[A0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x84c));
                    c.g[A1][0] = 0u64;
                    call_ptr(c, 0x00279220, 0x00234420)?; // call_indirect
                    c.g[V1][0] = 0x3;
                    let t = c.g[V0][0] != c.g[V1][0];
                    c.g[V1][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                    if t {
                        break 'b_234440;
                    } else {
                        c.cycles += 5;
                        c.g[A0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x84c));
                        c.g[A1][0] = 0u64;
                        c.g[A2][0] = 0u64;
                        call_ptr(c, 0x00279040, 0x0023443c)?; // call_indirect
                        c.g[V1][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                        break 'b_234440;
                    }
                }
                c.cycles += 5;
                c.g[A1][0] = 0x2;
                c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x84));
                c.g[A0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x94));
                call_ptr(c, 0x001f36d8, 0x00234450)?; // call_indirect
                c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x1c));
                break 'b_234454;
            }
            'b_234740: {
                'b_23473c: {
                    c.cycles += 3;
                    c.g[V0][0] = (c.g[V1][0] < 0x5u64) as u64;
                    let t = c.g[V0][0] == 0u64;
                    c.g[V0][0] = 0x480000;
                    if t {
                        break 'b_23473c;
                    } else {
                        'b_2345f4: {
                            'b_2345c4: {
                                'b_234494: {
                                    c.cycles += 6;
                                    c.g[V1][0] = sx((c.g[V1][0] as u32) << 2);
                                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x3fe0));
                                    c.g[V1][0] =
                                        sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                                    c.g[A0][0] = c.lw(c.g[V1][0] as u32);
                                    let t = c.g[A0][0] as u32;
                                    match t {
                                        0x002343b0 => {
                                            if event_due(c) {
                                                deliver_event_here(c, 0x002343b0);
                                            }
                                            continue 'l_2343b0;
                                        }
                                        0x00234478 => {
                                            c.cycles += 4;
                                            c.g[A0][0] =
                                                c.lw((c.g[GP][0] as u32).wrapping_sub(0x84c));
                                            call_ptr(c, 0x00279298, 0x00234480)?; // call_indirect
                                            let t = c.g[V0][0] != 0u64;
                                            c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x20));
                                            if t {
                                                break 'b_234740;
                                            } else {
                                                c.cycles += 3;
                                                c.g[V0][0] = 0x1;
                                                let t = true;
                                                c.sw(
                                                    (c.g[S1][0] as u32).wrapping_add(0x1c),
                                                    c.g[V0][0],
                                                );
                                                if t {
                                                    break 'b_234740;
                                                } else {
                                                    break 'b_234494;
                                                }
                                            }
                                        }
                                        0x00234494 => {
                                            break 'b_234494;
                                        }
                                        0x002345c4 => {
                                            break 'b_2345c4;
                                        }
                                        0x002345f4 => {
                                            break 'b_2345f4;
                                        }
                                        0x0023473c => {
                                            break 'b_23473c;
                                        }
                                        _ => {
                                            c.jump_out(t, 0x002343b0, 0x00234750);
                                            return Ok(());
                                        }
                                    }
                                }
                                'b_23456c: {
                                    'b_234568: {
                                        'b_234518: {
                                            'b_2344f8: {
                                                'b_2344f4: {
                                                    c.cycles += 14;
                                                    call_ptr(c, 0x0014dc80, 0x0023449c)?; // call_indirect
                                                    c.g[A1][0] = 0u64;
                                                    c.g[A0][0] = c.g[V0][0];
                                                    call_ptr(c, 0x0014dd58, 0x002344a8)?; // call_indirect
                                                    c.g[A0][0] = c.g[S1][0];
                                                    call_ptr(c, 0x00234910, 0x002344b0)?; // GameStatePreRaceLoad_CheckIntroScript
                                                    c.g[V0][0] = 0x530000;
                                                    c.g[A2][0] = 0x4;
                                                    c.g[V0][0] =
                                                        sx((c.g[V0][0] as u32)
                                                            .wrapping_add(0x5bc8));
                                                    c.g[S0][0] = c
                                                        .lb((c.g[V0][0] as u32).wrapping_add(0x48));
                                                    c.g[V1][0] = c
                                                        .lb((c.g[V0][0] as u32).wrapping_add(0x4a));
                                                    let t = c.g[S0][0] == c.g[A2][0];
                                                    c.g[A1][0] = c
                                                        .lb((c.g[V0][0] as u32).wrapping_add(0x49));
                                                    if t {
                                                        break 'b_2344f4;
                                                    } else {
                                                        'b_2344e4: {
                                                            c.cycles += 3;
                                                            c.g[A0][0] = 0x5;
                                                            let t = c.g[S0][0] != c.g[A0][0];
                                                            c.g[V0][0] = 0x6;
                                                            if t {
                                                                break 'b_2344e4;
                                                            } else {
                                                                c.cycles += 2;
                                                                let t = c.g[V1][0] != c.g[A2][0];
                                                                c.g[V0][0] = c
                                                                    .lw((c.g[GP][0] as u32)
                                                                        .wrapping_sub(0x488));
                                                                if t {
                                                                    break 'b_2344f8;
                                                                } else {
                                                                    c.cycles += 1;
                                                                    c.g[V0][0] = 0x6;
                                                                    break 'b_2344e4;
                                                                }
                                                            }
                                                        }
                                                        c.cycles += 2;
                                                        let t = c.g[S0][0] != c.g[V0][0];

                                                        if t {
                                                            break 'b_234518;
                                                        } else {
                                                            c.cycles += 2;
                                                            let t = c.g[V1][0] == c.g[A0][0];

                                                            if t {
                                                                break 'b_234518;
                                                            } else {
                                                                break 'b_2344f4;
                                                            }
                                                        }
                                                    }
                                                }
                                                c.cycles += 1;
                                                c.g[V0][0] =
                                                    c.lw((c.g[GP][0] as u32).wrapping_sub(0x488));
                                                break 'b_2344f8;
                                            }
                                            c.cycles += 8;
                                            c.g[A0][0] =
                                                c.lw((c.g[V0][0] as u32).wrapping_add(0xc));
                                            call_ptr(c, 0x0012ab20, 0x00234500)?; // call_indirect
                                            c.g[V0][0] =
                                                c.lw((c.g[GP][0] as u32).wrapping_sub(0x488));
                                            c.g[A0][0] =
                                                c.lw((c.g[V0][0] as u32).wrapping_add(0xc));
                                            call_ptr(c, 0x0012ac48, 0x0023450c)?; // call_indirect
                                            c.g[V0][0] = 0x1;
                                            let t = true;
                                            c.sw(
                                                (c.g[S1][0] as u32).wrapping_add(0x10),
                                                c.g[V0][0],
                                            );
                                            if t {
                                                break 'b_234568;
                                            } else {
                                                break 'b_234518;
                                            }
                                        }
                                        c.cycles += 2;
                                        let t = c.g[A1][0] != 0u64;
                                        c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x488));
                                        if t {
                                            break 'b_23456c;
                                        } else {
                                            'b_234564: {
                                                c.cycles += 7;
                                                c.g[A0][0] =
                                                    c.lw((c.g[V0][0] as u32).wrapping_add(0xc));
                                                call_ptr(c, 0x00128958, 0x00234528)?; // call_indirect
                                                c.g[V0][0] =
                                                    c.lw((c.g[GP][0] as u32).wrapping_sub(0x488));
                                                c.g[A0][0] =
                                                    c.lw((c.g[V0][0] as u32).wrapping_add(0xc));
                                                c.g[V1][0] =
                                                    c.lw((c.g[A0][0] as u32).wrapping_add(0x80));
                                                if c.g[V1][0] != 0u64 {
                                                    c.g[V1][0] =
                                                        c.lw((c.g[V0][0] as u32).wrapping_add(0xc));
                                                    break 'b_234564;
                                                } else {
                                                    'b_234560: {
                                                        'b_234554: {
                                                            c.cycles += 2;
                                                            let t = c.g[S0][0] != 0u64;

                                                            if t {
                                                                break 'b_234554;
                                                            } else {
                                                                c.cycles += 4;
                                                                c.g[A1][0] = 0u64;
                                                                call_ptr(
                                                                    c, 0x00128998, 0x0023454c,
                                                                )?; // call_indirect
                                                                let t = true;
                                                                c.g[V0][0] = c
                                                                    .lw((c.g[GP][0] as u32)
                                                                        .wrapping_sub(0x488));
                                                                if t {
                                                                    break 'b_234560;
                                                                } else {
                                                                    break 'b_234554;
                                                                }
                                                            }
                                                        }
                                                        c.cycles += 3;
                                                        c.g[A1][0] = 0x2;
                                                        call_ptr(c, 0x00128998, 0x0023455c)?; // call_indirect
                                                        c.g[V0][0] = c
                                                            .lw((c.g[GP][0] as u32)
                                                                .wrapping_sub(0x488));
                                                        break 'b_234560;
                                                    }
                                                    c.cycles += 1;
                                                    c.g[V1][0] =
                                                        c.lw((c.g[V0][0] as u32).wrapping_add(0xc));
                                                    break 'b_234564;
                                                }
                                            }
                                            c.cycles += 1;
                                            c.sw((c.g[V1][0] as u32).wrapping_add(0x8c), 0u64);
                                            break 'b_234568;
                                        }
                                    }
                                    c.cycles += 1;
                                    c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x488));
                                    break 'b_23456c;
                                }
                                'b_2345bc: {
                                    'b_2345a4: {
                                        'b_234590: {
                                            c.cycles += 6;
                                            c.g[A1][0] = 0u64;
                                            c.g[A0][0] =
                                                c.lw((c.g[V0][0] as u32).wrapping_add(0xc));
                                            call_ptr(c, 0x00128a48, 0x00234578)?; // call_indirect
                                            c.g[V0][0] = 0x5;
                                            let t = c.g[S0][0] == c.g[V0][0];
                                            c.g[V0][0] =
                                                c.lw((c.g[GP][0] as u32).wrapping_sub(0x488));
                                            if t {
                                                break 'b_234590;
                                            } else {
                                                c.cycles += 2;
                                                let t = c.g[S0][0] != 0u64;
                                                c.g[V0][0] = 0x4;
                                                if t {
                                                    break 'b_2345a4;
                                                } else {
                                                    c.cycles += 1;
                                                    c.g[V0][0] =
                                                        c.lw(
                                                            (c.g[GP][0] as u32).wrapping_sub(0x488)
                                                        );
                                                    break 'b_234590;
                                                }
                                            }
                                        }
                                        c.cycles += 5;
                                        c.g[A1][0] = 0x1;
                                        c.g[A0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0xc));
                                        call_ptr(c, 0x00128a48, 0x0023459c)?; // call_indirect
                                        let t = true;
                                        c.g[V0][0] = 0x2;
                                        if t {
                                            break 'b_2345bc;
                                        } else {
                                            break 'b_2345a4;
                                        }
                                    }
                                    'b_2345b8: {
                                        c.cycles += 2;
                                        let t = c.g[S0][0] == c.g[V0][0];
                                        c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x488));
                                        if t {
                                            break 'b_2345b8;
                                        } else {
                                            c.cycles += 3;
                                            c.g[A1][0] = 0x2;
                                            c.g[A0][0] =
                                                c.lw((c.g[V0][0] as u32).wrapping_add(0xc));
                                            call_ptr(c, 0x00128a48, 0x002345b8)?; // call_indirect
                                            break 'b_2345b8;
                                        }
                                    }
                                    c.cycles += 1;
                                    c.g[V0][0] = 0x2;
                                    break 'b_2345bc;
                                }
                                c.cycles += 2;
                                let t = true;
                                c.sw((c.g[S1][0] as u32).wrapping_add(0x1c), c.g[V0][0]);
                                if t {
                                    break 'b_23473c;
                                } else {
                                    break 'b_2345c4;
                                }
                            }
                            'b_2345ec: {
                                c.cycles += 5;
                                c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x488));
                                c.g[A0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0xc));
                                call_ptr(c, 0x0012a180, 0x002345d0)?; // call_indirect
                                let t = c.g[V0][0] != 0u64;
                                c.g[V0][0] = 0x3;
                                if t {
                                    break 'b_2345ec;
                                } else {
                                    c.cycles += 5;
                                    c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x488));
                                    c.g[A0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0xc));
                                    call_ptr(c, 0x001296f8, 0x002345e4)?; // call_indirect
                                    let t = true;
                                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x20));
                                    if t {
                                        break 'b_234740;
                                    } else {
                                        break 'b_2345ec;
                                    }
                                }
                            }
                            c.cycles += 2;
                            let t = true;
                            c.sw((c.g[S1][0] as u32).wrapping_add(0x1c), c.g[V0][0]);
                            if t {
                                break 'b_23473c;
                            } else {
                                break 'b_2345f4;
                            }
                        }
                        c.cycles += 5;
                        c.g[A0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x84c));
                        c.g[A1][0] = 0x1;
                        call_ptr(c, 0x00279220, 0x00234600)?; // call_indirect
                        let t = c.g[V0][0] != 0u64;
                        c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x20));
                        if t {
                            break 'b_234740;
                        } else {
                            'b_234620: {
                                c.cycles += 5;
                                c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x488));
                                c.g[A0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0xc));
                                c.g[V1][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x84));
                                let t = (c.g[V1][0] as i64) <= 0;
                                c.g[V0][0] = 0x1;
                                if t {
                                    break 'b_234620;
                                } else {
                                    c.cycles += 1;
                                    c.sw((c.g[A0][0] as u32).wrapping_add(0x8c), c.g[V0][0]);
                                    break 'b_234620;
                                }
                            }
                            'b_234638: {
                                c.cycles += 5;
                                c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x488));
                                c.g[A0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0xc));
                                c.g[V1][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x80));
                                let t = (c.g[V1][0] as i64) <= 0;
                                c.g[V0][0] = 0x1;
                                if t {
                                    break 'b_234638;
                                } else {
                                    c.cycles += 1;
                                    c.sw((c.g[A0][0] as u32).wrapping_add(0x14), c.g[V0][0]);
                                    break 'b_234638;
                                }
                            }
                            'b_23466c: {
                                c.cycles += 6;
                                c.g[A0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x84c));
                                c.g[A1][0] = 0u64;
                                call_ptr(c, 0x002791d8, 0x00234644)?; // call_indirect
                                c.g[V1][0] = 0x2;
                                let t = c.g[V0][0] != c.g[V1][0];
                                c.g[A0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x84c));
                                if t {
                                    break 'b_23466c;
                                } else {
                                    c.cycles += 7;
                                    c.g[A2][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x14));
                                    c.g[A1][0] = 0u64;
                                    c.g[A3][0] = 0x1;
                                    c.g[A2][0] = (c.g[A2][0] < 0x1u64) as u64;
                                    call_ptr(c, 0x00278f68, 0x00234664)?; // call_indirect
                                    let t = true;
                                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x20));
                                    if t {
                                        break 'b_234740;
                                    } else {
                                        break 'b_23466c;
                                    }
                                }
                            }
                            'b_234698: {
                                c.cycles += 9;
                                c.g[A1][0] = 0u64;
                                call_ptr(c, 0x00279220, 0x00234674)?; // call_indirect
                                c.g[A0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x84c));
                                c.g[S0][0] = c.g[V0][0];
                                c.g[A1][0] = 0u64;
                                c.g[A2][0] = 0u64;
                                call_ptr(c, 0x00279148, 0x00234688)?; // call_indirect
                                let t = c.g[S0][0] == 0u64;
                                c.g[V1][0] = 0u64;
                                if t {
                                    break 'b_234698;
                                } else {
                                    c.cycles += 2;
                                    c.g[V0][0] = c.g[V0][0] ^ 0x5;
                                    c.g[V1][0] = (0u64 < c.g[V0][0]) as u64;
                                    break 'b_234698;
                                }
                            }
                            c.cycles += 2;
                            let t = c.g[V1][0] != 0u64;
                            c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x20));
                            if t {
                                break 'b_234740;
                            } else {
                                'b_2346e8: {
                                    c.cycles += 10;
                                    call_ptr(c, 0x0014dc80, 0x002346a8)?; // call_indirect
                                    c.g[A0][0] = c.g[V0][0];
                                    c.g[A1][0] = 0u64;
                                    call_ptr(c, 0x0014dd58, 0x002346b4)?; // call_indirect
                                    c.g[V1][0] = 0x530000;
                                    c.g[A0][0] = 0x4;
                                    c.g[V0][0] = c.lb((c.g[V1][0] as u32).wrapping_add(0x5c10));
                                    let t = c.g[V0][0] == c.g[A0][0];
                                    c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x488));
                                    if t {
                                        break 'b_2346e8;
                                    } else {
                                        c.cycles += 7;
                                        c.g[A0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0xc));
                                        call_ptr(c, 0x001289f0, 0x002346d0)?; // call_indirect
                                        c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x488));
                                        c.g[A0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0xc));
                                        c.g[V1][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x80));
                                        let t = (c.g[V1][0] as i64) <= 0;
                                        c.g[V0][0] = 0x1;
                                        if t {
                                            break 'b_2346e8;
                                        } else {
                                            c.cycles += 1;
                                            c.sw(
                                                (c.g[A0][0] as u32).wrapping_add(0x14),
                                                c.g[V0][0],
                                            );
                                            break 'b_2346e8;
                                        }
                                    }
                                }
                                'b_23472c: {
                                    c.cycles += 3;
                                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x10));
                                    let t = c.g[V0][0] == 0u64;
                                    c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x488));
                                    if t {
                                        break 'b_23472c;
                                    } else {
                                        c.cycles += 4;
                                        c.g[A0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0xc));
                                        call_ptr(c, 0x0012abd0, 0x002346fc)?; // call_indirect
                                        let t = c.g[V0][0] == 0u64;
                                        c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x488));
                                        if t {
                                            break 'b_23473c;
                                        } else {
                                            c.cycles += 4;
                                            c.g[A0][0] =
                                                c.lw((c.g[V0][0] as u32).wrapping_add(0xc));
                                            call_ptr(c, 0x0012acf8, 0x0023470c)?; // call_indirect
                                            let t = c.g[V0][0] == 0u64;
                                            c.g[V0][0] =
                                                c.lw((c.g[GP][0] as u32).wrapping_sub(0x488));
                                            if t {
                                                break 'b_23473c;
                                            } else {
                                                c.cycles += 6;
                                                c.g[A0][0] =
                                                    c.lw((c.g[V0][0] as u32).wrapping_add(0xc));
                                                call_ptr(c, 0x0012b030, 0x0023471c)?; // call_indirect
                                                c.g[V0][0] =
                                                    c.lw((c.g[GP][0] as u32).wrapping_sub(0x488));
                                                c.g[A0][0] =
                                                    c.lw((c.g[V0][0] as u32).wrapping_add(0xc));
                                                call_ptr(c, 0x0012b000, 0x00234728)?; // call_indirect
                                                c.sw((c.g[S1][0] as u32).wrapping_add(0x10), 0u64);
                                                break 'b_23472c;
                                            }
                                        }
                                    }
                                }
                                c.cycles += 4;
                                c.g[V0][0] = 0x4;
                                c.g[A0][0] = c.g[S1][0];
                                c.sw((c.g[S1][0] as u32).wrapping_add(0x1c), c.g[V0][0]);
                                call_ptr(c, 0x00233aa0, 0x0023473c)?; // GameState_GotoNext
                                break 'b_23473c;
                            }
                        }
                    }
                }
                c.cycles += 1;
                c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x20));
                break 'b_234740;
            }
            c.cycles += 4;
            c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x10));
            c.g[RA][0] = c.ld(c.g[SP][0] as u32);
            let t = c.g[RA][0] as u32;
            c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x30));
            c.pc = t;
            return Ok(());
        }
        Ok(())
    })
}

/// Native resume of `game_state_pre_race_load_update` (converted from the `entries` body): any entry
/// other than 0x002343b0, after an unwound callee or event.
#[allow(
    unreachable_code,
    unused_assignments,
    unused_labels,
    unused_mut,
    unused_variables
)]
fn game_state_pre_race_load_update_resume(c: &mut Cpu) {
    guest(c, |c| {
        let mut pc: u32 = c.pc;
        loop {
            match pc {
                0x002343b0 => {
                    c.cycles += 9;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x30));
                    c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x10));
                    c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x20));
                    c.g[S1][0] = c.g[A0][0];
                    c.sd(c.g[SP][0] as u32, c.g[RA][0]);
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x1c));
                    c.g[V0][0] = ((c.g[V0][0] as i64) < 3i64) as u64;
                    let t = c.g[V0][0] == 0u64;
                    c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                    if t {
                        pc = 0x00234414;
                        continue;
                    }
                    pc = 0x002343d4;
                    continue;
                }
                0x002343d4 => {
                    c.cycles += 10;
                    c.g[A1][0] = 0x2;
                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x84));
                    c.g[RA][0] = sx(0x002343e4);
                    c.g[A0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x94));
                    call_ptr(c, 0x001f36c0, 0x002343e4)?;
                    c.g[A0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x84c));
                    c.g[RA][0] = sx(0x002343f0);
                    c.g[A1][0] = 0u64;
                    call_ptr(c, 0x00279220, 0x002343f0)?;
                    c.g[V1][0] = 0x4;

                    if c.g[V0][0] != c.g[V1][0] {
                        c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x1c));
                        pc = 0x00234454;
                        continue;
                    }
                    pc = 0x002343fc;
                    continue;
                }
                0x002343fc => {
                    c.cycles += 6;
                    c.g[A0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x84c));
                    c.g[A1][0] = 0u64;
                    c.g[RA][0] = sx(0x0023440c);
                    c.g[A2][0] = 0x1;
                    call_ptr(c, 0x00279040, 0x0023440c)?;
                    let t = true;
                    c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x1c));
                    if t {
                        pc = 0x00234454;
                        continue;
                    }
                    pc = 0x00234414;
                    continue;
                }
                0x00234414 => {
                    c.cycles += 6;
                    c.g[A0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x84c));
                    c.g[RA][0] = sx(0x00234420);
                    c.g[A1][0] = 0u64;
                    call_ptr(c, 0x00279220, 0x00234420)?;
                    c.g[V1][0] = 0x3;
                    let t = c.g[V0][0] != c.g[V1][0];
                    c.g[V1][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                    if t {
                        pc = 0x00234440;
                        continue;
                    }
                    pc = 0x0023442c;
                    continue;
                }
                0x0023442c => {
                    c.cycles += 5;
                    c.g[A0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x84c));
                    c.g[A1][0] = 0u64;
                    c.g[RA][0] = sx(0x0023443c);
                    c.g[A2][0] = 0u64;
                    call_ptr(c, 0x00279040, 0x0023443c)?;
                    c.g[V1][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                    pc = 0x00234440;
                    continue;
                }
                0x00234440 => {
                    c.cycles += 5;
                    c.g[A1][0] = 0x2;
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x84));
                    c.g[RA][0] = sx(0x00234450);
                    c.g[A0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x94));
                    call_ptr(c, 0x001f36d8, 0x00234450)?;
                    c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x1c));
                    pc = 0x00234454;
                    continue;
                }
                0x00234454 => {
                    c.cycles += 3;
                    c.g[V0][0] = (c.g[V1][0] < 0x5u64) as u64;
                    let t = c.g[V0][0] == 0u64;
                    c.g[V0][0] = 0x480000;
                    if t {
                        pc = 0x0023473c;
                        continue;
                    }
                    pc = 0x00234460;
                    continue;
                }
                0x00234460 => {
                    c.cycles += 6;
                    c.g[V1][0] = sx((c.g[V1][0] as u32) << 2);
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x3fe0));
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    c.g[A0][0] = c.lw(c.g[V1][0] as u32);
                    let t = c.g[A0][0] as u32;

                    pc = t;
                    continue;
                }
                0x00234478 => {
                    c.cycles += 4;
                    c.g[RA][0] = sx(0x00234480);
                    c.g[A0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x84c));
                    call_ptr(c, 0x00279298, 0x00234480)?;
                    let t = c.g[V0][0] != 0u64;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x20));
                    if t {
                        pc = 0x00234740;
                        continue;
                    }
                    pc = 0x00234488;
                    continue;
                }
                0x00234488 => {
                    c.cycles += 3;
                    c.g[V0][0] = 0x1;
                    let t = true;
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x1c), c.g[V0][0]);
                    if t {
                        pc = 0x00234740;
                        continue;
                    }
                    pc = 0x00234494;
                    continue;
                }
                0x00234494 => {
                    c.cycles += 14;
                    c.g[RA][0] = sx(0x0023449c);
                    call_ptr(c, 0x0014dc80, 0x0023449c)?;
                    c.g[A1][0] = 0u64;
                    c.g[RA][0] = sx(0x002344a8);
                    c.g[A0][0] = c.g[V0][0];
                    call_ptr(c, 0x0014dd58, 0x002344a8)?;
                    c.g[RA][0] = sx(0x002344b0);
                    c.g[A0][0] = c.g[S1][0];
                    Callee {
                        addr: 0x00234910,
                        f: ee::s06::GameStatePreRaceLoad_CheckIntroScript,
                    }
                    .call(c, 0x002344b0)?;
                    c.g[V0][0] = 0x530000;
                    c.g[A2][0] = 0x4;
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x5bc8));
                    c.g[S0][0] = c.lb((c.g[V0][0] as u32).wrapping_add(0x48));
                    c.g[V1][0] = c.lb((c.g[V0][0] as u32).wrapping_add(0x4a));
                    let t = c.g[S0][0] == c.g[A2][0];
                    c.g[A1][0] = c.lb((c.g[V0][0] as u32).wrapping_add(0x49));
                    if t {
                        pc = 0x002344f4;
                        continue;
                    }
                    pc = 0x002344cc;
                    continue;
                }
                0x002344cc => {
                    c.cycles += 3;
                    c.g[A0][0] = 0x5;
                    let t = c.g[S0][0] != c.g[A0][0];
                    c.g[V0][0] = 0x6;
                    if t {
                        pc = 0x002344e4;
                        continue;
                    }
                    pc = 0x002344d8;
                    continue;
                }
                0x002344d8 => {
                    c.cycles += 2;
                    let t = c.g[V1][0] != c.g[A2][0];
                    c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x488));
                    if t {
                        pc = 0x002344f8;
                        continue;
                    }
                    pc = 0x002344e0;
                    continue;
                }
                0x002344e0 => {
                    c.cycles += 1;
                    c.g[V0][0] = 0x6;
                    pc = 0x002344e4;
                    continue;
                }
                0x002344e4 => {
                    c.cycles += 2;
                    let t = c.g[S0][0] != c.g[V0][0];

                    if t {
                        pc = 0x00234518;
                        continue;
                    }
                    pc = 0x002344ec;
                    continue;
                }
                0x002344ec => {
                    c.cycles += 2;
                    let t = c.g[V1][0] == c.g[A0][0];

                    if t {
                        pc = 0x00234518;
                        continue;
                    }
                    pc = 0x002344f4;
                    continue;
                }
                0x002344f4 => {
                    c.cycles += 1;
                    c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x488));
                    pc = 0x002344f8;
                    continue;
                }
                0x002344f8 => {
                    c.cycles += 8;
                    c.g[RA][0] = sx(0x00234500);
                    c.g[A0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0xc));
                    call_ptr(c, 0x0012ab20, 0x00234500)?;
                    c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x488));
                    c.g[RA][0] = sx(0x0023450c);
                    c.g[A0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0xc));
                    call_ptr(c, 0x0012ac48, 0x0023450c)?;
                    c.g[V0][0] = 0x1;
                    let t = true;
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x10), c.g[V0][0]);
                    if t {
                        pc = 0x00234568;
                        continue;
                    }
                    pc = 0x00234518;
                    continue;
                }
                0x00234518 => {
                    c.cycles += 2;
                    let t = c.g[A1][0] != 0u64;
                    c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x488));
                    if t {
                        pc = 0x0023456c;
                        continue;
                    }
                    pc = 0x00234520;
                    continue;
                }
                0x00234520 => {
                    c.cycles += 7;
                    c.g[RA][0] = sx(0x00234528);
                    c.g[A0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0xc));
                    call_ptr(c, 0x00128958, 0x00234528)?;
                    c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x488));
                    c.g[A0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0xc));
                    c.g[V1][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x80));

                    if c.g[V1][0] != 0u64 {
                        c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0xc));
                        pc = 0x00234564;
                        continue;
                    }
                    pc = 0x0023453c;
                    continue;
                }
                0x0023453c => {
                    c.cycles += 2;
                    let t = c.g[S0][0] != 0u64;

                    if t {
                        pc = 0x00234554;
                        continue;
                    }
                    pc = 0x00234544;
                    continue;
                }
                0x00234544 => {
                    c.cycles += 4;
                    c.g[RA][0] = sx(0x0023454c);
                    c.g[A1][0] = 0u64;
                    call_ptr(c, 0x00128998, 0x0023454c)?;
                    let t = true;
                    c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x488));
                    if t {
                        pc = 0x00234560;
                        continue;
                    }
                    pc = 0x00234554;
                    continue;
                }
                0x00234554 => {
                    c.cycles += 3;
                    c.g[RA][0] = sx(0x0023455c);
                    c.g[A1][0] = 0x2;
                    call_ptr(c, 0x00128998, 0x0023455c)?;
                    c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x488));
                    pc = 0x00234560;
                    continue;
                }
                0x00234560 => {
                    c.cycles += 1;
                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0xc));
                    pc = 0x00234564;
                    continue;
                }
                0x00234564 => {
                    c.cycles += 1;
                    c.sw((c.g[V1][0] as u32).wrapping_add(0x8c), 0u64);
                    pc = 0x00234568;
                    continue;
                }
                0x00234568 => {
                    c.cycles += 1;
                    c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x488));
                    pc = 0x0023456c;
                    continue;
                }
                0x0023456c => {
                    c.cycles += 6;
                    c.g[A1][0] = 0u64;
                    c.g[RA][0] = sx(0x00234578);
                    c.g[A0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0xc));
                    call_ptr(c, 0x00128a48, 0x00234578)?;
                    c.g[V0][0] = 0x5;
                    let t = c.g[S0][0] == c.g[V0][0];
                    c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x488));
                    if t {
                        pc = 0x00234590;
                        continue;
                    }
                    pc = 0x00234584;
                    continue;
                }
                0x00234584 => {
                    c.cycles += 2;
                    let t = c.g[S0][0] != 0u64;
                    c.g[V0][0] = 0x4;
                    if t {
                        pc = 0x002345a4;
                        continue;
                    }
                    pc = 0x0023458c;
                    continue;
                }
                0x0023458c => {
                    c.cycles += 1;
                    c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x488));
                    pc = 0x00234590;
                    continue;
                }
                0x00234590 => {
                    c.cycles += 5;
                    c.g[A1][0] = 0x1;
                    c.g[RA][0] = sx(0x0023459c);
                    c.g[A0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0xc));
                    call_ptr(c, 0x00128a48, 0x0023459c)?;
                    let t = true;
                    c.g[V0][0] = 0x2;
                    if t {
                        pc = 0x002345bc;
                        continue;
                    }
                    pc = 0x002345a4;
                    continue;
                }
                0x002345a4 => {
                    c.cycles += 2;
                    let t = c.g[S0][0] == c.g[V0][0];
                    c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x488));
                    if t {
                        pc = 0x002345b8;
                        continue;
                    }
                    pc = 0x002345ac;
                    continue;
                }
                0x002345ac => {
                    c.cycles += 3;
                    c.g[A1][0] = 0x2;
                    c.g[RA][0] = sx(0x002345b8);
                    c.g[A0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0xc));
                    call_ptr(c, 0x00128a48, 0x002345b8)?;
                    pc = 0x002345b8;
                    continue;
                }
                0x002345b8 => {
                    c.cycles += 1;
                    c.g[V0][0] = 0x2;
                    pc = 0x002345bc;
                    continue;
                }
                0x002345bc => {
                    c.cycles += 2;
                    let t = true;
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x1c), c.g[V0][0]);
                    if t {
                        pc = 0x0023473c;
                        continue;
                    }
                    pc = 0x002345c4;
                    continue;
                }
                0x002345c4 => {
                    c.cycles += 5;
                    c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x488));
                    c.g[RA][0] = sx(0x002345d0);
                    c.g[A0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0xc));
                    call_ptr(c, 0x0012a180, 0x002345d0)?;
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = 0x3;
                    if t {
                        pc = 0x002345ec;
                        continue;
                    }
                    pc = 0x002345d8;
                    continue;
                }
                0x002345d8 => {
                    c.cycles += 5;
                    c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x488));
                    c.g[RA][0] = sx(0x002345e4);
                    c.g[A0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0xc));
                    call_ptr(c, 0x001296f8, 0x002345e4)?;
                    let t = true;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x20));
                    if t {
                        pc = 0x00234740;
                        continue;
                    }
                    pc = 0x002345ec;
                    continue;
                }
                0x002345ec => {
                    c.cycles += 2;
                    let t = true;
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x1c), c.g[V0][0]);
                    if t {
                        pc = 0x0023473c;
                        continue;
                    }
                    pc = 0x002345f4;
                    continue;
                }
                0x002345f4 => {
                    c.cycles += 5;
                    c.g[A0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x84c));
                    c.g[RA][0] = sx(0x00234600);
                    c.g[A1][0] = 0x1;
                    call_ptr(c, 0x00279220, 0x00234600)?;
                    let t = c.g[V0][0] != 0u64;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x20));
                    if t {
                        pc = 0x00234740;
                        continue;
                    }
                    pc = 0x00234608;
                    continue;
                }
                0x00234608 => {
                    c.cycles += 5;
                    c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x488));
                    c.g[A0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0xc));
                    c.g[V1][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x84));
                    let t = (c.g[V1][0] as i64) <= 0;
                    c.g[V0][0] = 0x1;
                    if t {
                        pc = 0x00234620;
                        continue;
                    }
                    pc = 0x0023461c;
                    continue;
                }
                0x0023461c => {
                    c.cycles += 1;
                    c.sw((c.g[A0][0] as u32).wrapping_add(0x8c), c.g[V0][0]);
                    pc = 0x00234620;
                    continue;
                }
                0x00234620 => {
                    c.cycles += 5;
                    c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x488));
                    c.g[A0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0xc));
                    c.g[V1][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x80));
                    let t = (c.g[V1][0] as i64) <= 0;
                    c.g[V0][0] = 0x1;
                    if t {
                        pc = 0x00234638;
                        continue;
                    }
                    pc = 0x00234634;
                    continue;
                }
                0x00234634 => {
                    c.cycles += 1;
                    c.sw((c.g[A0][0] as u32).wrapping_add(0x14), c.g[V0][0]);
                    pc = 0x00234638;
                    continue;
                }
                0x00234638 => {
                    c.cycles += 6;
                    c.g[A0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x84c));
                    c.g[RA][0] = sx(0x00234644);
                    c.g[A1][0] = 0u64;
                    call_ptr(c, 0x002791d8, 0x00234644)?;
                    c.g[V1][0] = 0x2;
                    let t = c.g[V0][0] != c.g[V1][0];
                    c.g[A0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x84c));
                    if t {
                        pc = 0x0023466c;
                        continue;
                    }
                    pc = 0x00234650;
                    continue;
                }
                0x00234650 => {
                    c.cycles += 7;
                    c.g[A2][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x14));
                    c.g[A1][0] = 0u64;
                    c.g[A3][0] = 0x1;
                    c.g[RA][0] = sx(0x00234664);
                    c.g[A2][0] = (c.g[A2][0] < 0x1u64) as u64;
                    call_ptr(c, 0x00278f68, 0x00234664)?;
                    let t = true;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x20));
                    if t {
                        pc = 0x00234740;
                        continue;
                    }
                    pc = 0x0023466c;
                    continue;
                }
                0x0023466c => {
                    c.cycles += 9;
                    c.g[RA][0] = sx(0x00234674);
                    c.g[A1][0] = 0u64;
                    call_ptr(c, 0x00279220, 0x00234674)?;
                    c.g[A0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x84c));
                    c.g[S0][0] = c.g[V0][0];
                    c.g[A1][0] = 0u64;
                    c.g[RA][0] = sx(0x00234688);
                    c.g[A2][0] = 0u64;
                    call_ptr(c, 0x00279148, 0x00234688)?;
                    let t = c.g[S0][0] == 0u64;
                    c.g[V1][0] = 0u64;
                    if t {
                        pc = 0x00234698;
                        continue;
                    }
                    pc = 0x00234690;
                    continue;
                }
                0x00234690 => {
                    c.cycles += 2;
                    c.g[V0][0] = c.g[V0][0] ^ 0x5;
                    c.g[V1][0] = (0u64 < c.g[V0][0]) as u64;
                    pc = 0x00234698;
                    continue;
                }
                0x00234698 => {
                    c.cycles += 2;
                    let t = c.g[V1][0] != 0u64;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x20));
                    if t {
                        pc = 0x00234740;
                        continue;
                    }
                    pc = 0x002346a0;
                    continue;
                }
                0x002346a0 => {
                    c.cycles += 10;
                    c.g[RA][0] = sx(0x002346a8);
                    call_ptr(c, 0x0014dc80, 0x002346a8)?;
                    c.g[A0][0] = c.g[V0][0];
                    c.g[RA][0] = sx(0x002346b4);
                    c.g[A1][0] = 0u64;
                    call_ptr(c, 0x0014dd58, 0x002346b4)?;
                    c.g[V1][0] = 0x530000;
                    c.g[A0][0] = 0x4;
                    c.g[V0][0] = c.lb((c.g[V1][0] as u32).wrapping_add(0x5c10));
                    let t = c.g[V0][0] == c.g[A0][0];
                    c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x488));
                    if t {
                        pc = 0x002346e8;
                        continue;
                    }
                    pc = 0x002346c8;
                    continue;
                }
                0x002346c8 => {
                    c.cycles += 7;
                    c.g[RA][0] = sx(0x002346d0);
                    c.g[A0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0xc));
                    call_ptr(c, 0x001289f0, 0x002346d0)?;
                    c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x488));
                    c.g[A0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0xc));
                    c.g[V1][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x80));
                    let t = (c.g[V1][0] as i64) <= 0;
                    c.g[V0][0] = 0x1;
                    if t {
                        pc = 0x002346e8;
                        continue;
                    }
                    pc = 0x002346e4;
                    continue;
                }
                0x002346e4 => {
                    c.cycles += 1;
                    c.sw((c.g[A0][0] as u32).wrapping_add(0x14), c.g[V0][0]);
                    pc = 0x002346e8;
                    continue;
                }
                0x002346e8 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x10));
                    let t = c.g[V0][0] == 0u64;
                    c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x488));
                    if t {
                        pc = 0x0023472c;
                        continue;
                    }
                    pc = 0x002346f4;
                    continue;
                }
                0x002346f4 => {
                    c.cycles += 4;
                    c.g[RA][0] = sx(0x002346fc);
                    c.g[A0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0xc));
                    call_ptr(c, 0x0012abd0, 0x002346fc)?;
                    let t = c.g[V0][0] == 0u64;
                    c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x488));
                    if t {
                        pc = 0x0023473c;
                        continue;
                    }
                    pc = 0x00234704;
                    continue;
                }
                0x00234704 => {
                    c.cycles += 4;
                    c.g[RA][0] = sx(0x0023470c);
                    c.g[A0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0xc));
                    call_ptr(c, 0x0012acf8, 0x0023470c)?;
                    let t = c.g[V0][0] == 0u64;
                    c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x488));
                    if t {
                        pc = 0x0023473c;
                        continue;
                    }
                    pc = 0x00234714;
                    continue;
                }
                0x00234714 => {
                    c.cycles += 6;
                    c.g[RA][0] = sx(0x0023471c);
                    c.g[A0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0xc));
                    call_ptr(c, 0x0012b030, 0x0023471c)?;
                    c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x488));
                    c.g[RA][0] = sx(0x00234728);
                    c.g[A0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0xc));
                    call_ptr(c, 0x0012b000, 0x00234728)?;
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x10), 0u64);
                    pc = 0x0023472c;
                    continue;
                }
                0x0023472c => {
                    c.cycles += 4;
                    c.g[V0][0] = 0x4;
                    c.g[A0][0] = c.g[S1][0];
                    c.g[RA][0] = sx(0x0023473c);
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x1c), c.g[V0][0]);
                    Callee {
                        addr: 0x00233aa0,
                        f: ee::s06::GameState_GotoNext,
                    }
                    .call(c, 0x0023473c)?;
                    pc = 0x0023473c;
                    continue;
                }
                0x0023473c => {
                    c.cycles += 1;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x20));
                    pc = 0x00234740;
                    continue;
                }
                0x00234740 => {
                    c.cycles += 4;
                    c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x10));
                    c.g[RA][0] = c.ld(c.g[SP][0] as u32);
                    let t = c.g[RA][0] as u32;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x30));
                    c.pc = t;
                    return Ok(());
                }
                _ => {
                    c.jump_out(pc, 0x002343b0, 0x00234750);
                    return Ok(());
                }
            }
        }
    });
}

// ---------------------------------------------------------------------------
// cFELoadScreen_Load (0x233438)
// ---------------------------------------------------------------------------

/// Offsets of the load-screen state object (`this`).
pub(crate) const FE_LOAD_SCREEN_UI_ENGINE: u32 = 0xc;

pub(crate) const FE_LOAD_SCREEN_STATE: u32 = 0x18;

/// `void cFELoadScreen_Load(cFELoadScreen* this)` (0x233438): builds the
/// loading screen. Calls the app object's vtable slot (`+0x10d8`), creates the
/// UI engine (`this+0xc`, 0x70 bytes, `cUIEngine_loadFile`), copies two config
/// words into it, gives it a 0x1c-byte helper object, then picks one of three
/// screens (0x27: plain, no saved picture state or no mode byte: picture type
/// 1, else picture type 2), loads its pictures (`LoadPictures`), adds the screen
/// to the engine's list (`engine+0x18`) and marks `this+0x18 = -1`.
pub fn fe_load_screen_load(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 59;
        let frame = Frame::open(c, 0x40);
        c.g[A2][0] = c.lw(oc1009_gp_minus(c, 0x854));
        frame.save(c, S0, 0x30);
        c.g[A1][0] = 0x100;
        frame.save(c, S2, 0x10);
        frame.save(c, S1, 0x20);
        c.g[S2][0] = c.g[A0][0];
        frame.save_ra(c, 0);
        c.g[V0][0] = c.lw(oc1009_ea(c.g[A2][0], 0x10d8));
        c.g[A0][0] = c.lh(oc1009_ea(c.g[V0][0], 0x160));
        c.g[V1][0] = c.lw(oc1009_ea(c.g[V0][0], 0x164));
        let target = c.g[V1][0] as u32;
        c.g[A0][0] = sx(oc1009_ea(c.g[A2][0], c.g[A0][0] as u32));
        call_ptr(c, target, 0x0023_346c)?;
        // engine = new cUIEngine (0x70 bytes)
        c.g[A1][0] = 0x0048_0000;
        c.g[A2][0] = 0x100;
        c.g[A1][0] = oc1009_base_minus(c.g[A1][0] as u32, 0x4968);
        c.g[A3][0] = 0;
        c.g[A0][0] = 0x70;
        call_ptr(c, 0x0031_7d70, 0x0023_3484)?;
        c.g[A0][0] = c.g[V0][0];
        call_ptr(c, 0x0039_7b08, 0x0023_348c)?;
        c.g[A1][0] = 0x0048_0000;
        c.g[A0][0] = c.g[V0][0];
        c.g[A1][0] = oc1009_base_minus(c.g[A1][0] as u32, 0x4050);
        c.sw(oc1009_ea(c.g[S2][0], FE_LOAD_SCREEN_UI_ENGINE), c.g[V0][0]);
        call_ptr(c, 0x0039_7c40, 0x0023_34a0)?;
        // copy two config words of the game object into the engine
        c.g[T0][0] = c.lw(oc1009_gp_minus(c, 0x848));
        c.g[A1][0] = 0x0048_0000;
        c.g[T1][0] = c.lw(oc1009_ea(c.g[S2][0], FE_LOAD_SCREEN_UI_ENGINE));
        c.g[A0][0] = 0x1c;
        c.g[V0][0] = c.lw(oc1009_ea(c.g[T0][0], 0x88));
        c.g[A1][0] = oc1009_base_minus(c.g[A1][0] as u32, 0x4040);
        c.g[A2][0] = 0x100;
        c.g[A3][0] = 0;
        c.sw(oc1009_ea(c.g[T1][0], 0x8), c.g[V0][0]);
        c.g[V1][0] = c.lw(oc1009_ea(c.g[T0][0], 0x8c));
        c.g[V0][0] = c.lw(oc1009_ea(c.g[S2][0], FE_LOAD_SCREEN_UI_ENGINE));
        c.sw(oc1009_ea(c.g[V0][0], 0x10), c.g[V1][0]);
        // helper object (0x1c bytes) at engine+0xc
        call_ptr(c, 0x0031_7d70, 0x0023_34d4)?;
        c.g[V1][0] = 0x0047_0000;
        c.g[A0][0] = c.lw(oc1009_ea(c.g[S2][0], FE_LOAD_SCREEN_UI_ENGINE));
        c.g[V1][0] = oc1009_base_minus(c.g[V1][0] as u32, 0x2e30);
        c.sb(oc1009_ea(c.g[V0][0], 0x4), 0);
        c.sw(oc1009_ea(c.g[V0][0], 0x8), c.g[V1][0]);
        c.sw(oc1009_ea(c.g[V0][0], 0x18), 0);
        c.sw(oc1009_ea(c.g[V0][0], 0xc), 0);
        c.sw(oc1009_ea(c.g[V0][0], 0x10), 0);
        c.sw(oc1009_ea(c.g[V0][0], 0x14), 0);
        c.sw(oc1009_ea(c.g[A0][0], 0xc), c.g[V0][0]);
        c.g[V0][0] = c.lw(oc1009_gp_minus(c, 0x848));
        c.g[S0][0] = c.lw(oc1009_ea(c.g[V0][0], 0xc0));
        call_ptr(c, 0x0014_dc80, 0x0023_3508)?;
        c.g[A0][0] = c.g[V0][0];
        c.g[A1][0] = 0;
        call_ptr(c, 0x0014_dd58, 0x0023_3514)?;
        c.g[V1][0] = c.lw(oc1009_gp_minus(c, 0x172c));
        c.g[V0][0] = 0x27;
        // Which screen: 0 = id 0x27 (plain), 1 = picture type 1, 2 = picture type 2.
        let kind;
        if c.g[V1][0] != c.g[V0][0] {
            c.g[V0][0] = c.lw(oc1009_ea(c.g[S0][0], 0x9c));
            c.cycles += 2;
            let no_state = c.g[V0][0] == 0;
            c.g[V0][0] = 0x0053_0000;
            if no_state {
                kind = 1;
            } else {
                c.cycles += 3;
                c.g[V1][0] = c.lb(oc1009_ea(c.g[V0][0], 0x5c11));
                let has_mode = c.g[V1][0] != 0;
                c.g[A1][0] = 0x0048_0000;
                kind = if has_mode { 2 } else { 1 };
            }
        } else {
            kind = 0;
        }
        match kind {
            0 => {
                c.cycles += 15;
                c.g[A1][0] = 0x0048_0000;
                c.g[A0][0] = 0x48;
                c.g[A1][0] = oc1009_base_minus(c.g[A1][0] as u32, 0x4030);
                c.g[A2][0] = 0;
                c.g[A3][0] = 0;
                call_ptr(c, 0x0031_7d70, 0x0023_353c)?;
                c.g[S0][0] = c.g[V0][0];
                c.g[A1][0] = c.lw(oc1009_ea(c.g[S2][0], FE_LOAD_SCREEN_UI_ENGINE));
                c.g[A0][0] = c.g[S0][0];
                c.g[S1][0] = c.g[S0][0];
                call_ptr(c, 0x0039_e2a0, 0x0023_3550)?;
                c.g[V1][0] = 0x0048_0000;
                c.g[V1][0] = oc1009_base_minus(c.g[V1][0] as u32, 0x3ac8);
                c.sw(oc1009_ea(c.g[S0][0], 0x8), c.g[V1][0]);
                c.cycles += 1;
            }
            1 => {
                c.cycles += 21;
                c.g[A1][0] = 0x0048_0000;
                c.g[A0][0] = 0x4c;
                c.g[A1][0] = oc1009_base_minus(c.g[A1][0] as u32, 0x4018);
                c.g[A2][0] = 0;
                c.g[A3][0] = 0;
                call_ptr(c, 0x0031_7d70, 0x0023_358c)?;
                c.g[S0][0] = c.g[V0][0];
                c.g[A1][0] = c.lw(oc1009_ea(c.g[S2][0], FE_LOAD_SCREEN_UI_ENGINE));
                c.g[A0][0] = c.g[S0][0];
                c.g[S1][0] = c.g[S0][0];
                call_ptr(c, 0x0039_e2a0, 0x0023_35a0)?;
                c.g[V1][0] = 0x0048_0000;
                c.sw(oc1009_ea(c.g[S0][0], 0x48), 0);
                c.g[V1][0] = oc1009_base_minus(c.g[V1][0] as u32, 0x3928);
                c.g[A0][0] = c.g[S2][0];
                c.sw(oc1009_ea(c.g[S0][0], 0x8), c.g[V1][0]);
                c.g[A1][0] = 1;
                c.sw(oc1009_ea(c.g[S1][0], 0x48), c.g[S2][0]);
                call_ptr(c, 0x0023_3640, 0x0023_35c0)?;
            }
            _ => {
                c.cycles += 18;
                c.g[A0][0] = 0x4c;
                c.g[A1][0] = oc1009_base_minus(c.g[A1][0] as u32, 0x4000);
                c.g[A2][0] = 0;
                c.g[A3][0] = 0;
                call_ptr(c, 0x0031_7d70, 0x0023_35dc)?;
                c.g[S0][0] = c.g[V0][0];
                c.g[A1][0] = c.lw(oc1009_ea(c.g[S2][0], FE_LOAD_SCREEN_UI_ENGINE));
                c.g[A0][0] = c.g[S0][0];
                c.g[S1][0] = c.g[S0][0];
                call_ptr(c, 0x0039_e2a0, 0x0023_35f0)?;
                c.g[V1][0] = 0x0048_0000;
                c.sw(oc1009_ea(c.g[S0][0], 0x48), 0);
                c.g[V1][0] = oc1009_base_minus(c.g[V1][0] as u32, 0x39f8);
                c.g[A0][0] = c.g[S2][0];
                c.sw(oc1009_ea(c.g[S0][0], 0x8), c.g[V1][0]);
                c.g[A1][0] = 2;
                c.sw(oc1009_ea(c.g[S1][0], 0x48), c.g[S2][0]);
                call_ptr(c, 0x0023_3640, 0x0023_3610)?;
                c.cycles += 1;
            }
        }
        // (screen kind 1 has no extra cycle: the generated block exits one step earlier)
        c.g[A0][0] = c.lw(oc1009_ea(c.g[S2][0], FE_LOAD_SCREEN_UI_ENGINE));
        // engine->screens.add(screen)
        c.cycles += 11;
        c.g[A1][0] = c.g[S1][0];
        c.g[A0][0] = sx(oc1009_ea(c.g[A0][0], 0x18));
        call_ptr(c, 0x0039_f400, 0x0023_3620)?;
        c.g[V0][0] = u64::MAX;
        frame.restore(c, S0, 0x30);
        c.sw(oc1009_ea(c.g[S2][0], FE_LOAD_SCREEN_STATE), c.g[V0][0]);
        frame.restore(c, S1, 0x20);
        frame.restore(c, S2, 0x10);
        frame.restore_ra(c, 0);
        frame.close(c);
        Ok(())
    });
}

// ---------------------------------------------------------------------------
// cFELoadScreen_LoadPictures (0x233640)
// ---------------------------------------------------------------------------

/// `void cFELoadScreen_LoadPictures(cFELoadScreen* this, int type)` (0x233640):
/// opens the `0x47bd78` big file (stack `cBigFile`), and loads the loading
/// screen's rider picture(s). Type 1: one picture named from the rider's
/// character id (player 0 or 1 depending on the load-screen options at
/// `0x534b30`, else the local player's) into `this+0x10`; type 2 with two
/// players (`0x535c11 == 2`): one picture per player into `this+0x10` and
/// `this+0x14`. Closes the big file (`cBigFile::~cBigFile(2)`).
pub fn fe_load_screen_load_pictures(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 30;
        let frame = Frame::open(c, 0x110);
        frame.save(c, S0, 0x100);
        frame.save(c, S2, 0xe0);
        c.g[S0][0] = c.g[A1][0];
        frame.save(c, S3, 0xd0);
        frame.save(c, S7, 0x90);
        frame.save(c, S1, 0xf0);
        frame.save(c, S4, 0xc0);
        frame.save(c, S5, 0xb0);
        frame.save(c, S6, 0xa0);
        frame.save_ra(c, 0x80);
        c.g[S2][0] = c.g[A0][0];
        call_ptr(c, 0x0014_dc80, 0x0023_3674)?;
        c.g[A0][0] = c.g[V0][0];
        c.g[A1][0] = 1;
        call_ptr(c, 0x0014_dd58, 0x0023_3680)?;
        c.g[S3][0] = c.g[V0][0];
        call_ptr(c, 0x0014_dc80, 0x0023_3688)?;
        c.g[A1][0] = 0;
        c.g[A0][0] = c.g[V0][0];
        call_ptr(c, 0x0014_dd58, 0x0023_3694)?;
        // stack cBigFile at sp+0x70
        c.g[A0][0] = sx(oc1009_ea(c.g[SP][0], 0x70));
        c.g[A1][0] = 0x0048_0000;
        c.g[S7][0] = c.g[A0][0];
        c.g[A1][0] = oc1009_base_minus(c.g[A1][0] as u32, 0x4288);
        c.g[A2][0] = 0x100;
        call_ptr(c, 0x0031_68b0, 0x0023_36ac)?;
        c.g[V1][0] = 1;
        let not_type1 = c.g[S0][0] != c.g[V1][0];
        c.g[V0][0] = 2;
        if !not_type1 {
            // type 1: one picture
            c.cycles += 10;
            c.g[V1][0] = c.lw(oc1009_gp_minus(c, 0x848));
            c.g[V0][0] = 0x0048_0000;
            c.g[S1][0] = oc1009_base_minus(c.g[V0][0] as u32, 0x4270);
            c.g[A1][0] = 7;
            c.g[A0][0] = c.lw(oc1009_ea(c.g[V1][0], 0x78));
            call_ptr(c, 0x0014_dd58, 0x0023_36d0)?;
            c.g[V1][0] = 0x0053_0000;
            c.g[V0][0] = c.lw(oc1009_ea(c.g[V1][0], 0x4b30));
            let opt_off = c.g[V0][0] == 0;
            c.g[A0][0] = sx(oc1009_ea(c.g[V1][0], 0x4b30));
            if !opt_off {
                // options on: rider index 0 or 1 by the alternate flag at +8
                c.cycles += 3;
                c.g[V0][0] = c.lw(oc1009_ea(c.g[A0][0], 0x8));
                let alt_off = c.g[V0][0] == 0;
                c.g[S0][0] = 0x0044_0000;
                c.g[A0][0] = c.g[S3][0];
                if alt_off {
                    c.cycles += 3;
                    c.g[S0][0] = sx(oc1009_ea(c.g[S0][0], 0x2928));
                    c.g[A1][0] = 1;
                } else {
                    c.cycles += 4;
                    c.g[S0][0] = sx(oc1009_ea(c.g[S0][0], 0x2928));
                    c.g[A1][0] = 0;
                }
                c.cycles += 11;
                call_ptr(c, 0x0014_7398, 0x0023_3710)?;
                c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
                c.g[A3][0] = c.lw(oc1009_gp_minus(c, 0x5b8));
                c.g[V0][0] = sx(oc1009_ea(c.g[V0][0], c.g[S0][0] as u32));
                c.g[A1][0] = c.g[S1][0];
                c.g[A2][0] = c.lw(c.g[V0][0] as u32);
                c.g[A0][0] = c.g[SP][0];
                call_ptr(c, 0x0041_7828, 0x0023_372c)?;
                c.g[A1][0] = 0x0300_0000;
            } else {
                c.cycles += 16;
                c.g[S0][0] = 0x0044_0000;
                c.g[A0][0] = c.g[S3][0];
                c.g[S0][0] = sx(oc1009_ea(c.g[S0][0], 0x2928));
                c.g[A1][0] = 0;
                call_ptr(c, 0x0014_6e98, 0x0023_3748)?;
                c.g[A0][0] = c.g[S3][0];
                c.g[A1][0] = c.g[V0][0];
                call_ptr(c, 0x0014_7398, 0x0023_3754)?;
                c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
                c.g[A3][0] = c.lw(oc1009_gp_minus(c, 0x5b8));
                c.g[V0][0] = sx(oc1009_ea(c.g[V0][0], c.g[S0][0] as u32));
                c.g[A1][0] = c.g[S1][0];
                c.g[A2][0] = c.lw(c.g[V0][0] as u32);
                c.g[A0][0] = c.g[SP][0];
                call_ptr(c, 0x0041_7828, 0x0023_3770)?;
                c.g[A1][0] = 0x0300_0000;
            }
            // data = FileLoad(name, 0x3000100); this->tex = CreateTexture(data)
            c.cycles += 19;
            c.g[A0][0] = c.g[SP][0];
            c.g[A1][0] |= 0x100;
            call_ptr(c, 0x003e_2190, 0x0023_3780)?;
            c.g[T2][0] = c.lw(oc1009_gp_minus(c, 0x854));
            c.g[S0][0] = c.g[V0][0];
            c.g[A1][0] = c.lw(oc1009_ea(c.g[S0][0], 0x14));
            c.g[A2][0] = 0x0048_0000;
            c.g[V1][0] = c.lw(oc1009_ea(c.g[T2][0], 0x10d8));
            c.g[A2][0] = oc1009_base_minus(c.g[A2][0] as u32, 0x4260);
            c.g[A1][0] = sx(oc1009_ea(c.g[S0][0], c.g[A1][0] as u32));
            c.g[A3][0] = 0;
            c.g[A0][0] = c.lh(oc1009_ea(c.g[V1][0], 0x170));
            c.g[T0][0] = 1;
            c.g[V0][0] = c.lw(oc1009_ea(c.g[V1][0], 0x174));
            c.g[T1][0] = u64::MAX;
            let target = c.g[V0][0] as u32;
            c.g[A0][0] = sx(oc1009_ea(c.g[T2][0], c.g[A0][0] as u32));
            call_ptr(c, target, 0x0023_37b8)?;
            let no_data = c.g[S0][0] == 0;
            c.sw(oc1009_ea(c.g[S2][0], 0x10), c.g[V0][0]);
            if no_data {
                c.cycles += 1;
            } else {
                c.cycles += 4;
                c.g[A0][0] = c.g[S0][0];
                call_ptr(c, 0x0031_7e98, 0x0023_37c8)?;
            }
            c.g[A0][0] = c.g[S7][0];
        } else {
            c.cycles += 2;
            let not_type2 = c.g[S0][0] != c.g[V0][0];
            c.g[A0][0] = c.g[S7][0];
            if !not_type2 {
                c.cycles += 4;
                c.g[V0][0] = 0x0053_0000;
                c.g[V1][0] = c.lb(oc1009_ea(c.g[V0][0], 0x5c11));
                let not_two_players = c.g[V1][0] != c.g[S0][0];
                c.g[V0][0] = 0x0044_0000;
                if !not_two_players {
                    c.cycles += 6;
                    c.g[S2][0] = sx(oc1009_ea(c.g[S2][0], 0x10));
                    c.g[S6][0] = sx(oc1009_ea(c.g[V0][0], 0x2928));
                    c.g[S1][0] = 0;
                    c.g[S5][0] = 0x0048_0000;
                    c.g[S4][0] = 0x0048_0000;
                    loop {
                        c.cycles += 29;
                        c.g[A0][0] = c.g[S3][0];
                        c.g[A1][0] = c.g[S1][0];
                        call_ptr(c, 0x0014_7488, 0x0023_380c)?;
                        c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
                        c.g[A3][0] = c.lw(oc1009_gp_minus(c, 0x5b4));
                        c.g[V0][0] = sx(oc1009_ea(c.g[V0][0], c.g[S6][0] as u32));
                        c.g[A0][0] = c.g[SP][0];
                        c.g[A2][0] = c.lw(c.g[V0][0] as u32);
                        c.g[A1][0] = oc1009_base_minus(c.g[S5][0] as u32, 0x4270);
                        call_ptr(c, 0x0041_7828, 0x0023_3828)?;
                        c.g[A1][0] = 0x0300_0000;
                        c.g[A0][0] = c.g[SP][0];
                        c.g[A1][0] |= 0x100;
                        call_ptr(c, 0x003e_2190, 0x0023_3838)?;
                        c.g[T2][0] = c.lw(oc1009_gp_minus(c, 0x854));
                        c.g[S0][0] = c.g[V0][0];
                        c.g[A1][0] = c.lw(oc1009_ea(c.g[S0][0], 0x14));
                        c.g[A2][0] = oc1009_base_minus(c.g[S4][0] as u32, 0x4260);
                        c.g[V1][0] = c.lw(oc1009_ea(c.g[T2][0], 0x10d8));
                        c.g[A3][0] = 0;
                        c.g[A1][0] = sx(oc1009_ea(c.g[S0][0], c.g[A1][0] as u32));
                        c.g[T0][0] = 1;
                        c.g[A0][0] = c.lh(oc1009_ea(c.g[V1][0], 0x170));
                        c.g[T1][0] = u64::MAX;
                        c.g[V0][0] = c.lw(oc1009_ea(c.g[V1][0], 0x174));
                        let target = c.g[V0][0] as u32;
                        c.g[A0][0] = sx(oc1009_ea(c.g[T2][0], c.g[A0][0] as u32));
                        call_ptr(c, target, 0x0023_386c)?;
                        let no_data = c.g[S0][0] == 0;
                        c.sw(c.g[S2][0] as u32, c.g[V0][0]);
                        if !no_data {
                            c.cycles += 2;
                            c.g[A0][0] = c.g[S0][0];
                            call_ptr(c, 0x0031_7e98, 0x0023_387c)?;
                        }
                        c.cycles += 4;
                        c.g[S1][0] = sx(oc1009_ea(c.g[S1][0], 1));
                        c.g[V0][0] = ((c.g[S1][0] as i64) < 2) as u64;
                        let again = c.g[V0][0] != 0;
                        c.g[S2][0] = sx(oc1009_ea(c.g[S2][0], 4));
                        if !again {
                            break;
                        }
                        if event_due(c) {
                            deliver_event_here(c, 0x0023_3800);
                        }
                    }
                    c.cycles += 1;
                    c.g[A0][0] = c.g[S7][0];
                }
            }
        }
        // cBigFile::~cBigFile(a0 = stack file, 2)
        c.cycles += 13;
        c.g[A1][0] = 2;
        call_ptr(c, 0x0031_68e8, 0x0023_3898)?;
        frame.restore(c, S0, 0x100);
        frame.restore(c, S1, 0xf0);
        frame.restore(c, S2, 0xe0);
        frame.restore(c, S3, 0xd0);
        frame.restore(c, S4, 0xc0);
        frame.restore(c, S5, 0xb0);
        frame.restore(c, S6, 0xa0);
        frame.restore(c, S7, 0x90);
        frame.restore_ra(c, 0x80);
        frame.close(c);
        Ok(())
    });
}

/// `GameState_LoadState(self, obj)` (0x233b28): the load-state hook of a
/// game state. `obj` is the loader; its vtable (`*obj`) holds a half-word
/// offset at `+0x10` (added to `obj` to make the `this` of the call) and the
/// function at `+0x14`, called with `(this, self, 4)`.
pub fn game_state_load_state(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 13;
        let frame = Frame::open(c, 0x10);
        c.g[A3][0] = c.g[A1][0];
        frame.save_ra(c, 0);
        c.g[A1][0] = c.g[A0][0];
        c.g[A2][0] = 0x4;
        let obj = c.g[A3][0] as u32;
        c.g[V1][0] = c.lw(obj);
        let vt = c.g[V1][0] as u32;
        c.g[A0][0] = c.lh(vt.wrapping_add(0x10));
        c.g[V0][0] = c.lw(vt.wrapping_add(0x14));
        let target = c.g[V0][0] as u32;
        c.g[A0][0] = sx(obj.wrapping_add(c.g[A0][0] as u32));
        call_ptr(c, target, 0x0023_3b50)?;
        frame.restore_ra(c, 0);
        frame.close(c);
        Ok(())
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::difftest::check;
    pub(crate) use crate::game::fe::festateloadhint::tests::oc1016_install_fakes;

    use crate::difftest::fakes;

    use crate::difftest::fakes::machine;

    use crate::difftest::fakes::FAKE;

    use crate::difftest::Rng;
    use crate::difftest::DATA;
    use crate::difftest::GAME_GP;

    pub(crate) use crate::game::fe::feasyncfile::tests::base_17 as base_3;

    use ssx3_ee as ee;

    // ------------------------------------------------------------- AI / riders

    // ------------------------------------------------------------------
    // Game state.

    pub(crate) fn r32_seed(seed: u32) -> u32 {
        seed.wrapping_mul(0x9e37_79b9) ^ 0x1234
    }

    #[test]
    fn cfe_load_screen_unload_matches() {
        check(
            ee::s06::f_00233930__generated,
            cfe_load_screen_unload,
            40,
            &|c, seed| {
                let _r = base_3(c, seed, 0x2339);
                c.g[A0][0] = DATA as u64;
                c.bus.write32(DATA + 0x18, (seed % 4) as u32);
                c.bus
                    .write32(DATA + 0xc, if seed % 3 == 0 { 0 } else { DATA + 0x1000 });
                c.bus.write32(DATA + 0x10, 0);
                c.bus.write32(DATA + 0x14, seed as u32);
            },
        );
    }

    use crate::difftest::fakes::covered;

    use crate::difftest::elf_image;
    use crate::difftest::fakes::LOG_RESULTS;

    // ------------------------------------------------------------ fixture.
    //
    // The functions here are BE/game-state glue: they walk a graph of game
    // objects (world, game, replay, game-mode manager, BE interfaces) and call
    // already ported and generated helpers. The fixture is a small, acyclic
    // object graph: level 2 holds small integers only, level 1 holds small
    // integers or pointers to level 2, so a dereference chain always ends and
    // no list or counter runs away. The BE interfaces come from the fake
    // calls (`BELibrary_GetInterface` ends in a vtable call the fakes answer
    // with a level-1 pointer).

    pub(crate) const OC444_L1: u32 = DATA;

    pub(crate) const OC444_L2: u32 = DATA + 0x4000;

    pub(crate) const OC444_WORLD: u32 = DATA + 0x8000;

    /// The test object most functions take as `self` (0x1000 bytes).
    pub(crate) const OC444_OBJ: u32 = DATA + 0x9000;

    /// A second object (stream, stats, texture data; 0x1000 bytes).
    pub(crate) const OC444_OBJ2: u32 = DATA + 0xa000;

    pub(crate) const OC444_GAME: u32 = DATA + 0xb000;

    pub(crate) const OC444_REPLAY: u32 = DATA + 0xb400;

    pub(crate) const OC444_AI: u32 = DATA + 0xb800;

    pub(crate) const OC444_GM: u32 = DATA + 0xc000;

    pub(crate) const OC444_SCRIPT: u32 = DATA + 0xc800;

    pub(crate) const OC444_ASYNC: u32 = DATA + 0xd000;

    pub(crate) const OC444_HANDLER: u32 = DATA + 0xd800;

    pub(crate) const OC444_VTABLE: u32 = DATA + 0xdc00;

    /// `D_005305B0`: the BE profile and race table (rider slots at +0..+0xc).
    pub(crate) const OC444_RACEDB: u32 = 0x0053_05b0;

    /// `cBENewRaceInterface_newRace` (`D_00535BC8`).
    pub(crate) const OC444_NEWRACE: u32 = 0x0053_5bc8;

    /// A word of the fixture graph: a small integer or a pointer into `base`.
    pub(crate) fn oc444_word(r: &mut Rng, base: u32) -> u32 {
        if r.next_u32() % 3 == 0 {
            base + (r.next_u32() & 0x3ff0)
        } else {
            r.next_u32() % 6
        }
    }

    /// `words` small integers (0..6) from `base`.
    pub(crate) fn oc444_small(c: &mut Cpu, r: &mut Rng, base: u32, words: u32) {
        for i in 0..words {
            let v = r.next_u32() % 6;
            c.bus.write32(base + 4 * i, v);
        }
    }

    /// The machine every test starts from: game image, fake calls, the object
    /// graph described above, the BE singletons and the race tables.
    pub(crate) fn oc444_env(c: &mut Cpu, seed: u32, salt: u64, calls: u32) -> Rng {
        let mut r = machine(c, seed, salt, calls);
        elf_image(c);
        for i in 0..0x1000u32 {
            let v = r.next_u32() % 6;
            c.bus.write32(OC444_L2 + 4 * i, v);
        }
        for i in 0..0x1000u32 {
            let w = oc444_word(&mut r, OC444_L2);
            c.bus.write32(OC444_L1 + 4 * i, w);
        }
        for n in 0..8u32 {
            let p = OC444_L1 + (r.next_u32() & 0x3ff0);
            c.bus.write32(LOG_RESULTS + 4 * n, p);
        }
        for base in [
            OC444_WORLD,
            OC444_OBJ,
            OC444_OBJ2,
            OC444_GAME,
            OC444_REPLAY,
            OC444_AI,
            OC444_GM,
            OC444_SCRIPT,
            OC444_ASYNC,
        ] {
            oc444_small(c, &mut r, base, 0x100);
        }
        oc444_small(c, &mut r, OC444_OBJ, 0x400);
        oc444_small(c, &mut r, OC444_OBJ2, 0x400);
        // World -> game -> (replay, AI, ...), game-mode manager, FE async.
        c.bus.write32(OC444_WORLD + 0x84, OC444_GAME);
        c.bus.write32(OC444_WORLD + 0xc0, OC444_GM);
        c.bus.write32(OC444_WORLD + 0x11c, OC444_ASYNC);
        c.bus.write32(OC444_GAME + 0xc, OC444_AI);
        c.bus.write32(OC444_GAME + 0x28, OC444_REPLAY);
        let replay_mode = [0, 3, 10, 0][r.next_u32() as usize % 4];
        c.bus.write32(OC444_REPLAY, replay_mode);
        let ai_count = r.next_u32() % 4;
        c.bus.write32(OC444_AI + 0x7c, ai_count);
        for i in 0..4u32 {
            c.bus.write32(OC444_AI + 0x40 + 4 * i, OC444_L2 + 0x40 * i);
        }
        let gm_total = 3 + r.next_u32() % 3;
        c.bus.write32(OC444_GM + 0x10, gm_total);
        let gm_humans = r.next_u32() % 3;
        c.bus.write32(OC444_GM + 0x14, gm_humans);
        let gm_flag = r.next_u32() % 2;
        c.bus.write32(OC444_GM + 0x98, gm_flag);
        c.bus.write32(OC444_GM + 0x9c, r.next_u32() % 2);
        // gp singletons.
        for off in [
            0x1e74u32,
            0x2a90,
            0x304,
            0xce8,
            0xffff_e138,
            0xffff_fdfc,
            0xffff_fa4c,
            0xffff_f7b4,
            0xffff_f7ac,
        ] {
            let w = oc444_word(&mut r, OC444_L1);
            c.bus.write32(GAME_GP.wrapping_add(off), w);
        }
        c.bus.write32(GAME_GP - 0x848, OC444_WORLD);
        c.bus.write32(GAME_GP - 0x84c, OC444_SCRIPT);
        c.bus.write32(GAME_GP - 0x488, OC444_GAME);
        c.bus.write32(GAME_GP - 0x1f04, OC444_L1 + 0x3000);
        c.bus.write32(GAME_GP - 0x1efc, 0);
        let map_state = r.next_u32() % 2;
        c.bus.write32(GAME_GP - 0xb54, map_state);
        let map_style = r.next_u32() % 4;
        c.bus.write32(GAME_GP - 0xb5c, map_style);
        // Race tables: BE rider -> profile, profile slots, race setup.
        oc444_small(c, &mut r, OC444_RACEDB, 0x18);
        oc444_small(c, &mut r, OC444_NEWRACE, 0x14);
        for k in 0..4u32 {
            let p = r.next_u32() % 3;
            c.bus.write32(OC444_RACEDB + 4 * k, p);
        }
        for p in 0..3u32 {
            let slot = 0x0053_5b20 + 0x1c * p;
            let unused = if r.next_u32() % 6 == 0 { u32::MAX } else { 0 };
            c.bus.write32(slot + 0xc, unused);
            let bits = r.next_u32();
            c.bus.write32(slot + 0x10, bits & 1);
            c.bus.write8(slot + 0x11, (bits >> 8) as u8 % 4);
        }
        let racedb_mode = [0u8, 5, 4, 1, 2, 3][r.next_u32() as usize % 6];
        c.bus.write8(OC444_RACEDB + 0x48, racedb_mode);
        let racedb_flag = (r.next_u32() % 5 == 0) as u8;
        c.bus.write8(OC444_RACEDB + 0x49, racedb_flag);
        c.bus.write8(OC444_NEWRACE + 0x48, (r.next_u32() % 7) as u8);
        c.bus.write8(OC444_NEWRACE + 0x49, (r.next_u32() % 2) as u8);
        c.bus
            .write8(OC444_NEWRACE + 0x4a, (r.next_u32() % 12) as u8);
        let humans = r.next_u32() % 4;
        c.bus.write32(OC444_NEWRACE + 0x34, humans);
        oc444_small(c, &mut r, 0x0053_5c18, 0x280);
        oc444_small(c, &mut r, 0x0053_6640, 0x40);
        // Game-mode handlers: vtable slot at +0x44 is a fake method.
        c.bus.write32(OC444_VTABLE + 0x40, 0);
        c.bus.write32(OC444_VTABLE + 0x44, FAKE);
        c.bus.write32(OC444_HANDLER, OC444_VTABLE);
        for h in 0..4u32 {
            c.bus.write32(0x0053_6668 + 4 * h, OC444_HANDLER);
        }
        let aux = r.next_u32() % 2;
        c.bus.write32(0x0053_66a8, aux);
        r
    }

    /// The pool allocator and the arena (`rbc_test_allocator`), for callees
    /// that allocate.
    pub(crate) fn oc444_allocator(c: &mut Cpu) {
        c.bus.write32(GAME_GP + 0xdd8, 1);
        const POOLS: [(u32, u32, u32); 7] = [
            (0x2a70, 0x800, 8),
            (0x2a60, 0x2000, 0x10),
            (0x2a6c, 0x32000, 0x20),
            (0x2a7c, 0x25800, 0x40),
            (0x2a84, 0x25800, 0x80),
            (0x2a78, 0x20000, 0x100),
            (0x2a68, 0x20000, 0x200),
        ];
        let mut nodes = DATA + 0x24_000;
        for (i, (slot, head, block)) in POOLS.into_iter().enumerate() {
            let pool = DATA + 0x20_000 + 0x100 * i as u32;
            for n in 0..16u32 {
                let node = nodes + block * n;
                c.bus.write32(node, if n == 15 { 0 } else { node + block });
            }
            c.bus.write32(pool + head, nodes);
            c.bus.write32(GAME_GP + slot, pool);
            nodes += block * 16;
        }
        c.g[A0][0] = 0x004f_f250;
        c.g[A1][0] = (DATA + 0x4_0000) as u64;
        c.g[A2][0] = 0x4_0000;
        c.g[RA][0] = crate::difftest::RA as u64;
        c.pc = 0x0031_ff60;
        ee::s10::DLHeap_InitArena(c);
    }

    /// Run `hand` against `generated` from the fixture machine, entering at
    /// `entry`; `args` sets the arguments and the function's own state.
    pub(crate) fn oc444_run(
        generated: GuestFn,
        hand: GuestFn,
        entry: u32,
        salt: u64,
        seeds: u32,
        args: &dyn Fn(&mut Cpu, &mut Rng, u32),
    ) {
        covered(generated, hand, seeds, &|c, seed| {
            let mut r = oc444_env(c, seed, salt, 4);
            args(c, &mut r, seed);
            c.pc = entry;
        });
    }

    // ----------------------------------- GameModule_QuitToLoadScreen etc.

    /// `GameStateFinish_Update(self)`: the countdown, the three states and the
    /// advance to the next game state.
    #[test]
    fn game_state_finish_update_matches() {
        oc444_run(
            ee::s06::f_00233cd8__generated,
            game_state_finish_update,
            0x0023_3cd8,
            0x23_3cd8,
            150,
            &|c, r, seed| {
                c.g[A0][0] = OC444_OBJ as u64;
                c.bus
                    .write32(OC444_OBJ + 0x10, [0u32, 1, 2, 0, 1, 7][seed as usize % 6]);
                c.bus
                    .write32(OC444_OBJ + 0x14, [0u32, 1, 2][r.next_u32() as usize % 3]);
            },
        );
    }

    /// `GameStatePreRaceLoad_Update(self)`: every state of the switch (the
    /// jump table is in the game image).
    #[test]
    fn game_state_pre_race_load_update_matches() {
        oc444_run(
            ee::s06::f_002343b0__generated,
            game_state_pre_race_load_update,
            0x0023_43b0,
            0x23_43b0,
            200,
            &|c, r, seed| {
                oc444_allocator(c);
                c.g[A0][0] = OC444_OBJ as u64;
                c.bus
                    .write32(OC444_OBJ + 0x1c, [0u32, 1, 2, 3, 4, 5][seed as usize % 6]);
                c.bus.write32(OC444_OBJ + 0x14, r.next_u32() % 2);
                c.bus.write32(OC444_OBJ + 0x18, r.next_u32() % 2);
            },
        );
    }

    pub(crate) use crate::game::fe::festateloadhint::tests::oc1009_machine;
    pub(crate) use crate::game::fe::festateloadhint::tests::oc1009_queue;

    pub(crate) use crate::game::fe::festateloadhint::tests::OC1009_GOBJ;

    /// Fixture objects.
    pub(crate) const OC1009_APP: u32 = DATA + 0x21_1000;

    pub(crate) const OC1009_APP_VT: u32 = DATA + 0x21_2000;

    pub(crate) const OC1009_GM: u32 = DATA + 0x21_4000;

    pub(crate) const OC1009_THIS: u32 = DATA + 0x21_0000;

    /// The app object (`gp-0x854`) with its UI vtable: slots `+0x160` and
    /// `+0x170` point at fake method addresses outside the function table.
    pub(crate) fn oc1009_app_object(c: &mut Cpu, delta: u16) {
        c.bus.write32(GAME_GP - 0x854, OC1009_APP);
        c.bus.write32(OC1009_APP + 0x10d8, OC1009_APP_VT);
        c.bus.write16(OC1009_APP_VT + 0x160, delta);
        c.bus.write32(OC1009_APP_VT + 0x164, fakes::FAKE);
        c.bus.write16(OC1009_APP_VT + 0x170, delta);
        c.bus.write32(OC1009_APP_VT + 0x174, fakes::FAKE + 0x10);
    }

    /// `cFELoadScreen_Load`: the three screens (id 0x27; no saved state; two
    /// players) and unwinds at every call.
    #[test]
    fn fe_load_screen_load_matches() {
        check(
            ee::s06::f_00233438__generated,
            fe_load_screen_load,
            120,
            &|c, seed| {
                let mut r = oc1009_machine(c, seed, 0x0023_3438, 14);
                oc1009_app_object(c, (r.next_u32() % 0x40) as u16);
                c.bus.write32(GAME_GP - 0x848, OC1009_GOBJ);
                c.bus.write32(OC1009_GOBJ + 0x88, r.next_u32());
                c.bus.write32(OC1009_GOBJ + 0x8c, r.next_u32());
                c.bus.write32(OC1009_GOBJ + 0xc0, OC1009_GM);
                let kind = seed % 4;
                c.bus
                    .write32(GAME_GP - 0x172c, if kind == 0 { 0x27 } else { 0x26 });
                c.bus
                    .write32(OC1009_GM + 0x9c, if kind == 1 { 0 } else { 1 });
                c.bus.write8(0x0053_5c11, if kind == 3 { 2 } else { 0 });
                c.g[A0][0] = OC1009_THIS as u64;
            },
        );
    }

    /// The rider-name tables the picture loader indexes with the (small) ids
    /// its callees return, and the options record at `0x534b30`.
    pub(crate) fn oc1009_lp_setup(c: &mut Cpu, seed: u32, salt: u64) -> Rng {
        let mut r = oc1009_machine(c, seed, salt, 22);
        oc1009_app_object(c, (r.next_u32() % 0x40) as u16);
        c.bus.write32(GAME_GP - 0x848, OC1009_GOBJ);
        c.bus.write32(OC1009_GOBJ + 0x78, r.next_u32());
        c.bus.write32(GAME_GP - 0x5b8, r.next_u32());
        c.bus.write32(GAME_GP - 0x5b4, r.next_u32());
        // the callee ids are small (they index a table)
        let ids: Vec<u32> = (0..4).map(|_| 2 + r.next_u32() % 6).collect();
        oc1009_queue(c, 0x0014_7398, &ids);
        oc1009_queue(c, 0x0014_7488, &ids);
        oc1009_queue(c, 0x0014_6e98, &ids);
        // the picture data: present or missing, per call
        let missing = |bit: u32| if (seed >> bit) & 1 == 1 { 1 } else { 0 };
        oc1009_queue(c, 0x003e_2190, &[missing(3), missing(4)]);
        let (on, alt) = ((seed >> 5) & 1, (seed >> 6) & 1);
        c.bus.write32(0x0053_4b30, on);
        c.bus.write32(0x0053_4b38, alt);
        r
    }

    /// `cFELoadScreen_LoadPictures`: type 1 (options on/off, alternate rider
    /// on/off), type 2 with one and two players, another type; present and
    /// missing picture data.
    #[test]
    fn fe_load_screen_load_pictures_matches() {
        check(
            ee::s06::f_00233640__generated,
            fe_load_screen_load_pictures,
            320,
            &|c, seed| {
                let _r = oc1009_lp_setup(c, seed, 0x0023_3640);
                let ty = [1u64, 1, 2, 3][(seed % 4) as usize];
                c.g[A0][0] = OC1009_THIS as u64;
                c.g[A1][0] = ty;
                c.bus
                    .write8(0x0053_5c11, if (seed >> 7) & 1 == 1 { 2 } else { 0 });
            },
        );
    }

    /// The gate of this module's call fakes, in each test's own RAM: the
    /// magic at `OC1016_CTRL`, the zero mask at `+8` (bit n: call n returns 0)
    /// and the result every fake returns when non-zero, at `+16`.
    pub(crate) const OC1016_CTRL: u32 = DATA + 0x20_0000;

    pub(crate) const OC1016_MAGIC: u32 = 0x1016_c0de;

    /// A test machine with the callee fakes armed: `forced` (0 for none) is
    /// the result of every fake, `mask` the calls that return 0.
    pub(crate) fn oc1016_machine(
        c: &mut Cpu,
        seed: u32,
        salt: u64,
        calls: u32,
        forced: u32,
        mask: u64,
    ) -> Rng {
        oc1016_install_fakes();
        let r = machine(c, seed, salt, calls);
        c.bus.write32(OC1016_CTRL, OC1016_MAGIC);
        c.bus.write64(OC1016_CTRL + 8, mask);
        c.bus.write32(OC1016_CTRL + 16, forced);
        r
    }

    /// The setup of the three load-state functions: `self` in a0, the loader
    /// object pointer in a1 whose vtable has a half-word offset and the fake
    /// call target (outside the table: the machine's miss hook).
    pub(crate) fn load_state_setup(c: &mut Cpu, seed: u32, salt: u64) {
        let mut r = machine(c, seed, salt, 8);
        let this = DATA + 0x1000;
        let slot = DATA + 0x2000;
        let obj = DATA + 0x3000;
        c.g[A0][0] = sx(this);
        c.g[A1][0] = sx(slot);
        c.bus.write32(slot, obj);
        c.bus.write16(obj + 0x10, (r.next_u32() & 0xffff) as u16);
        c.bus.write32(obj + 0x14, fakes::FAKE);
    }

    #[test]
    fn game_state_load_state_matches() {
        check(
            ee::s06::f_00233b28__generated,
            game_state_load_state,
            300,
            &|c, seed| load_state_setup(c, seed, 0x233b28),
        );
    }
}
