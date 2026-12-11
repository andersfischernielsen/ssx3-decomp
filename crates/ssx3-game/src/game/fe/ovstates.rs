//! `src/fe/ovstates.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::abi;
use crate::abi::r32;

use crate::call::call_ptr;
use crate::call::guest;
use crate::call::sp;
use crate::call::Callee;
use crate::call::Flow;
use crate::call::Frame;

use crate::events::deliver_event_here;
use crate::events::event_due;

use crate::guest::Addr;

use ssx3_ee as ee;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[
    (0x0019_4778, c_fe_state_title_init, "cFEStateTitle_Init"),
    (
        0x0019_4aa8,
        cfe_state_main_menu_init,
        "cFEStateMainMenu_Init",
    ),
    (
        0x0019_4ea8,
        main_menu_on_widget_action,
        "cFEStateMainMenu_OnWidgetAction",
    ),
    (
        0x0019_5328,
        main_menu_on_child_event,
        "cFEStateMainMenu_OnChildEvent",
    ),
];

// ---------------------------------------------------------------------------
// Callees.

pub(crate) mod callee {}

/// Cross-shard direct calls the generator emitted as `call_indirect(c, addr)`.
pub(crate) mod table {}

// ---------------------------------------------------------------------------
// Front-end states.

// ---------------------------------------------------------------------------
// Front-end widget notifications.

// ---------------------------------------------------------------------------
// Front-end state changes.

/// `void cFEStateTitle_Init(cFEStateTitle* st)` (0x00194778): clear the
/// autosave counter, create the title screen from the screen engine named by
/// `st+0x10`, start it, then set the FE music screen.
pub fn c_fe_state_title_init(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 17;
        c.g[SP][0] = sx(sp(c).wrapping_sub(0x30));
        c.sq(S0, sp(c).wrapping_add(0x20));
        c.g[S0][0] = c.g[A0][0];
        c.sq(S1, sp(c).wrapping_add(0x10));
        c.sd(sp(c), c.g[RA][0]);
        c.g[A0][0] = sx(0x004a_17c8); // "cFEStateTitle"
        c.sw((c.g[S0][0] as u32).wrapping_add(0x48), 0);
        c.g[S1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x10));
        call_ptr(c, 0x0031_7670, 0x0019_47a0)?; // StrHash
        c.g[A0][0] = c.g[S1][0];
        c.g[A2][0] = c.g[V0][0];
        c.g[A1][0] = c.g[S0][0];
        c.g[A3][0] = 0;
        call_ptr(c, 0x0039_7cc0, 0x0019_47b4)?; // UIEngine_CreateScreen
        c.sw((c.g[S0][0] as u32).wrapping_add(0x40), c.g[V0][0]);
        if c.g[V0][0] != 0 {
            c.cycles += 4;
            c.g[A0][0] = c.g[V0][0];
            c.g[A1][0] = 0;
            c.g[A2][0] = 0;
            call_ptr(c, 0x0039_c870, 0x0019_47cc)?; // UIScreen_StartThread
        }
        c.cycles += 10;
        call_ptr(c, 0x0028_b180, 0x0019_47d4)?; // SSXAudioSystem_GetInstance
        c.g[A0][0] = c.g[V0][0];
        c.g[A1][0] = 0;
        call_ptr(c, 0x0028_f140, 0x0019_47e0)?; // SSXAudioSystem_SetFEMusicScreen
        c.lq(S0, sp(c).wrapping_add(0x20));
        c.lq(S1, sp(c).wrapping_add(0x10));
        c.g[RA][0] = c.ld(sp(c));
        c.g[SP][0] = sx(sp(c).wrapping_add(0x30));
        abi::ret(c);
        Ok(())
    })
}

/// `a + off`.
#[inline(always)]
pub(crate) fn at(a: u32, off: u32) -> u32 {
    a.wrapping_add(off)
}

/// `addiu sp, sp, -n`.
#[inline(always)]
pub(crate) fn open(c: &mut Cpu, n: u32) {
    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(n));
}

/// `addiu sp, sp, n; jr ra` (`ra` already reloaded by the caller).
#[inline(always)]
pub(crate) fn close(c: &mut Cpu, n: u32) {
    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(n));
    abi::ret(c);
}

// ---------------------------------------------------------------------------
// FE widget messages.

// ---------------------------------------------------------------------------
// Front end: title / main menu.

/// `void cFEStateMainMenu::Init(cFEStateMainMenu* this)` (0x194aa8).
///
/// Front-end main menu initialisation: adds the "main menu" screen to the UI
/// engine (`this + 0x10`; 0x397cc0, screen stored at `this + 0x40`) and
/// plays its first frame (0x39c870), clears the `cBERules` words at 0x5308b8
/// (0x20 bytes) and the flags `+0x48`/`+0x54`, resets the network/game
/// systems (0x266cd8, 0x261008, 0x25b688, `cGameComm_destroy` 0x256c50,
/// `cCommSystem_destroy` 0x255898), submits back-end interface 7 of the world
/// (`gp - 0x848`), selects audio state 1 (0x28b180, 0x28f140), then, for the
/// controller ports 0 and 1, calls two virtual slots of the engine's input
/// object, counting in `this + 0x55` the ports whose second call succeeded.
pub fn cfe_state_main_menu_init(c: &mut Cpu) {
    guest(c, |c| {
        'b_194afc: {
            c.cycles += 17;
            c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x40));
            c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x20));
            c.g[S1][0] = c.g[A0][0];
            c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x10));
            c.sd(c.g[SP][0] as u32, c.g[RA][0]);
            c.g[A0][0] = 0x460000;
            c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x30));
            c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x30));
            c.g[S0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x10));
            call_ptr(c, 0x00317670, 0x00194ad0)?;
            c.g[A0][0] = c.g[S0][0];
            c.g[A2][0] = c.g[V0][0];
            c.g[A1][0] = c.g[S1][0];
            c.g[A3][0] = 0u64;
            call_ptr(c, 0x00397cc0, 0x00194ae4)?;
            let t = c.g[V0][0] == 0u64;
            c.sw((c.g[S1][0] as u32).wrapping_add(0x40), c.g[V0][0]);
            if t {
                break 'b_194afc;
            } else {
                c.cycles += 4;
                c.g[A0][0] = c.g[V0][0];
                c.g[A1][0] = 0u64;
                c.g[A2][0] = 0u64;
                call_ptr(c, 0x0039c870, 0x00194afc)?;
                break 'b_194afc;
            }
        }
        c.cycles += 37;
        c.g[A0][0] = 0x530000;
        c.g[A2][0] = 0x20;
        c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x8b8));
        c.g[A1][0] = 0u64;
        call_ptr(c, 0x003e6448, 0x00194b10)?;
        c.g[S2][0] = 0u64;
        c.sw((c.g[S1][0] as u32).wrapping_add(0x48), 0u64);
        c.sb((c.g[S1][0] as u32).wrapping_add(0x54), 0u64);
        call_ptr(c, 0x00266cd8, 0x00194b20)?;
        call_ptr(c, 0x00261008, 0x00194b28)?;
        call_ptr(c, 0x0025b688, 0x00194b30)?;
        call_ptr(c, 0x00256c50, 0x00194b38)?;
        call_ptr(c, 0x00255898, 0x00194b40)?;
        c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
        c.g[A1][0] = 0x7;
        c.g[A0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x78));
        call_ptr(c, 0x0014dd58, 0x00194b50)?;
        c.g[A0][0] = 0x530000;
        c.sw((c.g[A0][0] as u32).wrapping_add(0x4b30), 0u64);
        c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0xc));
        c.g[A0][0] = c.lh((c.g[V1][0] as u32).wrapping_add(0x8));
        c.g[A1][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0xc));
        let t = c.g[A1][0] as u32;
        c.g[A0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[A0][0] as u32));
        call_ptr(c, t, 0x00194b6c)?;
        call_ptr(c, 0x0028b180, 0x00194b74)?;
        c.g[A0][0] = c.g[V0][0];
        c.g[A1][0] = 0x1;
        call_ptr(c, 0x0028f140, 0x00194b80)?;
        c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x10));
        c.g[S0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0xc));
        c.sb((c.g[S1][0] as u32).wrapping_add(0x55), 0u64);
        c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x8));
        'l_194b90: loop {
            'b_194bd0: {
                c.cycles += 13;
                c.g[A1][0] = c.g[S2][0] & 0xff;
                c.g[S2][0] = sx((c.g[S2][0] as u32).wrapping_add(0x1));
                c.g[A0][0] = c.lh((c.g[V1][0] as u32).wrapping_add(0x160));
                c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x164));
                let t = c.g[V0][0] as u32;
                c.g[A0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                call_ptr(c, t, 0x00194ba8)?;
                c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x8));
                c.g[A0][0] = c.lh((c.g[V1][0] as u32).wrapping_add(0x168));
                c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x16c));
                let t = c.g[V0][0] as u32;
                c.g[A0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                call_ptr(c, t, 0x00194bbc)?;
                let t = c.g[V0][0] == 0u64;
                c.g[V1][0] = ((c.g[S2][0] as i64) < 2i64) as u64;
                if t {
                    break 'b_194bd0;
                } else {
                    c.cycles += 3;
                    c.g[V0][0] = c.lbu((c.g[S1][0] as u32).wrapping_add(0x55));
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x1));
                    c.sb((c.g[S1][0] as u32).wrapping_add(0x55), c.g[V0][0]);
                    break 'b_194bd0;
                }
            }
            c.cycles += 2;
            if c.g[V1][0] != 0u64 {
                c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x8));
                if event_due(c) {
                    deliver_event_here(c, 0x00194b90);
                }
                continue 'l_194b90;
            } else {
                c.cycles += 6;
                c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x30));
                c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x20));
                c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x10));
                c.g[RA][0] = c.ld(c.g[SP][0] as u32);
                let t = c.g[RA][0] as u32;
                c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x40));
                c.pc = t;
                return Ok(());
            }
        }
    })
}

