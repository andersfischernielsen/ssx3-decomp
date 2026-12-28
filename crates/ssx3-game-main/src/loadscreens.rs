//! `loadscreens` (main loop and game modes): `DebugMenu_Update` (0x0017b4e0).
//!
//! The debug menu's per-frame update stays in guest RAM at its original layout (the menu object,
//! the race settings at `0x0053_5bc8`, the network options at `0x0053_4b30`, the app and graphics
//! managers reached through `gp`). Locals are Rust values and every guest call goes through
//! [`gcall`] by address, including the interface `update` vtable slot (`slot 1`), whose dynamic
//! target is read from the object's vtable each time.
//!
//! Floats: the only float operation is the input binding's `cvt.w.s` / `mfc1` truncation to
//! `dir`; it uses `FpuF32::to_i32`, the same PS2 conversion as the old body. The interface's
//! update virtual calls, the two graphics vtable calls in case 10, and the audio playlist calls
//! keep their exact call order and arguments.
//!
//! Not reproduced on purpose: cycle charges, the guest stack frame and its saved registers, stale
//! argument registers for callees that do not read them, incidental `v0`/`v1` leftovers (the
//! function returns void), and the old body's mid-function resume table. Kernel services: the
//! old body's `EATimer_ServiceCallbacks(0)` and `THREAD_yieldticks(1)` in the comm busy loop stay
//! guest calls by address (the installed native owners in `ssx3-game-sys` back them in the game);
//! the loop is bounded by the comm state itself.

use crate::call::{Unwound, gcall};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

/// `int InputBinding_EvalBool(input, 0x65)`.
const INPUT_BINDING_EVAL_BOOL: u32 = 0x0032_0c48;
/// `void DebugMenu_StartMultiplayer(self)`.
const DEBUG_MENU_START_MULTIPLAYER: u32 = 0x0017_d0a8;
/// `void* EA_MemAllocNamed(size, name, flags, a3)`.
const MEM_ALLOC_NAMED: u32 = 0x0031_7d70;
/// `void* cPreFELoadScreen_ctor(buffer)` / `void* cPreGameLoadScreen_ctor(buffer)`.
const PREFE_LOADSCREEN_CTOR: u32 = 0x0023_2738;
const PREGAME_LOADSCREEN_CTOR: u32 = 0x0023_2720;
/// `void App_SetNextState(app, module)`.
const APP_SET_NEXT_STATE: u32 = 0x0031_6ef8;
/// `float InputBinding_EvalFloat(input, 0x3d)`.
const INPUT_BINDING_EVAL_FLOAT: u32 = 0x0032_0bf0;
/// `void* BELibrary_GetInterface(be, kind)`.
const BE_GET_INTERFACE: u32 = 0x0014_dd58;
/// `void* BELibrary_GetInstance()`.
const BE_GET_INSTANCE: u32 = 0x0014_dc80;
/// `int cBENewRaceInterface_setGameMode(race, mode)` (generated alias `BENewRaceInt_SetEventType`).
const BENEW_RACE_SET_GAME_MODE: u32 = 0x0014_4df0;
/// `int cBENewRaceInterface_setNumberAI(race, count)`.
const BENEW_RACE_SET_NUM_AI: u32 = 0x0014_4d98;
/// `int cBENewRaceInterface_setGameEvent(race, event)`.
const BENEW_RACE_SET_EVENT: u32 = 0x0014_51e8;
/// `void cBENewRaceInterface_setTrackStrings(race, name)`.
const BENEW_RACE_SET_TRACK_STRINGS: u32 = 0x0014_4b20;
/// `int cBENewPlayerInterface_getPlayerCharID(player, index)` (`GetCharacterBySlot`).
const BENEW_PLAYER_GET_CHARACTER: u32 = 0x0014_7488;
/// `int cBENewPlayerInterface_getFirstTimeWCFlag(player, 0)`.
const BENEW_PLAYER_GET_FIRST_TIME_WC: u32 = 0x0014_5c38;
/// `void cBENewPlayerInterface_setFirstTimeWCFlag(player, 0, value)`.
const BENEW_PLAYER_SET_FIRST_TIME_WC: u32 = 0x0014_5cb0;
/// `void cBENewPlayerInterface_setCharProfileFlag(player, value, 0, 14)`.
const BENEW_PLAYER_SET_CHAR_PROFILE_FLAG: u32 = 0x0014_5dd0;
/// `void cBENewPlayerInterface_setCharacterBySlot(player, 0, slot)`.
const BENEW_PLAYER_SET_CHARACTER_BY_SLOT: u32 = 0x0014_7448;
/// `void cBENewPlayerInterface_setControlMap(player, 0, map)`.
const BENEW_PLAYER_SET_CONTROL_MAP: u32 = 0x0014_7658;
/// `int DebugMenu_NextEnabledItem(sub, index)` / `PrevEnabledItem`.
const DEBUG_MENU_NEXT_ENABLED_ITEM: u32 = 0x0017_a028;
const DEBUG_MENU_PREV_ENABLED_ITEM: u32 = 0x0017_a0b8;
/// `int DebugMenu_DispatchItemOp(sub, index, mode)`.
const DEBUG_MENU_DISPATCH_ITEM_OP: u32 = 0x0017_a158;
/// `int DebugMenu_FindNextItem(sub, index, mode)` / `FindPrevItem`.
const DEBUG_MENU_FIND_NEXT_ITEM: u32 = 0x0017_a220;
const DEBUG_MENU_FIND_PREV_ITEM: u32 = 0x0017_a2c8;
/// `void DebugMenu_SelectBackground(bg, index)`.
const DEBUG_MENU_SELECT_BACKGROUND: u32 = 0x0017_ac98;
/// `void DebugMenu_SetGameMode(self, quick)`.
const DEBUG_MENU_SET_GAME_MODE: u32 = 0x0017_d008;
/// `int DebugMenu_DispatchItemAction(self, quick, mode, event)`.
const DEBUG_MENU_DISPATCH_ITEM_ACTION: u32 = 0x0017_d1b8;
/// `void* SSXAudioSystem_GetInstance()` and `void SSXAudioSystem_LoadPlaylist(snd, entry)`.
const SSX_AUDIO_GET_INSTANCE: u32 = 0x0028_b180;
const SSX_AUDIO_LOAD_PLAYLIST: u32 = 0x0028_9520;
/// `void ssx_LoadNetGuiElf()` and `void DNASAuth_RunBlocking()`.
const SSX_LOAD_NET_GUI_ELF: u32 = 0x0025_6088;
const DNASAUTH_RUN_BLOCKING: u32 = 0x0025_60b0;
/// `void cCommSystem_Connect(comm, 0)`, `void cCommSystem_Update(comm)` and
/// `void cCommSystem_Disconnect(comm)`.
const COMM_CONNECT: u32 = 0x0025_5f50;
const COMM_UPDATE: u32 = 0x0025_5a20;
const COMM_DISCONNECT: u32 = 0x0025_5fa0;
/// `int EATimer_ServiceCallbacks(0)` and `void THREAD_yieldticks(1)`.
const TIMER_SERVICE_CALLBACKS: u32 = 0x003e_5928;
const THREAD_YIELD_TICKS: u32 = 0x003e_52b0;

// --- Guest data, constants and field offsets. -------------------------------------------------

/// Allocator tags for the two load screens (`D_0045CE48`, `D_0045CE60`).
const TAG_PREFE_LOADSCREEN: u32 = 0x0045_ce48;
const TAG_PREGAME_LOADSCREEN: u32 = 0x0045_ce60;

/// `gp`-relative pointers and words.
const GP_APP: u32 = 0x848;
const GP_GFX: u32 = 0x854;
const GP_COMM: u32 = 0x238;
const GP_COMM_ONLINE: u32 = 0x234;
const GP_SUB_MENU_FLAG: u32 = 0x1f38;

/// `SSXApp` fields.
const APP_F60: u32 = 0x60;
const APP_BE: u32 = 0x78;
const APP_TIME: u32 = 0x80;
const APP_INPUT: u32 = 0xb0;

/// `sLS_B1B0` fields and `sLSSub_B1B0` entry layout (entries at `self + 8`, stride `0x8c`).
const LS_SUB: u32 = 0x04;
const LS_SUB_LOADED: u32 = 0x8c0c;
const LS_BG: u32 = 0x8c10;
const LS_BG_COUNT: u32 = 0x8c14;
const LS_F8C1C: u32 = 0x8c1c;
const LS_F8C20: u32 = 0x8c20;
const LS_F8C24: u32 = 0x8c24;
const LS_F8C28: u32 = 0x8c28;
const LS_F8C2C: u32 = 0x8c2c;
const LS_F8C30: u32 = 0x8c30;
const LS_F8C34: u32 = 0x8c34;
const LS_F8C44: u32 = 0x8c44;
const ENTRY_SIZE: u32 = 0x8c;
const ENTRY_NAME: u32 = 0x08;
const ENTRY_KIND: u32 = 0x88;
const ENTRY_F84: u32 = 0x8c;
const ENTRY_ACTIVE: u32 = 0x90;