/// `void cFEStateMainMenu_OnWidgetAction(self, Widget* item, int event)`
/// (0x00194ea8): main menu events. 5 select: the item's `mMiscData` (jump
/// table at 0x4600b0, 5 to 49) sets the game path and the go-to-next flag
/// (49 also creates the online managers), then the next state is pushed; 6
/// back; 7 options; 8 the hidden cheat counter that reveals the three
/// extra menu items at 7.
pub fn main_menu_on_widget_action(c: &mut Cpu) {
    if c.pc != 0x00194ea8 {
        return main_menu_on_widget_action_resume(c);
    }
    guest(c, |c| 'l_194ea8: loop {
        'b_1952d4: {
            'b_1952d0: {
                'b_1952cc: {
                    c.cycles += 8;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x40));
                    c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x20));
                    c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x10));
                    c.g[S1][0] = c.g[A0][0];
                    c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x30));
                    c.g[S2][0] = c.g[A1][0];
                    let t = c.g[S2][0] == 0u64;
                    c.sd(c.g[SP][0] as u32, c.g[RA][0]);
                    if t {
                        break 'b_1952cc;
                    } else {
                        'b_195208: {
                            'b_1951ac: {
                                'b_195188: {
                                    'b_19516c: {
                                        c.cycles += 3;
                                        c.g[V0][0] = 0x6;
                                        let t = c.g[A2][0] == c.g[V0][0];
                                        c.g[V0][0] = (c.g[A2][0] < 0x7u64) as u64;
                                        if t {
                                            break 'b_19516c;
                                        } else {
                                            'b_194f08: {
                                                'b_194eec: {
                                                    c.cycles += 2;
                                                    let t = c.g[V0][0] == 0u64;
                                                    c.g[V0][0] = 0x5;
                                                    if t {
                                                        break 'b_194eec;
                                                    } else {
                                                        c.cycles += 2;
                                                        let t = c.g[A2][0] == c.g[V0][0];
                                                        c.lq(
                                                            16,
                                                            (c.g[SP][0] as u32).wrapping_add(0x30),
                                                        );
                                                        if t {
                                                            break 'b_194f08;
                                                        } else {
                                                            c.cycles += 2;
                                                            let t = true;
                                                            c.lq(
                                                                17,
                                                                (c.g[SP][0] as u32)
                                                                    .wrapping_add(0x20),
                                                            );
                                                            if t {
                                                                break 'b_1952d4;
                                                            } else {
                                                                break 'b_194eec;
                                                            }
                                                        }
                                                    }
                                                }
                                                c.cycles += 3;
                                                c.g[V0][0] = 0x7;
                                                let t = c.g[A2][0] == c.g[V0][0];
                                                c.g[V0][0] = 0x8;
                                                if t {
                                                    break 'b_1951ac;
                                                } else {
                                                    c.cycles += 2;
                                                    let t = c.g[A2][0] == c.g[V0][0];
                                                    c.lq(
                                                        16,
                                                        (c.g[SP][0] as u32).wrapping_add(0x30),
                                                    );
                                                    if t {
                                                        break 'b_195208;
                                                    } else {
                                                        c.cycles += 2;
                                                        let t = true;
                                                        c.lq(
                                                            17,
                                                            (c.g[SP][0] as u32).wrapping_add(0x20),
                                                        );
                                                        if t {
                                                            break 'b_1952d4;
                                                        } else {
                                                            break 'b_194f08;
                                                        }
                                                    }
                                                }
                                            }
                                            'b_194fd0: {
                                                c.cycles += 13;
                                                c.g[RA][0] = sx(0x00194f10);
                                                c.g[A0][0] = 0u64;
                                                call_ptr(c, 0x001a86e8, 0x00194f10)?;
                                                c.g[RA][0] = sx(0x00194f18);
                                                call_ptr(c, 0x0014dc80, 0x00194f18)?;
                                                c.g[A0][0] = c.g[V0][0];
                                                c.g[RA][0] = sx(0x00194f24);
                                                c.g[A1][0] = 0u64;
                                                call_ptr(c, 0x0014dd58, 0x00194f24)?;
                                                c.g[S0][0] = c.g[V0][0];
                                                c.g[V0][0] =
                                                    c.lw((c.g[S2][0] as u32).wrapping_add(0x18));
                                                c.g[A0][0] =
                                                    sx((c.g[V0][0] as u32).wrapping_sub(0x5));
                                                c.g[V1][0] = (c.g[A0][0] < 0x2du64) as u64;
                                                let t = c.g[V1][0] == 0u64;
                                                c.g[V0][0] = 0x460000;
                                                if t {
                                                    break 'b_194fd0;
                                                } else {
                                                    'b_194fcc: {
                                                        'b_194fc8: {
                                                            'b_194f9c: {
                                                                'b_194f88: {
                                                                    'b_194f68: {
                                                                        c.cycles += 6;
                                                                        c.g[V1][0] =
                                                                            sx((c.g[A0][0] as u32)
                                                                                << 2);
                                                                        c.g[V0][0] =
                                                                            sx((c.g[V0][0] as u32)
                                                                                .wrapping_add(
                                                                                    0xb0,
                                                                                ));
                                                                        c.g[V1][0] =
                                                                            sx((c.g[V1][0] as u32)
                                                                                .wrapping_add(
                                                                                    c.g[V0][0]
                                                                                        as u32,
                                                                                ));
                                                                        c.g[A0][0] =
                                                                            c.lw(c.g[V1][0] as u32);
                                                                        let t = c.g[A0][0] as u32;
                                                                        match t {
                                                                            0x00194ea8 => {
                                                                                if event_due(c) {
                                                                                    deliver_event_here(c, 0x00194ea8);
                                                                                }
                                                                                continue 'l_194ea8;
                                                                            }
                                                                            0x00194f54 => {
                                                                                c.cycles += 5;
                                                                                c.g[A0][0] =
                                                                                    c.g[S0][0];
                                                                                c.g[RA][0] =
                                                                                    sx(0x00194f60);
                                                                                c.g[A1][0] = 0u64;
                                                                                call_ptr(
                                                                                    c, 0x00145108,
                                                                                    0x00194f60,
                                                                                )?;
                                                                                let t = true;
                                                                                c.g[V0][0] = 0x1;
                                                                                if t {
                                                                                    break 'b_194fcc;
                                                                                } else {
                                                                                    break 'b_194f68;
                                                                                }
                                                                            }
                                                                            0x00194f68 => {
                                                                                break 'b_194f68;
                                                                            }
                                                                            0x00194f88 => {
                                                                                break 'b_194f88;
                                                                            }
                                                                            0x00194f9c => {
                                                                                break 'b_194f9c;
                                                                            }
                                                                            0x00194fc8 => {
                                                                                break 'b_194fc8;
                                                                            }
                                                                            0x00194fd0 => {
                                                                                break 'b_194fd0;
                                                                            }
                                                                            _ => {
                                                                                c.jump_out(
                                                                                    t, 0x00194ea8,
                                                                                    0x001952e4,
                                                                                );
                                                                                return Ok(());
                                                                            }
                                                                        }
                                                                    }
                                                                    c.cycles += 8;
                                                                    c.g[A0][0] = c.g[S0][0];
                                                                    c.g[RA][0] = sx(0x00194f74);
                                                                    c.g[A1][0] = 0x1;
                                                                    call_ptr(
                                                                        c, 0x00145108, 0x00194f74,
                                                                    )?;
                                                                    c.g[V0][0] = c
                                                                        .lb((c.g[S1][0] as u32)
                                                                            .wrapping_add(0x54));
                                                                    c.g[V1][0] = 0x1;
                                                                    c.sw(
                                                                        (c.g[S1][0] as u32)
                                                                            .wrapping_add(0x48),
                                                                        c.g[V1][0],
                                                                    );
                                                                    let t = true;
                                                                    c.g[V0][0] = ((c.g[V0][0]
                                                                        as i64)
                                                                        < 7i64)
                                                                        as u64;
                                                                    if t {
                                                                        break 'b_194fd0;
                                                                    } else {
                                                                        break 'b_194f88;
                                                                    }
                                                                }
                                                                c.cycles += 5;
                                                                c.g[A0][0] = c.g[S0][0];
                                                                c.g[RA][0] = sx(0x00194f94);
                                                                c.g[A1][0] = 0x2;
                                                                call_ptr(
                                                                    c, 0x00145108, 0x00194f94,
                                                                )?;
                                                                let t = true;
                                                                c.g[V0][0] = 0x1;
                                                                if t {
                                                                    break 'b_194fcc;
                                                                } else {
                                                                    break 'b_194f9c;
                                                                }
                                                            }
                                                            c.cycles += 11;
                                                            c.g[A0][0] = c.g[S0][0];
                                                            c.g[RA][0] = sx(0x00194fa8);
                                                            c.g[A1][0] = 0x2;
                                                            call_ptr(c, 0x00145108, 0x00194fa8)?;
                                                            c.g[RA][0] = sx(0x00194fb0);
                                                            call_ptr(c, 0x00255860, 0x00194fb0)?;
                                                            c.g[RA][0] = sx(0x00194fb8);
                                                            call_ptr(c, 0x0025b650, 0x00194fb8)?;
                                                            c.g[RA][0] = sx(0x00194fc0);
                                                            call_ptr(c, 0x00260f80, 0x00194fc0)?;
                                                            c.g[RA][0] = sx(0x00194fc8);
                                                            call_ptr(c, 0x00266ca0, 0x00194fc8)?;
                                                            break 'b_194fc8;
                                                        }
                                                        c.cycles += 1;
                                                        c.g[V0][0] = 0x1;
                                                        break 'b_194fcc;
                                                    }
                                                    c.cycles += 1;
                                                    c.sw(
                                                        (c.g[S1][0] as u32).wrapping_add(0x48),
                                                        c.g[V0][0],
                                                    );
                                                    break 'b_194fd0;
                                                }
                                            }
                                            'b_195150: {
                                                c.cycles += 9;
                                                c.g[V0][0] =
                                                    c.lw((c.g[S0][0] as u32).wrapping_add(0xc));
                                                c.g[A0][0] =
                                                    c.lh((c.g[V0][0] as u32).wrapping_add(0x8));
                                                c.g[V1][0] =
                                                    c.lw((c.g[V0][0] as u32).wrapping_add(0xc));
                                                let t = c.g[V1][0] as u32;
                                                c.g[RA][0] = sx(0x00194fe4);
                                                c.g[A0][0] = sx((c.g[S0][0] as u32)
                                                    .wrapping_add(c.g[A0][0] as u32));
                                                call_ptr(c, t, 0x00194fe4)?;
                                                c.g[A0][0] =
                                                    c.lw((c.g[S2][0] as u32).wrapping_add(0x18));
                                                c.g[V0][0] = 0x16;
                                                if c.g[A0][0] != c.g[V0][0] {
                                                    c.g[V0][0] = c
                                                        .lw((c.g[S1][0] as u32).wrapping_add(0x10));
                                                    break 'b_195150;
                                                } else {
                                                    c.cycles += 3;
                                                    c.g[V0][0] = c
                                                        .lw((c.g[S1][0] as u32).wrapping_add(0x48));
                                                    if c.g[V0][0] != 0u64 {
                                                        c.g[V0][0] = c
                                                            .lw((c.g[S1][0] as u32)
                                                                .wrapping_add(0x10));
                                                        break 'b_195150;
                                                    } else {
                                                        'b_1950a0: {
                                                            c.cycles += 35;
                                                            c.g[V0][0] = c.lb((c.g[S1][0] as u32)
                                                                .wrapping_add(0x14));
                                                            c.g[A1][0] = 0x460000;
                                                            c.g[A3][0] = 0u64;
                                                            c.g[A1][0] = sx((c.g[A1][0] as u32)
                                                                .wrapping_add(0x80));
                                                            c.g[A0][0] = 0x4c;
                                                            c.g[A2][0] = 0u64;
                                                            c.g[RA][0] = sx(0x00195020);
                                                            c.sw(
                                                                (c.g[S1][0] as u32)
                                                                    .wrapping_add(0x50),
                                                                c.g[V0][0],
                                                            );
                                                            call_ptr(c, 0x00317d70, 0x00195020)?;
                                                            c.g[S0][0] = c.g[V0][0];
                                                            c.g[A1][0] = c.lw((c.g[S1][0] as u32)
                                                                .wrapping_add(0x10));
                                                            c.g[A2][0] = c.g[S1][0];
                                                            c.g[RA][0] = sx(0x00195034);
                                                            c.g[A0][0] = c.g[S0][0];
                                                            call_ptr(c, 0x0039e318, 0x00195034)?;
                                                            c.g[A1][0] = c.lw((c.g[S1][0] as u32)
                                                                .wrapping_add(0x50));
                                                            c.g[V1][0] = 0x470000;
                                                            c.g[A0][0] = c.lw((c.g[S1][0] as u32)
                                                                .wrapping_add(0x10));
                                                            c.g[V0][0] = 0x1;
                                                            c.g[V1][0] = sx((c.g[V1][0] as u32)
                                                                .wrapping_sub(0x6ae8));
                                                            c.g[V0][0] = sx((c.g[V0][0] as u32)
                                                                << ((c.g[A1][0] as u32) & 31));
                                                            c.g[A1][0] = c.g[S0][0];
                                                            c.g[A0][0] = sx((c.g[A0][0] as u32)
                                                                .wrapping_add(0x18));
                                                            c.sw(
                                                                (c.g[S0][0] as u32)
                                                                    .wrapping_add(0x8),
                                                                c.g[V1][0],
                                                            );
                                                            c.sb(
                                                                (c.g[S0][0] as u32)
                                                                    .wrapping_add(0x15),
                                                                c.g[V0][0],
                                                            );
                                                            c.g[RA][0] = sx(0x00195064);
                                                            c.sb(
                                                                (c.g[S0][0] as u32)
                                                                    .wrapping_add(0x48),
                                                                0u64,
                                                            );
                                                            call_ptr(c, 0x0039f290, 0x00195064)?;
                                                            c.sw(
                                                                (c.g[S1][0] as u32)
                                                                    .wrapping_add(0x4c),
                                                                c.g[S2][0],
                                                            );
                                                            c.g[A0][0] = 0x4a0000;
                                                            c.g[RA][0] = sx(0x00195074);
                                                            c.g[A0][0] = sx((c.g[A0][0] as u32)
                                                                .wrapping_add(0x17e0));
                                                            call_ptr(c, 0x00317670, 0x00195074)?;
                                                            c.g[A0][0] = c.lw((c.g[S1][0] as u32)
                                                                .wrapping_add(0x40));
                                                            c.g[RA][0] = sx(0x00195080);
                                                            c.g[A1][0] = c.g[V0][0];
                                                            call_ptr(c, 0x0039d860, 0x00195080)?;
                                                            c.g[A2][0] = c.g[V0][0];
                                                            let t = c.g[A2][0] == 0u64;
                                                            c.g[A1][0] = 0u64;
                                                            if t {
                                                                break 'b_1950a0;
                                                            } else {
                                                                c.cycles += 5;
                                                                c.g[V0][0] = c
                                                                    .lw((c.g[A2][0] as u32)
                                                                        .wrapping_add(0x8));
                                                                c.g[A0][0] = c
                                                                    .lh((c.g[V0][0] as u32)
                                                                        .wrapping_add(0x48));
                                                                c.g[V1][0] = c
                                                                    .lw((c.g[V0][0] as u32)
                                                                        .wrapping_add(0x4c));
                                                                let t = c.g[V1][0] as u32;
                                                                c.g[RA][0] = sx(0x001950a0);
                                                                c.g[A0][0] = sx((c.g[A2][0]
                                                                    as u32)
                                                                    .wrapping_add(
                                                                        c.g[A0][0] as u32,
                                                                    ));
                                                                call_ptr(c, t, 0x001950a0)?;
                                                                break 'b_1950a0;
                                                            }
                                                        }
                                                        'b_1950d8: {
                                                            c.cycles += 9;
                                                            c.g[A0][0] = 0x460000;
                                                            c.g[RA][0] = sx(0x001950ac);
                                                            c.g[A0][0] = sx((c.g[A0][0] as u32)
                                                                .wrapping_add(0xa0));
                                                            call_ptr(c, 0x00317670, 0x001950ac)?;
                                                            c.g[A0][0] = c.lw((c.g[S1][0] as u32)
                                                                .wrapping_add(0x40));
                                                            c.g[RA][0] = sx(0x001950b8);
                                                            c.g[A1][0] = c.g[V0][0];
                                                            call_ptr(c, 0x0039d860, 0x001950b8)?;
                                                            c.g[A2][0] = c.g[V0][0];
                                                            let t = c.g[A2][0] == 0u64;
                                                            c.g[A1][0] = 0u64;
                                                            if t {
                                                                break 'b_1950d8;
                                                            } else {
                                                                c.cycles += 5;
                                                                c.g[V0][0] = c
                                                                    .lw((c.g[A2][0] as u32)
                                                                        .wrapping_add(0x8));
                                                                c.g[A0][0] = c
                                                                    .lh((c.g[V0][0] as u32)
                                                                        .wrapping_add(0x48));
                                                                c.g[V1][0] = c
                                                                    .lw((c.g[V0][0] as u32)
                                                                        .wrapping_add(0x4c));
                                                                let t = c.g[V1][0] as u32;
                                                                c.g[RA][0] = sx(0x001950d8);
                                                                c.g[A0][0] = sx((c.g[A2][0]
                                                                    as u32)
                                                                    .wrapping_add(
                                                                        c.g[A0][0] as u32,
                                                                    ));
                                                                call_ptr(c, t, 0x001950d8)?;
                                                                break 'b_1950d8;
                                                            }
                                                        }
                                                        'b_195110: {
                                                            c.cycles += 9;
                                                            c.g[A0][0] = 0x4a0000;
                                                            c.g[RA][0] = sx(0x001950e4);
                                                            c.g[A0][0] = sx((c.g[A0][0] as u32)
                                                                .wrapping_add(0x1458));
                                                            call_ptr(c, 0x00317670, 0x001950e4)?;
                                                            c.g[A0][0] = c.lw((c.g[S1][0] as u32)
                                                                .wrapping_add(0x40));
                                                            c.g[RA][0] = sx(0x001950f0);
                                                            c.g[A1][0] = c.g[V0][0];
                                                            call_ptr(c, 0x0039d860, 0x001950f0)?;
                                                            c.g[A2][0] = c.g[V0][0];
                                                            let t = c.g[A2][0] == 0u64;
                                                            c.g[A1][0] = 0u64;
                                                            if t {
                                                                break 'b_195110;
                                                            } else {
                                                                c.cycles += 5;
                                                                c.g[V0][0] = c
                                                                    .lw((c.g[A2][0] as u32)
                                                                        .wrapping_add(0x8));
                                                                c.g[A0][0] = c
                                                                    .lh((c.g[V0][0] as u32)
                                                                        .wrapping_add(0x48));
                                                                c.g[V1][0] = c
                                                                    .lw((c.g[V0][0] as u32)
                                                                        .wrapping_add(0x4c));
                                                                let t = c.g[V1][0] as u32;
                                                                c.g[RA][0] = sx(0x00195110);
                                                                c.g[A0][0] = sx((c.g[A2][0]
                                                                    as u32)
                                                                    .wrapping_add(
                                                                        c.g[A0][0] as u32,
                                                                    ));
                                                                call_ptr(c, t, 0x00195110)?;
                                                                break 'b_195110;
                                                            }
                                                        }
                                                        c.cycles += 9;
                                                        c.g[A0][0] = 0x4a0000;
                                                        c.g[RA][0] = sx(0x0019511c);
                                                        c.g[A0][0] = sx((c.g[A0][0] as u32)
                                                            .wrapping_add(0x1460));
                                                        call_ptr(c, 0x00317670, 0x0019511c)?;
                                                        c.g[A0][0] = c
                                                            .lw((c.g[S1][0] as u32)
                                                                .wrapping_add(0x40));
                                                        c.g[RA][0] = sx(0x00195128);
                                                        c.g[A1][0] = c.g[V0][0];
                                                        call_ptr(c, 0x0039d860, 0x00195128)?;
                                                        c.g[A2][0] = c.g[V0][0];
                                                        let t = c.g[A2][0] == 0u64;
                                                        c.g[A1][0] = 0u64;
                                                        if t {
                                                            break 'b_1952cc;
                                                        } else {
                                                            c.cycles += 7;
                                                            c.g[V0][0] = c.lw((c.g[A2][0] as u32)
                                                                .wrapping_add(0x8));
                                                            c.g[A0][0] = c.lh((c.g[V0][0] as u32)
                                                                .wrapping_add(0x48));
                                                            c.g[V1][0] = c.lw((c.g[V0][0] as u32)
                                                                .wrapping_add(0x4c));
                                                            let t = c.g[V1][0] as u32;
                                                            c.g[RA][0] = sx(0x00195148);
                                                            c.g[A0][0] = sx((c.g[A2][0] as u32)
                                                                .wrapping_add(c.g[A0][0] as u32));
                                                            call_ptr(c, t, 0x00195148)?;
                                                            let t = true;
                                                            c.lq(
                                                                16,
                                                                (c.g[SP][0] as u32)
                                                                    .wrapping_add(0x30),
                                                            );
                                                            if t {
                                                                break 'b_1952d0;
                                                            } else {
                                                                break 'b_195150;
                                                            }
                                                        }
                                                    }
                                                }
                                            }
                                            c.cycles += 7;
                                            c.g[A1][0] = c.g[S1][0];
                                            c.g[A2][0] =
                                                c.lw((c.g[S2][0] as u32).wrapping_add(0x18));
                                            c.g[A3][0] = c.lw(c.g[V0][0] as u32);
                                            c.g[V1][0] =
                                                c.lw((c.g[A3][0] as u32).wrapping_add(0x4));
                                            c.g[A0][0] =
                                                c.lh((c.g[V1][0] as u32).wrapping_add(0x20));
                                            let t = true;
                                            c.g[V0][0] =
                                                c.lw((c.g[V1][0] as u32).wrapping_add(0x24));
                                            if t {
                                                break 'b_195188;
                                            } else {
                                                break 'b_19516c;
                                            }
                                        }
                                    }
                                    c.cycles += 7;
                                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x10));
                                    c.g[A1][0] = c.g[S1][0];
                                    c.g[A2][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x18));
                                    c.g[A3][0] = c.lw(c.g[V0][0] as u32);
                                    c.g[V1][0] = c.lw((c.g[A3][0] as u32).wrapping_add(0x4));
                                    c.g[A0][0] = c.lh((c.g[V1][0] as u32).wrapping_add(0x28));
                                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x2c));
                                    break 'b_195188;
                                }
                                c.cycles += 4;
                                let t = c.g[V0][0] as u32;
                                c.g[RA][0] = sx(0x00195190);
                                c.g[A0][0] =
                                    sx((c.g[A3][0] as u32).wrapping_add(c.g[A0][0] as u32));
                                call_ptr(c, t, 0x00195190)?;
                                let t = c.g[V0][0] == 0u64;
                                c.g[A1][0] = c.g[V0][0];
                                if t {
                                    break 'b_1952cc;
                                } else {
                                    c.cycles += 5;
                                    c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x10));
                                    c.g[RA][0] = sx(0x001951a4);
                                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x18));
                                    call_ptr(c, 0x0039f400, 0x001951a4)?;
                                    let t = true;
                                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x30));
                                    if t {
                                        break 'b_1952d0;
                                    } else {
                                        break 'b_1951ac;
                                    }
                                }
                            }
                            c.cycles += 23;
                            c.g[A1][0] = 0x460000;
                            c.g[A3][0] = 0u64;
                            c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x2968));
                            c.g[A0][0] = 0x54;
                            c.g[RA][0] = sx(0x001951c4);
                            c.g[A2][0] = 0x100;
                            call_ptr(c, 0x00317d70, 0x001951c4)?;
                            c.g[A1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x10));
                            c.g[A0][0] = c.g[V0][0];
                            c.g[RA][0] = sx(0x001951d4);
                            c.g[A2][0] = 0x1;
                            Callee {
                                addr: 0x001887a0,
                                f: ee::s02::cFEStateOptions_ctor,
                            }
                            .call(c, 0x001951d4)?;
                            c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x1c));
                            c.g[A0][0] = 0xffffffffffffc0ff;
                            c.g[A1][0] = c.g[V0][0];
                            c.g[A2][0] = 0u64;
                            c.g[V1][0] = c.g[V1][0] & c.g[A0][0];
                            c.g[A3][0] = 0u64;
                            c.g[V1][0] = c.g[V1][0] | 0x100;
                            c.sw((c.g[V0][0] as u32).wrapping_add(0x1c), c.g[V1][0]);
                            c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x10));
                            c.g[RA][0] = sx(0x00195200);
                            c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x18));
                            call_ptr(c, 0x0039f320, 0x00195200)?;
                            let t = true;
                            c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x30));
                            if t {
                                break 'b_1952d0;
                            } else {
                                break 'b_195208;
                            }
                        }
                        c.cycles += 7;
                        c.g[V0][0] = c.lbu((c.g[S1][0] as u32).wrapping_add(0x54));
                        c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x1));
                        c.g[V1][0] = sx((c.g[V0][0] as u32) << 24);
                        c.g[V1][0] = sx(((c.g[V1][0] as u32) as i32 >> 24) as u32);
                        c.g[V1][0] = ((c.g[V1][0] as i64) < 7i64) as u64;
                        let t = c.g[V1][0] != 0u64;
                        c.sb((c.g[S1][0] as u32).wrapping_add(0x54), c.g[V0][0]);
                        if t {
                            break 'b_1952cc;
                        } else {
                            'b_19525c: {
                                c.cycles += 9;
                                c.g[A0][0] = 0x460000;
                                c.g[RA][0] = sx(0x00195230);
                                c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x60));
                                call_ptr(c, 0x00317670, 0x00195230)?;
                                c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x40));
                                c.g[RA][0] = sx(0x0019523c);
                                c.g[A1][0] = c.g[V0][0];
                                call_ptr(c, 0x0039d860, 0x0019523c)?;
                                c.g[A2][0] = c.g[V0][0];
                                let t = c.g[A2][0] == 0u64;
                                c.g[A1][0] = 0u64;
                                if t {
                                    break 'b_19525c;
                                } else {
                                    c.cycles += 5;
                                    c.g[V0][0] = c.lw((c.g[A2][0] as u32).wrapping_add(0x8));
                                    c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x40));
                                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x44));
                                    let t = c.g[V1][0] as u32;
                                    c.g[RA][0] = sx(0x0019525c);
                                    c.g[A0][0] =
                                        sx((c.g[A2][0] as u32).wrapping_add(c.g[A0][0] as u32));
                                    call_ptr(c, t, 0x0019525c)?;
                                    break 'b_19525c;
                                }
                            }
                            'b_195294: {
                                c.cycles += 9;
                                c.g[A0][0] = 0x460000;
                                c.g[RA][0] = sx(0x00195268);
                                c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x40));
                                call_ptr(c, 0x00317670, 0x00195268)?;
                                c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x40));
                                c.g[RA][0] = sx(0x00195274);
                                c.g[A1][0] = c.g[V0][0];
                                call_ptr(c, 0x0039d860, 0x00195274)?;
                                c.g[A2][0] = c.g[V0][0];
                                let t = c.g[A2][0] == 0u64;
                                c.g[A1][0] = 0u64;
                                if t {
                                    break 'b_195294;
                                } else {
                                    c.cycles += 5;
                                    c.g[V0][0] = c.lw((c.g[A2][0] as u32).wrapping_add(0x8));
                                    c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x40));
                                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x44));
                                    let t = c.g[V1][0] as u32;
                                    c.g[RA][0] = sx(0x00195294);
                                    c.g[A0][0] =
                                        sx((c.g[A2][0] as u32).wrapping_add(c.g[A0][0] as u32));
                                    call_ptr(c, t, 0x00195294)?;
                                    break 'b_195294;
                                }
                            }
                            c.cycles += 9;
                            c.g[A0][0] = 0x4a0000;
                            c.g[RA][0] = sx(0x001952a0);
                            c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x17e8));
                            call_ptr(c, 0x00317670, 0x001952a0)?;
                            c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x40));
                            c.g[RA][0] = sx(0x001952ac);
                            c.g[A1][0] = c.g[V0][0];
                            call_ptr(c, 0x0039d860, 0x001952ac)?;
                            c.g[A2][0] = c.g[V0][0];
                            let t = c.g[A2][0] == 0u64;
                            c.g[A1][0] = 0u64;
                            if t {
                                break 'b_1952cc;
                            } else {
                                c.cycles += 5;
                                c.g[V0][0] = c.lw((c.g[A2][0] as u32).wrapping_add(0x8));
                                c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x40));
                                c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x44));
                                let t = c.g[V1][0] as u32;
                                c.g[RA][0] = sx(0x001952cc);
                                c.g[A0][0] =
                                    sx((c.g[A2][0] as u32).wrapping_add(c.g[A0][0] as u32));
                                call_ptr(c, t, 0x001952cc)?;
                                break 'b_1952cc;
                            }
                        }
                    }
                }
                c.cycles += 1;
                c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x30));
                break 'b_1952d0;
            }
            c.cycles += 1;
            c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x20));
            break 'b_1952d4;
        }
        c.cycles += 4;
        c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x10));
        c.g[RA][0] = c.ld(c.g[SP][0] as u32);
        let t = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x40));
        c.pc = t;
        return Ok(());
    });
}