/// `cBENewRaceInterface_newRace` (`0x0053_5bc8`) fields.
const NEW_RACE: u32 = 0x0053_5bc8;
const RACE_NUM_AI: u32 = 0x3c;
const RACE_KIND: u32 = 0x40;
const RACE_MODE: u32 = 0x48;
const RACE_QUICK: u32 = 0x49;
const RACE_EVENT: u32 = 0x4a;

/// Network options (`0x0053_4b30`).
const NETWORK_OPT: u32 = 0x0053_4b30;
const NET_OPT_IS_HOST: u32 = 8;

/// `D_00535C11[0]` (menu byte).
const SUB_MENU_BYTE: u32 = 0x0053_5c11;

/// Graphics manager (`D_004A289C`): vtable pointer at `+0x10d8` and its slots 8/9.
const GFX_VTABLE: u32 = 0x10d8;
const GFX_SLOT8: u32 = 0x40;
const GFX_SLOT9: u32 = 0x48;

/// `cCommSystem` state field.
const COMM_STATE: u32 = 0x20;

/// Vtable slot 1 of the `cBENew*Interface` objects: delta at `+8`, method at `+0xc`.
const OBJ_VTABLE: u32 = 0x0c;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

#[inline]
fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

#[inline]
fn rd_i8(c: &mut Cpu, a: u32) -> i32 {
    c.lb(a) as i32
}

/// Signed 32-bit division remainder as the EE `div` leaves it in `hi`: quotient/remainder truncate
/// toward zero, divisor zero leaves the dividend as the remainder, and `MIN / -1` gives 0.
fn srem(n: i32, d: i32) -> i32 {
    if d == 0 {
        n
    } else if n == i32::MIN && d == -1 {
        0
    } else {
        n % d
    }
}

#[inline]
fn entry_field(index: u32, offset: u32) -> u32 {
    offset.wrapping_add(index.wrapping_mul(ENTRY_SIZE))
}

#[inline]
fn app_ptr(c: &mut Cpu, gp: u32) -> u32 {
    rd32(c, gp.wrapping_sub(GP_APP))
}

/// The inlined interface `update` (`vt[1].fn(this + vt[1].delta)`), called by address.
fn update_interface(c: &mut Cpu, obj: u32) -> R<()> {
    let vt = rd32(c, obj.wrapping_add(OBJ_VTABLE));
    let delta = c.lh(vt.wrapping_add(8)) as u32;
    let f = rd32(c, vt.wrapping_add(0xc));
    gcall(c, f, [obj.wrapping_add(delta)])?;
    Ok(())
}

/// Publish the selected item (`D_004A11B8`, race kind, track strings).
fn apply_selection(c: &mut Cpu, this: u32, gp: u32, race: u32) -> R<()> {
    let idx = rd32(c, this.wrapping_add(LS_F8C20));
    let kind = rd32(c, this.wrapping_add(entry_field(idx, ENTRY_KIND)));
    wr32(c, gp.wrapping_sub(GP_SUB_MENU_FLAG), 1);
    wr32(c, NEW_RACE.wrapping_add(RACE_KIND), kind);
    if rd32(c, this.wrapping_add(entry_field(idx, ENTRY_F84))) == 0 {
        wr32(c, gp.wrapping_sub(GP_SUB_MENU_FLAG), 0);
    }
    if kind == 0x16 {
        gcall(
            c,
            BENEW_RACE_SET_TRACK_STRINGS,
            [race, this.wrapping_add(entry_field(idx, ENTRY_NAME))],
        )?;
    }
    Ok(())
}

/// `DebugMenu_DispatchItemAction` and the AI-count clamp that follows it in cases 0/1/2.
fn dispatch_item_action_and_clamp_ai(c: &mut Cpu, this: u32, _gp: u32, race: u32) -> R<()> {
    let num_ai = rd32(c, NEW_RACE.wrapping_add(RACE_NUM_AI)) as i32;
    let quick = rd_i8(c, NEW_RACE.wrapping_add(RACE_QUICK));
    let mode = rd_i8(c, NEW_RACE.wrapping_add(RACE_MODE));
    let event = rd_i8(c, NEW_RACE.wrapping_add(RACE_EVENT));
    let max_ai = gcall(
        c,
        DEBUG_MENU_DISPATCH_ITEM_ACTION,
        [this, quick as u32, mode as u32, event as u32],
    )? as i32;
    if max_ai < num_ai {
        gcall(c, BENEW_RACE_SET_NUM_AI, [race, max_ai as u32])?;
        update_interface(c, race)?;
    }
    Ok(())
}

/// The event setter with its retry loop (`ev = (ev + 1) % 14` until accepted), then the update
/// the old body makes only after a retry.
fn set_event_retrying(c: &mut Cpu, race: u32, mut ev: i32) -> R<()> {
    if gcall(c, BENEW_RACE_SET_EVENT, [race, ev as u32])? == 0 {
        loop {
            ev = srem(ev.wrapping_add(1), 14);
            if gcall(c, BENEW_RACE_SET_EVENT, [race, ev as u32])? != 0 {
                break;
            }
        }
        update_interface(c, race)?;
    }
    Ok(())
}

/// The common tail: refresh the player character id and the menu values from `*app->be`.
fn common_tail(c: &mut Cpu, this: u32, gp: u32) -> R<()> {
    let be = gcall(c, BE_GET_INSTANCE, [])?;
    let player = gcall(c, BE_GET_INTERFACE, [be, 1])?;
    let app = app_ptr(c, gp);
    let be_ptr = rd32(c, app.wrapping_add(APP_BE));
    let value = rd32(c, be_ptr);
    wr32(c, this.wrapping_add(LS_F8C24), value);
    let char_id = gcall(c, BENEW_PLAYER_GET_CHARACTER, [player, 0])?;
    wr32(c, this.wrapping_add(LS_F8C28), char_id);
    Ok(())
}

// --- DebugMenu_Update (0x0017b4e0). ------------------------------------------------------------