/// Native resume of `main_menu_on_widget_action` (converted from the `entries` body): any entry
/// other than 0x00194ea8, after an unwound callee or event.
#[allow(
    unreachable_code,
    unused_assignments,
    unused_labels,
    unused_mut,
    unused_variables
)]
fn main_menu_on_widget_action_resume(c: &mut Cpu) {
    guest(c, |c| {
        let mut pc: u32 = c.pc;
        loop {
            match pc {
                0x00194ea8 => {
                    c.cycles += 8;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x40));
                    c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x20));
                    c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x10));
                    c.g[S1][0] = c.g[A0][0];
                    c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x30));
                    c.g[S2][0] = c.g[A1][0];
                    let t = c.g[S2][0] == 0u64;
                    c.sd(c.g[SP][0] as u32, c.g[RA][0]);
                    if t {
                        pc = 0x001952cc;
                        continue;
                    }
                    pc = 0x00194ec8;
                    continue;
                }
                0x00194ec8 => {
                    c.cycles += 3;
                    c.g[V0][0] = 0x6;
                    let t = c.g[A2][0] == c.g[V0][0];
                    c.g[V0][0] = (c.g[A2][0] < 0x7u64) as u64;
                    if t {
                        pc = 0x0019516c;
                        continue;
                    }
                    pc = 0x00194ed4;
                    continue;
                }
                0x00194ed4 => {
                    c.cycles += 2;
                    let t = c.g[V0][0] == 0u64;
                    c.g[V0][0] = 0x5;
                    if t {
                        pc = 0x00194eec;
                        continue;
                    }
                    pc = 0x00194edc;
                    continue;
                }
                0x00194edc => {
                    c.cycles += 2;
                    let t = c.g[A2][0] == c.g[V0][0];
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x30));
                    if t {
                        pc = 0x00194f08;
                        continue;
                    }
                    pc = 0x00194ee4;
                    continue;
                }
                0x00194ee4 => {
                    c.cycles += 2;
                    let t = true;
                    c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x20));
                    if t {
                        pc = 0x001952d4;
                        continue;
                    }
                    pc = 0x00194eec;
                    continue;
                }
                0x00194eec => {
                    c.cycles += 3;
                    c.g[V0][0] = 0x7;
                    let t = c.g[A2][0] == c.g[V0][0];
                    c.g[V0][0] = 0x8;
                    if t {
                        pc = 0x001951ac;
                        continue;
                    }
                    pc = 0x00194ef8;
                    continue;
                }
                0x00194ef8 => {
                    c.cycles += 2;
                    let t = c.g[A2][0] == c.g[V0][0];
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x30));
                    if t {
                        pc = 0x00195208;
                        continue;
                    }
                    pc = 0x00194f00;
                    continue;
                }
                0x00194f00 => {
                    c.cycles += 2;
                    let t = true;
                    c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x20));
                    if t {
                        pc = 0x001952d4;
                        continue;
                    }
                    pc = 0x00194f08;
                    continue;
                }
                0x00194f08 => {
                    c.cycles += 13;
                    c.g[RA][0] = sx(0x00194f10);
                    c.g[A0][0] = 0u64;
                    call_ptr(c, 0x001a86e8, 0x00194f10)?;
                    c.g[RA][0] = sx(0x00194f18);
                    call_ptr(c, 0x0014dc80, 0x00194f18)?;
                    c.g[A0][0] = c.g[V0][0];
                    c.g[RA][0] = sx(0x00194f24);
                    c.g[A1][0] = 0u64;
                    call_ptr(c, 0x0014dd58, 0x00194f24)?;
                    c.g[S0][0] = c.g[V0][0];
                    c.g[V0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x18));
                    c.g[A0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x5));
                    c.g[V1][0] = (c.g[A0][0] < 0x2du64) as u64;
                    let t = c.g[V1][0] == 0u64;
                    c.g[V0][0] = 0x460000;
                    if t {
                        pc = 0x00194fd0;
                        continue;
                    }
                    pc = 0x00194f3c;
                    continue;
                }
                0x00194f3c => {
                    c.cycles += 6;
                    c.g[V1][0] = sx((c.g[A0][0] as u32) << 2);
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0xb0));
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    c.g[A0][0] = c.lw(c.g[V1][0] as u32);
                    let t = c.g[A0][0] as u32;

                    pc = t;
                    continue;
                }
                0x00194f54 => {
                    c.cycles += 5;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x00194f60);
                    c.g[A1][0] = 0u64;
                    call_ptr(c, 0x00145108, 0x00194f60)?;
                    let t = true;
                    c.g[V0][0] = 0x1;
                    if t {
                        pc = 0x00194fcc;
                        continue;
                    }
                    pc = 0x00194f68;
                    continue;
                }
                0x00194f68 => {
                    c.cycles += 8;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x00194f74);
                    c.g[A1][0] = 0x1;
                    call_ptr(c, 0x00145108, 0x00194f74)?;
                    c.g[V0][0] = c.lb((c.g[S1][0] as u32).wrapping_add(0x54));
                    c.g[V1][0] = 0x1;
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x48), c.g[V1][0]);
                    let t = true;
                    c.g[V0][0] = ((c.g[V0][0] as i64) < 7i64) as u64;
                    if t {
                        pc = 0x00194fd0;
                        continue;
                    }
                    pc = 0x00194f88;
                    continue;
                }
                0x00194f88 => {
                    c.cycles += 5;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x00194f94);
                    c.g[A1][0] = 0x2;
                    call_ptr(c, 0x00145108, 0x00194f94)?;
                    let t = true;
                    c.g[V0][0] = 0x1;
                    if t {
                        pc = 0x00194fcc;
                        continue;
                    }
                    pc = 0x00194f9c;
                    continue;
                }
                0x00194f9c => {
                    c.cycles += 11;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x00194fa8);
                    c.g[A1][0] = 0x2;
                    call_ptr(c, 0x00145108, 0x00194fa8)?;
                    c.g[RA][0] = sx(0x00194fb0);
                    call_ptr(c, 0x00255860, 0x00194fb0)?;
                    c.g[RA][0] = sx(0x00194fb8);
                    call_ptr(c, 0x0025b650, 0x00194fb8)?;
                    c.g[RA][0] = sx(0x00194fc0);
                    call_ptr(c, 0x00260f80, 0x00194fc0)?;
                    c.g[RA][0] = sx(0x00194fc8);
                    call_ptr(c, 0x00266ca0, 0x00194fc8)?;
                    pc = 0x00194fc8;
                    continue;
                }
                0x00194fc8 => {
                    c.cycles += 1;
                    c.g[V0][0] = 0x1;
                    pc = 0x00194fcc;
                    continue;
                }
                0x00194fcc => {
                    c.cycles += 1;
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x48), c.g[V0][0]);
                    pc = 0x00194fd0;
                    continue;
                }
                0x00194fd0 => {
                    c.cycles += 9;
                    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0xc));
                    c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x8));
                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0xc));
                    let t = c.g[V1][0] as u32;
                    c.g[RA][0] = sx(0x00194fe4);
                    c.g[A0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    call_ptr(c, t, 0x00194fe4)?;
                    c.g[A0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x18));
                    c.g[V0][0] = 0x16;

                    if c.g[A0][0] != c.g[V0][0] {
                        c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x10));
                        pc = 0x00195150;
                        continue;
                    }
                    pc = 0x00194ff4;
                    continue;
                }
                0x00194ff4 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x48));

                    if c.g[V0][0] != 0u64 {
                        c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x10));
                        pc = 0x00195150;
                        continue;
                    }
                    pc = 0x00195000;
                    continue;
                }
                0x00195000 => {
                    c.cycles += 35;
                    c.g[V0][0] = c.lb((c.g[S1][0] as u32).wrapping_add(0x14));
                    c.g[A1][0] = 0x460000;
                    c.g[A3][0] = 0u64;
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x80));
                    c.g[A0][0] = 0x4c;
                    c.g[A2][0] = 0u64;
                    c.g[RA][0] = sx(0x00195020);
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x50), c.g[V0][0]);
                    call_ptr(c, 0x00317d70, 0x00195020)?;
                    c.g[S0][0] = c.g[V0][0];
                    c.g[A1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x10));
                    c.g[A2][0] = c.g[S1][0];
                    c.g[RA][0] = sx(0x00195034);
                    c.g[A0][0] = c.g[S0][0];
                    call_ptr(c, 0x0039e318, 0x00195034)?;
                    c.g[A1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x50));
                    c.g[V1][0] = 0x470000;
                    c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x10));
                    c.g[V0][0] = 0x1;
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_sub(0x6ae8));
                    c.g[V0][0] = sx((c.g[V0][0] as u32) << ((c.g[A1][0] as u32) & 31));
                    c.g[A1][0] = c.g[S0][0];
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x18));
                    c.sw((c.g[S0][0] as u32).wrapping_add(0x8), c.g[V1][0]);
                    c.sb((c.g[S0][0] as u32).wrapping_add(0x15), c.g[V0][0]);
                    c.g[RA][0] = sx(0x00195064);
                    c.sb((c.g[S0][0] as u32).wrapping_add(0x48), 0u64);
                    call_ptr(c, 0x0039f290, 0x00195064)?;
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x4c), c.g[S2][0]);
                    c.g[A0][0] = 0x4a0000;
                    c.g[RA][0] = sx(0x00195074);
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x17e0));
                    call_ptr(c, 0x00317670, 0x00195074)?;
                    c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x40));
                    c.g[RA][0] = sx(0x00195080);
                    c.g[A1][0] = c.g[V0][0];
                    call_ptr(c, 0x0039d860, 0x00195080)?;
                    c.g[A2][0] = c.g[V0][0];
                    let t = c.g[A2][0] == 0u64;
                    c.g[A1][0] = 0u64;
                    if t {
                        pc = 0x001950a0;
                        continue;
                    }
                    pc = 0x0019508c;
                    continue;
                }
                0x0019508c => {
                    c.cycles += 5;
                    c.g[V0][0] = c.lw((c.g[A2][0] as u32).wrapping_add(0x8));
                    c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x48));
                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x4c));
                    let t = c.g[V1][0] as u32;
                    c.g[RA][0] = sx(0x001950a0);
                    c.g[A0][0] = sx((c.g[A2][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    call_ptr(c, t, 0x001950a0)?;
                    pc = 0x001950a0;
                    continue;
                }
                0x001950a0 => {
                    c.cycles += 9;
                    c.g[A0][0] = 0x460000;
                    c.g[RA][0] = sx(0x001950ac);
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0xa0));
                    call_ptr(c, 0x00317670, 0x001950ac)?;
                    c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x40));
                    c.g[RA][0] = sx(0x001950b8);
                    c.g[A1][0] = c.g[V0][0];
                    call_ptr(c, 0x0039d860, 0x001950b8)?;
                    c.g[A2][0] = c.g[V0][0];
                    let t = c.g[A2][0] == 0u64;
                    c.g[A1][0] = 0u64;
                    if t {
                        pc = 0x001950d8;
                        continue;
                    }
                    pc = 0x001950c4;
                    continue;
                }
                0x001950c4 => {
                    c.cycles += 5;
                    c.g[V0][0] = c.lw((c.g[A2][0] as u32).wrapping_add(0x8));
                    c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x48));
                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x4c));
                    let t = c.g[V1][0] as u32;
                    c.g[RA][0] = sx(0x001950d8);
                    c.g[A0][0] = sx((c.g[A2][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    call_ptr(c, t, 0x001950d8)?;
                    pc = 0x001950d8;
                    continue;
                }
                0x001950d8 => {
                    c.cycles += 9;
                    c.g[A0][0] = 0x4a0000;
                    c.g[RA][0] = sx(0x001950e4);
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x1458));
                    call_ptr(c, 0x00317670, 0x001950e4)?;
                    c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x40));
                    c.g[RA][0] = sx(0x001950f0);
                    c.g[A1][0] = c.g[V0][0];
                    call_ptr(c, 0x0039d860, 0x001950f0)?;
                    c.g[A2][0] = c.g[V0][0];
                    let t = c.g[A2][0] == 0u64;
                    c.g[A1][0] = 0u64;
                    if t {
                        pc = 0x00195110;
                        continue;
                    }
                    pc = 0x001950fc;
                    continue;
                }
                0x001950fc => {
                    c.cycles += 5;
                    c.g[V0][0] = c.lw((c.g[A2][0] as u32).wrapping_add(0x8));
                    c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x48));
                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x4c));
                    let t = c.g[V1][0] as u32;
                    c.g[RA][0] = sx(0x00195110);
                    c.g[A0][0] = sx((c.g[A2][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    call_ptr(c, t, 0x00195110)?;
                    pc = 0x00195110;
                    continue;
                }
                0x00195110 => {
                    c.cycles += 9;
                    c.g[A0][0] = 0x4a0000;
                    c.g[RA][0] = sx(0x0019511c);
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x1460));
                    call_ptr(c, 0x00317670, 0x0019511c)?;
                    c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x40));
                    c.g[RA][0] = sx(0x00195128);
                    c.g[A1][0] = c.g[V0][0];
                    call_ptr(c, 0x0039d860, 0x00195128)?;
                    c.g[A2][0] = c.g[V0][0];
                    let t = c.g[A2][0] == 0u64;
                    c.g[A1][0] = 0u64;
                    if t {
                        pc = 0x001952cc;
                        continue;
                    }
                    pc = 0x00195134;
                    continue;
                }
                0x00195134 => {
                    c.cycles += 7;
                    c.g[V0][0] = c.lw((c.g[A2][0] as u32).wrapping_add(0x8));
                    c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x48));
                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x4c));
                    let t = c.g[V1][0] as u32;
                    c.g[RA][0] = sx(0x00195148);
                    c.g[A0][0] = sx((c.g[A2][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    call_ptr(c, t, 0x00195148)?;
                    let t = true;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x30));
                    if t {
                        pc = 0x001952d0;
                        continue;
                    }
                    pc = 0x00195150;
                    continue;
                }
                0x00195150 => {
                    c.cycles += 7;
                    c.g[A1][0] = c.g[S1][0];
                    c.g[A2][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x18));
                    c.g[A3][0] = c.lw(c.g[V0][0] as u32);
                    c.g[V1][0] = c.lw((c.g[A3][0] as u32).wrapping_add(0x4));
                    c.g[A0][0] = c.lh((c.g[V1][0] as u32).wrapping_add(0x20));
                    let t = true;
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x24));
                    if t {
                        pc = 0x00195188;
                        continue;
                    }
                    pc = 0x0019516c;
                    continue;
                }
                0x0019516c => {
                    c.cycles += 7;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x10));
                    c.g[A1][0] = c.g[S1][0];
                    c.g[A2][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x18));
                    c.g[A3][0] = c.lw(c.g[V0][0] as u32);
                    c.g[V1][0] = c.lw((c.g[A3][0] as u32).wrapping_add(0x4));
                    c.g[A0][0] = c.lh((c.g[V1][0] as u32).wrapping_add(0x28));
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x2c));
                    pc = 0x00195188;
                    continue;
                }
                0x00195188 => {
                    c.cycles += 4;
                    let t = c.g[V0][0] as u32;
                    c.g[RA][0] = sx(0x00195190);
                    c.g[A0][0] = sx((c.g[A3][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    call_ptr(c, t, 0x00195190)?;
                    let t = c.g[V0][0] == 0u64;
                    c.g[A1][0] = c.g[V0][0];
                    if t {
                        pc = 0x001952cc;
                        continue;
                    }
                    pc = 0x00195198;
                    continue;
                }
                0x00195198 => {
                    c.cycles += 5;
                    c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x10));
                    c.g[RA][0] = sx(0x001951a4);
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x18));
                    call_ptr(c, 0x0039f400, 0x001951a4)?;
                    let t = true;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x30));
                    if t {
                        pc = 0x001952d0;
                        continue;
                    }
                    pc = 0x001951ac;
                    continue;
                }
                0x001951ac => {
                    c.cycles += 23;
                    c.g[A1][0] = 0x460000;
                    c.g[A3][0] = 0u64;
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x2968));
                    c.g[A0][0] = 0x54;
                    c.g[RA][0] = sx(0x001951c4);
                    c.g[A2][0] = 0x100;
                    call_ptr(c, 0x00317d70, 0x001951c4)?;
                    c.g[A1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x10));
                    c.g[A0][0] = c.g[V0][0];
                    c.g[RA][0] = sx(0x001951d4);
                    c.g[A2][0] = 0x1;
                    Callee {
                        addr: 0x001887a0,
                        f: ee::s02::cFEStateOptions_ctor,
                    }
                    .call(c, 0x001951d4)?;
                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x1c));
                    c.g[A0][0] = 0xffffffffffffc0ff;
                    c.g[A1][0] = c.g[V0][0];
                    c.g[A2][0] = 0u64;
                    c.g[V1][0] = c.g[V1][0] & c.g[A0][0];
                    c.g[A3][0] = 0u64;
                    c.g[V1][0] = c.g[V1][0] | 0x100;
                    c.sw((c.g[V0][0] as u32).wrapping_add(0x1c), c.g[V1][0]);
                    c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x10));
                    c.g[RA][0] = sx(0x00195200);
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x18));
                    call_ptr(c, 0x0039f320, 0x00195200)?;
                    let t = true;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x30));
                    if t {
                        pc = 0x001952d0;
                        continue;
                    }
                    pc = 0x00195208;
                    continue;
                }
                0x00195208 => {
                    c.cycles += 7;
                    c.g[V0][0] = c.lbu((c.g[S1][0] as u32).wrapping_add(0x54));
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x1));
                    c.g[V1][0] = sx((c.g[V0][0] as u32) << 24);
                    c.g[V1][0] = sx(((c.g[V1][0] as u32) as i32 >> 24) as u32);
                    c.g[V1][0] = ((c.g[V1][0] as i64) < 7i64) as u64;
                    let t = c.g[V1][0] != 0u64;
                    c.sb((c.g[S1][0] as u32).wrapping_add(0x54), c.g[V0][0]);
                    if t {
                        pc = 0x001952cc;
                        continue;
                    }
                    pc = 0x00195224;
                    continue;
                }
                0x00195224 => {
                    c.cycles += 9;
                    c.g[A0][0] = 0x460000;
                    c.g[RA][0] = sx(0x00195230);
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x60));
                    call_ptr(c, 0x00317670, 0x00195230)?;
                    c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x40));
                    c.g[RA][0] = sx(0x0019523c);
                    c.g[A1][0] = c.g[V0][0];
                    call_ptr(c, 0x0039d860, 0x0019523c)?;
                    c.g[A2][0] = c.g[V0][0];
                    let t = c.g[A2][0] == 0u64;
                    c.g[A1][0] = 0u64;
                    if t {
                        pc = 0x0019525c;
                        continue;
                    }
                    pc = 0x00195248;
                    continue;
                }
                0x00195248 => {
                    c.cycles += 5;
                    c.g[V0][0] = c.lw((c.g[A2][0] as u32).wrapping_add(0x8));
                    c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x40));
                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x44));
                    let t = c.g[V1][0] as u32;
                    c.g[RA][0] = sx(0x0019525c);
                    c.g[A0][0] = sx((c.g[A2][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    call_ptr(c, t, 0x0019525c)?;
                    pc = 0x0019525c;
                    continue;
                }
                0x0019525c => {
                    c.cycles += 9;
                    c.g[A0][0] = 0x460000;
                    c.g[RA][0] = sx(0x00195268);
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x40));
                    call_ptr(c, 0x00317670, 0x00195268)?;
                    c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x40));
                    c.g[RA][0] = sx(0x00195274);
                    c.g[A1][0] = c.g[V0][0];
                    call_ptr(c, 0x0039d860, 0x00195274)?;
                    c.g[A2][0] = c.g[V0][0];
                    let t = c.g[A2][0] == 0u64;
                    c.g[A1][0] = 0u64;
                    if t {
                        pc = 0x00195294;
                        continue;
                    }
                    pc = 0x00195280;
                    continue;
                }
                0x00195280 => {
                    c.cycles += 5;
                    c.g[V0][0] = c.lw((c.g[A2][0] as u32).wrapping_add(0x8));
                    c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x40));
                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x44));
                    let t = c.g[V1][0] as u32;
                    c.g[RA][0] = sx(0x00195294);
                    c.g[A0][0] = sx((c.g[A2][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    call_ptr(c, t, 0x00195294)?;
                    pc = 0x00195294;
                    continue;
                }
                0x00195294 => {
                    c.cycles += 9;
                    c.g[A0][0] = 0x4a0000;
                    c.g[RA][0] = sx(0x001952a0);
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x17e8));
                    call_ptr(c, 0x00317670, 0x001952a0)?;
                    c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x40));
                    c.g[RA][0] = sx(0x001952ac);
                    c.g[A1][0] = c.g[V0][0];
                    call_ptr(c, 0x0039d860, 0x001952ac)?;
                    c.g[A2][0] = c.g[V0][0];
                    let t = c.g[A2][0] == 0u64;
                    c.g[A1][0] = 0u64;
                    if t {
                        pc = 0x001952cc;
                        continue;
                    }
                    pc = 0x001952b8;
                    continue;
                }
                0x001952b8 => {
                    c.cycles += 5;
                    c.g[V0][0] = c.lw((c.g[A2][0] as u32).wrapping_add(0x8));
                    c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x40));
                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x44));
                    let t = c.g[V1][0] as u32;
                    c.g[RA][0] = sx(0x001952cc);
                    c.g[A0][0] = sx((c.g[A2][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    call_ptr(c, t, 0x001952cc)?;
                    pc = 0x001952cc;
                    continue;
                }
                0x001952cc => {
                    c.cycles += 1;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x30));
                    pc = 0x001952d0;
                    continue;
                }
                0x001952d0 => {
                    c.cycles += 1;
                    c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x20));
                    pc = 0x001952d4;
                    continue;
                }
                0x001952d4 => {
                    c.cycles += 4;
                    c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x10));
                    c.g[RA][0] = c.ld(c.g[SP][0] as u32);
                    let t = c.g[RA][0] as u32;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x40));
                    c.pc = t;
                    return Ok(());
                }
                _ => {
                    c.jump_out(pc, 0x00194ea8, 0x001952e4);
                    return Ok(());
                }
            }
        }
    });
}

/// One "show widget" step of `cFEStateMainMenu_OnChildEvent`: look up the
/// string at `hi + lo` (`0x317670`), find the child widget of the state's
/// screen (`0x39d860`), and when found call its vtable slot at +0x4c with
/// `a1 = 1` (show).
pub(crate) fn oc851_show_widget(c: &mut Cpu, hi: u32, lo: u32, ras: [u32; 3]) -> Flow {
    c.cycles += 9;
    c.g[A0][0] = hi as u64;
    c.g[A0][0] = sx(r32(c, A0).wrapping_add(lo));
    call_ptr(c, 0x0031_7670, ras[0])?;
    c.g[A0][0] = Addr(r32(c, S0).wrapping_add(0x40)).lw(c);
    c.g[A1][0] = c.g[V0][0];
    call_ptr(c, 0x0039_d860, ras[1])?;
    c.g[A2][0] = c.g[V0][0];
    let found = c.g[A2][0] != 0;
    c.g[A1][0] = 1;
    if found {
        c.cycles += 5;
        c.g[V0][0] = Addr(r32(c, A2).wrapping_add(8)).lw(c);
        c.g[A0][0] = Addr(r32(c, V0).wrapping_add(0x48)).lh(c);
        c.g[V1][0] = Addr(r32(c, V0).wrapping_add(0x4c)).lw(c);
        let t = r32(c, V1);
        c.g[A0][0] = sx(r32(c, A2).wrapping_add(r32(c, A0)));
        call_ptr(c, t, ras[2])?;
    }
    Ok(())
}