/// `void DebugMenu_Update(sLS_B1B0* self)` (0x0017b4e0): the debug menu's per-frame input and
/// selection logic across the fifteen menu pages.
pub fn debug_menu_update(c: &mut Cpu, this: u32) -> R<()> {
    let gp = c.g[GP][0] as u32;

    let app = app_ptr(c, gp);
    let input = rd32(c, app.wrapping_add(APP_INPUT));
    if gcall(c, INPUT_BINDING_EVAL_BOOL, [input, 0x65])? != 0 {
        gcall(c, DEBUG_MENU_START_MULTIPLAYER, [this])?;
        if rd32(c, this.wrapping_add(LS_F8C1C)) == 14 {
            let app = app_ptr(c, gp);
            wr32(c, app.wrapping_add(APP_F60), 1);
            let alloc = gcall(c, MEM_ALLOC_NAMED, [8, TAG_PREFE_LOADSCREEN, 0x100, 0])?;
            let module = gcall(c, PREFE_LOADSCREEN_CTOR, [alloc])?;
            let app = app_ptr(c, gp);
            gcall(c, APP_SET_NEXT_STATE, [app, module])?;
        } else {
            let alloc = gcall(c, MEM_ALLOC_NAMED, [8, TAG_PREGAME_LOADSCREEN, 0x100, 0])?;
            let module = gcall(c, PREGAME_LOADSCREEN_CTOR, [alloc])?;
            let app = app_ptr(c, gp);
            gcall(c, APP_SET_NEXT_STATE, [app, module])?;
        }
    }

    let app = app_ptr(c, gp);
    let input = rd32(c, app.wrapping_add(APP_INPUT));
    gcall(c, INPUT_BINDING_EVAL_FLOAT, [input, 0x3d])?;
    let dir = FpuF32(c.f[0]).to_i32();

    if dir == 0 && rd32(c, this.wrapping_add(LS_F8C30)) == u32::MAX {
        let value = srem(
            (rd32(c, this.wrapping_add(LS_F8C1C)) as i32).wrapping_add(14),
            15,
        );
        wr32(c, this.wrapping_add(LS_F8C1C), value as u32);
        if value == 13 {
            if rd32(c, gp.wrapping_sub(GP_COMM)) == 0 {
                wr32(c, this.wrapping_add(LS_F8C1C), 11);
            } else if (rd32(c, gp.wrapping_sub(GP_COMM_ONLINE)) as i32) <= 0 {
                wr32(c, this.wrapping_add(LS_F8C1C), 12);
            }
        }
        return Ok(());
    }

    if dir == 1 && rd32(c, this.wrapping_add(LS_F8C30)) == u32::MAX {
        let value = srem(
            (rd32(c, this.wrapping_add(LS_F8C1C)) as i32).wrapping_add(1),
            15,
        );
        wr32(c, this.wrapping_add(LS_F8C1C), value as u32);
        if value == 12 && rd32(c, gp.wrapping_sub(GP_COMM)) == 0 {
            wr32(c, this.wrapping_add(LS_F8C1C), 14);
        }
        if rd32(c, this.wrapping_add(LS_F8C1C)) == 13 {
            let comm = rd32(c, gp.wrapping_sub(GP_COMM));
            let online = rd32(c, gp.wrapping_sub(GP_COMM_ONLINE)) as i32;
            if comm == 0 || online <= 0 {
                wr32(c, this.wrapping_add(LS_F8C1C), 14);
            }
        }
        return Ok(());
    }

    let page = rd32(c, this.wrapping_add(LS_F8C1C));
    if page < 15 {
        match page {
            0 => {
                let app = app_ptr(c, gp);
                let be = rd32(c, app.wrapping_add(APP_BE));
                let race = gcall(c, BE_GET_INTERFACE, [be, 0])?;
                let mut quick = rd_i8(c, NEW_RACE.wrapping_add(RACE_QUICK));
                let next_quick = if dir == 3 {
                    srem(quick.wrapping_add(1), 3)
                } else if dir == 2 {
                    srem(quick.wrapping_add(2), 3)
                } else {
                    quick
                };
                if dir == 3 || dir == 2 {
                    quick = next_quick;
                    if quick == 0 {
                        if rd32(c, this.wrapping_add(LS_SUB_LOADED)) != 0 {
                            let mut idx = rd32(c, this.wrapping_add(LS_F8C20));
                            if rd32(c, this.wrapping_add(entry_field(idx, ENTRY_ACTIVE))) == 0 {
                                idx = gcall(
                                    c,
                                    DEBUG_MENU_NEXT_ENABLED_ITEM,
                                    [this.wrapping_add(LS_SUB), idx],
                                )?;
                                wr32(c, this.wrapping_add(LS_F8C20), idx);
                            }
                            let kind = rd32(c, this.wrapping_add(entry_field(idx, ENTRY_KIND)));
                            wr32(c, gp.wrapping_sub(GP_SUB_MENU_FLAG), 1);
                            wr32(c, NEW_RACE.wrapping_add(RACE_KIND), kind);
                        } else {
                            quick = if dir == 3 { 1 } else { 2 };
                        }
                    }
                    gcall(c, DEBUG_MENU_SET_GAME_MODE, [this, quick as u32])?;
                }

                let mut changed = false;
                let mut mode = rd_i8(c, NEW_RACE.wrapping_add(RACE_MODE));
                loop {
                    while gcall(c, BENEW_RACE_SET_GAME_MODE, [race, mode as u32])? == 0 {
                        mode = srem(mode.wrapping_add(1), 7);
                    }
                    let idx = rd32(c, this.wrapping_add(LS_F8C20));
                    if gcall(
                        c,
                        DEBUG_MENU_DISPATCH_ITEM_OP,
                        [this.wrapping_add(LS_SUB), idx, mode as u32],
                    )? == 0
                    {
                        changed = true;
                        let idx = rd32(c, this.wrapping_add(LS_F8C20));
                        let new_idx = gcall(
                            c,
                            DEBUG_MENU_FIND_NEXT_ITEM,
                            [this.wrapping_add(LS_SUB), idx, mode as u32],
                        )?;
                        wr32(c, this.wrapping_add(LS_F8C20), new_idx);
                    }
                    if (rd32(c, this.wrapping_add(LS_F8C20)) as i32) >= 0 {
                        break;
                    }
                }
                if changed {
                    apply_selection(c, this, gp, race)?;
                }
                update_interface(c, race)?;
                let ev = rd_i8(c, NEW_RACE.wrapping_add(RACE_EVENT));
                set_event_retrying(c, race, ev)?;
                dispatch_item_action_and_clamp_ai(c, this, gp, race)?;
            }
            1 => {
                let app = app_ptr(c, gp);
                let be = rd32(c, app.wrapping_add(APP_BE));
                let race = gcall(c, BE_GET_INTERFACE, [be, 0])?;
                let quick = rd_i8(c, NEW_RACE.wrapping_add(RACE_QUICK));
                if quick == 0 {
                    gcall(c, BENEW_RACE_SET_GAME_MODE, [race, 4])?;
                    gcall(c, BENEW_RACE_SET_NUM_AI, [race, 0])?;
                    update_interface(c, race)?;
                } else {
                    let mut mode = rd_i8(c, NEW_RACE.wrapping_add(RACE_MODE));
                    if dir != 2 && dir != 3 {
                        return Ok(());
                    }
                    let mut changed = false;
                    loop {
                        loop {
                            if dir == 3 {
                                mode = srem(mode.wrapping_add(1), 7);
                            } else if dir == 2 {
                                mode = srem(mode.wrapping_add(6), 7);
                            }
                            if gcall(c, BENEW_RACE_SET_GAME_MODE, [race, mode as u32])? != 0 {
                                break;
                            }
                        }
                        let idx = rd32(c, this.wrapping_add(LS_F8C20));
                        if gcall(
                            c,
                            DEBUG_MENU_DISPATCH_ITEM_OP,
                            [this.wrapping_add(LS_SUB), idx, mode as u32],
                        )? == 0
                        {
                            changed = true;
                            let idx = rd32(c, this.wrapping_add(LS_F8C20));
                            let new_idx = gcall(
                                c,
                                DEBUG_MENU_FIND_NEXT_ITEM,
                                [this.wrapping_add(LS_SUB), idx, mode as u32],
                            )?;
                            wr32(c, this.wrapping_add(LS_F8C20), new_idx);
                        }
                        if (rd32(c, this.wrapping_add(LS_F8C20)) as i32) >= 0 {
                            break;
                        }
                    }
                    if changed {
                        apply_selection(c, this, gp, race)?;
                    }
                    update_interface(c, race)?;
                    let ev = rd_i8(c, NEW_RACE.wrapping_add(RACE_EVENT));
                    set_event_retrying(c, race, ev)?;
                    dispatch_item_action_and_clamp_ai(c, this, gp, race)?;
                }
            }
            2 => {
                let app = app_ptr(c, gp);
                let be = rd32(c, app.wrapping_add(APP_BE));
                let race = gcall(c, BE_GET_INTERFACE, [be, 0])?;
                let mut ev = rd_i8(c, NEW_RACE.wrapping_add(RACE_EVENT));
                let quick = rd_i8(c, NEW_RACE.wrapping_add(RACE_QUICK));
                if quick == 0 {
                    gcall(c, BENEW_RACE_SET_GAME_MODE, [race, 4])?;
                    gcall(c, BENEW_RACE_SET_NUM_AI, [race, 0])?;
                } else if dir == 2 || dir == 3 {
                    loop {
                        if dir == 3 {
                            ev = srem(ev.wrapping_add(1), 14);
                        } else if dir == 2 {
                            ev = srem(ev.wrapping_add(13), 14);
                        }
                        if gcall(c, BENEW_RACE_SET_EVENT, [race, ev as u32])? != 0 {
                            break;
                        }
                    }
                }
                update_interface(c, race)?;
                dispatch_item_action_and_clamp_ai(c, this, gp, race)?;
            }
            3 => {
                let app = app_ptr(c, gp);
                let be = rd32(c, app.wrapping_add(APP_BE));
                gcall(c, BE_GET_INTERFACE, [be, 0])?;
                let app = app_ptr(c, gp);
                let be = rd32(c, app.wrapping_add(APP_BE));
                let player = gcall(c, BE_GET_INTERFACE, [be, 1])?;
                let v = gcall(c, BENEW_PLAYER_GET_FIRST_TIME_WC, [player, 0])?;
                if rd_i8(c, SUB_MENU_BYTE) == 0 {
                    if dir != 2 && dir != 3 {
                        return Ok(());
                    }
                    let v = if dir == 3 {
                        1
                    } else if dir == 2 {
                        0
                    } else {
                        v
                    };
                    gcall(c, BENEW_PLAYER_SET_FIRST_TIME_WC, [player, 0, v])?;
                    gcall(c, BENEW_PLAYER_SET_CHAR_PROFILE_FLAG, [player, v, 0, 14])?;
                    update_interface(c, player)?;
                }
            }
            4 => {
                let app = app_ptr(c, gp);
                let be = rd32(c, app.wrapping_add(APP_BE));
                let race = gcall(c, BE_GET_INTERFACE, [be, 0])?;
                if dir != 2 && dir != 3 {
                    return Ok(());
                }
                let quick = rd_i8(c, NEW_RACE.wrapping_add(RACE_QUICK));
                if quick == 0 {
                    if dir == 3 {
                        let idx = rd32(c, this.wrapping_add(LS_F8C20));
                        let new_idx = gcall(
                            c,
                            DEBUG_MENU_NEXT_ENABLED_ITEM,
                            [this.wrapping_add(LS_SUB), idx],
                        )?;
                        wr32(c, this.wrapping_add(LS_F8C20), new_idx);
                    } else if dir == 2 {
                        let idx = rd32(c, this.wrapping_add(LS_F8C20));
                        let new_idx = gcall(
                            c,
                            DEBUG_MENU_PREV_ENABLED_ITEM,
                            [this.wrapping_add(LS_SUB), idx],
                        )?;
                        wr32(c, this.wrapping_add(LS_F8C20), new_idx);
                    }
                } else {
                    let mut mode = rd_i8(c, NEW_RACE.wrapping_add(RACE_MODE));
                    loop {
                        let idx = rd32(c, this.wrapping_add(LS_F8C20));
                        let page_mode = rd_i8(c, NEW_RACE.wrapping_add(RACE_MODE));
                        let new_idx = if dir == 3 {
                            gcall(
                                c,
                                DEBUG_MENU_FIND_NEXT_ITEM,
                                [this.wrapping_add(LS_SUB), idx, page_mode as u32],
                            )?
                        } else {
                            gcall(
                                c,
                                DEBUG_MENU_FIND_PREV_ITEM,
                                [this.wrapping_add(LS_SUB), idx, page_mode as u32],
                            )?
                        };
                        wr32(c, this.wrapping_add(LS_F8C20), new_idx);
                        if (rd32(c, this.wrapping_add(LS_F8C20)) as i32) < 0 {
                            loop {
                                mode = srem(mode.wrapping_add(1), 7);
                                if gcall(c, BENEW_RACE_SET_GAME_MODE, [race, mode as u32])? != 0 {
                                    break;
                                }
                            }
                        }
                        if (rd32(c, this.wrapping_add(LS_F8C20)) as i32) >= 0 {
                            break;
                        }
                    }
                    update_interface(c, race)?;
                }
                apply_selection(c, this, gp, race)?;
                update_interface(c, race)?;
            }
            5 => {
                let be = gcall(c, BE_GET_INSTANCE, [])?;
                let player = gcall(c, BE_GET_INTERFACE, [be, 1])?;
                if dir == 3 {
                    let value = srem(
                        (rd32(c, this.wrapping_add(LS_F8C28)) as i32).wrapping_add(1),
                        10,
                    );
                    wr32(c, this.wrapping_add(LS_F8C28), value as u32);
                } else if dir == 2 {
                    let value = srem(
                        (rd32(c, this.wrapping_add(LS_F8C28)) as i32).wrapping_add(9),
                        10,
                    );
                    wr32(c, this.wrapping_add(LS_F8C28), value as u32);
                }
                let slot = rd32(c, this.wrapping_add(LS_F8C28));
                gcall(c, BENEW_PLAYER_SET_CHARACTER_BY_SLOT, [player, 0, slot])?;
                update_interface(c, player)?;
            }
            6 => {
                if dir == 2 || dir == 3 {
                    let value = if rd32(c, this.wrapping_add(LS_F8C2C)) == 0 {
                        1
                    } else {
                        0
                    };
                    wr32(c, this.wrapping_add(LS_F8C2C), value);
                }
                let be = gcall(c, BE_GET_INSTANCE, [])?;
                let player = gcall(c, BE_GET_INTERFACE, [be, 1])?;
                let map = rd32(c, this.wrapping_add(LS_F8C2C));
                gcall(c, BENEW_PLAYER_SET_CONTROL_MAP, [player, 0, map])?;
                update_interface(c, player)?;
            }
            7 => {
                if dir == 3 || dir == 2 {
                    wr32(c, this.wrapping_add(LS_F8C24), 0);
                }
                let app = app_ptr(c, gp);
                let be_ref = rd32(c, app.wrapping_add(APP_BE));
                let value = rd32(c, this.wrapping_add(LS_F8C24));
                wr32(c, be_ref, value);
            }
            8 => {
                let app = app_ptr(c, gp);
                let be = rd32(c, app.wrapping_add(APP_BE));
                let race = gcall(c, BE_GET_INTERFACE, [be, 0])?;
                let num_ai_initial = rd32(c, NEW_RACE.wrapping_add(RACE_NUM_AI)) as i32;
                let quick = rd_i8(c, NEW_RACE.wrapping_add(RACE_QUICK));
                let mode = rd_i8(c, NEW_RACE.wrapping_add(RACE_MODE));
                let event = rd_i8(c, NEW_RACE.wrapping_add(RACE_EVENT));
                let max_ai = gcall(
                    c,
                    DEBUG_MENU_DISPATCH_ITEM_ACTION,
                    [this, quick as u32, mode as u32, event as u32],
                )? as i32;
                let mut num_ai = if max_ai < num_ai_initial {
                    max_ai
                } else {
                    num_ai_initial
                };
                loop {
                    if dir == 3 {
                        let cur = rd32(c, NEW_RACE.wrapping_add(RACE_NUM_AI)) as i32;
                        num_ai = srem(cur.wrapping_add(1), max_ai.wrapping_add(1));
                    } else if dir == 2 {
                        let cur = rd32(c, NEW_RACE.wrapping_add(RACE_NUM_AI)) as i32;
                        num_ai = srem(cur.wrapping_add(max_ai), max_ai.wrapping_add(1));
                    }
                    if gcall(c, BENEW_RACE_SET_NUM_AI, [race, num_ai as u32])? != 0 {
                        break;
                    }
                    if dir != 2 && dir != 3 {
                        break;
                    }
                }
                update_interface(c, race)?;
            }
            9 => {
                if dir == 3 {
                    let bg_count = rd32(c, this.wrapping_add(LS_BG_COUNT)) as i32;
                    let cur = rd32(c, this.wrapping_add(LS_F8C30)) as i32;
                    let value = srem(cur.wrapping_add(2), bg_count.wrapping_add(1)).wrapping_sub(1);
                    wr32(c, this.wrapping_add(LS_F8C30), value as u32);
                } else if dir == 2 {
                    let bg_count = rd32(c, this.wrapping_add(LS_BG_COUNT)) as i32;
                    let cur = rd32(c, this.wrapping_add(LS_F8C30)) as i32;
                    let value = srem(
                        cur.wrapping_add(bg_count).wrapping_add(1),
                        bg_count.wrapping_add(1),
                    )
                    .wrapping_sub(1);
                    wr32(c, this.wrapping_add(LS_F8C30), value as u32);
                }
                let bg = this.wrapping_add(LS_BG);
                let index = rd32(c, this.wrapping_add(LS_F8C30));
                gcall(c, DEBUG_MENU_SELECT_BACKGROUND, [bg, index])?;
            }
            10 => {
                if dir != 2 && dir != 3 {
                    return Ok(());
                }
                let gfx = rd32(c, gp.wrapping_sub(GP_GFX));
                let vt = rd32(c, gfx.wrapping_add(GFX_VTABLE));
                let delta8 = c.lh(vt.wrapping_add(GFX_SLOT8)) as u32;
                let delta9 = c.lh(vt.wrapping_add(GFX_SLOT9)) as u32;
                let fn9 = rd32(c, vt.wrapping_add(GFX_SLOT9 + 4));
                let this8 = gfx.wrapping_add(delta8);
                let this9 = gfx.wrapping_add(delta9);
                let r = gcall(c, fn9, [this9])?;
                let fn8 = rd32(c, vt.wrapping_add(GFX_SLOT8 + 4));
                gcall(c, fn8, [this8, r ^ 1])?;
            }
            11 => {
                if dir == 3 {
                    let snd = gcall(c, SSX_AUDIO_GET_INSTANCE, [])?;
                    let songs =
                        ssx3_game_base::audio::read_audio(c, snd as u32, |a| a.num_play_lists);
                    let cur = rd32(c, this.wrapping_add(LS_F8C34)) as i32;
                    let value = srem(cur.wrapping_add(1), songs);
                    wr32(c, this.wrapping_add(LS_F8C34), value as u32);
                    let snd = gcall(c, SSX_AUDIO_GET_INSTANCE, [])?;
                    let base = gcall(c, SSX_AUDIO_GET_INSTANCE, [])?;
                    let index = rd32(c, this.wrapping_add(LS_F8C34));
                    let playlist = base.wrapping_add(index.wrapping_mul(0x14).wrapping_add(0x60a4));
                    gcall(c, SSX_AUDIO_LOAD_PLAYLIST, [snd, playlist])?;
                } else if dir == 2 {
                    let songs_base = gcall(c, SSX_AUDIO_GET_INSTANCE, [])?;
                    let songs_a = ssx3_game_base::audio::read_audio(c, songs_base as u32, |a| {
                        a.num_play_lists
                    });
                    let songs_base2 = gcall(c, SSX_AUDIO_GET_INSTANCE, [])?;
                    let songs_b = ssx3_game_base::audio::read_audio(c, songs_base2 as u32, |a| {
                        a.num_play_lists
                    });
                    let cur = rd32(c, this.wrapping_add(LS_F8C34)) as i32;
                    let value = srem(cur.wrapping_add(songs_a).wrapping_sub(1), songs_b);
                    wr32(c, this.wrapping_add(LS_F8C34), value as u32);
                    let snd = gcall(c, SSX_AUDIO_GET_INSTANCE, [])?;
                    let base = gcall(c, SSX_AUDIO_GET_INSTANCE, [])?;
                    let index = rd32(c, this.wrapping_add(LS_F8C34));
                    let playlist = base.wrapping_add(index.wrapping_mul(0x14).wrapping_add(0x60a4));
                    gcall(c, SSX_AUDIO_LOAD_PLAYLIST, [snd, playlist])?;
                }
            }
            12 => {
                if dir == 6 {
                    if rd32(c, this.wrapping_add(LS_F8C44)) == 3 {
                        gcall(c, SSX_LOAD_NET_GUI_ELF, [])?;
                    }
                    if rd32(c, this.wrapping_add(LS_F8C44)) == 4 {
                        gcall(c, DNASAUTH_RUN_BLOCKING, [])?;
                    }
                }
                let comm = rd32(c, gp.wrapping_sub(GP_COMM));
                if comm == 0 {
                    return Ok(());
                }
                let online = rd32(c, gp.wrapping_sub(GP_COMM_ONLINE)) as i32;
                if dir == 3 {
                    let old = rd32(c, this.wrapping_add(LS_F8C44));
                    wr32(c, this.wrapping_add(LS_F8C44), old.wrapping_add(1));
                    if online <= 0 && old < 2 {
                        wr32(c, this.wrapping_add(LS_F8C44), 3);
                    }
                } else if dir == 2 {
                    let old = rd32(c, this.wrapping_add(LS_F8C44));
                    wr32(c, this.wrapping_add(LS_F8C44), old.wrapping_sub(1));
                    if online <= 0 && old.wrapping_sub(2) < 2 {
                        wr32(c, this.wrapping_add(LS_F8C44), 0);
                    }
                }
                let current = rd32(c, this.wrapping_add(LS_F8C44)) as i32;
                if current >= 5 {
                    wr32(c, this.wrapping_add(LS_F8C44), 0);
                }
                let current = rd32(c, this.wrapping_add(LS_F8C44)) as i32;
                if current < 0 {
                    wr32(c, this.wrapping_add(LS_F8C44), 4);
                }
                let app = app_ptr(c, gp);
                let be = rd32(c, app.wrapping_add(APP_BE));
                let net = gcall(c, BE_GET_INTERFACE, [be, 7])?;
                let mode = rd32(c, this.wrapping_add(LS_F8C44));
                let on = if mode == 0 {
                    0
                } else {
                    ((mode as i32) < 3) as u32
                };
                wr32(c, NETWORK_OPT, on);
                let is_host = if mode == 1 { 1 } else { 0 };
                wr32(c, NETWORK_OPT.wrapping_add(NET_OPT_IS_HOST), is_host);
                update_interface(c, net)?;
                let mode = rd32(c, this.wrapping_add(LS_F8C44)) as i32;
                if mode == 0 {
                    let comm = rd32(c, gp.wrapping_sub(GP_COMM));
                    let state = rd32(c, comm.wrapping_add(COMM_STATE));
                    if state != 1 {
                        gcall(c, COMM_DISCONNECT, [comm])?;
                    }
                } else if mode != 3 {
                    let comm = rd32(c, gp.wrapping_sub(GP_COMM));
                    let state = rd32(c, comm.wrapping_add(COMM_STATE));
                    if state == 1 {
                        gcall(c, COMM_CONNECT, [comm, 0])?;
                        let comm = rd32(c, gp.wrapping_sub(GP_COMM));
                        let state = rd32(c, comm.wrapping_add(COMM_STATE));
                        if state == 3 || state == 4 {
                            loop {
                                let comm = rd32(c, gp.wrapping_sub(GP_COMM));
                                gcall(c, COMM_UPDATE, [comm])?;
                                gcall(c, TIMER_SERVICE_CALLBACKS, [0])?;
                                gcall(c, THREAD_YIELD_TICKS, [1])?;
                                let comm = rd32(c, gp.wrapping_sub(GP_COMM));
                                let state = rd32(c, comm.wrapping_add(COMM_STATE));
                                if state != 3 && state != 4 {
                                    break;
                                }
                            }
                        }
                    }
                }
            }
            13 => {
                if rd32(c, gp.wrapping_sub(GP_COMM)) == 0 {
                    return Ok(());
                }
                if (rd32(c, gp.wrapping_sub(GP_COMM_ONLINE)) as i32) <= 0 {
                    return Ok(());
                }
                if dir == 6 {
                    let app = app_ptr(c, gp);
                    let time = rd32(c, app.wrapping_add(APP_TIME));
                    let value = rd32(c, time.wrapping_add(0x10));
                    wr32(c, time.wrapping_add(0x14), value);
                }
            }
            14 => {}
            _ => {}
        }
    }

    if dir == 2 || dir == 3 {
        common_tail(c, this, gp)?;
    }
    Ok(())
}