/// `void cFEStateMainMenu_onWidgetEvent(self, obj, int msg)` (0x195328):
/// message 0x15 does nothing; message 0x16 asks the widget (vtable +0xb8)
/// and, if it answers, copies the saved control (+0x50 into +0x14), sets
/// `mGoToNextState` (+0x48) and tells the multi-mode widget (+0x4c) to play
/// keyframe 2 and gets event 5; then it shows four widgets.
pub fn main_menu_on_child_event(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 7;
        let frame = Frame::open(c, 0x20);
        c.g[A3][0] = c.g[A1][0];
        frame.save(c, 16, 0x10);
        c.g[V0][0] = 0x15;
        frame.save_ra(c, 0);
        let is_15 = c.g[A2][0] == c.g[V0][0];
        c.g[S0][0] = c.g[A0][0];
        if is_15 {
            c.cycles += 1;
            frame.restore(c, 16, 0x10);
        } else {
            c.cycles += 3;
            c.g[V0][0] = 0x16;
            if c.g[A2][0] != c.g[V0][0] {
                frame.restore(c, 16, 0x10);
            } else {
                c.cycles += 8;
                c.g[V1][0] = Addr(r32(c, A3).wrapping_add(8)).lw(c);
                c.g[A1][0] = 0;
                c.g[A0][0] = Addr(r32(c, V1).wrapping_add(0xb8)).lh(c);
                c.g[V0][0] = Addr(r32(c, V1).wrapping_add(0xbc)).lw(c);
                let t = r32(c, V0);
                c.g[A0][0] = sx(r32(c, A3).wrapping_add(r32(c, A0)));
                call_ptr(c, t, 0x0019_5368)?;
                let none = c.g[V0][0] == 0;
                c.g[V0][0] = 1;
                if !none {
                    c.cycles += 13;
                    c.g[V1][0] = Addr(r32(c, S0).wrapping_add(0x50)).lb(c);
                    c.g[A0][0] = Addr(r32(c, S0).wrapping_add(0x4c)).lw(c);
                    c.g[A1][0] = 2;
                    let saved = c.g[V1][0];
                    Addr(r32(c, S0).wrapping_add(0x14)).sb(c, saved);
                    let one = c.g[V0][0];
                    Addr(r32(c, S0).wrapping_add(0x48)).sw(c, one);
                    call_ptr(c, 0x0039_ffa0, 0x0019_5388)?;
                    c.g[V1][0] = Addr(r32(c, S0).wrapping_add(8)).lw(c);
                    c.g[A2][0] = 5;
                    c.g[A1][0] = Addr(r32(c, S0).wrapping_add(0x4c)).lw(c);
                    c.g[A0][0] = Addr(r32(c, V1).wrapping_add(0x98)).lh(c);
                    c.g[V0][0] = Addr(r32(c, V1).wrapping_add(0x9c)).lw(c);
                    let t = r32(c, V0);
                    c.g[A0][0] = sx(r32(c, S0).wrapping_add(r32(c, A0)));
                    call_ptr(c, t, 0x0019_53a4)?;
                }
                oc851_show_widget(
                    c,
                    0x4a_0000,
                    0x17e0,
                    [0x0019_53b0, 0x0019_53bc, 0x0019_53dc],
                )?;
                oc851_show_widget(c, 0x46_0000, 0xa0, [0x0019_53e8, 0x0019_53f4, 0x0019_5414])?;
                oc851_show_widget(
                    c,
                    0x4a_0000,
                    0x1458,
                    [0x0019_5420, 0x0019_542c, 0x0019_544c],
                )?;
                oc851_show_widget(
                    c,
                    0x4a_0000,
                    0x1460,
                    [0x0019_5458, 0x0019_5464, 0x0019_5484],
                )?;
                c.cycles += 1;
                frame.restore(c, 16, 0x10);
            }
        }
        c.cycles += 3;
        frame.restore_ra(c, 0);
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

    pub(crate) use crate::game::fe::feasyncfile::tests::base_6 as base;

    pub(crate) use crate::game::fe::festatetrophyroom::tests::w;

    use ssx3_ee as ee;
    // gp - 0x428c

    // -------------------------------------------------------------- front end

    // ------------------------------------------------------- front end widgets

    #[test]
    fn c_fe_state_title_init_matches() {
        check(
            ee::s02::f_00194778__generated,
            c_fe_state_title_init,
            60,
            &|c, seed| {
                let mut r = base(c, seed, 0x1947, 3);
                w(
                    c,
                    DATA + 0x10,
                    if seed % 3 == 0 { 0 } else { DATA + 0x1000 },
                );
                fill(c, &mut r, DATA + 0x40, 4);
                c.g[A0][0] = sx(DATA);
            },
        );
    }

    /// Scrambled registers and a game-like `gp` (no fake-call hooks: these
    /// tests only reach callees that are already ported).
    pub(crate) fn base_3(c: &mut Cpu, seed: u32, salt: u64) -> Rng {
        let mut r = Rng(0x47_0133 ^ ((seed as u64) << 9) ^ salt);
        scramble(c, &mut r);
        c.g[GP][0] = GAME_GP as u64;
        r
    }

    // ------------------------------------------------------------------- FE.

    // ------------------------------------------------------- title screen timers

    use crate::difftest::fakes;
    use std::sync::atomic::AtomicUsize;

    /// The word that arms oc783's callee fakes in a machine's RAM.
    pub(crate) const OC783_CTRL: u32 = DATA + 0x30_0010;

    pub(crate) const OC783_MAGIC: u32 = 0x0783_f4ce;

    /// The mailbox word of the fake for `addr` (0: the fake's own pointer).
    pub(crate) fn oc783_mail(addr: u32) -> u32 {
        DATA + 0x30_2000 + (addr & 0xffc)
    }

    /// Arm the gated fakes in this machine.
    pub(crate) fn oc783_arm(c: &mut Cpu) {
        c.bus.write32(OC783_CTRL, OC783_MAGIC);
    }

    /// Make the fake for `addr` return `v` in `v0` (stored +3).
    pub(crate) fn oc783_force(c: &mut Cpu, addr: u32, v: u32) {
        c.bus.write32(oc783_mail(addr), v.wrapping_add(3));
    }

    /// Make the fake for `addr` return 0.
    pub(crate) fn oc783_force_zero(c: &mut Cpu, addr: u32) {
        c.bus.write32(oc783_mail(addr), 1);
    }

    /// The fake callee: logs the call like `fakes::fake_call`, then returns the
    /// forced result of its mailbox unless it unwound.
    pub(crate) fn oc783_fake_call(c: &mut Cpu, addr: u32) {
        let a0 = c.g[A0][0];
        let ra = c.g[RA][0] as u32;
        let mail = c.bus.read32(oc783_mail(addr));
        fakes::fake_call(c, addr);
        if c.pc == ra && mail != 0 {
            c.g[V0][0] = match mail {
                1 => 0,
                2 => a0,
                m => (m - 3) as u64,
            };
        }
    }

    macro_rules! oc783_fakes {
        ($(($fake:ident, $prev:ident, $slot:expr, $gen:expr, $addr:expr)),* $(,)?) => {
            $(
                static $prev: AtomicUsize = AtomicUsize::new(0);
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(OC783_CTRL) != OC783_MAGIC {
                        return fakes::fall_back(c, &$prev, $gen);
                    }
                    oc783_fake_call(c, $addr);
                }
            )*
            pub(crate) fn oc783_install_fakes() {
                use std::ptr::addr_of_mut;
                $( fakes::hook(addr_of_mut!($slot), $fake, &$prev); )*
            }
        };
    }

    oc783_fakes!(
        (
            oc783_fk_3e18c8,
            OC783_PREV_3E18C8,
            ee::s14::OVERRIDE_003E18C8,
            ee::s14::f_003e18c8__generated,
            0x003e_18c8
        ),
        (
            oc783_fk_3b39b8,
            OC783_PREV_3B39B8,
            ee::s13::OVERRIDE_003B39B8,
            ee::s13::f_003b39b8__generated,
            0x003b_39b8
        ),
        (
            oc783_fk_317670,
            OC783_PREV_317670,
            ee::s10::OVERRIDE_00317670,
            ee::s10::f_00317670__generated,
            0x0031_7670
        ),
        (
            oc783_fk_397cc0,
            OC783_PREV_397CC0,
            ee::s13::OVERRIDE_00397CC0,
            ee::s13::f_00397cc0__generated,
            0x0039_7cc0
        ),
        (
            oc783_fk_39c870,
            OC783_PREV_39C870,
            ee::s13::OVERRIDE_0039C870,
            ee::s13::f_0039c870__generated,
            0x0039_c870
        ),
        (
            oc783_fk_3e6448,
            OC783_PREV_3E6448,
            ee::s14::OVERRIDE_003E6448,
            ee::s14::f_003e6448__generated,
            0x003e_6448
        ),
        (
            oc783_fk_266cd8,
            OC783_PREV_266CD8,
            ee::s07::OVERRIDE_00266CD8,
            ee::s07::f_00266cd8__generated,
            0x0026_6cd8
        ),
        (
            oc783_fk_261008,
            OC783_PREV_261008,
            ee::s06::OVERRIDE_00261008,
            ee::s06::f_00261008__generated,
            0x0026_1008
        ),
        (
            oc783_fk_25b688,
            OC783_PREV_25B688,
            ee::s06::OVERRIDE_0025B688,
            ee::s06::f_0025b688__generated,
            0x0025_b688
        ),
        (
            oc783_fk_14dd58,
            OC783_PREV_14DD58,
            ee::s01::OVERRIDE_0014DD58,
            ee::s01::f_0014dd58__generated,
            0x0014_dd58
        ),
        (
            oc783_fk_28b180,
            OC783_PREV_28B180,
            ee::s07::OVERRIDE_0028B180,
            ee::s07::f_0028b180__generated,
            0x0028_b180
        ),
        (
            oc783_fk_2b0da0,
            OC783_PREV_2B0DA0,
            ee::s08::OVERRIDE_002B0DA0,
            ee::s08::f_002b0da0__generated,
            0x002b_0da0
        ),
        (
            oc783_fk_3dedc0,
            OC783_PREV_3DEDC0,
            ee::s14::OVERRIDE_003DEDC0,
            ee::s14::f_003dedc0__generated,
            0x003d_edc0
        ),
        (
            oc783_fk_317f38,
            OC783_PREV_317F38,
            ee::s10::OVERRIDE_00317F38,
            ee::s10::f_00317f38__generated,
            0x0031_7f38
        ),
        (
            oc783_fk_3ded50,
            OC783_PREV_3DED50,
            ee::s14::OVERRIDE_003DED50,
            ee::s14::f_003ded50__generated,
            0x003d_ed50
        ),
        (
            oc783_fk_287968,
            OC783_PREV_287968,
            ee::s07::OVERRIDE_00287968,
            ee::s07::f_00287968__generated,
            0x0028_7968
        ),
        (
            oc783_fk_2b0e60,
            OC783_PREV_2B0E60,
            ee::s08::OVERRIDE_002B0E60,
            ee::s08::f_002b0e60__generated,
            0x002b_0e60
        ),
        (
            oc783_fk_14dc80,
            OC783_PREV_14DC80,
            ee::s01::OVERRIDE_0014DC80,
            ee::s01::f_0014dc80__generated,
            0x0014_dc80
        ),
        (
            oc783_fk_2adf60,
            OC783_PREV_2ADF60,
            ee::s08::OVERRIDE_002ADF60,
            ee::s08::f_002adf60__generated,
            0x002a_df60
        ),
        (
            oc783_fk_2b9100,
            OC783_PREV_2B9100,
            ee::s08::OVERRIDE_002B9100,
            ee::s08::f_002b9100__generated,
            0x002b_9100
        ),
        (
            oc783_fk_252fa0,
            OC783_PREV_252FA0,
            ee::s06::OVERRIDE_00252FA0,
            ee::s06::f_00252fa0__generated,
            0x0025_2fa0
        ),
    );

    pub(crate) const OC783_MENU: u32 = DATA + 0x1_0000;

    pub(crate) const OC783_ENGINE: u32 = DATA + 0x2_0000;

    pub(crate) const OC783_INPUT: u32 = DATA + 0x3_0000;

    pub(crate) const OC783_INPUT_VT: u32 = DATA + 0x3_1000;

    pub(crate) const OC783_WORLD: u32 = DATA + 0x4_0000;

    pub(crate) const OC783_BE_IFACE: u32 = DATA + 0x4_1000;

    pub(crate) const OC783_BE_IFACE_VT: u32 = DATA + 0x4_2000;

    pub(crate) const OC783_AUDIO: u32 = DATA + 0x8_0000;

    /// `cFEStateMainMenu_Init`: the screen lookup succeeding or not, the
    /// second input call's result (0 or not) for both controller ports, and
    /// the unwinds of every call. The real `cGameComm_destroy` and
    /// `cCommSystem_destroy` wrappers run on empty globals and
    /// `func_0028F140` returns at once (audio state already selected).
    #[test]
    fn cfe_state_main_menu_init_matches() {
        oc783_install_fakes();
        fakes::covered(
            ee::s02::f_00194aa8__generated,
            cfe_state_main_menu_init,
            250,
            &|c, seed| {
                let mut r = machine(c, seed, 0x783c, 12);
                oc783_arm(c);
                c.g[A0][0] = sx(OC783_MENU);
                c.bus.write32(OC783_MENU + 0x10, OC783_ENGINE);
                // The engine's input object and its two virtual calls.
                c.bus.write32(OC783_ENGINE + 0xc, OC783_INPUT);
                c.bus.write32(OC783_INPUT + 8, OC783_INPUT_VT);
                c.bus
                    .write16(OC783_INPUT_VT + 0x160, (r.next_u32() as i16 & !3) as u16);
                c.bus.write32(OC783_INPUT_VT + 0x164, FAKE + 0x30);
                c.bus
                    .write16(OC783_INPUT_VT + 0x168, (r.next_u32() as i16 & !3) as u16);
                c.bus.write32(OC783_INPUT_VT + 0x16c, 0x0039_c870);
                // The world, its back-end interface 7 and the interface's
                // virtual submit.
                c.bus.write32(GAME_GP - 0x848, OC783_WORLD);
                c.bus.write32(OC783_WORLD + 0x78, r.next_u32());
                oc783_force(c, 0x0014_dd58, OC783_BE_IFACE);
                c.bus.write32(OC783_BE_IFACE + 0xc, OC783_BE_IFACE_VT);
                c.bus
                    .write16(OC783_BE_IFACE_VT + 8, (r.next_u32() as i16 & !3) as u16);
                c.bus.write32(OC783_BE_IFACE_VT + 0xc, FAKE + 0x20);
                // `func_0028F140` returns at once when the state is the same.
                oc783_force(c, 0x0028_b180, OC783_AUDIO);
                c.bus.write32(OC783_AUDIO + 0x6290, 1);
                // Screen found (non-zero) or not; the 0x39c870 result is also the
                // second input call's result.
                if seed % 3 == 0 {
                    oc783_force_zero(c, 0x0039_7cc0);
                }
                if (seed / 3) % 2 == 0 {
                    oc783_force_zero(c, 0x0039_c870);
                }
            },
        );
    }

    pub(crate) use crate::game::camera::trigger::cameratriggerfactory::tests::oc800_machine;
    pub(crate) use crate::game::camera::trigger::cameratriggerfactory::tests::oc800_mask;
    pub(crate) use crate::game::camera::trigger::cameratriggerfactory::tests::OC800_CTRL;
    pub(crate) use crate::game::camera::trigger::cameratriggerfactory::tests::OC800_MAGIC;
    pub(crate) use crate::game::camera::trigger::cameratriggerfactory::tests::OC800_SELF;
    pub(crate) use crate::game::camera::trigger::cameratriggerfactory::tests::OC800_SEQ;
    pub(crate) use crate::game::fe::festatecharselect::tests::oc800_engine;
    pub(crate) use crate::game::fe::festatecharselect::tests::oc800_widget;
    pub(crate) use crate::game::fe::festatecharselect::tests::OC800_ENG;

    pub(crate) use crate::game::fe::festatecharselect::tests::OC800_WIDGET;

    use crate::game::main::loadscreens::tests::oc736_fake_call;

    /// The fake callee: the shared oc736 fake (log, result mailbox), then the
    /// per-callee mask, if any, forces a 0 result on its clear bits.
    pub(crate) fn oc800_fake_call(c: &mut Cpu, addr: u32) {
        let ra = c.g[RA][0] as u32;
        let slot = OC800_SEQ + ((addr >> 2) & 0x3ff) * 8;
        let mask = c.bus.read32(slot);
        let n = c.bus.read32(slot + 4);
        if mask != 0 {
            c.bus.write32(slot + 4, n + 1);
        }
        oc736_fake_call(c, addr);
        if mask != 0 && c.pc == ra && (mask >> (n % 32)) & 1 == 0 {
            c.g[V0][0] = 0;
        }
    }

    macro_rules! oc800_fakes {
        ($(($fake:ident, $prev:ident, $slot:expr, $gen:expr, $addr:expr)),* $(,)?) => {
            $(
                static $prev: AtomicUsize = AtomicUsize::new(0);
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(OC800_CTRL) != OC800_MAGIC {
                        return fakes::fall_back(c, &$prev, $gen);
                    }
                    oc800_fake_call(c, $addr);
                }
            )*
            pub(crate) fn oc800_install_fakes() {
                use std::ptr::addr_of_mut;
                $( fakes::hook(addr_of_mut!($slot), $fake, &$prev); )*
            }
        };
    }

    oc800_fakes!(
        (
            oc800_fake_147318,
            OC800_PREV_147318,
            ee::s01::OVERRIDE_00147318,
            ee::s01::f_00147318__generated,
            0x00147318
        ),
        (
            oc800_fake_1474a8,
            OC800_PREV_1474A8,
            ee::s01::OVERRIDE_001474A8,
            ee::s01::f_001474a8__generated,
            0x001474a8
        ),
        (
            oc800_fake_181bd0,
            OC800_PREV_181BD0,
            ee::s02::OVERRIDE_00181BD0,
            ee::s02::f_00181bd0__generated,
            0x00181bd0
        ),
        (
            oc800_fake_1887a0,
            OC800_PREV_1887A0,
            ee::s02::OVERRIDE_001887A0,
            ee::s02::f_001887a0__generated,
            0x001887a0
        ),
        (
            oc800_fake_192240,
            OC800_PREV_192240,
            ee::s02::OVERRIDE_00192240,
            ee::s02::f_00192240__generated,
            0x00192240
        ),
        (
            oc800_fake_192488,
            OC800_PREV_192488,
            ee::s02::OVERRIDE_00192488,
            ee::s02::f_00192488__generated,
            0x00192488
        ),
        (
            oc800_fake_1a1cb8,
            OC800_PREV_1A1CB8,
            ee::s03::OVERRIDE_001A1CB8,
            ee::s03::f_001a1cb8__generated,
            0x001a1cb8
        ),
        (
            oc800_fake_1a86e8,
            OC800_PREV_1A86E8,
            ee::s03::OVERRIDE_001A86E8,
            ee::s03::f_001a86e8__generated,
            0x001a86e8
        ),
        (
            oc800_fake_1d53b0,
            OC800_PREV_1D53B0,
            ee::s04::OVERRIDE_001D53B0,
            ee::s04::f_001d53b0__generated,
            0x001d53b0
        ),
        (
            oc800_fake_25b650,
            OC800_PREV_25B650,
            ee::s06::OVERRIDE_0025B650,
            ee::s06::f_0025b650__generated,
            0x0025b650
        ),
        (
            oc800_fake_260f80,
            OC800_PREV_260F80,
            ee::s06::OVERRIDE_00260F80,
            ee::s06::f_00260f80__generated,
            0x00260f80
        ),
        (
            oc800_fake_266ca0,
            OC800_PREV_266CA0,
            ee::s07::OVERRIDE_00266CA0,
            ee::s07::f_00266ca0__generated,
            0x00266ca0
        ),
        (
            oc800_fake_317670,
            OC800_PREV_317670,
            ee::s10::OVERRIDE_00317670,
            ee::s10::f_00317670__generated,
            0x00317670
        ),
        (
            oc800_fake_317d70,
            OC800_PREV_317D70,
            ee::s10::OVERRIDE_00317D70,
            ee::s10::f_00317d70__generated,
            0x00317d70
        ),
        (
            oc800_fake_39a3f8,
            OC800_PREV_39A3F8,
            ee::s13::OVERRIDE_0039A3F8,
            ee::s13::f_0039a3f8__generated,
            0x0039a3f8
        ),
        (
            oc800_fake_39a568,
            OC800_PREV_39A568,
            ee::s13::OVERRIDE_0039A568,
            ee::s13::f_0039a568__generated,
            0x0039a568
        ),
        (
            oc800_fake_39a670,
            OC800_PREV_39A670,
            ee::s13::OVERRIDE_0039A670,
            ee::s13::f_0039a670__generated,
            0x0039a670
        ),
        (
            oc800_fake_39a768,
            OC800_PREV_39A768,
            ee::s13::OVERRIDE_0039A768,
            ee::s13::f_0039a768__generated,
            0x0039a768
        ),
        (
            oc800_fake_39a7a8,
            OC800_PREV_39A7A8,
            ee::s13::OVERRIDE_0039A7A8,
            ee::s13::f_0039a7a8__generated,
            0x0039a7a8
        ),
        (
            oc800_fake_39c778,
            OC800_PREV_39C778,
            ee::s13::OVERRIDE_0039C778,
            ee::s13::f_0039c778__generated,
            0x0039c778
        ),
        (
            oc800_fake_39c870,
            OC800_PREV_39C870,
            ee::s13::OVERRIDE_0039C870,
            ee::s13::f_0039c870__generated,
            0x0039c870
        ),
        (
            oc800_fake_39d860,
            OC800_PREV_39D860,
            ee::s13::OVERRIDE_0039D860,
            ee::s13::f_0039d860__generated,
            0x0039d860
        ),
        (
            oc800_fake_39e318,
            OC800_PREV_39E318,
            ee::s13::OVERRIDE_0039E318,
            ee::s13::f_0039e318__generated,
            0x0039e318
        ),
        (
            oc800_fake_39f320,
            OC800_PREV_39F320,
            ee::s13::OVERRIDE_0039F320,
            ee::s13::f_0039f320__generated,
            0x0039f320
        ),
        (
            oc800_fake_39f400,
            OC800_PREV_39F400,
            ee::s13::OVERRIDE_0039F400,
            ee::s13::f_0039f400__generated,
            0x0039f400
        ),
        (
            oc800_fake_3a1000,
            OC800_PREV_3A1000,
            ee::s13::OVERRIDE_003A1000,
            ee::s13::f_003a1000__generated,
            0x003a1000
        ),
        (
            oc800_fake_3e5698,
            OC800_PREV_3E5698,
            ee::s14::OVERRIDE_003E5698,
            ee::s14::f_003e5698__generated,
            0x003e5698
        ),
        (
            oc800_fake_3e56e0,
            OC800_PREV_3E56E0,
            ee::s14::OVERRIDE_003E56E0,
            ee::s14::f_003e56e0__generated,
            0x003e56e0
        ),
        (
            oc800_fake_3f3b18,
            OC800_PREV_3F3B18,
            ee::s14::OVERRIDE_003F3B18,
            ee::s14::f_003f3b18__generated,
            0x003f3b18
        ),
        (
            oc800_fake_41aa88,
            OC800_PREV_41AA88,
            ee::s15::OVERRIDE_0041AA88,
            ee::s15::f_0041aa88__generated,
            0x0041aa88
        ),
    );

    /// The jump table of the item switch of `cFEStateMainMenu_OnWidgetAction`
    /// (`mMiscData` 5 to 49): 5 -> 0x194fc8, 9 -> 0x194f68, 11 -> 0x194f54,
    /// 22 -> 0x194f88, 49 -> 0x194f9c, else 0x194fd0.
    pub(crate) fn oc800_main_menu_table(c: &mut Cpu) {
        for i in 0..45u32 {
            c.bus.write32(0x0046_00b0 + 4 * i, 0x0019_4fd0);
        }
        for (misc, t) in [
            (5u32, 0x0019_4fc8u32),
            (9, 0x0019_4f68),
            (11, 0x0019_4f54),
            (22, 0x0019_4f88),
            (49, 0x0019_4f9c),
        ] {
            c.bus.write32(0x0046_00b0 + 4 * (misc - 5), t);
        }
    }

    pub(crate) fn oc800_main_menu_setup(
        c: &mut Cpu,
        seed: u32,
        ev: u32,
        misc: u32,
        hack: u32,
        null_widget: bool,
    ) {
        let mut r = oc800_machine(c, seed, 0x0019_4ea8, 40);
        oc800_main_menu_table(c);
        oc800_engine(c, seed);
        c.bus.write32(OC800_SELF + 0x10, OC800_ENG);
        c.bus.write8(OC800_SELF + 0x14, (seed % 4) as u8);
        c.bus.write32(OC800_SELF + 0x40, OC800_ENG + 0x100);
        c.bus.write32(OC800_SELF + 0x48, 0);
        c.bus.write8(OC800_SELF + 0x54, hack as u8);
        oc800_widget(c, misc);
        let mask = match seed % 3 {
            0 => 0xffff_ffff,
            _ => r.next_u32() | 0x8000_0000,
        };
        oc800_mask(c, 0x0039_d860, mask);
        c.g[A0][0] = sx(OC800_SELF);
        c.g[A1][0] = if null_widget { 0 } else { sx(OC800_WIDGET) };
        c.g[A2][0] = sx(ev);
        c.pc = 0x0019_4ea8;
    }

    /// `cFEStateMainMenu_OnWidgetAction`: select with each item kind that has
    /// no online setup (game path 0 to 2, the plain go-on item, an item the
    /// switch ignores), back, options, the cheat counter below and at 7, an
    /// unknown event, and a null item.
    ///
    /// Not reached: the `mMiscData == 22 && !goToNextState` popup (the switch
    /// sets the flag on every path that leaves 22, so it is dead code).
    #[test]
    fn main_menu_on_widget_action_matches() {
        check(
            ee::s02::f_00194ea8__generated,
            main_menu_on_widget_action,
            300,
            &|c, seed| {
                let (ev, misc) = [
                    (5u32, 11u32),
                    (5, 9),
                    (5, 22),
                    (5, 5),
                    (5, 7),
                    (6, 0),
                    (7, 0),
                    (8, 0),
                    (0, 0),
                    (9, 0),
                ][(seed % 10) as usize];
                let hack = (seed / 10) % 9;
                let null_widget = (seed / 10) % 13 == 12;
                oc800_main_menu_setup(c, seed, ev, misc, hack, null_widget);
            },
        );
    }

    /// Item 49 of `cFEStateMainMenu_OnWidgetAction`: the online managers
    /// (`LobbyMan_Create`, `BuddyMan_Create`, `cVoipMan_Create` on fakes; the
    /// real `cCommSystem_Create` and its constructor, which have no override
    /// slot, on the fakes of their callees).
    #[test]
    fn main_menu_on_widget_action_online_matches() {
        check(
            ee::s02::f_00194ea8__generated,
            main_menu_on_widget_action,
            80,
            &|c, seed| {
                oc800_main_menu_setup(c, seed, 5, 49, 0, false);
            },
        );
    }

    pub(crate) use crate::game::fe::festatebigradio::tests::oc851_machine;

    pub(crate) use crate::game::fe::festatebigradio::tests::oc851_vtable;

    pub(crate) use crate::game::fe::festatebigradio::tests::OC851_OBJ2;
    pub(crate) use crate::game::fe::festatebigradio::tests::OC851_SELF;
    pub(crate) use crate::game::fe::festatebigradio::tests::OC851_VT_SELF;
    pub(crate) use crate::game::fe::festatebonusmaterial::tests::OC851_ZERO_LEAF;

    pub(crate) const OC851_VT_OBJ2: u32 = DATA + 0x8_3800;

    /// `cFEStateMainMenu_OnChildEvent`: messages 0x15 and 0x16 (with and
    /// without a widget answer), anything else; the four show-widget steps.
    #[test]
    fn main_menu_on_child_event_matches() {
        check(
            ee::s02::f_00195328__generated,
            main_menu_on_child_event,
            200,
            &|c, seed| {
                let mut r = oc851_machine(c, seed, 0x195328, 4);
                oc851_vtable(c, &mut r, OC851_VT_SELF, &[0x98]);
                c.bus.write32(OC851_SELF + 8, OC851_VT_SELF);
                c.bus.write32(OC851_SELF + 0x4c, DATA + 0x4_0000);
                c.bus.write8(OC851_SELF + 0x50, r.next_u32() as u8);
                // The widget object: slot 0xb8 is a fake, or a real leaf returning 0.
                oc851_vtable(c, &mut r, OC851_VT_OBJ2, &[0xb8]);
                if seed % 3 == 0 {
                    c.bus.write32(OC851_VT_OBJ2 + 0xbc, OC851_ZERO_LEAF);
                }
                c.bus.write32(OC851_OBJ2 + 8, OC851_VT_OBJ2);
                c.g[A0][0] = sx(OC851_SELF);
                c.g[A1][0] = sx(OC851_OBJ2);
                c.g[A2][0] = [0x15u64, 0x16, 0x16, 0x16, 0x17, 0][seed as usize % 6];
                c.pc = 0x0019_5328;
            },
        );
    }
}