// --- Register adapter. -------------------------------------------------------------------------

fn a_debug_menu_update(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let this = c.g[A0][0] as u32;
    let r = debug_menu_update(c, this);
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] =
    &[(0x0017_b4e0, a_debug_menu_update, "DebugMenu_Update")];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, put_words};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, T1, T2, T3, V0, V1};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n24/gates.tsv` row `loadscreens`).
    const GATE: u32 = DATA + 0x3560;
    const MAGIC: u32 = 0x5e24_0027;
    const ENTRY: u32 = 0x0017_b4e0;

    /// The private fixture range: `DATA + 0x108_0000 .. DATA + 0x10c_0000`.
    const F: u32 = DATA + 0x108_0000;
    const CFG: u32 = F;

    // CFG words.
    const CFG_BOOL: u32 = 0x00;
    const CFG_FLOAT_BITS: u32 = 0x04;
    const CFG_NEXT_IDX: u32 = 0x08;
    const CFG_OP_RET: u32 = 0x0c;
    const CFG_FIND_NEG: u32 = 0x10;
    const CFG_FIND_IDX: u32 = 0x14;
    const CFG_MODE_FAILS: u32 = 0x18;
    const CFG_EVENT_FAILS: u32 = 0x1c;
    const CFG_MAX_AI: u32 = 0x20;
    const CFG_NUM_AI_FAILS: u32 = 0x24;
    const CFG_WC_FLAG: u32 = 0x28;
    const CFG_CHAR_ID: u32 = 0x2c;
    const CFG_COMM_BUSY: u32 = 0x30;
    const CFG_COMM_UPDATE_LIMIT: u32 = 0x34;
    const CFG_FIND_COUNT: u32 = 0x38;
    const CFG_MODE_COUNT: u32 = 0x3c;
    const CFG_EVENT_COUNT: u32 = 0x40;
    const CFG_NUM_AI_COUNT: u32 = 0x44;
    const CFG_COMM_UPDATE_COUNT: u32 = 0x48;

    // Fixture objects.
    const APP: u32 = F + 0x100;
    const GFX: u32 = F + 0x200;
    const RACE: u32 = F + 0x300;
    const PLAYER: u32 = F + 0x400;
    const NET: u32 = F + 0x500;
    const BE: u32 = F + 0x600;
    const SND: u32 = F + 0x700;
    const ALLOC: u32 = F + 0x800;
    const COMM: u32 = F + 0x900;
    const TIME: u32 = F + 0xa00;
    const INPUT: u32 = F + 0xb00;
    const VT_RACE: u32 = F + 0xc00;
    const VT_PLAYER: u32 = F + 0xe00;
    const VT_NET: u32 = F + 0x1000;
    const VT_GFX: u32 = F + 0x1200;
    const SELF: u32 = F + 0x2000;

    /// The graphics manager's two synthetic vtable targets (`FAKE` is not in the function table).
    const GFX_METHOD8: u32 = fakes::FAKE + 0x100;
    const GFX_METHOD9: u32 = fakes::FAKE + 0x200;
    /// The interface `update` synthetic vtable target.
    const IFACE_UPDATE: u32 = fakes::FAKE + 0x300;

    /// The page dispatch jump table at `0x0045_ce80` (fifteen entries, from SLUS_207.72).
    const PAGE_TABLE: u32 = 0x0045_ce80;
    const PAGES: [u32; 15] = [
        0x0017_b734,
        0x0017_ba30,
        0x0017_bc60,
        0x0017_bd68,
        0x0017_be0c,
        0x0017_c004,
        0x0017_c098,
        0x0017_bfc8,
        0x0017_c104,
        0x0017_c1e4,
        0x0017_c290,
        0x0017_c2d4,
        0x0017_c374,
        0x0017_c554,
        0x0017_c580,
    ];

    fn put(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put8(c: &mut Cpu, a: u32, v: u8) {
        c.bus.write8(a, v);
    }

    fn put16(c: &mut Cpu, a: u32, v: u16) {
        c.bus.write16(a, v);
    }

    /// Gated fake callee: logs through the generated wrapper's `prof::enter` and returns a
    /// fixture answer. With the gate off it falls back to the generated body.
    macro_rules! fake_callee {
        ($name:ident, $shard:ident, $slot:ident, $gen:ident, |$c:ident| $body:block) => {
            fn $name($c: &mut Cpu) {
                if $c.bus.read32(GATE) != MAGIC {
                    return fall_back($c, prev_cell($name), ssx3_ee::$shard::$gen);
                }
                $body
                $c.pc = $c.g[RA][0] as u32;
                for r in [A0, A1, A2, A3, T0, T1, T2, T3, V1] {
                    $c.g[r][0] = 0;
                }
            }
        };
    }

    fn set_v0(c: &mut Cpu, v: u32) {
        c.g[V0][0] = sx(v);
    }

    /// Return 0 for the first `fails` calls, then 1 (bounded loops in the fixture).
    fn counter_fail_then_one(c: &mut Cpu, count_off: u32, fails_off: u32) -> u32 {
        let n = c.bus.read32(CFG + count_off);
        c.bus.write32(CFG + count_off, n + 1);
        if n < c.bus.read32(CFG + fails_off) {
            0
        } else {
            1
        }
    }

    // --- Gated fake callees. -------------------------------------------------------------------

    fake_callee!(
        fake_eval_bool,
        s10,
        OVERRIDE_00320C48,
        f_00320c48__generated,
        |c| {
            let __v = c.bus.read32(CFG + CFG_BOOL);
            set_v0(c, __v);
        }
    );
    fake_callee!(
        fake_start_multiplayer,
        s02,
        OVERRIDE_0017D0A8,
        f_0017d0a8__generated,
        |c| {
            set_v0(c, 0);
        }
    );
    fake_callee!(
        fake_mem_alloc,
        s10,
        OVERRIDE_00317D70,
        f_00317d70__generated,
        |c| {
            set_v0(c, ALLOC);
        }
    );
    fake_callee!(
        fake_prefe_ctor,
        s06,
        OVERRIDE_00232738,
        f_00232738__generated,
        |c| {
            set_v0(c, ALLOC);
        }
    );
    fake_callee!(
        fake_pregame_ctor,
        s06,
        OVERRIDE_00232720,
        f_00232720__generated,
        |c| {
            set_v0(c, ALLOC);
        }
    );
    fake_callee!(
        fake_set_next_state,
        s10,
        OVERRIDE_00316EF8,
        f_00316ef8__generated,
        |c| {
            set_v0(c, 0);
        }
    );
    fake_callee!(
        fake_eval_float,
        s10,
        OVERRIDE_00320BF0,
        f_00320bf0__generated,
        |c| {
            c.f[0] = c.bus.read32(CFG + CFG_FLOAT_BITS);
            set_v0(c, 0);
        }
    );
    fake_callee!(
        fake_get_interface,
        s01,
        OVERRIDE_0014DD58,
        f_0014dd58__generated,
        |c| {
            let kind = c.g[A1][0] as u32;
            let ans = match kind {
                0 => RACE,
                1 => PLAYER,
                7 => NET,
                _ => 0,
            };
            set_v0(c, ans);
        }
    );
    fake_callee!(
        fake_get_instance,
        s01,
        OVERRIDE_0014DC80,
        f_0014dc80__generated,
        |c| {
            set_v0(c, BE);
        }
    );
    fake_callee!(
        fake_set_game_mode,
        s01,
        OVERRIDE_00144DF0,
        f_00144df0__generated,
        |c| {
            let ans = counter_fail_then_one(c, CFG_MODE_COUNT, CFG_MODE_FAILS);
            set_v0(c, ans);
        }
    );
    fake_callee!(
        fake_set_num_ai,
        s01,
        OVERRIDE_00144D98,
        f_00144d98__generated,
        |c| {
            let ans = counter_fail_then_one(c, CFG_NUM_AI_COUNT, CFG_NUM_AI_FAILS);
            set_v0(c, ans);
        }
    );
    fake_callee!(
        fake_set_event,
        s01,
        OVERRIDE_001451E8,
        f_001451e8__generated,
        |c| {
            let ans = counter_fail_then_one(c, CFG_EVENT_COUNT, CFG_EVENT_FAILS);
            set_v0(c, ans);
        }
    );
    fake_callee!(
        fake_set_track_strings,
        s01,
        OVERRIDE_00144B20,
        f_00144b20__generated,
        |c| {
            set_v0(c, 0);
        }
    );
    fake_callee!(
        fake_get_first_time_wc,
        s01,
        OVERRIDE_00145C38,
        f_00145c38__generated,
        |c| {
            let __v = c.bus.read32(CFG + CFG_WC_FLAG);
            set_v0(c, __v);
        }
    );
    fake_callee!(
        fake_set_first_time_wc,
        s01,
        OVERRIDE_00145CB0,
        f_00145cb0__generated,
        |c| {
            set_v0(c, 0);
        }
    );
    fake_callee!(
        fake_set_char_profile_flag,
        s01,
        OVERRIDE_00145DD0,
        f_00145dd0__generated,
        |c| {
            set_v0(c, 0);
        }
    );
    fake_callee!(
        fake_set_character_by_slot,
        s01,
        OVERRIDE_00147448,
        f_00147448__generated,
        |c| {
            set_v0(c, 0);
        }
    );
    fake_callee!(
        fake_get_character,
        s01,
        OVERRIDE_00147488,
        f_00147488__generated,
        |c| {
            let __v = c.bus.read32(CFG + CFG_CHAR_ID);
            set_v0(c, __v);
        }
    );
    fake_callee!(
        fake_set_control_map,
        s01,
        OVERRIDE_00147658,
        f_00147658__generated,
        |c| {
            set_v0(c, 0);
        }
    );
    fake_callee!(
        fake_next_enabled,
        s02,
        OVERRIDE_0017A028,
        f_0017a028__generated,
        |c| {
            let __v = c.bus.read32(CFG + CFG_NEXT_IDX);
            set_v0(c, __v);
        }
    );
    fake_callee!(
        fake_prev_enabled,
        s02,
        OVERRIDE_0017A0B8,
        f_0017a0b8__generated,
        |c| {
            let __v = c.bus.read32(CFG + CFG_NEXT_IDX);
            set_v0(c, __v);
        }
    );
    fake_callee!(
        fake_dispatch_item_op,
        s02,
        OVERRIDE_0017A158,
        f_0017a158__generated,
        |c| {
            let __v = c.bus.read32(CFG + CFG_OP_RET);
            set_v0(c, __v);
        }
    );
    fake_callee!(
        fake_find_next,
        s02,
        OVERRIDE_0017A220,
        f_0017a220__generated,
        |c| {
            let n = c.bus.read32(CFG + CFG_FIND_COUNT);
            c.bus.write32(CFG + CFG_FIND_COUNT, n + 1);
            if n < c.bus.read32(CFG + CFG_FIND_NEG) {
                c.g[V0][0] = sx(u32::MAX);
            } else {
                let __v = c.bus.read32(CFG + CFG_FIND_IDX);
                set_v0(c, __v);
            }
        }
    );
    fake_callee!(
        fake_find_prev,
        s02,
        OVERRIDE_0017A2C8,
        f_0017a2c8__generated,
        |c| {
            let n = c.bus.read32(CFG + CFG_FIND_COUNT);
            c.bus.write32(CFG + CFG_FIND_COUNT, n + 1);
            if n < c.bus.read32(CFG + CFG_FIND_NEG) {
                c.g[V0][0] = sx(u32::MAX);
            } else {
                let __v = c.bus.read32(CFG + CFG_FIND_IDX);
                set_v0(c, __v);
            }
        }
    );
    fake_callee!(
        fake_select_background,
        s02,
        OVERRIDE_0017AC98,
        f_0017ac98__generated,
        |c| {
            set_v0(c, 0);
        }
    );
    fake_callee!(
        fake_debug_set_game_mode,
        s02,
        OVERRIDE_0017D008,
        f_0017d008__generated,
        |c| {
            set_v0(c, 0);
        }
    );
    fake_callee!(
        fake_dispatch_action,
        s02,
        OVERRIDE_0017D1B8,
        f_0017d1b8__generated,
        |c| {
            let __v = c.bus.read32(CFG + CFG_MAX_AI);
            set_v0(c, __v);
        }
    );
    fake_callee!(
        fake_load_playlist,
        s07,
        OVERRIDE_00289520,
        f_00289520__generated,
        |c| {
            set_v0(c, 0);
        }
    );
    fake_callee!(
        fake_audio_get_instance,
        s07,
        OVERRIDE_0028B180,
        f_0028b180__generated,
        |c| {
            set_v0(c, SND);
        }
    );
    fake_callee!(
        fake_load_net_gui,
        s06,
        OVERRIDE_00256088,
        f_00256088__generated,
        |c| {
            set_v0(c, 0);
        }
    );
    fake_callee!(
        fake_dnasauth_run,
        s06,
        OVERRIDE_002560B0,
        f_002560b0__generated,
        |c| {
            set_v0(c, 0);
        }
    );
    fake_callee!(
        fake_comm_connect,
        s06,
        OVERRIDE_00255F50,
        f_00255f50__generated,
        |c| {
            if c.bus.read32(CFG + CFG_COMM_BUSY) != 0 {
                c.bus.write32(COMM + COMM_STATE, 3);
            }
            set_v0(c, 0);
        }
    );
    fake_callee!(
        fake_comm_update,
        s06,
        OVERRIDE_00255A20,
        f_00255a20__generated,
        |c| {
            let n = c.bus.read32(CFG + CFG_COMM_UPDATE_COUNT);
            c.bus.write32(CFG + CFG_COMM_UPDATE_COUNT, n + 1);
            if n + 1 >= c.bus.read32(CFG + CFG_COMM_UPDATE_LIMIT) {
                c.bus.write32(COMM + COMM_STATE, 5);
            }
            set_v0(c, 0);
        }
    );
    fake_callee!(
        fake_comm_disconnect,
        s06,
        OVERRIDE_00255FA0,
        f_00255fa0__generated,
        |c| {
            set_v0(c, 0);
        }
    );
    fake_callee!(
        fake_timer_service,
        s14,
        OVERRIDE_003E5928,
        f_003e5928__generated,
        |c| {
            set_v0(c, 0);
        }
    );
    fake_callee!(
        fake_yield_ticks,
        s14,
        OVERRIDE_003E52B0,
        f_003e52b0__generated,
        |c| {
            set_v0(c, 0);
        }
    );

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            use std::ptr::addr_of_mut;
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00320C48),
                fake_eval_bool,
                prev_cell(fake_eval_bool),
            );
            hook(
                addr_of_mut!(ssx3_ee::s02::OVERRIDE_0017D0A8),
                fake_start_multiplayer,
                prev_cell(fake_start_multiplayer),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317D70),
                fake_mem_alloc,
                prev_cell(fake_mem_alloc),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_00232738),
                fake_prefe_ctor,
                prev_cell(fake_prefe_ctor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_00232720),
                fake_pregame_ctor,
                prev_cell(fake_pregame_ctor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00316EF8),
                fake_set_next_state,
                prev_cell(fake_set_next_state),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00320BF0),
                fake_eval_float,
                prev_cell(fake_eval_float),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_0014DD58),
                fake_get_interface,
                prev_cell(fake_get_interface),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_0014DC80),
                fake_get_instance,
                prev_cell(fake_get_instance),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_00144DF0),
                fake_set_game_mode,
                prev_cell(fake_set_game_mode),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_00144D98),
                fake_set_num_ai,
                prev_cell(fake_set_num_ai),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_001451E8),
                fake_set_event,
                prev_cell(fake_set_event),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_00144B20),
                fake_set_track_strings,
                prev_cell(fake_set_track_strings),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_00145C38),
                fake_get_first_time_wc,
                prev_cell(fake_get_first_time_wc),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_00145CB0),
                fake_set_first_time_wc,
                prev_cell(fake_set_first_time_wc),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_00145DD0),
                fake_set_char_profile_flag,
                prev_cell(fake_set_char_profile_flag),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_00147448),
                fake_set_character_by_slot,
                prev_cell(fake_set_character_by_slot),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_00147488),
                fake_get_character,
                prev_cell(fake_get_character),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_00147658),
                fake_set_control_map,
                prev_cell(fake_set_control_map),
            );
            hook(
                addr_of_mut!(ssx3_ee::s02::OVERRIDE_0017A028),
                fake_next_enabled,
                prev_cell(fake_next_enabled),
            );
            hook(
                addr_of_mut!(ssx3_ee::s02::OVERRIDE_0017A0B8),
                fake_prev_enabled,
                prev_cell(fake_prev_enabled),
            );
            hook(
                addr_of_mut!(ssx3_ee::s02::OVERRIDE_0017A158),
                fake_dispatch_item_op,
                prev_cell(fake_dispatch_item_op),
            );
            hook(
                addr_of_mut!(ssx3_ee::s02::OVERRIDE_0017A220),
                fake_find_next,
                prev_cell(fake_find_next),
            );
            hook(
                addr_of_mut!(ssx3_ee::s02::OVERRIDE_0017A2C8),
                fake_find_prev,
                prev_cell(fake_find_prev),
            );
            hook(
                addr_of_mut!(ssx3_ee::s02::OVERRIDE_0017AC98),
                fake_select_background,
                prev_cell(fake_select_background),
            );
            hook(
                addr_of_mut!(ssx3_ee::s02::OVERRIDE_0017D008),
                fake_debug_set_game_mode,
                prev_cell(fake_debug_set_game_mode),
            );
            hook(
                addr_of_mut!(ssx3_ee::s02::OVERRIDE_0017D1B8),
                fake_dispatch_action,
                prev_cell(fake_dispatch_action),
            );
            hook(
                addr_of_mut!(ssx3_ee::s07::OVERRIDE_00289520),
                fake_load_playlist,
                prev_cell(fake_load_playlist),
            );
            hook(
                addr_of_mut!(ssx3_ee::s07::OVERRIDE_0028B180),
                fake_audio_get_instance,
                prev_cell(fake_audio_get_instance),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_00256088),
                fake_load_net_gui,
                prev_cell(fake_load_net_gui),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_002560B0),
                fake_dnasauth_run,
                prev_cell(fake_dnasauth_run),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_00255F50),
                fake_comm_connect,
                prev_cell(fake_comm_connect),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_00255A20),
                fake_comm_update,
                prev_cell(fake_comm_update),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_00255FA0),
                fake_comm_disconnect,
                prev_cell(fake_comm_disconnect),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003E5928),
                fake_timer_service,
                prev_cell(fake_timer_service),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003E52B0),
                fake_yield_ticks,
                prev_cell(fake_yield_ticks),
            );
        });
        c.bus.write32(GATE, MAGIC);
    }

    fn float_bits(dir_choice: u32) -> u32 {
        match dir_choice {
            0 => 0.0f32.to_bits(),
            1 => 1.0f32.to_bits(),
            2 => 2.0f32.to_bits(),
            3 => 3.0f32.to_bits(),
            4 => 6.0f32.to_bits(),
            _ => (-1.0f32).to_bits(),
        }
    }

    fn setup(c: &mut Cpu, seed: u32) {
        let _ = fakes::machine(c, seed, MAGIC as u64 ^ ENTRY as u64, 0);
        c.pc = ENTRY;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));

        // Jump table and globals.
        put_words(c, PAGE_TABLE, &PAGES);
        put(c, GAME_GP.wrapping_sub(0x848), APP);
        put(c, GAME_GP.wrapping_sub(0x854), GFX);
        put(c, GAME_GP.wrapping_sub(0x1f38), 0x5a5a_5a5a);

        let idx = seed % 16;
        let q = seed / 16;
        let dir_choice = q % 6;
        let u = q / 6;
        let bool_on = (u & 1) != 0;
        let comm_present = ((u >> 1) & 1) != 0;
        let online_positive = ((u >> 2) & 1) != 0;
        let f8c30_minus1 = (u >= 8) || (seed % 7 == 0);

        // CFG controls.
        put(c, CFG + CFG_BOOL, bool_on as u32);
        put(c, CFG + CFG_FLOAT_BITS, float_bits(dir_choice));
        put(c, CFG + CFG_NEXT_IDX, (q / 2 + idx) % 16);
        put(c, CFG + CFG_OP_RET, ((q / 2) & 1) as u32);
        put(c, CFG + CFG_FIND_NEG, (seed % 3) as u32);
        put(c, CFG + CFG_FIND_IDX, (seed / 5) % 16);
        put(c, CFG + CFG_MODE_FAILS, ((seed / 7) % 3) as u32);
        put(c, CFG + CFG_EVENT_FAILS, ((seed / 11) % 3) as u32);
        put(c, CFG + CFG_MAX_AI, ((q / 3) % 4) as u32);
        put(c, CFG + CFG_NUM_AI_FAILS, ((seed / 13) % 3) as u32);
        put(c, CFG + CFG_WC_FLAG, ((seed >> 3) & 1) as u32);
        put(c, CFG + CFG_CHAR_ID, (seed % 10) as u32);
        put(c, CFG + CFG_COMM_BUSY, ((q / 2) & 1) as u32);
        put(c, CFG + CFG_COMM_UPDATE_LIMIT, 1 + (q % 2));
        put(c, CFG + CFG_FIND_COUNT, 0);
        put(c, CFG + CFG_MODE_COUNT, 0);
        put(c, CFG + CFG_EVENT_COUNT, 0);
        put(c, CFG + CFG_NUM_AI_COUNT, 0);
        put(c, CFG + CFG_COMM_UPDATE_COUNT, 0);

        // App, graphics, audio and comm objects.
        put(c, APP + APP_BE, BE);
        put(c, APP + APP_INPUT, INPUT);
        put(c, APP + APP_TIME, TIME);
        put(c, APP + APP_F60, 0);
        put(c, BE, 0x1357_9bdf);
        put(c, GFX + GFX_VTABLE, VT_GFX);
        put16(c, VT_GFX + GFX_SLOT8, 0x0040u16);
        put(c, VT_GFX + GFX_SLOT8 + 4, GFX_METHOD8);
        put16(c, VT_GFX + GFX_SLOT9, 0xfffcu16);
        put(c, VT_GFX + GFX_SLOT9 + 4, GFX_METHOD9);
        put(c, TIME + 0x10, 0x3e80_0000 ^ seed);
        put(c, TIME + 0x14, 0xdead_beef);
        put(c, SND + 0x6234, ((q + q / 11 + idx) % 6) as u32);
        put(
            c,
            COMM + COMM_STATE,
            if comm_present {
                match (seed / 3) % 3 {
                    0 => 1,
                    1 => 2,
                    _ => 5,
                }
            } else {
                0
            },
        );
        put(
            c,
            GAME_GP.wrapping_sub(0x238),
            if comm_present { COMM } else { 0 },
        );
        put(
            c,
            GAME_GP.wrapping_sub(0x234),
            if online_positive {
                1
            } else if (seed & 1) == 0 {
                0
            } else {
                (-1i32) as u32
            },
        );

        // Interfaces and their update vtables.
        for vt in [VT_RACE, VT_PLAYER, VT_NET] {
            let delta = match seed % 4 {
                0 => 0i16,
                1 => 4,
                2 => -4,
                _ => 0x7ffci16,
            };
            put16(c, vt + 8, delta as u16);
            put(c, vt + 0xc, IFACE_UPDATE);
        }
        put(c, RACE + OBJ_VTABLE, VT_RACE);
        put(c, PLAYER + OBJ_VTABLE, VT_PLAYER);
        put(c, NET + OBJ_VTABLE, VT_NET);

        // Race settings.
        put(c, NEW_RACE + RACE_NUM_AI, ((q / 2 + idx) % 5) as u32);
        put(c, NEW_RACE + RACE_KIND, 0x10 + (seed % 8));
        put8(
            c,
            NEW_RACE + RACE_MODE,
            [0u8, 1, 5, 6, 13, 0xff][dir_choice as usize],
        );
        put8(
            c,
            NEW_RACE + RACE_QUICK,
            [0u8, 1, 2, 0xff][((q / 2) % 4) as usize],
        );
        put8(
            c,
            NEW_RACE + RACE_EVENT,
            [0u8, 12, 13, 27, 0xff][(seed as usize / 5) % 5],
        );
        put(c, NETWORK_OPT, 0x5555_5555);
        put(c, NETWORK_OPT + NET_OPT_IS_HOST, 0xaaaa_aaaa);
        put8(c, SUB_MENU_BYTE, if q % 2 == 0 { 0 } else { 0x80 });

        // Menu object: page, sub-menu entries, flags.
        put(c, SELF + LS_F8C1C, idx);
        put(c, SELF + LS_F8C20, (q + idx) % 16);
        put(c, SELF + LS_F8C24, 0x1111_1111 ^ seed);
        put(c, SELF + LS_F8C28, (seed / 3) % 10);
        put(c, SELF + LS_F8C2C, (q & 1) as u32);
        put(
            c,
            SELF + LS_F8C30,
            if f8c30_minus1 {
                u32::MAX
            } else {
                (seed / 2) % 3
            },
        );
        put(c, SELF + LS_F8C34, (seed / 5) % 5);
        put(
            c,
            SELF + LS_F8C44,
            [0u32, 1, 2, 3, 4, 5, 0xffff_ffff][((q + idx / 2) % 7) as usize],
        );
        put(c, SELF + LS_SUB_LOADED, ((q / 4) & 1) as u32);
        put(
            c,
            SELF + LS_BG_COUNT,
            [0u32, 1, 2, 3, 0xffff_ffff][(q % 5) as usize],
        );
        for i in 0..16u32 {
            put(
                c,
                SELF.wrapping_add(entry_field(i, ENTRY_KIND)),
                if ((q + i) % 3) == 0 { 0x16 } else { 0x11 },
            );
            put(
                c,
                SELF.wrapping_add(entry_field(i, ENTRY_F84)),
                ((q / 2 + i) % 2) as u32,
            );
            put(
                c,
                SELF.wrapping_add(entry_field(i, ENTRY_ACTIVE)),
                ((q / 8 + i) % 2) as u32,
            );
        }
        c.g[A0][0] = SELF as u64;
        arm(c);
    }

    fn old(c: &mut Cpu) {
        ssx3_ee::s02::f_0017b4e0__generated(c);
    }

    fn typed(c: &mut Cpu) {
        a_debug_menu_update(c);
    }

    /// The boundary test over 1024 fixtures:
    /// - prologue input bool true/false; `f8C1C == 14` (FE load-screen path, sets app+0x60) vs
    ///   other (pre-game path); alloc and ctor/next-state calls;
    /// - direction float 0, 1, 2, 3, 6, other; early page wrap paths for dir 0/1 with
    ///   `f8C30 == -1`, comm absent/present, online <= 0/> 0, and page 12/13 adjustments;
    /// - every dispatch page 0..14 and the out-of-range page 15 (default);
    /// - page 0/1 quick changes for dir 3 and 2, sub-menu loaded/empty, active/inactive entries,
    ///   NextEnabledItem, mode retry loop (0..2 failures then success), DispatchItemOp changed /
    ///   unchanged, FindNextItem negative-then-valid outer loop, track strings for kind 0x16,
    ///   update vtable call, event retry loop, and DispatchItemAction maxAI clamp;
    /// - page 2 quick 0 fast path and quick != 0 event retry for dir 2/3;
    /// - page 3 first GetInterface discard, player fetch, wc flag, sub-menu byte zero/nonzero,
    ///   v overwrite for dir 2/3, profile calls;
    /// - page 4 quick 0 Next/Prev and quick != 0 FindNext/Prev outer/inner loops;
    /// - page 5/6 slot/control-map changes, page 7 `*be` store for dir 2/3 and other;
    /// - page 8 AI count clamp, `(numAI + 1/numAI+maxAI) % (maxAI+1)` and SetNumberAI retry;
    /// - page 9 background count wrap and select; page 10 two graphics vtable calls (fn9 then
    ///   fn8 with inverted result); page 11 both song-index directions and repeated
    ///   GetInstance/LoadPlaylist calls (including one zero song count);
    /// - page 12 net GUI/DNASAuth dir 6, online mode transitions and wrap, network option
    ///   writes, comm connect/update/yield loop (1-2 rounds) and disconnect, plus comm absent;
    /// - page 13 comm/online early returns and `f80->f14 = f80->f10`;
    /// - common tail for dir 2/3 on pages that break.
    ///
    /// Not reached: callee unwinds (the fixture fakes always return normally), event
    /// back-edge unwinding delivery (no event is ever due), and the old body's mid-function
    /// resume path (entry is always the function start).
    #[test]
    fn debug_menu_update_boundary() {
        fakes::boundary(old, typed, 1024, &|c, seed| setup(c, seed));
    }
}
