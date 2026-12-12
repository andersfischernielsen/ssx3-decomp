//! `src/fe/debugfe.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::abi;
use crate::abi::r32;

use crate::call::call_ptr;
use crate::call::guest;
use crate::call::sp;
use crate::call::Callee;
use crate::call::Flow;
use crate::call::Frame;
use crate::call::Unwound;
use crate::events::back_edge_unwinds;
use crate::events::deliver_event_here;
use crate::events::event_due;
pub(crate) use crate::game::ai::computer::lh_2 as lh;



















pub(crate) use crate::game::fe::fepopup::at as at_4;
pub(crate) use crate::game::fe::fepopup::ld;
pub(crate) use crate::game::fe::fepopup::lw_9 as lw_4;

pub(crate) use crate::game::fe::fepopup::sw_4 as sw_3;



pub(crate) use crate::game::fe::ovstatepause::p;



pub(crate) use crate::game::wscript::wscriptman::gp;
use crate::guest::Addr;
use ssx3_ee as ee;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::call_indirect;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[
    (
        0x0017_d0a8,
        oc817_debug_menu_start_multiplayer,
        "DebugMenu_StartMultiplayer",
    ),
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    (
        0x0017_fad0,
        debug_menu_module_shutdown,
        "DebugMenuModule_Shutdown",
    ),
    (0x0017_fb98, debug_menu_module_v06, "DebugMenuModule_v06"),
    (
        0x0017_fbf0,
        debug_menu_module_render,
        "DebugMenuModule_Render",
    ),
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    (0x0017_c5f8, debug_menu_render, "DebugMenu_Render"),
    
    
    
    (
        0x0017_db18,
        lobby_menu_update_state,
        "LobbyMenu_UpdateState",
    ),
    (
        0x0017_de70,
        lobby_menu_start_net_race,
        "LobbyMenu_StartNetRace",
    ),
    (0x0017_e5c8, lobby_menu_render, "LobbyMenu_Render"),
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    (
        0x0017_fe34,
        feui_input_direction_tail_73,
        "FEUIInput_IsDirection_tail73",
    ),
    (
        0x0017_fe3c,
        feui_input_direction_tail_74,
        "FEUIInput_IsDirection_tail74",
    ),
    (
        0x0017_fe44,
        feui_input_direction_tail_75,
        "FEUIInput_IsDirection_tail75",
    ),
    
    
    
    
];

// ---------------------------------------------------------------------------
// Callees (direct calls, same shard or cross-shard through the table).

pub(crate) mod callee {



    pub(crate) use crate::game::fe::fepopup::callee::C0017F500;



    pub(crate) use crate::game::wscript::wscriptman::callee::APP_MODULE_UPDATE_FADE;

    pub(crate) use crate::game::wscript::wscriptman::callee::DEBUG_MENU_MODULE_UPDATE_CURSOR_TRAIL;


    pub(crate) use crate::game::fe::feasyncfile::callee::EA_MEM_ALLOC_NAMED;












}

/// Cross-shard direct calls the generator emitted as `call_indirect`.
pub(crate) mod addr {



}

/// Cross-shard direct calls the generator emitted as `call_indirect`.
pub(crate) mod table {



}




// ---------------------------------------------------------------------------
// Lobby menu.


/// `void DebugMenuModule_v06(DebugMenuModule* self)` (0x17fb98): poll the
/// debug menu's child module (when no world is up) and update the cursor
/// trail.
pub fn debug_menu_module_v06(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 9;
        let frame = Frame::open(c, 0x20);
        frame.save(c, S0, 0x10);
        frame.save_ra(c, 0);
        let this = r32(c, A0);
        c.g[S0][0] = c.g[A0][0];
        callee::APP_MODULE_UPDATE_FADE.call(c, 0x0017_fbac)?;
        c.g[V0][0] = Addr(gp(c, -0x848)).lw(c);
        c.g[V1][0] = Addr(r32(c, V0)).off(4).lw(c);
        if c.g[V1][0] == 0 {
            c.cycles += 6;
            c.g[A1][0] = Addr(p(this, 0x14)).lw(c);
            c.g[V0][0] = Addr(r32(c, A1)).lw(c);
            c.g[A0][0] = Addr(r32(c, V0)).off(0x10).lh(c);
            c.g[V1][0] = Addr(r32(c, V0)).off(0x14).lw(c);
            let target = r32(c, V1);
            c.g[A0][0] = sx(r32(c, A1).wrapping_add(r32(c, A0)));
            call_ptr(c, target, 0x0017_fbd4)?;
        }
        c.cycles += 6;
        c.g[A0][0] = sx(this.wrapping_add(0x24));
        callee::DEBUG_MENU_MODULE_UPDATE_CURSOR_TRAIL.call(c, 0x0017_fbdc)?;
        frame.restore(c, S0, 0x10);
        frame.restore_ra(c, 0);
        frame.close(c);
        Ok(())
    })
}



// ---------------------------------------------------------------------------
// Front-end input (fe/feuiinput.cpp).



// ---------------------------------------------------------------------------
// Small helpers.

/// `reg + off` (32-bit address arithmetic).
#[inline(always)]
pub(crate) fn at(c: &Cpu, r: usize, off: u32) -> u32 {
    (c.g[r][0] as u32).wrapping_add(off)
}

/// The low 32 bits of a register.
#[inline(always)]
pub(crate) fn r32_2(c: &Cpu, r: usize) -> u32 {
    c.g[r][0] as u32
}

// ---------------------------------------------------------------------------
// Menus.










// ---------------------------------------------------------------------------
// Lobby menu.



// ---------------------------------------------------------------------------
// Front-end menus and screens.





/// `DebugMenuModule_Shutdown(this)` (0x17fad0): release the two debug
/// objects, clear the world's two debug counters and the font handle, and
/// stop the two debug sounds.
pub fn debug_menu_module_shutdown(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 8;
        let this = abi::arg(c, 0);
        let frame = Frame::open(c, 0x40);
        frame.save(c, 18, 0x10);
        frame.save(c, 16, 0x30);
        c.g[S2][0] = abi::arg64(c, 0);
        frame.save(c, 17, 0x20);
        c.g[S0][0] = sx(this.wrapping_add(0xc));
        frame.save_ra(c, 0);
        c.g[S1][0] = 1;

        loop {
            c.cycles += 3;
            c.g[A2][0] = Addr(c.g[S0][0] as u32).lw(c);
            let absent = c.g[A2][0] == 0;
            c.g[A1][0] = 3;
            if !absent {
                c.cycles += 5;
                c.g[V0][0] = Addr(c.g[A2][0] as u32).lw(c);
                c.g[A0][0] = Addr(c.g[V0][0] as u32).off(8).lh(c);
                c.g[V1][0] = Addr(c.g[V0][0] as u32).off(0xc).lw(c);
                let target = c.g[V1][0] as u32;
                c.g[A0][0] = sx((c.g[A2][0] as u32).wrapping_add(c.g[A0][0] as u32));
                call_ptr(c, target, 0x0017_fb10)?;
            }
            c.cycles += 3;
            c.g[S1][0] = sx((c.g[S1][0] as u32).wrapping_sub(1));
            let more = (c.g[S1][0] as i64) >= 0;
            c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(4));
            if !more {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, 0x0017_faf0);
            }
        }

        c.cycles += 6;
        c.g[V0][0] = Addr(gp(c, -0x848)).lw(c);
        Addr(c.g[V0][0] as u32).off(0x80).sw(c, 0);
        Addr(c.g[V0][0] as u32).off(0x7c).sw(c, 0);

        c.g[A1][0] = Addr(this).off(0x20).lw(c);
        let no_sound20 = (c.g[A1][0] as i64) < 0;
        c.g[A2][0] = Addr(gp(c, -0x854)).lw(c);
        if !no_sound20 {
            c.cycles += 5;
            c.g[V0][0] = Addr(c.g[A2][0] as u32).off(0x10d8).lw(c);
            c.g[A0][0] = Addr(c.g[V0][0] as u32).off(0x190).lh(c);
            c.g[V1][0] = Addr(c.g[V0][0] as u32).off(0x194).lw(c);
            let target = c.g[V1][0] as u32;
            c.g[A0][0] = sx((c.g[A2][0] as u32).wrapping_add(c.g[A0][0] as u32));
            call_ptr(c, target, 0x0017_fb48)?;
        }

        c.cycles += 3;
        c.g[A1][0] = Addr(this).off(0x1c).lw(c);
        let no_sound1c = (c.g[A1][0] as i64) < 0;
        c.g[A2][0] = Addr(gp(c, -0x854)).lw(c);
        if !no_sound1c {
            c.cycles += 5;
            c.g[V0][0] = Addr(c.g[A2][0] as u32).off(0x10d8).lw(c);
            c.g[A0][0] = Addr(c.g[V0][0] as u32).off(0x190).lh(c);
            c.g[V1][0] = Addr(c.g[V0][0] as u32).off(0x194).lw(c);
            let target = c.g[V1][0] as u32;
            c.g[A0][0] = sx((c.g[A2][0] as u32).wrapping_add(c.g[A0][0] as u32));
            call_ptr(c, target, 0x0017_fb68)?;
        }

        c.cycles += 3;
        c.g[A0][0] = Addr(this).off(0x18).lw(c);
        let no_font = c.g[A0][0] == 0;
        c.lq(16, frame.at(c, 0x30));
        if !no_font {
            c.cycles += 3;
            c.g[A1][0] = 3;
            call_ptr(c, 0x0039_16c0, 0x0017_fb7c)?;
            c.lq(16, frame.at(c, 0x30));
        }

        c.cycles += 5;
        frame.restore(c, 17, 0x20);
        frame.restore(c, 18, 0x10);
        frame.restore_ra(c, 0);
        frame.close(c);
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// Front-end screens.

// ---------------------------------------------------------------------------
// Lobby.



/// `int func_0017FBF0(void* self)` (0x17fbf0): render one debug-menu frame.
/// When the module render hook (render-settings slot 17) accepts, reset the
/// cursor trail, set up the 2D view, call the module's own draw and render
/// fade, then let the menu at_4 `self+0x14` draw itself.
pub fn debug_menu_module_render(c: &mut Cpu) {
    let frame = Frame::open(c, 0x50);
    'b_17fdd4: {
        c.cycles += 14;
        c.g[A1][0] = lw_4(c, r32(c, GP).wrapping_sub(0x854));
        frame.save(c, S0, 0x30);
        frame.save_ra(c, 0x20);
        c.g[S0][0] = c.g[A0][0];
        c.swc1(21, at_4(c, SP, 0x48));
        c.swc1(20, at_4(c, SP, 0x40));
        c.g[V1][0] = lw_4(c, at_4(c, A1, 0x10d8));
        c.g[A0][0] = lh(c, at_4(c, V1, 0x88));
        c.g[V0][0] = lw_4(c, at_4(c, V1, 0x8c));
        let t = c.g[V0][0] as u32;
        c.g[RA][0] = sx(0x0017fc20);
        c.g[A0][0] = sx(r32(c, A1).wrapping_add(r32(c, A0)));
        if call_ptr(c, t, 0x0017fc20).is_err() {
            return;
        }
        let t = c.g[V0][0] == 0u64;
        c.g[V0][0] = 0u64;
        if t {
            break 'b_17fdd4;
        } else {
            'b_17fdbc: {
                c.cycles += 4;
                c.g[RA][0] = sx(0x0017fc30);
                c.g[A0][0] = c.g[S0][0];
                if call_ptr(c, 0x00231d60, 0x0017fc30).is_err() {
                    return;
                }
                if c.g[V0][0] != 0u64 {
                    c.g[A1][0] = lw_4(c, r32(c, GP).wrapping_sub(0x854));
                    break 'b_17fdbc;
                } else {
                    c.cycles += 97;
                    c.g[V0][0] = lw_4(c, r32(c, GP).wrapping_sub(0x854));
                    c.g[AT][0] = 0x3f800000;
                    c.mtc1(1, 21);
                    c.g[V1][0] = lw_4(c, at_4(c, V0, 0x10d8));
                    c.g[A0][0] = lh(c, at_4(c, V1, 0x78));
                    sw_3(c, at_4(c, SP, 0x14), 0u64);
                    c.swc1(21, at_4(c, SP, 0x10));
                    c.g[A0][0] = sx(r32(c, V0).wrapping_add(r32(c, A0)));
                    c.lwc1(20, at_4(c, SP, 0x14));
                    sw_3(c, at_4(c, SP, 0x18), 0u64);
                    sw_3(c, at_4(c, SP, 0x1c), 0u64);
                    c.swc1(20, r32(c, SP));
                    c.swc1(20, at_4(c, SP, 0x4));
                    c.swc1(20, at_4(c, SP, 0x8));
                    c.g[V0][0] = lw_4(c, at_4(c, V1, 0x7c));
                    let t = c.g[V0][0] as u32;
                    c.g[RA][0] = sx(0x0017fc7c);
                    c.g[A1][0] = c.g[SP][0];
                    if call_ptr(c, t, 0x0017fc7c).is_err() {
                        return;
                    }
                    c.g[A3][0] = lw_4(c, r32(c, GP).wrapping_sub(0x854));
                    c.mov_s(12, 20);
                    c.g[AT][0] = 0x44200000;
                    c.mtc1(1, 14);
                    c.g[A2][0] = 0u64;
                    c.g[V0][0] = lw_4(c, at_4(c, A3, 0x10d8));
                    c.mov_s(17, 21);
                    c.g[AT][0] = 0x43f00000;
                    c.mtc1(1, 15);
                    c.mov_s(13, 12);
                    c.g[A0][0] = lh(c, at_4(c, V0, 0xd0));
                    c.g[A1][0] = 0u64;
                    c.g[AT][0] = 0xffffffffbf800000;
                    c.mtc1(1, 16);
                    c.g[V1][0] = lw_4(c, at_4(c, V0, 0xd4));
                    let t = c.g[V1][0] as u32;
                    c.g[RA][0] = sx(0x0017fcc0);
                    c.g[A0][0] = sx(r32(c, A3).wrapping_add(r32(c, A0)));
                    if call_ptr(c, t, 0x0017fcc0).is_err() {
                        return;
                    }
                    c.g[A2][0] = lw_4(c, r32(c, GP).wrapping_sub(0x854));
                    c.g[A1][0] = 0x500000;
                    c.g[A1][0] = sx(r32(c, A1).wrapping_sub(0xe60));
                    c.g[V0][0] = lw_4(c, at_4(c, A2, 0x10d8));
                    c.g[A0][0] = lh(c, at_4(c, V0, 0x110));
                    c.g[V1][0] = lw_4(c, at_4(c, V0, 0x114));
                    let t = c.g[V1][0] as u32;
                    c.g[RA][0] = sx(0x0017fce0);
                    c.g[A0][0] = sx(r32(c, A2).wrapping_add(r32(c, A0)));
                    if call_ptr(c, t, 0x0017fce0).is_err() {
                        return;
                    }
                    c.g[A3][0] = lw_4(c, r32(c, GP).wrapping_sub(0x854));
                    c.g[V1][0] = 0xfffffffffe7f0000;
                    c.g[V1][0] = c.g[V1][0] | 0xffff;
                    c.g[T1][0] = 0x1000000;
                    c.g[A0][0] = lw_4(c, at_4(c, A3, 0xe84));
                    c.g[A1][0] = 0xffffffffffcf0000;
                    c.g[A1][0] = c.g[A1][0] | 0xffff;
                    c.g[T2][0] = 0x300000;
                    c.g[V0][0] = lw_4(c, at_4(c, A0, 0x4));
                    c.g[A2][0] = 0xfffffffffff00000;
                    c.g[A2][0] = c.g[A2][0] | 0xfff;
                    c.g[T3][0] = 0xffffffffffffff83;
                    c.g[V0][0] = c.g[V0][0] & c.g[V1][0];
                    c.g[T0][0] = 0xffffffffffbf0000;
                    c.g[V0][0] = c.g[V0][0] | c.g[T1][0];
                    c.g[T0][0] = c.g[T0][0] | 0xffff;
                    sw_3(c, at_4(c, A0, 0x4), c.g[V0][0]);
                    c.g[T1][0] = 0x400000;
                    c.g[A0][0] = sx(at_4(c, S0, 0x24));
                    c.g[V1][0] = lw_4(c, at_4(c, A3, 0xe84));
                    c.g[V0][0] = lw_4(c, at_4(c, V1, 0x4));
                    c.g[V0][0] = c.g[V0][0] & c.g[A1][0];
                    c.g[V0][0] = c.g[V0][0] | c.g[T2][0];
                    sw_3(c, at_4(c, V1, 0x4), c.g[V0][0]);
                    c.g[A1][0] = lw_4(c, at_4(c, A3, 0xe84));
                    c.g[V0][0] = lw_4(c, at_4(c, A1, 0x4));
                    c.g[V0][0] = c.g[V0][0] & c.g[A2][0];
                    c.g[V0][0] = c.g[V0][0] | 0xd000;
                    sw_3(c, at_4(c, A1, 0x4), c.g[V0][0]);
                    c.g[V1][0] = lw_4(c, at_4(c, A3, 0xe84));
                    c.g[V0][0] = lw_4(c, at_4(c, V1, 0x4));
                    c.g[V0][0] = c.g[V0][0] & c.g[T3][0];
                    c.g[V0][0] = c.g[V0][0] | 0x14;
                    sw_3(c, at_4(c, V1, 0x4), c.g[V0][0]);
                    c.g[A1][0] = lw_4(c, at_4(c, A3, 0xe84));
                    c.g[V0][0] = lw_4(c, at_4(c, A1, 0x4));
                    c.g[V0][0] = c.g[V0][0] & c.g[T0][0];
                    c.g[V0][0] = c.g[V0][0] | c.g[T1][0];
                    sw_3(c, at_4(c, A1, 0x4), c.g[V0][0]);
                    c.g[RA][0] = sx(0x0017fd84);
                    c.g[A1][0] = lw_4(c, at_4(c, S0, 0x1c));
                    if callee::C0017F500.call(c, 0x0017fd84).is_err() {
                        return;
                    }
                    c.g[V1][0] = lw_4(c, r32(c, GP).wrapping_sub(0x854));
                    c.g[A1][0] = 0xfffffffffffffc1f;
                    c.g[A0][0] = lw_4(c, at_4(c, V1, 0xe84));
                    c.g[V0][0] = lw_4(c, at_4(c, A0, 0x8));
                    c.g[V0][0] = c.g[V0][0] & c.g[A1][0];
                    c.g[V0][0] = c.g[V0][0] | 0x120;
                    sw_3(c, at_4(c, A0, 0x8), c.g[V0][0]);
                    c.g[A1][0] = lw_4(c, at_4(c, S0, 0x14));
                    c.g[V0][0] = lw_4(c, r32(c, A1));
                    c.g[A0][0] = lh(c, at_4(c, V0, 0x18));
                    c.g[V1][0] = lw_4(c, at_4(c, V0, 0x1c));
                    let t = c.g[V1][0] as u32;
                    c.g[RA][0] = sx(0x0017fdb8);
                    c.g[A0][0] = sx(r32(c, A1).wrapping_add(r32(c, A0)));
                    if call_ptr(c, t, 0x0017fdb8).is_err() {
                        return;
                    }
                    c.g[A1][0] = lw_4(c, r32(c, GP).wrapping_sub(0x854));
                    break 'b_17fdbc;
                }
            }
            c.cycles += 6;
            c.g[V0][0] = lw_4(c, at_4(c, A1, 0x10d8));
            c.g[A0][0] = lh(c, at_4(c, V0, 0xa0));
            c.g[V1][0] = lw_4(c, at_4(c, V0, 0xa4));
            let t = c.g[V1][0] as u32;
            c.g[RA][0] = sx(0x0017fdd0);
            c.g[A0][0] = sx(r32(c, A1).wrapping_add(r32(c, A0)));
            if call_ptr(c, t, 0x0017fdd0).is_err() {
                return;
            }
            c.g[V0][0] = 0x1;
            break 'b_17fdd4;
        }
    }
    c.cycles += 6;
    frame.restore(c, S0, 0x30);
    c.g[RA][0] = ld(c, at_4(c, SP, 0x20));
    c.lwc1(21, at_4(c, SP, 0x48));
    c.lwc1(20, at_4(c, SP, 0x40));
    let t = c.g[RA][0] as u32;
    c.g[SP][0] = sx(at_4(c, SP, 0x50));
    c.pc = t;
    return;
}


// --------------------------------------------------- FEUIInput_PollUsbKeyboard






/// `void FEUIInput_dtor(FEUIInput *self, int flags)` (0x1dd530): resets the
/// vtable (0x46dba8) at `+8`; with `flags & 1` deletes `self`
/// (`__builtin_delete`, 0x317e50).
pub fn fe_ui_input_dtor(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 7;
        let frame = Frame::open(c, 0x10);
        c.g[V0][0] = 0x47_0000;
        frame.save_ra(c, 0);
        c.g[V0][0] = sx(r32(c, V0).wrapping_sub(0x2458));
        c.g[A1][0] &= 1;
        let keep = c.g[A1][0] == 0;
        Addr(r32(c, A0).wrapping_add(8)).sw(c, c.g[V0][0]);
        if !keep {
            c.cycles += 2;
            call_ptr(c, 0x0031_7e50, 0x001d_d554)?;
        }
        c.cycles += 3;
        frame.restore_ra(c, 0);
        frame.close(c);
        Ok(())
    })
}



















/// `sx((base as u32) + off)`: the 32-bit address arithmetic of the generated code.
pub(crate) fn menu_sx_add(base: u64, off: u32) -> u64 {
    sx((base as u32).wrapping_add(off))
}

/// `MenuSysItem_dtor(a0, 2)` (0x2ca280, through the function table), returning to `ret`.
pub(crate) fn menu_item_dtor(c: &mut Cpu, a0: u64, ret: u32) -> Flow {
    c.g[A0][0] = a0;
    c.g[A1][0] = 0x2;
    call_ptr(c, 0x002c_a280, ret)
}

/// `MenuSysPage_dtor(a0, a1)` (0x2caa80, through the function table), returning to `ret`.
pub(crate) fn menu_page_dtor(c: &mut Cpu, a0: u64, a1: u64, ret: u32) -> Flow {
    c.g[A0][0] = a0;
    c.g[A1][0] = a1;
    call_ptr(c, 0x002c_aa80, ret)
}



















/// `void DebugMenu_Render(cDebugMenuScreen *self)` (0x17c5f8): draws the debug
/// front-end menu: the background image (unless the active image is negative),
/// then rows of text with the current row highlighted, the event, path, mode,
/// location, rider and controller names, audio and network info. A converted
/// labelled-block body: every register, cycle and call kept. It has no resume
/// entries, so no `__entries` fallback.
pub fn debug_menu_render(c: &mut Cpu) {
    guest(c, |c| {
        'b_17cfcc: {
            'b_17c65c: {
                c.cycles += 21;
                c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x1d0));
                c.g[V0][0] = 0x8c10;
                c.sq(22, (c.g[SP][0] as u32).wrapping_add(0x140));
                c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x1a0));
                c.g[S6][0] = c.g[A0][0];
                c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x190));
                c.g[A0][0] = sx((c.g[S6][0] as u32).wrapping_add(c.g[V0][0] as u32));
                c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x180));
                c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x170));
                c.sq(20, (c.g[SP][0] as u32).wrapping_add(0x160));
                c.sq(21, (c.g[SP][0] as u32).wrapping_add(0x150));
                c.sq(23, (c.g[SP][0] as u32).wrapping_add(0x130));
                c.sq(30, (c.g[SP][0] as u32).wrapping_add(0x120));
                c.sd((c.g[SP][0] as u32).wrapping_add(0x110), c.g[RA][0]);
                c.swc1(23, (c.g[SP][0] as u32).wrapping_add(0x1c8));
                c.swc1(22, (c.g[SP][0] as u32).wrapping_add(0x1c0));
                c.swc1(21, (c.g[SP][0] as u32).wrapping_add(0x1b8));
                c.swc1(20, (c.g[SP][0] as u32).wrapping_add(0x1b0));
                c.g[V1][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x8));
                let t = (c.g[V1][0] as i64) < 0;
                c.g[V1][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                if t {
                    break 'b_17c65c;
                } else {
                    c.cycles += 4;
                    c.g[RA][0] = sx(0x0017c654);
                    Callee {
                        addr: 0x0017ae00,
                        f: ee::s02::DebugMenu_DrawBackground,
                    }
                    .call(c, 0x0017c654)?;
                    let t = true;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x1a0));
                    if t {
                        break 'b_17cfcc;
                    } else {
                        break 'b_17c65c;
                    }
                }
            }
            'b_17c95c: {
                'b_17c920: {
                    c.cycles += 158;
                    c.g[S2][0] = 0x4a0000;
                    c.g[AT][0] = 0x42700000;
                    c.mtc1(1, 20);
                    c.g[S2][0] = sx((c.g[S2][0] as u32).wrapping_add(0x12c0));
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x80));
                    c.g[AT][0] = 0x41a00000;
                    c.mtc1(1, 22);
                    c.g[RA][0] = sx(0x0017c680);
                    c.g[S4][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x18));
                    call_ptr(c, 0x0014dc80, 0x0017c680)?;
                    c.g[AT][0] = 0x44110000;
                    c.mtc1(1, 21);
                    c.g[A0][0] = c.g[V0][0];
                    c.g[RA][0] = sx(0x0017c694);
                    c.g[A1][0] = 0u64;
                    call_ptr(c, 0x0014dd58, 0x0017c694)?;
                    c.g[RA][0] = sx(0x0017c69c);
                    c.g[S5][0] = c.g[V0][0];
                    call_ptr(c, 0x0014dc80, 0x0017c69c)?;
                    c.g[A0][0] = c.g[V0][0];
                    c.g[RA][0] = sx(0x0017c6a8);
                    c.g[A1][0] = 0x2;
                    call_ptr(c, 0x0014dd58, 0x0017c6a8)?;
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x104), c.g[V0][0]);
                    c.g[A1][0] = 0x1;
                    c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                    c.g[RA][0] = sx(0x0017c6bc);
                    c.g[A0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x78));
                    call_ptr(c, 0x0014dd58, 0x0017c6bc)?;
                    c.lwc1(4, (c.g[S4][0] as u32).wrapping_add(0x34));
                    c.lwc1(3, (c.g[S4][0] as u32).wrapping_add(0x14));
                    c.cvt_s_w(3, 3);
                    c.lwc1(5, (c.g[S4][0] as u32).wrapping_add(0x30));
                    c.g[S1][0] = 0x8000;
                    c.lwc1(0, (c.g[GP][0] as u32).wrapping_sub(0x5b1c));
                    c.g[S1][0] = sx((c.g[S6][0] as u32).wrapping_add(c.g[S1][0] as u32));
                    c.g[AT][0] = 0x3f800000;
                    c.mtc1(1, 1);
                    c.g[FP][0] = c.g[V0][0];
                    c.lwc1(2, (c.g[GP][0] as u32).wrapping_sub(0x5b18));
                    c.g[S0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x10));
                    c.swc1(5, (c.g[S4][0] as u32).wrapping_add(0x38));
                    c.g[V1][0] = c.g[SP][0];
                    c.swc1(4, (c.g[S4][0] as u32).wrapping_add(0x3c));
                    c.g[A1][0] = 0x460000;
                    c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0x1c));
                    c.mul_s(23, 3, 4);
                    c.swc1(1, (c.g[SP][0] as u32).wrapping_add(0x20));
                    c.mov_s(13, 22);
                    c.swc1(2, (c.g[SP][0] as u32).wrapping_add(0x2c));
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x3140));
                    c.swc1(1, c.g[SP][0] as u32);
                    c.mov_s(12, 20);
                    c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0x4));
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x8), 0u64);
                    c.sw((c.g[SP][0] as u32).wrapping_add(0xc), 0u64);
                    c.swc1(1, (c.g[SP][0] as u32).wrapping_add(0x10));
                    c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0x14));
                    c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0x18));
                    c.swc1(2, (c.g[SP][0] as u32).wrapping_add(0x24));
                    c.swc1(2, (c.g[SP][0] as u32).wrapping_add(0x28));
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xc1c));
                    if c.g[V0][0] != 0 {
                        c.g[V1][0] = c.g[S0][0];
                    }
                    c.ldl(2, (c.g[V1][0] as u32).wrapping_add(0x7));
                    c.ldr(2, c.g[V1][0] as u32);
                    c.ldl(6, (c.g[V1][0] as u32).wrapping_add(0xf));
                    c.ldr(6, (c.g[V1][0] as u32).wrapping_add(0x8));
                    c.sdl(2, (c.g[S4][0] as u32).wrapping_add(0x47));
                    c.sdr(2, (c.g[S4][0] as u32).wrapping_add(0x40));
                    c.sdl(6, (c.g[S4][0] as u32).wrapping_add(0x4f));
                    c.sdr(6, (c.g[S4][0] as u32).wrapping_add(0x48));
                    c.g[RA][0] = sx(0x0017c76c);
                    c.g[A0][0] = c.g[S4][0];
                    call_ptr(c, 0x00391cb0, 0x0017c76c)?;
                    c.g[RA][0] = sx(0x0017c774);
                    c.g[A0][0] = c.g[S5][0];
                    call_ptr(c, 0x00145378, 0x0017c774)?;
                    c.g[A1][0] = c.g[V0][0];
                    c.mov_s(13, 22);
                    c.g[A0][0] = c.g[S4][0];
                    c.g[RA][0] = sx(0x0017c788);
                    c.mov_s(12, 21);
                    call_ptr(c, 0x00392a60, 0x0017c788)?;
                    c.add_s(22, 23, 22);
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xc1c));
                    c.g[V1][0] = c.g[SP][0];
                    c.g[A1][0] = 0x460000;
                    c.mov_s(12, 20);
                    c.g[V0][0] = c.g[V0][0] ^ 0x1;
                    c.mov_s(13, 22);
                    if c.g[V0][0] != 0 {
                        c.g[V1][0] = c.g[S0][0];
                    }
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x3130));
                    c.ldl(2, (c.g[V1][0] as u32).wrapping_add(0x7));
                    c.ldr(2, c.g[V1][0] as u32);
                    c.ldl(6, (c.g[V1][0] as u32).wrapping_add(0xf));
                    c.ldr(6, (c.g[V1][0] as u32).wrapping_add(0x8));
                    c.sdl(2, (c.g[S4][0] as u32).wrapping_add(0x47));
                    c.sdr(2, (c.g[S4][0] as u32).wrapping_add(0x40));
                    c.sdl(6, (c.g[S4][0] as u32).wrapping_add(0x4f));
                    c.sdr(6, (c.g[S4][0] as u32).wrapping_add(0x48));
                    c.g[RA][0] = sx(0x0017c7d4);
                    c.g[A0][0] = c.g[S4][0];
                    call_ptr(c, 0x00391cb0, 0x0017c7d4)?;
                    c.g[RA][0] = sx(0x0017c7dc);
                    c.g[A0][0] = c.g[S5][0];
                    call_ptr(c, 0x00145398, 0x0017c7dc)?;
                    c.g[A1][0] = c.g[V0][0];
                    c.mov_s(13, 22);
                    c.g[A0][0] = c.g[S4][0];
                    c.g[RA][0] = sx(0x0017c7f0);
                    c.mov_s(12, 21);
                    call_ptr(c, 0x00392a60, 0x0017c7f0)?;
                    c.add_s(22, 22, 23);
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xc1c));
                    c.g[V1][0] = c.g[SP][0];
                    c.g[A1][0] = 0x460000;
                    c.mov_s(12, 20);
                    c.g[V0][0] = c.g[V0][0] ^ 0x2;
                    c.mov_s(13, 22);
                    if c.g[V0][0] != 0 {
                        c.g[V1][0] = c.g[S0][0];
                    }
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x3120));
                    c.ldl(2, (c.g[V1][0] as u32).wrapping_add(0x7));
                    c.ldr(2, c.g[V1][0] as u32);
                    c.ldl(6, (c.g[V1][0] as u32).wrapping_add(0xf));
                    c.ldr(6, (c.g[V1][0] as u32).wrapping_add(0x8));
                    c.sdl(2, (c.g[S4][0] as u32).wrapping_add(0x47));
                    c.sdr(2, (c.g[S4][0] as u32).wrapping_add(0x40));
                    c.sdl(6, (c.g[S4][0] as u32).wrapping_add(0x4f));
                    c.sdr(6, (c.g[S4][0] as u32).wrapping_add(0x48));
                    c.g[RA][0] = sx(0x0017c83c);
                    c.g[A0][0] = c.g[S4][0];
                    call_ptr(c, 0x00391cb0, 0x0017c83c)?;
                    c.g[RA][0] = sx(0x0017c844);
                    c.g[A0][0] = c.g[S5][0];
                    call_ptr(c, 0x00145340, 0x0017c844)?;
                    c.g[A1][0] = c.g[V0][0];
                    c.mov_s(13, 22);
                    c.g[A0][0] = c.g[S4][0];
                    c.g[RA][0] = sx(0x0017c858);
                    c.mov_s(12, 21);
                    call_ptr(c, 0x00392a60, 0x0017c858)?;
                    c.add_s(22, 22, 23);
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xc1c));
                    c.g[A1][0] = 0x460000;
                    c.mov_s(12, 20);
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x3110));
                    c.g[V0][0] = c.g[V0][0] ^ 0x3;
                    c.mov_s(13, 22);
                    if c.g[V0][0] == 0 {
                        c.g[S0][0] = c.g[SP][0];
                    }
                    c.ldl(2, (c.g[S0][0] as u32).wrapping_add(0x7));
                    c.ldr(2, c.g[S0][0] as u32);
                    c.ldl(3, (c.g[S0][0] as u32).wrapping_add(0xf));
                    c.ldr(3, (c.g[S0][0] as u32).wrapping_add(0x8));
                    c.sdl(2, (c.g[S4][0] as u32).wrapping_add(0x47));
                    c.sdr(2, (c.g[S4][0] as u32).wrapping_add(0x40));
                    c.sdl(3, (c.g[S4][0] as u32).wrapping_add(0x4f));
                    c.sdr(3, (c.g[S4][0] as u32).wrapping_add(0x48));
                    c.g[RA][0] = sx(0x0017c8a0);
                    c.g[A0][0] = c.g[S4][0];
                    call_ptr(c, 0x00391cb0, 0x0017c8a0)?;
                    c.g[A0][0] = c.g[FP][0];
                    c.g[RA][0] = sx(0x0017c8ac);
                    c.g[A1][0] = 0u64;
                    call_ptr(c, 0x00145c38, 0x0017c8ac)?;
                    c.g[A2][0] = c.g[V0][0];
                    c.mov_s(13, 22);
                    c.mov_s(12, 21);
                    c.g[A1][0] = c.g[S2][0];
                    c.g[A0][0] = c.g[S4][0];
                    c.g[RA][0] = sx(0x0017c8c8);
                    c.add_s(22, 22, 23);
                    call_ptr(c, 0x001dca80, 0x0017c8c8)?;
                    c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x1f38));
                    let t = c.g[V0][0] == 0u64;
                    c.g[S0][0] = 0x460000;
                    if t {
                        break 'b_17c920;
                    } else {
                        c.cycles += 19;
                        c.g[S3][0] = sx((c.g[SP][0] as u32).wrapping_add(0x30));
                        c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_sub(0x30f8));
                        c.g[RA][0] = sx(0x0017c8e4);
                        c.g[A0][0] = c.g[S5][0];
                        call_ptr(c, 0x00144bc0, 0x0017c8e4)?;
                        c.g[S7][0] = c.g[S3][0];
                        c.g[S2][0] = sx((c.g[V0][0] as u32).wrapping_add(0x4));
                        c.g[RA][0] = sx(0x0017c8f4);
                        c.g[A0][0] = c.g[S5][0];
                        call_ptr(c, 0x00144bc0, 0x0017c8f4)?;
                        c.g[S1][0] = sx((c.g[V0][0] as u32).wrapping_add(0x44));
                        c.g[RA][0] = sx(0x0017c900);
                        c.g[A0][0] = c.g[S5][0];
                        call_ptr(c, 0x00144bc0, 0x0017c900)?;
                        c.g[A1][0] = c.g[S0][0];
                        c.g[A2][0] = c.g[S2][0];
                        c.g[A3][0] = c.g[S1][0];
                        c.g[T0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x34));
                        c.g[RA][0] = sx(0x0017c918);
                        c.g[A0][0] = c.g[S3][0];
                        call_ptr(c, 0x00417828, 0x0017c918)?;
                        let t = true;
                        c.g[S0][0] = 0x8000;
                        if t {
                            break 'b_17c95c;
                        } else {
                            break 'b_17c920;
                        }
                    }
                }
                c.cycles += 15;
                c.g[S0][0] = 0x4a0000;
                c.g[S2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x30));
                c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x12c8));
                c.g[RA][0] = sx(0x0017c934);
                c.g[A0][0] = c.g[S5][0];
                call_ptr(c, 0x00144bc0, 0x0017c934)?;
                c.g[S1][0] = sx((c.g[V0][0] as u32).wrapping_add(0x34));
                c.g[RA][0] = sx(0x0017c940);
                c.g[A0][0] = c.g[S5][0];
                call_ptr(c, 0x00144bc0, 0x0017c940)?;
                c.g[S7][0] = c.g[S2][0];
                c.g[A1][0] = c.g[S0][0];
                c.g[A2][0] = c.g[S1][0];
                c.g[A3][0] = sx((c.g[V0][0] as u32).wrapping_add(0x34));
                c.g[RA][0] = sx(0x0017c958);
                c.g[A0][0] = c.g[S2][0];
                call_ptr(c, 0x00417828, 0x0017c958)?;
                c.g[S0][0] = 0x8000;
                break 'b_17c95c;
            }
            'b_17cc74: {
                'b_17cc6c: {
                    c.cycles += 194;
                    c.g[V1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x10));
                    c.g[S0][0] = sx((c.g[S6][0] as u32).wrapping_add(c.g[S0][0] as u32));
                    c.g[AT][0] = 0x42700000;
                    c.mtc1(1, 20);
                    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0xc1c));
                    c.g[A1][0] = 0x4a0000;
                    c.g[AT][0] = 0x44110000;
                    c.mtc1(1, 21);
                    c.mov_s(13, 22);
                    c.g[V0][0] = c.g[V0][0] ^ 0x4;
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x12d0));
                    if c.g[V0][0] == 0 {
                        c.g[V1][0] = c.g[SP][0];
                    }
                    c.g[A0][0] = c.g[S4][0];
                    c.ldl(8, (c.g[V1][0] as u32).wrapping_add(0x7));
                    c.ldr(8, c.g[V1][0] as u32);
                    c.ldl(2, (c.g[V1][0] as u32).wrapping_add(0xf));
                    c.ldr(2, (c.g[V1][0] as u32).wrapping_add(0x8));
                    c.sdl(8, (c.g[S4][0] as u32).wrapping_add(0x47));
                    c.sdr(8, (c.g[S4][0] as u32).wrapping_add(0x40));
                    c.sdl(2, (c.g[S4][0] as u32).wrapping_add(0x4f));
                    c.sdr(2, (c.g[S4][0] as u32).wrapping_add(0x48));
                    c.mov_s(12, 20);
                    c.g[T0][0] = 0x4a0000;
                    c.g[S1][0] = 0x4a0000;
                    c.g[S2][0] = sx((c.g[T0][0] as u32).wrapping_add(0x12c0));
                    c.g[RA][0] = sx(0x0017c9c8);
                    c.g[S3][0] = c.g[S1][0];
                    call_ptr(c, 0x00391cb0, 0x0017c9c8)?;
                    c.g[S1][0] = sx((c.g[S1][0] as u32).wrapping_add(0x12f0));
                    c.g[A1][0] = c.g[S7][0];
                    c.mov_s(13, 22);
                    c.g[A0][0] = c.g[S4][0];
                    c.g[RA][0] = sx(0x0017c9e0);
                    c.mov_s(12, 21);
                    call_ptr(c, 0x00392a60, 0x0017c9e0)?;
                    c.add_s(22, 22, 23);
                    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0xc1c));
                    c.g[V1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x10));
                    c.g[A1][0] = 0x460000;
                    c.mov_s(12, 20);
                    c.g[V0][0] = c.g[V0][0] ^ 0x5;
                    c.mov_s(13, 22);
                    if c.g[V0][0] == 0 {
                        c.g[V1][0] = c.g[SP][0];
                    }
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x30e8));
                    c.ldl(2, (c.g[V1][0] as u32).wrapping_add(0x7));
                    c.ldr(2, c.g[V1][0] as u32);
                    c.ldl(6, (c.g[V1][0] as u32).wrapping_add(0xf));
                    c.ldr(6, (c.g[V1][0] as u32).wrapping_add(0x8));
                    c.sdl(2, (c.g[S4][0] as u32).wrapping_add(0x47));
                    c.sdr(2, (c.g[S4][0] as u32).wrapping_add(0x40));
                    c.sdl(6, (c.g[S4][0] as u32).wrapping_add(0x4f));
                    c.sdr(6, (c.g[S4][0] as u32).wrapping_add(0x48));
                    c.g[RA][0] = sx(0x0017ca2c);
                    c.g[A0][0] = c.g[S4][0];
                    call_ptr(c, 0x00391cb0, 0x0017ca2c)?;
                    c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x104));
                    c.g[RA][0] = sx(0x0017ca38);
                    c.g[A1][0] = 0u64;
                    call_ptr(c, 0x0014ee28, 0x0017ca38)?;
                    c.g[A1][0] = c.g[V0][0];
                    c.mov_s(13, 22);
                    c.g[A0][0] = c.g[S4][0];
                    c.g[RA][0] = sx(0x0017ca4c);
                    c.mov_s(12, 21);
                    call_ptr(c, 0x00392a60, 0x0017ca4c)?;
                    c.add_s(22, 22, 23);
                    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0xc1c));
                    c.g[V1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x10));
                    c.g[A1][0] = 0x460000;
                    c.mov_s(12, 20);
                    c.g[V0][0] = c.g[V0][0] ^ 0x6;
                    c.mov_s(13, 22);
                    if c.g[V0][0] == 0 {
                        c.g[V1][0] = c.g[SP][0];
                    }
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x30d8));
                    c.ldl(2, (c.g[V1][0] as u32).wrapping_add(0x7));
                    c.ldr(2, c.g[V1][0] as u32);
                    c.ldl(6, (c.g[V1][0] as u32).wrapping_add(0xf));
                    c.ldr(6, (c.g[V1][0] as u32).wrapping_add(0x8));
                    c.sdl(2, (c.g[S4][0] as u32).wrapping_add(0x47));
                    c.sdr(2, (c.g[S4][0] as u32).wrapping_add(0x40));
                    c.sdl(6, (c.g[S4][0] as u32).wrapping_add(0x4f));
                    c.sdr(6, (c.g[S4][0] as u32).wrapping_add(0x48));
                    c.g[RA][0] = sx(0x0017ca98);
                    c.g[A0][0] = c.g[S4][0];
                    call_ptr(c, 0x00391cb0, 0x0017ca98)?;
                    c.g[A0][0] = c.g[FP][0];
                    c.g[RA][0] = sx(0x0017caa4);
                    c.g[A1][0] = 0u64;
                    call_ptr(c, 0x00147618, 0x0017caa4)?;
                    c.g[A2][0] = c.g[V0][0];
                    c.mov_s(13, 22);
                    c.g[A1][0] = c.g[S2][0];
                    c.g[A0][0] = c.g[S4][0];
                    c.mov_s(12, 21);
                    c.g[RA][0] = sx(0x0017cac0);
                    c.add_s(22, 22, 23);
                    call_ptr(c, 0x001dca80, 0x0017cac0)?;
                    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0xc1c));
                    c.g[V1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x10));
                    c.g[A1][0] = 0x4a0000;
                    c.mov_s(13, 22);
                    c.g[V0][0] = c.g[V0][0] ^ 0x7;
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x12d8));
                    if c.g[V0][0] == 0 {
                        c.g[V1][0] = c.g[SP][0];
                    }
                    c.g[A0][0] = c.g[S4][0];
                    c.ldl(2, (c.g[V1][0] as u32).wrapping_add(0x7));
                    c.ldr(2, c.g[V1][0] as u32);
                    c.ldl(6, (c.g[V1][0] as u32).wrapping_add(0xf));
                    c.ldr(6, (c.g[V1][0] as u32).wrapping_add(0x8));
                    c.sdl(2, (c.g[S4][0] as u32).wrapping_add(0x47));
                    c.sdr(2, (c.g[S4][0] as u32).wrapping_add(0x40));
                    c.sdl(6, (c.g[S4][0] as u32).wrapping_add(0x4f));
                    c.sdr(6, (c.g[S4][0] as u32).wrapping_add(0x48));
                    c.g[RA][0] = sx(0x0017cb08);
                    c.mov_s(12, 20);
                    call_ptr(c, 0x00391cb0, 0x0017cb08)?;
                    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0xc24));
                    c.g[V1][0] = sx((c.g[GP][0] as u32).wrapping_sub(0x1e10));
                    c.mov_s(13, 22);
                    c.g[A0][0] = c.g[S4][0];
                    c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
                    c.mov_s(12, 21);
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[V1][0] as u32));
                    c.add_s(22, 22, 23);
                    c.g[RA][0] = sx(0x0017cb30);
                    c.g[A1][0] = c.lw(c.g[V0][0] as u32);
                    call_ptr(c, 0x00392a60, 0x0017cb30)?;
                    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0xc1c));
                    c.g[V1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x10));
                    c.g[A1][0] = 0x460000;
                    c.mov_s(13, 22);
                    c.g[V0][0] = c.g[V0][0] ^ 0x8;
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x30c8));
                    if c.g[V0][0] == 0 {
                        c.g[V1][0] = c.g[SP][0];
                    }
                    c.g[A0][0] = c.g[S4][0];
                    c.ldl(2, (c.g[V1][0] as u32).wrapping_add(0x7));
                    c.ldr(2, c.g[V1][0] as u32);
                    c.ldl(6, (c.g[V1][0] as u32).wrapping_add(0xf));
                    c.ldr(6, (c.g[V1][0] as u32).wrapping_add(0x8));
                    c.sdl(2, (c.g[S4][0] as u32).wrapping_add(0x47));
                    c.sdr(2, (c.g[S4][0] as u32).wrapping_add(0x40));
                    c.sdl(6, (c.g[S4][0] as u32).wrapping_add(0x4f));
                    c.sdr(6, (c.g[S4][0] as u32).wrapping_add(0x48));
                    c.g[RA][0] = sx(0x0017cb78);
                    c.mov_s(12, 20);
                    call_ptr(c, 0x00391cb0, 0x0017cb78)?;
                    c.g[V0][0] = 0x530000;
                    c.mov_s(13, 22);
                    c.g[A2][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x5c04));
                    c.g[A1][0] = c.g[S2][0];
                    c.g[A0][0] = c.g[S4][0];
                    c.g[RA][0] = sx(0x0017cb94);
                    c.mov_s(12, 21);
                    call_ptr(c, 0x001dca80, 0x0017cb94)?;
                    c.add_s(22, 22, 23);
                    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0xc1c));
                    c.g[V1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x10));
                    c.g[A1][0] = 0x460000;
                    c.g[A0][0] = c.g[S4][0];
                    c.g[V0][0] = c.g[V0][0] ^ 0x9;
                    c.mov_s(13, 22);
                    if c.g[V0][0] == 0 {
                        c.g[V1][0] = c.g[SP][0];
                    }
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x30b0));
                    c.ldl(2, (c.g[V1][0] as u32).wrapping_add(0x7));
                    c.ldr(2, c.g[V1][0] as u32);
                    c.ldl(6, (c.g[V1][0] as u32).wrapping_add(0xf));
                    c.ldr(6, (c.g[V1][0] as u32).wrapping_add(0x8));
                    c.sdl(2, (c.g[S4][0] as u32).wrapping_add(0x47));
                    c.sdr(2, (c.g[S4][0] as u32).wrapping_add(0x40));
                    c.sdl(6, (c.g[S4][0] as u32).wrapping_add(0x4f));
                    c.sdr(6, (c.g[S4][0] as u32).wrapping_add(0x48));
                    c.g[RA][0] = sx(0x0017cbe0);
                    c.mov_s(12, 20);
                    call_ptr(c, 0x00391cb0, 0x0017cbe0)?;
                    c.g[A2][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0xc30));
                    c.g[A1][0] = c.g[S2][0];
                    c.mov_s(13, 22);
                    c.mov_s(12, 21);
                    c.g[A0][0] = c.g[S4][0];
                    c.g[RA][0] = sx(0x0017cbfc);
                    c.add_s(22, 22, 23);
                    call_ptr(c, 0x001dca80, 0x0017cbfc)?;
                    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0xc1c));
                    c.g[V1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x10));
                    c.g[A1][0] = 0x4a0000;
                    c.g[A0][0] = c.g[S4][0];
                    c.g[V0][0] = c.g[V0][0] ^ 0xa;
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x12e8));
                    if c.g[V0][0] == 0 {
                        c.g[V1][0] = c.g[SP][0];
                    }
                    c.mov_s(12, 20);
                    c.ldl(2, (c.g[V1][0] as u32).wrapping_add(0x7));
                    c.ldr(2, c.g[V1][0] as u32);
                    c.ldl(6, (c.g[V1][0] as u32).wrapping_add(0xf));
                    c.ldr(6, (c.g[V1][0] as u32).wrapping_add(0x8));
                    c.sdl(2, (c.g[S4][0] as u32).wrapping_add(0x47));
                    c.sdr(2, (c.g[S4][0] as u32).wrapping_add(0x40));
                    c.sdl(6, (c.g[S4][0] as u32).wrapping_add(0x4f));
                    c.sdr(6, (c.g[S4][0] as u32).wrapping_add(0x48));
                    c.g[RA][0] = sx(0x0017cc44);
                    c.mov_s(13, 22);
                    call_ptr(c, 0x00391cb0, 0x0017cc44)?;
                    c.g[A1][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x854));
                    c.g[V1][0] = c.lw((c.g[A1][0] as u32).wrapping_add(0x10d8));
                    c.g[A0][0] = c.lh((c.g[V1][0] as u32).wrapping_add(0x48));
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x4c));
                    let t = c.g[V0][0] as u32;
                    c.g[RA][0] = sx(0x0017cc5c);
                    c.g[A0][0] = sx((c.g[A1][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    call_ptr(c, t, 0x0017cc5c)?;
                    let t = c.g[V0][0] == 0u64;
                    c.g[V0][0] = 0x460000;
                    if t {
                        break 'b_17cc6c;
                    } else {
                        c.cycles += 2;
                        let t = true;
                        c.g[A2][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x3098));
                        if t {
                            break 'b_17cc74;
                        } else {
                            break 'b_17cc6c;
                        }
                    }
                }
                c.cycles += 2;
                c.g[V0][0] = 0x460000;
                c.g[A2][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x3088));
                break 'b_17cc74;
            }
            'b_17cd34: {
                c.cycles += 46;
                c.g[AT][0] = 0x44110000;
                c.mtc1(1, 12);
                c.g[A1][0] = c.g[S1][0];
                c.mov_s(13, 22);
                c.g[RA][0] = sx(0x0017cc8c);
                c.g[A0][0] = c.g[S4][0];
                call_ptr(c, 0x001dca80, 0x0017cc8c)?;
                c.add_s(22, 22, 23);
                c.g[V0][0] = 0x8000;
                c.g[AT][0] = 0x42700000;
                c.mtc1(1, 12);
                c.g[S1][0] = sx((c.g[S6][0] as u32).wrapping_add(c.g[V0][0] as u32));
                c.g[A1][0] = 0x460000;
                c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xc1c));
                c.g[V0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x10));
                c.mov_s(13, 22);
                c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x3078));
                c.g[V1][0] = c.g[V1][0] ^ 0xb;
                c.g[A0][0] = c.g[S4][0];
                if c.g[V1][0] == 0 {
                    c.g[V0][0] = c.g[SP][0];
                }
                c.ldl(3, (c.g[V0][0] as u32).wrapping_add(0x7));
                c.ldr(3, c.g[V0][0] as u32);
                c.ldl(6, (c.g[V0][0] as u32).wrapping_add(0xf));
                c.ldr(6, (c.g[V0][0] as u32).wrapping_add(0x8));
                c.sdl(3, (c.g[S4][0] as u32).wrapping_add(0x47));
                c.sdr(3, (c.g[S4][0] as u32).wrapping_add(0x40));
                c.sdl(6, (c.g[S4][0] as u32).wrapping_add(0x4f));
                c.sdr(6, (c.g[S4][0] as u32).wrapping_add(0x48));
                c.g[RA][0] = sx(0x0017cce8);
                c.g[S0][0] = sx((c.g[S3][0] as u32).wrapping_add(0x12f0));
                call_ptr(c, 0x00391cb0, 0x0017cce8)?;
                c.g[RA][0] = sx(0x0017ccf0);
                call_ptr(c, 0x0028b180, 0x0017ccf0)?;
                c.g[A2][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xc34));
                c.g[V1][0] = 0x14;
                c.g[AT][0] = 0x44110000;
                c.mtc1(1, 12);
                c.mov_s(13, 22);
                c.mult(0, 6, 6, 3);
                c.g[A0][0] = c.g[S4][0];
                c.g[A1][0] = c.g[S0][0];
                c.add_s(22, 22, 23);
                c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_add(0x60a4));
                c.g[RA][0] = sx(0x0017cd20);
                c.g[A2][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[A2][0] as u32));
                call_ptr(c, 0x001dca80, 0x0017cd20)?;
                c.g[A0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x238));
                let t = c.g[A0][0] == 0u64;
                c.sw((c.g[SP][0] as u32).wrapping_add(0x100), 0u64);
                if t {
                    break 'b_17cd34;
                } else {
                    c.cycles += 2;
                    c.g[RA][0] = sx(0x0017cd34);
                    c.g[A1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x100));
                    call_ptr(c, 0x00256038, 0x0017cd34)?;
                    break 'b_17cd34;
                }
            }
            'b_17ce04: {
                'b_17cdd0: {
                    c.cycles += 25;
                    c.g[A2][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x100));
                    c.g[S0][0] = sx((c.g[SP][0] as u32).wrapping_add(0xb0));
                    c.g[A3][0] = c.lbu((c.g[SP][0] as u32).wrapping_add(0x102));
                    c.g[A1][0] = 0x460000;
                    c.g[T0][0] = c.lbu((c.g[SP][0] as u32).wrapping_add(0x101));
                    c.g[T1][0] = c.g[A2][0] & 0xff;
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x3068));
                    c.g[A0][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x0017cd5c);
                    c.g[A2][0] = sx((c.g[A2][0] as u32) >> 24);
                    call_ptr(c, 0x00417828, 0x0017cd5c)?;
                    c.g[V0][0] = 0x460000;
                    c.g[V1][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x238));
                    c.g[T0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x3048));
                    c.ldl(4, (c.g[T0][0] as u32).wrapping_add(0x7));
                    c.ldr(4, c.g[T0][0] as u32);
                    c.ldl(5, (c.g[T0][0] as u32).wrapping_add(0xf));
                    c.ldr(5, (c.g[T0][0] as u32).wrapping_add(0x8));
                    c.g[A3][0] = c.lw((c.g[T0][0] as u32).wrapping_add(0x10));
                    c.sdl(4, (c.g[SP][0] as u32).wrapping_add(0xd7));
                    c.sdr(4, (c.g[SP][0] as u32).wrapping_add(0xd0));
                    c.sdl(5, (c.g[SP][0] as u32).wrapping_add(0xdf));
                    c.sdr(5, (c.g[SP][0] as u32).wrapping_add(0xd8));
                    c.sw((c.g[SP][0] as u32).wrapping_add(0xe0), c.g[A3][0]);
                    let t = c.g[V1][0] == 0u64;
                    c.g[A2][0] = c.g[S0][0];
                    if t {
                        break 'b_17cdd0;
                    } else {
                        c.cycles += 14;
                        c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xc1c));
                        c.g[V1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x10));
                        c.g[V0][0] = c.g[V0][0] ^ 0xc;
                        if c.g[V0][0] == 0 {
                            c.g[V1][0] = c.g[SP][0];
                        }
                        c.ldl(2, (c.g[V1][0] as u32).wrapping_add(0x7));
                        c.ldr(2, c.g[V1][0] as u32);
                        c.ldl(4, (c.g[V1][0] as u32).wrapping_add(0xf));
                        c.ldr(4, (c.g[V1][0] as u32).wrapping_add(0x8));
                        c.sdl(2, (c.g[S4][0] as u32).wrapping_add(0x47));
                        c.sdr(2, (c.g[S4][0] as u32).wrapping_add(0x40));
                        c.sdl(4, (c.g[S4][0] as u32).wrapping_add(0x4f));
                        c.sdr(4, (c.g[S4][0] as u32).wrapping_add(0x48));
                        let t = true;
                        c.g[S1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x20));
                        if t {
                            break 'b_17ce04;
                        } else {
                            break 'b_17cdd0;
                        }
                    }
                }
                c.cycles += 13;
                c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xc1c));
                c.g[V1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x20));
                c.g[S1][0] = c.g[V1][0];
                c.g[V0][0] = c.g[V0][0] ^ 0xc;
                if c.g[V0][0] == 0 {
                    c.g[V1][0] = c.g[SP][0];
                }
                c.ldl(8, (c.g[V1][0] as u32).wrapping_add(0x7));
                c.ldr(8, c.g[V1][0] as u32);
                c.ldl(2, (c.g[V1][0] as u32).wrapping_add(0xf));
                c.ldr(2, (c.g[V1][0] as u32).wrapping_add(0x8));
                c.sdl(8, (c.g[S4][0] as u32).wrapping_add(0x47));
                c.sdr(8, (c.g[S4][0] as u32).wrapping_add(0x40));
                c.sdl(2, (c.g[S4][0] as u32).wrapping_add(0x4f));
                c.sdr(2, (c.g[S4][0] as u32).wrapping_add(0x48));
                break 'b_17ce04;
            }
            'b_17cf60: {
                c.cycles += 66;
                c.g[AT][0] = 0x42700000;
                c.mtc1(1, 21);
                c.g[A1][0] = 0x460000;
                c.mov_s(13, 22);
                c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x3030));
                c.g[A0][0] = c.g[S4][0];
                c.g[RA][0] = sx(0x0017ce24);
                c.mov_s(12, 21);
                call_ptr(c, 0x001dc990, 0x0017ce24)?;
                c.g[AT][0] = 0x43a00000;
                c.mtc1(1, 20);
                c.g[S0][0] = 0x8000;
                c.g[AT][0] = 0x44110000;
                c.mtc1(1, 12);
                c.g[S0][0] = sx((c.g[S6][0] as u32).wrapping_add(c.g[S0][0] as u32));
                c.g[A1][0] = sx((c.g[S3][0] as u32).wrapping_add(0x12f0));
                c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0xc44));
                c.mov_s(13, 22);
                c.g[A0][0] = c.g[S4][0];
                c.add_s(22, 22, 23);
                c.g[V1][0] = sx((c.g[V1][0] as u32) << 2);
                c.g[V0][0] = sx((c.g[SP][0] as u32).wrapping_add(c.g[V1][0] as u32));
                c.g[RA][0] = sx(0x0017ce60);
                c.g[A2][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0xd0));
                call_ptr(c, 0x001dca80, 0x0017ce60)?;
                c.g[AT][0] = 0x40a00000;
                c.mtc1(1, 0);
                c.g[V1][0] = c.g[SP][0];
                c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0xc1c));
                c.g[A1][0] = 0x4a0000;
                c.add_s(22, 22, 0);
                c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1318));
                c.g[V0][0] = c.g[V0][0] ^ 0xd;
                c.g[A0][0] = c.g[S4][0];
                if c.g[V0][0] != 0 {
                    c.g[V1][0] = c.g[S1][0];
                }
                c.mov_s(12, 20);
                c.ldl(6, (c.g[V1][0] as u32).wrapping_add(0x7));
                c.ldr(6, c.g[V1][0] as u32);
                c.ldl(7, (c.g[V1][0] as u32).wrapping_add(0xf));
                c.ldr(7, (c.g[V1][0] as u32).wrapping_add(0x8));
                c.sdl(6, (c.g[S4][0] as u32).wrapping_add(0x47));
                c.sdr(6, (c.g[S4][0] as u32).wrapping_add(0x40));
                c.sdl(7, (c.g[S4][0] as u32).wrapping_add(0x4f));
                c.sdr(7, (c.g[S4][0] as u32).wrapping_add(0x48));
                c.g[RA][0] = sx(0x0017ceb4);
                c.mov_s(13, 22);
                call_ptr(c, 0x001dca40, 0x0017ceb4)?;
                c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0xc1c));
                c.g[V1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x10));
                c.add_s(13, 22, 23);
                c.g[A1][0] = 0x460000;
                c.g[V0][0] = c.g[V0][0] ^ 0xe;
                c.g[A0][0] = c.g[S4][0];
                if c.g[V0][0] == 0 {
                    c.g[V1][0] = c.g[SP][0];
                }
                c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x3020));
                c.ldl(6, (c.g[V1][0] as u32).wrapping_add(0x7));
                c.ldr(6, c.g[V1][0] as u32);
                c.ldl(7, (c.g[V1][0] as u32).wrapping_add(0xf));
                c.ldr(7, (c.g[V1][0] as u32).wrapping_add(0x8));
                c.sdl(6, (c.g[S4][0] as u32).wrapping_add(0x47));
                c.sdr(6, (c.g[S4][0] as u32).wrapping_add(0x40));
                c.sdl(7, (c.g[S4][0] as u32).wrapping_add(0x4f));
                c.sdr(7, (c.g[S4][0] as u32).wrapping_add(0x48));
                c.g[RA][0] = sx(0x0017cefc);
                c.mov_s(12, 20);
                call_ptr(c, 0x001dca40, 0x0017cefc)?;
                c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x4));
                let t = c.g[V1][0] != 0u64;
                c.g[A1][0] = 0x460000;
                if t {
                    break 'b_17cf60;
                } else {
                    c.cycles += 21;
                    c.lwc1(0, (c.g[GP][0] as u32).wrapping_sub(0x5b14));
                    c.g[AT][0] = 0x3f800000;
                    c.mtc1(1, 1);
                    c.mov_s(12, 20);
                    c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0xf8));
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x3010));
                    c.swc1(1, (c.g[SP][0] as u32).wrapping_add(0xf0));
                    c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0xf4));
                    c.sw((c.g[SP][0] as u32).wrapping_add(0xfc), 0u64);
                    c.g[AT][0] = 0x43d20000;
                    c.mtc1(1, 13);
                    c.ldl(3, (c.g[SP][0] as u32).wrapping_add(0xf7));
                    c.ldr(3, (c.g[SP][0] as u32).wrapping_add(0xf0));
                    c.ldl(6, (c.g[SP][0] as u32).wrapping_add(0xff));
                    c.ldr(6, (c.g[SP][0] as u32).wrapping_add(0xf8));
                    c.sdl(3, (c.g[S4][0] as u32).wrapping_add(0x47));
                    c.sdr(3, (c.g[S4][0] as u32).wrapping_add(0x40));
                    c.sdl(6, (c.g[S4][0] as u32).wrapping_add(0x4f));
                    c.sdr(6, (c.g[S4][0] as u32).wrapping_add(0x48));
                    c.g[RA][0] = sx(0x0017cf60);
                    c.g[A0][0] = c.g[S4][0];
                    call_ptr(c, 0x00392908, 0x0017cf60)?;
                    break 'b_17cf60;
                }
            }
            c.cycles += 27;
            c.g[AT][0] = 0x3f000000;
            c.mtc1(1, 0);
            c.g[A1][0] = 0x460000;
            c.g[AT][0] = 0x3f800000;
            c.mtc1(1, 1);
            c.g[A0][0] = c.g[S4][0];
            c.mov_s(14, 0);
            c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0xf4));
            c.swc1(1, (c.g[SP][0] as u32).wrapping_add(0xf0));
            c.mov_s(12, 21);
            c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0xf8));
            c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x2ff8));
            c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0xfc));
            c.mov_s(15, 14);
            c.g[AT][0] = 0x43d20000;
            c.mtc1(1, 13);
            c.ldl(2, (c.g[SP][0] as u32).wrapping_add(0xf7));
            c.ldr(2, (c.g[SP][0] as u32).wrapping_add(0xf0));
            c.ldl(3, (c.g[SP][0] as u32).wrapping_add(0xff));
            c.ldr(3, (c.g[SP][0] as u32).wrapping_add(0xf8));
            c.sdl(2, (c.g[S4][0] as u32).wrapping_add(0x47));
            c.sdr(2, (c.g[S4][0] as u32).wrapping_add(0x40));
            c.sdl(3, (c.g[S4][0] as u32).wrapping_add(0x4f));
            c.sdr(3, (c.g[S4][0] as u32).wrapping_add(0x48));
            c.g[RA][0] = sx(0x0017cfc8);
            c.g[A2][0] = 0x7;
            call_ptr(c, 0x001dc9d0, 0x0017cfc8)?;
            c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x1a0));
            break 'b_17cfcc;
        }
        c.cycles += 15;
        c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x190));
        c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x180));
        c.lq(19, (c.g[SP][0] as u32).wrapping_add(0x170));
        c.lq(20, (c.g[SP][0] as u32).wrapping_add(0x160));
        c.lq(21, (c.g[SP][0] as u32).wrapping_add(0x150));
        c.lq(22, (c.g[SP][0] as u32).wrapping_add(0x140));
        c.lq(23, (c.g[SP][0] as u32).wrapping_add(0x130));
        c.lq(30, (c.g[SP][0] as u32).wrapping_add(0x120));
        c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x110));
        c.lwc1(23, (c.g[SP][0] as u32).wrapping_add(0x1c8));
        c.lwc1(22, (c.g[SP][0] as u32).wrapping_add(0x1c0));
        c.lwc1(21, (c.g[SP][0] as u32).wrapping_add(0x1b8));
        c.lwc1(20, (c.g[SP][0] as u32).wrapping_add(0x1b0));
        let t = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x1d0));
        c.pc = t;
        return Ok(());
    });
}



/// `DebugMenu_StartMultiplayer` (0x0017d0a8): the normal entry, converted from the generated body
/// (a `match pc` / labelled-block body: every register, cycle and call kept).
/// Any other `pc` (a resume after an unwound callee or event) runs the
/// generated body (at install: its `__generated` alias).
pub fn oc817_debug_menu_start_multiplayer(c: &mut Cpu) {
    if c.pc != 0x0017d0a8 {
        return oc817_debug_menu_start_multiplayer_resume(c);
    }
    guest(c, |c| {
        let mut pc: u32 = 0x0017d0a8;
        loop {
            match pc {
                0x0017d0a8 => {
                    c.cycles += 12;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x60));
                    c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                    c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x40));
                    c.g[A1][0] = 0x7;
                    c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x50));
                    c.sd((c.g[SP][0] as u32).wrapping_add(0x30), c.g[RA][0]);
                    c.g[RA][0] = sx(0x0017d0c8);
                    c.g[A0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x78));
                    call_ptr(c, 0x0014dd58, 0x0017d0c8)?;
                    c.g[V1][0] = 0x530000;
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x4b30));
                    let t = c.g[V0][0] == 0u64;
                    c.g[S1][0] = c.g[V1][0];
                    if t {
                        pc = 0x0017d1a4;
                        continue;
                    }
                    pc = 0x0017d0d8;
                    continue;
                }
                0x0017d0d8 => {
                    c.cycles += 8;
                    c.g[A0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x238));
                    c.g[RA][0] = sx(0x0017d0e4);
                    c.g[A1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x20));
                    call_ptr(c, 0x00256038, 0x0017d0e4)?;
                    c.g[V0][0] = 0xa0a0000;
                    c.g[V1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x20));
                    c.g[V0][0] = c.g[V0][0] | 0x3519;
                    let t = c.g[V1][0] != c.g[V0][0];
                    c.g[V0][0] = 0x460000;
                    if t {
                        pc = 0x0017d108;
                        continue;
                    }
                    pc = 0x0017d0f8;
                    continue;
                }
                0x0017d0f8 => {
                    c.cycles += 4;
                    c.g[V0][0] = 0x460000;
                    c.g[V1][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x2fe8));
                    let t = true;
                    c.g[A0][0] = c.ld((c.g[V0][0] as u32).wrapping_sub(0x2fe8));
                    if t {
                        pc = 0x0017d110;
                        continue;
                    }
                    pc = 0x0017d108;
                    continue;
                }
                0x0017d108 => {
                    c.cycles += 2;
                    c.g[V1][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x2fd8));
                    c.g[A0][0] = c.ld((c.g[V0][0] as u32).wrapping_sub(0x2fd8));
                    pc = 0x0017d110;
                    continue;
                }
                0x0017d110 => {
                    c.cycles += 7;
                    c.g[A1][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x8));
                    c.sd(c.g[SP][0] as u32, c.g[A0][0]);
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x8), c.g[A1][0]);
                    c.g[V1][0] = sx((c.g[S1][0] as u32).wrapping_add(0x4b30));
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x8));
                    let t = c.g[V0][0] == 0u64;
                    c.g[A1][0] = c.g[SP][0];
                    if t {
                        pc = 0x0017d13c;
                        continue;
                    }
                    pc = 0x0017d12c;
                    continue;
                }
                0x0017d12c => {
                    c.cycles += 4;
                    c.g[A2][0] = c.lhu((c.g[V1][0] as u32).wrapping_add(0xc));
                    c.g[A0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x238));
                    let t = true;
                    c.g[A3][0] = 0x1;
                    if t {
                        pc = 0x0017d148;
                        continue;
                    }
                    pc = 0x0017d13c;
                    continue;
                }
                0x0017d13c => {
                    c.cycles += 3;
                    c.g[A2][0] = c.lhu((c.g[V1][0] as u32).wrapping_add(0xc));
                    c.g[A0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x238));
                    c.g[A3][0] = 0u64;
                    pc = 0x0017d148;
                    continue;
                }
                0x0017d148 => {
                    c.cycles += 4;
                    c.g[RA][0] = sx(0x0017d150);
                    call_ptr(c, 0x00255bf8, 0x0017d150)?;
                    let t = true;
                    c.g[S0][0] = c.g[V0][0];
                    if t {
                        pc = 0x0017d170;
                        continue;
                    }
                    pc = 0x0017d158;
                    continue;
                }
                0x0017d158 => {
                    c.cycles += 6;
                    c.g[RA][0] = sx(0x0017d160);
                    c.g[A0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x238));
                    call_ptr(c, 0x00255a20, 0x0017d160)?;
                    c.g[RA][0] = sx(0x0017d168);
                    c.g[A0][0] = 0u64;
                    call_ptr(c, 0x003e5928, 0x0017d168)?;
                    c.g[RA][0] = sx(0x0017d170);
                    c.g[A0][0] = 0x1;
                    call_ptr(c, 0x003e52b0, 0x0017d170)?;
                    pc = 0x0017d170;
                    continue;
                }
                0x0017d170 => {
                    c.cycles += 5;
                    c.g[A0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x238));
                    c.g[RA][0] = sx(0x0017d17c);
                    c.g[A1][0] = c.g[S0][0];
                    call_ptr(c, 0x00255d50, 0x0017d17c)?;
                    let t = c.g[V0][0] == 0u64;
                    c.g[V0][0] = sx((c.g[S1][0] as u32).wrapping_add(0x4b30));
                    if t {
                        if back_edge_unwinds(c, 0x0017d158) {
                            return Ok(());
                        }
                        pc = 0x0017d158;
                        continue;
                    }
                    pc = 0x0017d184;
                    continue;
                }
                0x0017d184 => {
                    c.cycles += 8;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x0017d190);
                    c.g[A1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x8));
                    call_ptr(c, 0x00256bf8, 0x0017d190)?;
                    c.g[A0][0] = c.lw((c.g[GP][0] as u32).wrapping_add(0x304));
                    c.g[RA][0] = sx(0x0017d19c);
                    c.g[A1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x20));
                    call_ptr(c, 0x00266d58, 0x0017d19c)?;
                    c.g[RA][0] = sx(0x0017d1a4);
                    c.g[A0][0] = c.lw((c.g[GP][0] as u32).wrapping_add(0x304));
                    call_ptr(c, 0x00266e30, 0x0017d1a4)?;
                    pc = 0x0017d1a4;
                    continue;
                }
                0x0017d1a4 => {
                    c.cycles += 5;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x50));
                    c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x40));
                    c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x30));
                    let t = c.g[RA][0] as u32;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x60));
                    c.pc = t;
                    return Ok(());
                }
                _ => {
                    c.jump_out(pc, 0x0017d0a8, 0x0017d1b8);
                    return Ok(());
                }
            }
        }
    });
}

/// Native resume of `oc817_debug_menu_start_multiplayer` (converted from the `generated` body): any entry
/// other than 0x0017d0a8, after an unwound callee or event.
#[allow(
    unreachable_code,
    unused_assignments,
    unused_labels,
    unused_mut,
    unused_variables
)]
fn oc817_debug_menu_start_multiplayer_resume(c: &mut Cpu) {
    guest(c, |c| {
        let mut pc: u32 = c.pc;
        loop {
            match pc {
                0x0017d0a8 => {
                    c.cycles += 12;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x60));
                    c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                    c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x40));
                    c.g[A1][0] = 0x7;
                    c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x50));
                    c.sd((c.g[SP][0] as u32).wrapping_add(0x30), c.g[RA][0]);
                    c.g[RA][0] = sx(0x0017d0c8);
                    c.g[A0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x78));
                    call_ptr(c, 0x0014dd58, 0x0017d0c8)?;
                    c.g[V1][0] = 0x530000;
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x4b30));
                    let t = c.g[V0][0] == 0u64;
                    c.g[S1][0] = c.g[V1][0];
                    if t {
                        pc = 0x0017d1a4;
                        continue;
                    }
                    pc = 0x0017d0d8;
                    continue;
                }
                0x0017d0d8 => {
                    c.cycles += 8;
                    c.g[A0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x238));
                    c.g[RA][0] = sx(0x0017d0e4);
                    c.g[A1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x20));
                    call_ptr(c, 0x00256038, 0x0017d0e4)?;
                    c.g[V0][0] = 0xa0a0000;
                    c.g[V1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x20));
                    c.g[V0][0] = c.g[V0][0] | 0x3519;
                    let t = c.g[V1][0] != c.g[V0][0];
                    c.g[V0][0] = 0x460000;
                    if t {
                        pc = 0x0017d108;
                        continue;
                    }
                    pc = 0x0017d0f8;
                    continue;
                }
                0x0017d0f8 => {
                    c.cycles += 4;
                    c.g[V0][0] = 0x460000;
                    c.g[V1][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x2fe8));
                    let t = true;
                    c.g[A0][0] = c.ld((c.g[V0][0] as u32).wrapping_sub(0x2fe8));
                    if t {
                        pc = 0x0017d110;
                        continue;
                    }
                    pc = 0x0017d108;
                    continue;
                }
                0x0017d108 => {
                    c.cycles += 2;
                    c.g[V1][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x2fd8));
                    c.g[A0][0] = c.ld((c.g[V0][0] as u32).wrapping_sub(0x2fd8));
                    pc = 0x0017d110;
                    continue;
                }
                0x0017d110 => {
                    c.cycles += 7;
                    c.g[A1][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x8));
                    c.sd(c.g[SP][0] as u32, c.g[A0][0]);
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x8), c.g[A1][0]);
                    c.g[V1][0] = sx((c.g[S1][0] as u32).wrapping_add(0x4b30));
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x8));
                    let t = c.g[V0][0] == 0u64;
                    c.g[A1][0] = c.g[SP][0];
                    if t {
                        pc = 0x0017d13c;
                        continue;
                    }
                    pc = 0x0017d12c;
                    continue;
                }
                0x0017d12c => {
                    c.cycles += 4;
                    c.g[A2][0] = c.lhu((c.g[V1][0] as u32).wrapping_add(0xc));
                    c.g[A0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x238));
                    let t = true;
                    c.g[A3][0] = 0x1;
                    if t {
                        pc = 0x0017d148;
                        continue;
                    }
                    pc = 0x0017d13c;
                    continue;
                }
                0x0017d13c => {
                    c.cycles += 3;
                    c.g[A2][0] = c.lhu((c.g[V1][0] as u32).wrapping_add(0xc));
                    c.g[A0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x238));
                    c.g[A3][0] = 0u64;
                    pc = 0x0017d148;
                    continue;
                }
                0x0017d148 => {
                    c.cycles += 4;
                    c.g[RA][0] = sx(0x0017d150);
                    call_ptr(c, 0x00255bf8, 0x0017d150)?;
                    let t = true;
                    c.g[S0][0] = c.g[V0][0];
                    if t {
                        pc = 0x0017d170;
                        continue;
                    }
                    pc = 0x0017d158;
                    continue;
                }
                0x0017d158 => {
                    c.cycles += 6;
                    c.g[RA][0] = sx(0x0017d160);
                    c.g[A0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x238));
                    call_ptr(c, 0x00255a20, 0x0017d160)?;
                    c.g[RA][0] = sx(0x0017d168);
                    c.g[A0][0] = 0u64;
                    call_ptr(c, 0x003e5928, 0x0017d168)?;
                    c.g[RA][0] = sx(0x0017d170);
                    c.g[A0][0] = 0x1;
                    call_ptr(c, 0x003e52b0, 0x0017d170)?;
                    pc = 0x0017d170;
                    continue;
                }
                0x0017d170 => {
                    c.cycles += 5;
                    c.g[A0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x238));
                    c.g[RA][0] = sx(0x0017d17c);
                    c.g[A1][0] = c.g[S0][0];
                    call_ptr(c, 0x00255d50, 0x0017d17c)?;
                    let t = c.g[V0][0] == 0u64;
                    c.g[V0][0] = sx((c.g[S1][0] as u32).wrapping_add(0x4b30));
                    if t {
                        if back_edge_unwinds(c, 0x0017d158) {
                            return Ok(());
                        }
                        pc = 0x0017d158;
                        continue;
                    }
                    pc = 0x0017d184;
                    continue;
                }
                0x0017d184 => {
                    c.cycles += 8;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x0017d190);
                    c.g[A1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x8));
                    call_ptr(c, 0x00256bf8, 0x0017d190)?;
                    c.g[A0][0] = c.lw((c.g[GP][0] as u32).wrapping_add(0x304));
                    c.g[RA][0] = sx(0x0017d19c);
                    c.g[A1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x20));
                    call_ptr(c, 0x00266d58, 0x0017d19c)?;
                    c.g[RA][0] = sx(0x0017d1a4);
                    c.g[A0][0] = c.lw((c.g[GP][0] as u32).wrapping_add(0x304));
                    call_ptr(c, 0x00266e30, 0x0017d1a4)?;
                    pc = 0x0017d1a4;
                    continue;
                }
                0x0017d1a4 => {
                    c.cycles += 5;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x50));
                    c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x40));
                    c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x30));
                    let t = c.g[RA][0] as u32;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x60));
                    c.pc = t;
                    return Ok(());
                }
                _ => {
                    c.jump_out(pc, 0x0017d0a8, 0x0017d1b8);
                    return Ok(());
                }
            }
        }
    });
}

/// `dst = src + off` (`addiu`, sign-extended 32-bit result).
pub(crate) fn oc818_lea(c: &mut Cpu, dst: usize, src: usize, off: u32) {
    c.g[dst][0] = sx(r32(c, src).wrapping_add(off));
}






/// Where `LobbyMenu_UpdateState` goes after a state's handler.
#[derive(Clone, Copy)]
pub(crate) enum Oc818Next {
    /// Another handler of the jump table (by its target address).
    Seg(u32),
    /// The tail that reloads the state first (`+1` cycle).
    Pre,
    /// The state comparison (`v0` already holds the state).
    Cmp,
}

/// `cMenuSys_IsActive(&self->menuSys)` into `v0`, `reg = &self->menuSys`.
pub(crate) fn oc818_us_is_active(c: &mut Cpu, reg: usize, ret: u32) -> Flow {
    c.cycles += 5;
    oc818_lea(c, reg, S1, 8);
    c.g[A0][0] = c.g[reg][0];
    call_ptr(c, 0x002c_c098, ret)
}

/// `cMenuSys_PushPage(&self->menuSys, page)`.
pub(crate) fn oc818_us_push(c: &mut Cpu, ret: u32) -> Flow {
    call_ptr(c, 0x002c_c3b8, ret)
}

/// `v0 = self->state`.
pub(crate) fn oc818_us_state(c: &mut Cpu) {
    c.g[V0][0] = c.lw(r32(c, S1).wrapping_add(4));
}

/// One state handler of `LobbyMenu_UpdateState`, entered at the generated
/// block `target` of its jump table.
pub(crate) fn oc818_us_handler(c: &mut Cpu, target: u32) -> Result<Oc818Next, Unwound> {
    use Oc818Next::*;
    Ok(match target {
        // State 0: connect the network layer.
        0x0017_db5c => {
            c.cycles += 5;
            c.g[A0][0] = c.lw(r32(c, GP).wrapping_sub(0x238));
            c.g[V0][0] = c.lw(r32(c, A0).wrapping_add(0x20));
            c.g[V0][0] ^= 1;
            let busy = c.g[V0][0] != 0;
            c.g[V0][0] = 1;
            if !busy {
                c.cycles += 3;
                c.g[A1][0] = 0;
                call_ptr(c, 0x0025_5f50, 0x0017_db78)?;
                c.g[V0][0] = 1;
            }
            c.cycles += 2;
            c.sw(r32(c, S1).wrapping_add(4), c.g[V0][0]);
            Pre
        }
        // State 1: wait for the connection.
        0x0017_db84 => {
            c.cycles += 6;
            c.g[V1][0] = c.lw(r32(c, GP).wrapping_sub(0x238));
            c.g[V0][0] = c.lw(r32(c, V1).wrapping_add(0x20));
            c.g[V0][0] = sx(r32(c, V0).wrapping_sub(3));
            c.g[V0][0] = (c.g[V0][0] < 2) as u64;
            if c.g[V0][0] != 0 {
                oc818_us_state(c);
                Cmp
            } else {
                c.cycles += 6;
                c.g[A0][0] = c.lw(r32(c, GP).wrapping_sub(0xc8));
                c.g[A1][0] = 0;
                call_ptr(c, 0x0025_b6d8, 0x0017_dba8)?;
                c.g[V0][0] = 2;
                c.sw(r32(c, S1).wrapping_add(4), c.g[V0][0]);
                Pre
            }
        }
        // State 13: push the abort page.
        0x0017_dbb4 => {
            oc818_us_is_active(c, S0, 0x0017_dbc0)?;
            if c.g[V0][0] != 0 {
                oc818_us_state(c);
                Cmp
            } else {
                c.cycles += 5;
                c.g[A0][0] = c.g[S0][0];
                oc818_lea(c, A1, S1, 0x1aac);
                oc818_us_push(c, 0x0017_dbd4)?;
                oc818_us_state(c);
                Cmp
            }
        }
        // State 17: occupants page, state 12.
        0x0017_dbdc => {
            oc818_us_is_active(c, S0, 0x0017_dbe8)?;
            if c.g[V0][0] != 0 {
                oc818_us_state(c);
                Cmp
            } else {
                c.cycles += 7;
                c.g[V0][0] = 0xc;
                c.g[A0][0] = c.g[S0][0];
                c.sw(r32(c, S1).wrapping_add(4), c.g[V0][0]);
                oc818_lea(c, A1, S1, 0x1044);
                oc818_us_push(c, 0x0017_dc04)?;
                oc818_us_state(c);
                Cmp
            }
        }
        // State 24: occupants page, then state 12.
        0x0017_dc0c => {
            oc818_us_is_active(c, S0, 0x0017_dc18)?;
            if c.g[V0][0] != 0 {
                oc818_us_state(c);
                Cmp
            } else {
                c.cycles += 6;
                c.g[A0][0] = c.g[S0][0];
                oc818_lea(c, A1, S1, 0x1044);
                oc818_us_push(c, 0x0017_dc2c)?;
                c.g[V0][0] = 0xc;
                c.sw(r32(c, S1).wrapping_add(4), c.g[V0][0]);
                Pre
            }
        }
        // States 21 and 20: login page, state 3.
        0x0017_dc38 | 0x0017_dc5c => {
            let ret = if target == 0x0017_dc38 {
                0x0017_dc44
            } else {
                0x0017_dc68
            };
            oc818_us_is_active(c, S0, ret)?;
            if c.g[V0][0] != 0 {
                oc818_us_state(c);
                Cmp
            } else {
                c.cycles += 4;
                c.g[V0][0] = 3;
                c.g[A0][0] = c.g[S0][0];
                c.sw(r32(c, S1).wrapping_add(4), c.g[V0][0]);
                Seg(0x0017_dda8)
            }
        }
        // States 18 and 19: back to state 0 once the menu is gone.
        0x0017_dc80 => {
            c.cycles += 4;
            oc818_lea(c, A0, S1, 8);
            call_ptr(c, 0x002c_c098, 0x0017_dc88)?;
            if c.g[V0][0] == 0 {
                c.sw(r32(c, S1).wrapping_add(4), 0);
                Pre
            } else {
                c.cycles += 2;
                oc818_us_state(c);
                Cmp
            }
        }
        // State 22: persona page, state 6.
        0x0017_dc98 => {
            oc818_us_is_active(c, S2, 0x0017_dca4)?;
            if c.g[V0][0] != 0 {
                oc818_us_state(c);
                Cmp
            } else {
                c.cycles += 10;
                oc818_lea(c, S0, S1, 0x74c);
                c.g[A1][0] = c.lw(r32(c, GP).wrapping_sub(0xc8));
                c.g[A0][0] = c.g[S0][0];
                call_ptr(c, 0x001d_b418, 0x0017_dcbc)?;
                c.g[A0][0] = c.g[S2][0];
                c.g[A1][0] = c.g[S0][0];
                oc818_us_push(c, 0x0017_dcc8)?;
                c.g[V0][0] = 6;
                c.sw(r32(c, S1).wrapping_add(4), c.g[V0][0]);
                Pre
            }
        }
        // State 23: room page, state 10.
        0x0017_dcd4 => {
            oc818_us_is_active(c, S0, 0x0017_dce0)?;
            if c.g[V0][0] != 0 {
                oc818_us_state(c);
                Cmp
            } else {
                c.cycles += 6;
                c.g[A0][0] = c.g[S0][0];
                oc818_lea(c, A1, S1, 0xd2c);
                oc818_us_push(c, 0x0017_dcf4)?;
                c.g[V0][0] = 0xa;
                c.sw(r32(c, S1).wrapping_add(4), c.g[V0][0]);
                Pre
            }
        }
        // States 15 and 6: re-push the challenge / persona page when no
        // page is up.
        0x0017_dd00 | 0x0017_dd1c => {
            let (page, ret) = if target == 0x0017_dd00 {
                (0x18c0, 0x0017_dd14)
            } else {
                (0x74c, 0x0017_dd30)
            };
            c.cycles += 3;
            c.g[V0][0] = c.lw(r32(c, S1).wrapping_add(8));
            let up = c.g[V0][0] != 0;
            oc818_lea(c, A0, S1, 8);
            if up {
                Pre
            } else {
                c.cycles += 4;
                oc818_lea(c, A1, S1, page);
                oc818_us_push(c, ret)?;
                oc818_us_state(c);
                Cmp
            }
        }
        // State 10: room list.
        0x0017_dd38 => {
            c.cycles += 4;
            c.g[V0][0] = c.lw(r32(c, S1).wrapping_add(8));
            oc818_lea(c, A0, S1, 8);
            let up = c.g[V0][0] != 0;
            oc818_lea(c, S0, S1, 0xd2c);
            if !up {
                c.cycles += 2;
                c.g[A1][0] = c.g[S0][0];
                oc818_us_push(c, 0x0017_dd50)?;
            }
            c.cycles += 5;
            c.g[A1][0] = c.lw(r32(c, GP).wrapping_sub(0xc8));
            c.g[A0][0] = c.g[S0][0];
            call_ptr(c, 0x001d_b528, 0x0017_dd5c)?;
            oc818_us_state(c);
            Cmp
        }
        // State 12: occupants list, or leave the room.
        0x0017_dd64 => {
            c.cycles += 3;
            c.g[V0][0] = c.lw(r32(c, S1).wrapping_add(8));
            let up = c.g[V0][0] != 0;
            c.g[A1][0] = c.lw(r32(c, GP).wrapping_sub(0xc8));
            if !up {
                c.cycles += 7;
                c.g[A0][0] = c.lw(r32(c, GP).wrapping_sub(0xc8));
                c.g[A1][0] = u64::MAX;
                c.g[A2][0] = 0;
                call_ptr(c, 0x0025_d800, 0x0017_dd80)?;
                c.g[V0][0] = 0xb;
                c.sw(r32(c, S1).wrapping_add(4), c.g[V0][0]);
                Pre
            } else {
                c.cycles += 4;
                oc818_lea(c, A0, S1, 0x1044);
                call_ptr(c, 0x001d_b620, 0x0017_dd94)?;
                oc818_us_state(c);
                Cmp
            }
        }
        // State 3: re-push the login page when no page is up.
        0x0017_dd9c => {
            c.cycles += 3;
            c.g[V0][0] = c.lw(r32(c, S1).wrapping_add(8));
            let up = c.g[V0][0] != 0;
            oc818_lea(c, A0, S1, 8);
            if up {
                Pre
            } else {
                Seg(0x0017_dda8)
            }
        }
        // Push the login page (`a0 = &menuSys`).
        0x0017_dda8 => {
            c.cycles += 4;
            oc818_lea(c, A1, S1, 0x70);
            oc818_us_push(c, 0x0017_ddb0)?;
            oc818_us_state(c);
            Cmp
        }
        // State 14: occupants page, state 12.
        0x0017_ddb8 => {
            c.cycles += 3;
            c.g[V0][0] = c.lw(r32(c, S1).wrapping_add(8));
            let up = c.g[V0][0] != 0;
            oc818_lea(c, A0, S1, 8);
            if up {
                Pre
            } else {
                c.cycles += 6;
                c.g[V0][0] = 0xc;
                oc818_lea(c, A1, S1, 0x1044);
                c.sw(r32(c, S1).wrapping_add(4), c.g[V0][0]);
                oc818_us_push(c, 0x0017_ddd4)?;
                oc818_us_state(c);
                Cmp
            }
        }
        // State 16: when the game channel is up, start the pre-game load.
        0x0017_dddc => {
            c.cycles += 5;
            c.g[A0][0] = c.lw(r32(c, GP).wrapping_sub(0x238));
            c.g[A1][0] = c.lw(r32(c, S1).wrapping_add(0x1c10));
            call_ptr(c, 0x0025_5d50, 0x0017_dde8)?;
            let down = c.g[V0][0] == 0;
            c.g[V0][0] = c.lw(r32(c, GP).wrapping_sub(0xc8));
            if !down {
                c.cycles += 22;
                c.g[A0][0] = c.lw(r32(c, S1).wrapping_add(0x1c10));
                c.g[A1][0] = c.lw(r32(c, V0).wrapping_add(0xb4));
                call_ptr(c, 0x0025_6bf8, 0x0017_ddfc)?;
                c.g[A1][0] = 0x46_0000;
                c.g[A3][0] = 0;
                c.g[A2][0] = 0x100;
                c.g[A1][0] = sx(r32(c, A1).wrapping_sub(0x31a0));
                c.g[A0][0] = 8;
                call_ptr(c, 0x0031_7d70, 0x0017_de14)?;
                c.g[A0][0] = c.g[V0][0];
                call_ptr(c, 0x0023_2720, 0x0017_de1c)?;
                c.g[A0][0] = c.lw(r32(c, GP).wrapping_sub(0x848));
                c.g[A1][0] = c.g[V0][0];
                call_ptr(c, 0x0031_6ef8, 0x0017_de28)?;
                c.g[A0][0] = c.lw(r32(c, GP).wrapping_sub(0x238));
                c.g[A1][0] = c.g[SP][0];
                call_ptr(c, 0x0025_6038, 0x0017_de34)?;
                c.g[A0][0] = c.lw(r32(c, GP).wrapping_add(0x304));
                c.g[A1][0] = c.lw(sp(c));
                call_ptr(c, 0x0026_6d58, 0x0017_de40)?;
                c.g[A0][0] = c.lw(r32(c, GP).wrapping_add(0x304));
                call_ptr(c, 0x0026_6e30, 0x0017_de48)?;
            }
            Pre
        }
        // Not a handled state (a table entry of 0x17de48).
        _ => Pre,
    })
}

/// `void LobbyMenu_UpdateState(LobbyMenu* self)` (0x17db18): the lobby
/// menu's state machine. Run the handler of the current state (a jump table
/// of 25 entries: connect, log in, persona and room pages, occupants, start
/// of the pre-game load); repeat while a handler changed the state.
pub fn lobby_menu_update_state(c: &mut Cpu) {
    if c.pc != 0x0017_db18 {
        return lobby_menu_update_state_resume(c);
    }
    guest(c, |c| {
        c.cycles += 8;
        let frame = Frame::open(c, 0x60);
        frame.save(c, S1, 0x40);
        frame.save(c, S0, 0x50);
        c.g[S1][0] = c.g[A0][0];
        frame.save(c, S2, 0x30);
        frame.save(c, S3, 0x20);
        frame.save_ra(c, 0x10);
        c.g[S3][0] = c.lw(r32(c, S1).wrapping_add(4));
        loop {
            c.cycles += 3;
            c.g[V0][0] = (c.g[S3][0] < 0x19) as u64;
            let out = c.g[V0][0] == 0;
            c.g[V0][0] = 0x46_0000;
            let mut next = if out {
                Oc818Next::Pre
            } else {
                c.cycles += 6;
                c.g[V1][0] = sx(r32(c, S3) << 2);
                c.g[V0][0] = sx(r32(c, V0).wrapping_sub(0x2e20));
                c.g[V1][0] = sx(r32(c, V1).wrapping_add(r32(c, V0)));
                c.g[A0][0] = c.lw(r32(c, V1));
                let target = r32(c, A0);
                match target {
                    0x0017_db5c | 0x0017_db84 | 0x0017_dbb4 | 0x0017_dbdc | 0x0017_dc0c
                    | 0x0017_dc38 | 0x0017_dc5c | 0x0017_dc80 | 0x0017_dc98 | 0x0017_dcd4
                    | 0x0017_dd00 | 0x0017_dd1c | 0x0017_dd38 | 0x0017_dd64 | 0x0017_dd9c
                    | 0x0017_ddb8 | 0x0017_dddc => Oc818Next::Seg(target),
                    0x0017_de48 => Oc818Next::Pre,
                    _ => {
                        c.jump_out(target, 0x0017_db18, 0x0017_de70);
                        return Ok(());
                    }
                }
            };
            loop {
                match next {
                    Oc818Next::Seg(target) => next = oc818_us_handler(c, target)?,
                    Oc818Next::Pre => {
                        c.cycles += 1;
                        c.g[V0][0] = c.lw(r32(c, S1).wrapping_add(4));
                        break;
                    }
                    Oc818Next::Cmp => break,
                }
            }
            c.cycles += 2;
            if c.g[V0][0] != c.g[S3][0] {
                c.g[S3][0] = c.lw(r32(c, S1).wrapping_add(4));
                if event_due(c) {
                    deliver_event_here(c, 0x0017_db38);
                }
                continue;
            }
            c.cycles += 7;
            frame.restore(c, S0, 0x50);
            frame.restore(c, S1, 0x40);
            frame.restore(c, S2, 0x30);
            frame.restore(c, S3, 0x20);
            frame.restore_ra(c, 0x10);
            frame.close(c);
            return Ok(());
        }
    })
}

/// Native resume of `lobby_menu_update_state` (converted from the `entries` body): any entry
/// other than 0x0017db18, after an unwound callee or event.
#[allow(
    unreachable_code,
    unused_assignments,
    unused_labels,
    unused_mut,
    unused_variables
)]
fn lobby_menu_update_state_resume(c: &mut Cpu) {
    guest(c, |c| {
        let mut pc: u32 = c.pc;
        loop {
            match pc {
                0x0017db18 => {
                    c.cycles += 8;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x60));
                    c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x40));
                    c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x50));
                    c.g[S1][0] = c.g[A0][0];
                    c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x30));
                    c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x20));
                    c.sd((c.g[SP][0] as u32).wrapping_add(0x10), c.g[RA][0]);
                    c.g[S3][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x4));
                    pc = 0x0017db38;
                    continue;
                }
                0x0017db38 => {
                    c.cycles += 3;
                    c.g[V0][0] = (c.g[S3][0] < 0x19u64) as u64;
                    let t = c.g[V0][0] == 0u64;
                    c.g[V0][0] = 0x460000;
                    if t {
                        pc = 0x0017de48;
                        continue;
                    }
                    pc = 0x0017db44;
                    continue;
                }
                0x0017db44 => {
                    c.cycles += 6;
                    c.g[V1][0] = sx((c.g[S3][0] as u32) << 2);
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x2e20));
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    c.g[A0][0] = c.lw(c.g[V1][0] as u32);
                    let t = c.g[A0][0] as u32;

                    pc = t;
                    continue;
                }
                0x0017db5c => {
                    c.cycles += 5;
                    c.g[A0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x238));
                    c.g[V0][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x20));
                    c.g[V0][0] = c.g[V0][0] ^ 0x1;
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = 0x1;
                    if t {
                        pc = 0x0017db7c;
                        continue;
                    }
                    pc = 0x0017db70;
                    continue;
                }
                0x0017db70 => {
                    c.cycles += 3;
                    c.g[RA][0] = sx(0x0017db78);
                    c.g[A1][0] = 0u64;
                    call_ptr(c, 0x00255f50, 0x0017db78)?;
                    c.g[V0][0] = 0x1;
                    pc = 0x0017db7c;
                    continue;
                }
                0x0017db7c => {
                    c.cycles += 2;
                    let t = true;
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x4), c.g[V0][0]);
                    if t {
                        pc = 0x0017de48;
                        continue;
                    }
                    pc = 0x0017db84;
                    continue;
                }
                0x0017db84 => {
                    c.cycles += 6;
                    c.g[V1][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x238));
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x20));
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x3));
                    c.g[V0][0] = (c.g[V0][0] < 0x2u64) as u64;

                    if c.g[V0][0] != 0u64 {
                        c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x4));
                        pc = 0x0017de4c;
                        continue;
                    }
                    pc = 0x0017db9c;
                    continue;
                }
                0x0017db9c => {
                    c.cycles += 6;
                    c.g[A0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0xc8));
                    c.g[RA][0] = sx(0x0017dba8);
                    c.g[A1][0] = 0u64;
                    call_ptr(c, 0x0025b6d8, 0x0017dba8)?;
                    c.g[V0][0] = 0x2;
                    let t = true;
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x4), c.g[V0][0]);
                    if t {
                        pc = 0x0017de48;
                        continue;
                    }
                    pc = 0x0017dbb4;
                    continue;
                }
                0x0017dbb4 => {
                    c.cycles += 5;
                    c.g[S0][0] = sx((c.g[S1][0] as u32).wrapping_add(0x8));
                    c.g[RA][0] = sx(0x0017dbc0);
                    c.g[A0][0] = c.g[S0][0];
                    call_ptr(c, 0x002cc098, 0x0017dbc0)?;

                    if c.g[V0][0] != 0u64 {
                        c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x4));
                        pc = 0x0017de4c;
                        continue;
                    }
                    pc = 0x0017dbc8;
                    continue;
                }
                0x0017dbc8 => {
                    c.cycles += 5;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x0017dbd4);
                    c.g[A1][0] = sx((c.g[S1][0] as u32).wrapping_add(0x1aac));
                    call_ptr(c, 0x002cc3b8, 0x0017dbd4)?;
                    let t = true;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x4));
                    if t {
                        pc = 0x0017de4c;
                        continue;
                    }
                    pc = 0x0017dbdc;
                    continue;
                }
                0x0017dbdc => {
                    c.cycles += 5;
                    c.g[S0][0] = sx((c.g[S1][0] as u32).wrapping_add(0x8));
                    c.g[RA][0] = sx(0x0017dbe8);
                    c.g[A0][0] = c.g[S0][0];
                    call_ptr(c, 0x002cc098, 0x0017dbe8)?;

                    if c.g[V0][0] != 0u64 {
                        c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x4));
                        pc = 0x0017de4c;
                        continue;
                    }
                    pc = 0x0017dbf0;
                    continue;
                }
                0x0017dbf0 => {
                    c.cycles += 7;
                    c.g[V0][0] = 0xc;
                    c.g[A0][0] = c.g[S0][0];
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x4), c.g[V0][0]);
                    c.g[RA][0] = sx(0x0017dc04);
                    c.g[A1][0] = sx((c.g[S1][0] as u32).wrapping_add(0x1044));
                    call_ptr(c, 0x002cc3b8, 0x0017dc04)?;
                    let t = true;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x4));
                    if t {
                        pc = 0x0017de4c;
                        continue;
                    }
                    pc = 0x0017dc0c;
                    continue;
                }
                0x0017dc0c => {
                    c.cycles += 5;
                    c.g[S0][0] = sx((c.g[S1][0] as u32).wrapping_add(0x8));
                    c.g[RA][0] = sx(0x0017dc18);
                    c.g[A0][0] = c.g[S0][0];
                    call_ptr(c, 0x002cc098, 0x0017dc18)?;

                    if c.g[V0][0] != 0u64 {
                        c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x4));
                        pc = 0x0017de4c;
                        continue;
                    }
                    pc = 0x0017dc20;
                    continue;
                }
                0x0017dc20 => {
                    c.cycles += 6;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x0017dc2c);
                    c.g[A1][0] = sx((c.g[S1][0] as u32).wrapping_add(0x1044));
                    call_ptr(c, 0x002cc3b8, 0x0017dc2c)?;
                    c.g[V0][0] = 0xc;
                    let t = true;
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x4), c.g[V0][0]);
                    if t {
                        pc = 0x0017de48;
                        continue;
                    }
                    pc = 0x0017dc38;
                    continue;
                }
                0x0017dc38 => {
                    c.cycles += 5;
                    c.g[S0][0] = sx((c.g[S1][0] as u32).wrapping_add(0x8));
                    c.g[RA][0] = sx(0x0017dc44);
                    c.g[A0][0] = c.g[S0][0];
                    call_ptr(c, 0x002cc098, 0x0017dc44)?;

                    if c.g[V0][0] != 0u64 {
                        c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x4));
                        pc = 0x0017de4c;
                        continue;
                    }
                    pc = 0x0017dc4c;
                    continue;
                }
                0x0017dc4c => {
                    c.cycles += 4;
                    c.g[V0][0] = 0x3;
                    c.g[A0][0] = c.g[S0][0];
                    let t = true;
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x4), c.g[V0][0]);
                    if t {
                        pc = 0x0017dda8;
                        continue;
                    }
                    pc = 0x0017dc5c;
                    continue;
                }
                0x0017dc5c => {
                    c.cycles += 5;
                    c.g[S0][0] = sx((c.g[S1][0] as u32).wrapping_add(0x8));
                    c.g[RA][0] = sx(0x0017dc68);
                    c.g[A0][0] = c.g[S0][0];
                    call_ptr(c, 0x002cc098, 0x0017dc68)?;

                    if c.g[V0][0] != 0u64 {
                        c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x4));
                        pc = 0x0017de4c;
                        continue;
                    }
                    pc = 0x0017dc70;
                    continue;
                }
                0x0017dc70 => {
                    c.cycles += 4;
                    c.g[V0][0] = 0x3;
                    c.g[A0][0] = c.g[S0][0];
                    let t = true;
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x4), c.g[V0][0]);
                    if t {
                        pc = 0x0017dda8;
                        continue;
                    }
                    pc = 0x0017dc80;
                    continue;
                }
                0x0017dc80 => {
                    c.cycles += 4;
                    c.g[RA][0] = sx(0x0017dc88);
                    c.g[A0][0] = sx((c.g[S1][0] as u32).wrapping_add(0x8));
                    call_ptr(c, 0x002cc098, 0x0017dc88)?;

                    if c.g[V0][0] == 0u64 {
                        c.sw((c.g[S1][0] as u32).wrapping_add(0x4), 0u64);
                        pc = 0x0017de48;
                        continue;
                    }
                    pc = 0x0017dc90;
                    continue;
                }
                0x0017dc90 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x4));
                    if t {
                        pc = 0x0017de4c;
                        continue;
                    }
                    pc = 0x0017dc98;
                    continue;
                }
                0x0017dc98 => {
                    c.cycles += 5;
                    c.g[S2][0] = sx((c.g[S1][0] as u32).wrapping_add(0x8));
                    c.g[RA][0] = sx(0x0017dca4);
                    c.g[A0][0] = c.g[S2][0];
                    call_ptr(c, 0x002cc098, 0x0017dca4)?;

                    if c.g[V0][0] != 0u64 {
                        c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x4));
                        pc = 0x0017de4c;
                        continue;
                    }
                    pc = 0x0017dcac;
                    continue;
                }
                0x0017dcac => {
                    c.cycles += 10;
                    c.g[S0][0] = sx((c.g[S1][0] as u32).wrapping_add(0x74c));
                    c.g[A1][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0xc8));
                    c.g[RA][0] = sx(0x0017dcbc);
                    c.g[A0][0] = c.g[S0][0];
                    call_ptr(c, 0x001db418, 0x0017dcbc)?;
                    c.g[A0][0] = c.g[S2][0];
                    c.g[RA][0] = sx(0x0017dcc8);
                    c.g[A1][0] = c.g[S0][0];
                    call_ptr(c, 0x002cc3b8, 0x0017dcc8)?;
                    c.g[V0][0] = 0x6;
                    let t = true;
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x4), c.g[V0][0]);
                    if t {
                        pc = 0x0017de48;
                        continue;
                    }
                    pc = 0x0017dcd4;
                    continue;
                }
                0x0017dcd4 => {
                    c.cycles += 5;
                    c.g[S0][0] = sx((c.g[S1][0] as u32).wrapping_add(0x8));
                    c.g[RA][0] = sx(0x0017dce0);
                    c.g[A0][0] = c.g[S0][0];
                    call_ptr(c, 0x002cc098, 0x0017dce0)?;

                    if c.g[V0][0] != 0u64 {
                        c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x4));
                        pc = 0x0017de4c;
                        continue;
                    }
                    pc = 0x0017dce8;
                    continue;
                }
                0x0017dce8 => {
                    c.cycles += 6;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x0017dcf4);
                    c.g[A1][0] = sx((c.g[S1][0] as u32).wrapping_add(0xd2c));
                    call_ptr(c, 0x002cc3b8, 0x0017dcf4)?;
                    c.g[V0][0] = 0xa;
                    let t = true;
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x4), c.g[V0][0]);
                    if t {
                        pc = 0x0017de48;
                        continue;
                    }
                    pc = 0x0017dd00;
                    continue;
                }
                0x0017dd00 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    let t = c.g[V0][0] != 0u64;
                    c.g[A0][0] = sx((c.g[S1][0] as u32).wrapping_add(0x8));
                    if t {
                        pc = 0x0017de48;
                        continue;
                    }
                    pc = 0x0017dd0c;
                    continue;
                }
                0x0017dd0c => {
                    c.cycles += 4;
                    c.g[RA][0] = sx(0x0017dd14);
                    c.g[A1][0] = sx((c.g[S1][0] as u32).wrapping_add(0x18c0));
                    call_ptr(c, 0x002cc3b8, 0x0017dd14)?;
                    let t = true;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x4));
                    if t {
                        pc = 0x0017de4c;
                        continue;
                    }
                    pc = 0x0017dd1c;
                    continue;
                }
                0x0017dd1c => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    let t = c.g[V0][0] != 0u64;
                    c.g[A0][0] = sx((c.g[S1][0] as u32).wrapping_add(0x8));
                    if t {
                        pc = 0x0017de48;
                        continue;
                    }
                    pc = 0x0017dd28;
                    continue;
                }
                0x0017dd28 => {
                    c.cycles += 4;
                    c.g[RA][0] = sx(0x0017dd30);
                    c.g[A1][0] = sx((c.g[S1][0] as u32).wrapping_add(0x74c));
                    call_ptr(c, 0x002cc3b8, 0x0017dd30)?;
                    let t = true;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x4));
                    if t {
                        pc = 0x0017de4c;
                        continue;
                    }
                    pc = 0x0017dd38;
                    continue;
                }
                0x0017dd38 => {
                    c.cycles += 4;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    c.g[A0][0] = sx((c.g[S1][0] as u32).wrapping_add(0x8));
                    let t = c.g[V0][0] != 0u64;
                    c.g[S0][0] = sx((c.g[S1][0] as u32).wrapping_add(0xd2c));
                    if t {
                        pc = 0x0017dd50;
                        continue;
                    }
                    pc = 0x0017dd48;
                    continue;
                }
                0x0017dd48 => {
                    c.cycles += 2;
                    c.g[RA][0] = sx(0x0017dd50);
                    c.g[A1][0] = c.g[S0][0];
                    call_ptr(c, 0x002cc3b8, 0x0017dd50)?;
                    pc = 0x0017dd50;
                    continue;
                }
                0x0017dd50 => {
                    c.cycles += 5;
                    c.g[A1][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0xc8));
                    c.g[RA][0] = sx(0x0017dd5c);
                    c.g[A0][0] = c.g[S0][0];
                    call_ptr(c, 0x001db528, 0x0017dd5c)?;
                    let t = true;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x4));
                    if t {
                        pc = 0x0017de4c;
                        continue;
                    }
                    pc = 0x0017dd64;
                    continue;
                }
                0x0017dd64 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    let t = c.g[V0][0] != 0u64;
                    c.g[A1][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0xc8));
                    if t {
                        pc = 0x0017dd8c;
                        continue;
                    }
                    pc = 0x0017dd70;
                    continue;
                }
                0x0017dd70 => {
                    c.cycles += 7;
                    c.g[A0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0xc8));
                    c.g[A1][0] = 0xffffffffffffffff;
                    c.g[RA][0] = sx(0x0017dd80);
                    c.g[A2][0] = 0u64;
                    call_ptr(c, 0x0025d800, 0x0017dd80)?;
                    c.g[V0][0] = 0xb;
                    let t = true;
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x4), c.g[V0][0]);
                    if t {
                        pc = 0x0017de48;
                        continue;
                    }
                    pc = 0x0017dd8c;
                    continue;
                }
                0x0017dd8c => {
                    c.cycles += 4;
                    c.g[RA][0] = sx(0x0017dd94);
                    c.g[A0][0] = sx((c.g[S1][0] as u32).wrapping_add(0x1044));
                    call_ptr(c, 0x001db620, 0x0017dd94)?;
                    let t = true;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x4));
                    if t {
                        pc = 0x0017de4c;
                        continue;
                    }
                    pc = 0x0017dd9c;
                    continue;
                }
                0x0017dd9c => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    let t = c.g[V0][0] != 0u64;
                    c.g[A0][0] = sx((c.g[S1][0] as u32).wrapping_add(0x8));
                    if t {
                        pc = 0x0017de48;
                        continue;
                    }
                    pc = 0x0017dda8;
                    continue;
                }
                0x0017dda8 => {
                    c.cycles += 4;
                    c.g[RA][0] = sx(0x0017ddb0);
                    c.g[A1][0] = sx((c.g[S1][0] as u32).wrapping_add(0x70));
                    call_ptr(c, 0x002cc3b8, 0x0017ddb0)?;
                    let t = true;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x4));
                    if t {
                        pc = 0x0017de4c;
                        continue;
                    }
                    pc = 0x0017ddb8;
                    continue;
                }
                0x0017ddb8 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    let t = c.g[V0][0] != 0u64;
                    c.g[A0][0] = sx((c.g[S1][0] as u32).wrapping_add(0x8));
                    if t {
                        pc = 0x0017de48;
                        continue;
                    }
                    pc = 0x0017ddc4;
                    continue;
                }
                0x0017ddc4 => {
                    c.cycles += 6;
                    c.g[V0][0] = 0xc;
                    c.g[A1][0] = sx((c.g[S1][0] as u32).wrapping_add(0x1044));
                    c.g[RA][0] = sx(0x0017ddd4);
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x4), c.g[V0][0]);
                    call_ptr(c, 0x002cc3b8, 0x0017ddd4)?;
                    let t = true;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x4));
                    if t {
                        pc = 0x0017de4c;
                        continue;
                    }
                    pc = 0x0017dddc;
                    continue;
                }
                0x0017dddc => {
                    c.cycles += 5;
                    c.g[A0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x238));
                    c.g[RA][0] = sx(0x0017dde8);
                    c.g[A1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x1c10));
                    call_ptr(c, 0x00255d50, 0x0017dde8)?;
                    let t = c.g[V0][0] == 0u64;
                    c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0xc8));
                    if t {
                        pc = 0x0017de48;
                        continue;
                    }
                    pc = 0x0017ddf0;
                    continue;
                }
                0x0017ddf0 => {
                    c.cycles += 22;
                    c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x1c10));
                    c.g[RA][0] = sx(0x0017ddfc);
                    c.g[A1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0xb4));
                    call_ptr(c, 0x00256bf8, 0x0017ddfc)?;
                    c.g[A1][0] = 0x460000;
                    c.g[A3][0] = 0u64;
                    c.g[A2][0] = 0x100;
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x31a0));
                    c.g[RA][0] = sx(0x0017de14);
                    c.g[A0][0] = 0x8;
                    call_ptr(c, 0x00317d70, 0x0017de14)?;
                    c.g[RA][0] = sx(0x0017de1c);
                    c.g[A0][0] = c.g[V0][0];
                    call_ptr(c, 0x00232720, 0x0017de1c)?;
                    c.g[A0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                    c.g[RA][0] = sx(0x0017de28);
                    c.g[A1][0] = c.g[V0][0];
                    call_ptr(c, 0x00316ef8, 0x0017de28)?;
                    c.g[A0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x238));
                    c.g[RA][0] = sx(0x0017de34);
                    c.g[A1][0] = c.g[SP][0];
                    call_ptr(c, 0x00256038, 0x0017de34)?;
                    c.g[A0][0] = c.lw((c.g[GP][0] as u32).wrapping_add(0x304));
                    c.g[RA][0] = sx(0x0017de40);
                    c.g[A1][0] = c.lw(c.g[SP][0] as u32);
                    call_ptr(c, 0x00266d58, 0x0017de40)?;
                    c.g[RA][0] = sx(0x0017de48);
                    c.g[A0][0] = c.lw((c.g[GP][0] as u32).wrapping_add(0x304));
                    call_ptr(c, 0x00266e30, 0x0017de48)?;
                    pc = 0x0017de48;
                    continue;
                }
                0x0017de48 => {
                    c.cycles += 1;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x4));
                    pc = 0x0017de4c;
                    continue;
                }
                0x0017de4c => {
                    c.cycles += 2;

                    if c.g[V0][0] != c.g[S3][0] {
                        c.g[S3][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x4));
                        if back_edge_unwinds(c, 0x0017db38) {
                            return Ok(());
                        }
                        pc = 0x0017db38;
                        continue;
                    }
                    pc = 0x0017de54;
                    continue;
                }
                0x0017de54 => {
                    c.cycles += 7;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x50));
                    c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x40));
                    c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x30));
                    c.lq(19, (c.g[SP][0] as u32).wrapping_add(0x20));
                    c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x10));
                    let t = c.g[RA][0] as u32;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x60));
                    c.pc = t;
                    return Ok(());
                }
                _ => {
                    c.jump_out(pc, 0x0017db18, 0x0017de70);
                    return Ok(());
                }
            }
        }
    });
}

/// `void LobbyMenu_StartNetRace(LobbyMenu* self)` (0x17de70): configure the
/// new-race interface (net game, mode 4, no AI), the player interface
/// (players 0 and 1, riders 2..5 cleared) and the network interface (host or
/// guest from the lobby manager), open the game channel to the opponent's
/// address and enter state 16.
pub fn lobby_menu_start_net_race(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 40;
        let frame = Frame::open(c, 0x160);
        frame.save(c, S4, 0x110);
        frame.save(c, S0, 0x150);
        c.g[S4][0] = c.g[A0][0];
        frame.save(c, S1, 0x140);
        frame.save(c, S2, 0x130);
        frame.save(c, S3, 0x120);
        c.g[S2][0] = 2;
        frame.save_ra(c, 0x100);
        c.g[S3][0] = 0x53_0000;
        call_ptr(c, 0x0014_dc80, 0x0017_de9c)?;
        c.g[A0][0] = c.g[V0][0];
        c.g[A1][0] = 0;
        call_ptr(c, 0x0014_dd58, 0x0017_dea8)?;
        c.g[S0][0] = c.g[V0][0];
        c.g[A1][0] = 1;
        c.g[A0][0] = c.g[S0][0];
        call_ptr(c, 0x0014_5108, 0x0017_deb8)?;
        c.g[A0][0] = c.g[S0][0];
        c.g[A1][0] = 4;
        call_ptr(c, 0x0014_4df0, 0x0017_dec4)?;
        c.g[A1][0] = 0;
        c.g[A0][0] = c.g[S0][0];
        call_ptr(c, 0x0014_4d98, 0x0017_ded0)?;
        c.g[V1][0] = 0x53_0000;
        c.g[A0][0] = 1;
        c.sw(r32(c, V1).wrapping_add(0x5c08), 0);
        c.sw(r32(c, GP).wrapping_sub(0x1f38), c.g[A0][0]);
        oc818_start_net_race_vcall(c, S0, 0x0017_def4)?;
        call_ptr(c, 0x0014_dc80, 0x0017_defc)?;
        c.g[A0][0] = c.g[V0][0];
        c.g[A1][0] = 1;
        call_ptr(c, 0x0014_dd58, 0x0017_df08)?;
        c.g[S1][0] = c.g[V0][0];
        c.g[A1][0] = c.g[S2][0];
        loop {
            c.cycles += 11;
            c.g[A0][0] = c.g[S1][0];
            c.g[A2][0] = u64::MAX;
            call_ptr(c, 0x0014_7220, 0x0017_df1c)?;
            c.g[A1][0] = c.g[S2][0];
            c.g[A0][0] = c.g[S1][0];
            c.g[A2][0] = 0;
            c.g[S2][0] = sx(r32(c, S2).wrapping_add(1));
            call_ptr(c, 0x0014_7338, 0x0017_df30)?;
            c.g[V0][0] = ((c.g[S2][0] as i64) < 6) as u64;
            let again = c.g[V0][0] != 0;
            c.g[A1][0] = c.g[S2][0];
            if !again {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, 0x0017_df10);
            }
        }
        c.cycles += 31;
        c.g[A0][0] = c.g[S1][0];
        c.g[A1][0] = 0;
        c.g[A2][0] = 0;
        oc818_lea(c, S0, S3, 0x4b30);
        call_ptr(c, 0x0014_72c8, 0x0017_df50)?;
        c.g[A2][0] = u64::MAX;
        c.g[A1][0] = 1;
        c.g[A0][0] = c.g[S1][0];
        call_ptr(c, 0x0014_72c8, 0x0017_df60)?;
        oc818_start_net_race_vcall(c, S1, 0x0017_df74)?;
        c.g[V0][0] = c.lw(r32(c, GP).wrapping_sub(0x848));
        c.g[A1][0] = 7;
        c.g[A0][0] = c.lw(r32(c, V0).wrapping_add(0x78));
        call_ptr(c, 0x0014_dd58, 0x0017_df84)?;
        c.g[V1][0] = 1;
        c.g[A0][0] = c.lw(r32(c, GP).wrapping_sub(0xc8));
        c.sw(r32(c, S3).wrapping_add(0x4b30), c.g[V1][0]);
        c.g[V1][0] = c.lw(r32(c, A0).wrapping_add(0xb4));
        c.sw(r32(c, S0).wrapping_add(8), c.g[V1][0]);
        c.g[A1][0] = c.lw(r32(c, V0).wrapping_add(0xc));
        c.g[A0][0] = c.lh(r32(c, A1).wrapping_add(8));
        c.g[V1][0] = c.lw(r32(c, A1).wrapping_add(0xc));
        let target = r32(c, V1);
        c.g[A0][0] = sx(r32(c, V0).wrapping_add(r32(c, A0)));
        call_ptr(c, target, 0x0017_dfac)?;
        c.g[V0][0] = c.lw(r32(c, S0).wrapping_add(8));
        let host = c.g[V0][0] == 0;
        c.g[V0][0] = c.lw(r32(c, GP).wrapping_sub(0xc8));
        if host {
            c.cycles += 1;
            c.g[A2][0] = c.lw(r32(c, V0).wrapping_add(0xa8));
        } else {
            c.cycles += 2;
            c.g[A2][0] = c.lw(r32(c, V0).wrapping_add(0xac));
        }
        c.cycles += 27;
        c.g[T1][0] = c.g[A2][0] & 0xff;
        c.g[A3][0] = sx(r32(c, A2) >> 16);
        c.g[T0][0] = sx(r32(c, A2) >> 8);
        c.g[A1][0] = 0x46_0000;
        c.g[A0][0] = c.g[SP][0];
        c.g[T0][0] &= 0xff;
        c.g[A1][0] = sx(r32(c, A1).wrapping_sub(0x3068));
        c.g[A3][0] &= 0xff;
        c.g[A2][0] = sx(r32(c, A2) >> 24);
        call_ptr(c, 0x0041_7828, 0x0017_dfec)?;
        oc818_lea(c, V1, S3, 0x4b30);
        c.g[A0][0] = c.lw(r32(c, GP).wrapping_sub(0x238));
        c.g[A3][0] = c.lw(r32(c, V1).wrapping_add(8));
        c.g[A1][0] = c.g[SP][0];
        c.g[A2][0] = c.lhu(r32(c, V1).wrapping_add(0xc));
        call_ptr(c, 0x0025_5bf8, 0x0017_e004)?;
        c.g[V1][0] = 0x10;
        c.sw(r32(c, S4).wrapping_add(0x1c10), c.g[V0][0]);
        c.sw(r32(c, S4).wrapping_add(4), c.g[V1][0]);
        frame.restore(c, S0, 0x150);
        frame.restore(c, S1, 0x140);
        frame.restore(c, S2, 0x130);
        frame.restore(c, S3, 0x120);
        frame.restore(c, S4, 0x110);
        frame.restore_ra(c, 0x100);
        frame.close(c);
        Ok(())
    })
}

/// A virtual call on the object at `*(reg + 0xc)`: `a0 = reg + vtable->delta`
/// (halfword at `vtable + 8`), target at `vtable + 0xc`, returning to `ret`.
pub(crate) fn oc818_start_net_race_vcall(c: &mut Cpu, reg: usize, ret: u32) -> Flow {
    c.g[V0][0] = c.lw(r32(c, reg).wrapping_add(0xc));
    c.g[A0][0] = c.lh(r32(c, V0).wrapping_add(8));
    c.g[V1][0] = c.lw(r32(c, V0).wrapping_add(0xc));
    let target = r32(c, V1);
    c.g[A0][0] = sx(r32(c, reg).wrapping_add(r32(c, A0)));
    call_ptr(c, target, ret)
}

/// `LobbyMenu_Render` (0x0017e5c8, cDebugLobbyScreen_draw): the debug lobby screen.
/// Draws the status text of the lobby state (jump table on `self.mState`, 0..24:
/// centred 'Connecting...' captions, error texts through `LobbyMan_GetErrorString`,
/// the 'Play Game' table of game name, opponent, host flag and addresses), then
/// the menu (`MenuSys_Draw`) and, with the comm system in net state 5, the local
/// address. The normal entry, converted from the generated labelled-block body
/// (every register, cycle and call kept).
/// Any other `pc` (a resume after an unwound callee or event) runs the
/// generated body (`__entries` now; at install switch to its `__generated` alias).
pub fn lobby_menu_render(c: &mut Cpu) {
    if c.pc != 0x0017e5c8 {
        return lobby_menu_render_resume(c);
    }
    guest(c, |c| 'l_17e5c8: loop {
        'b_17f1a8: {
            c.cycles += 17;
            c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x90));
            c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
            c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x30));
            c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x50));
            c.g[S2][0] = c.g[A0][0];
            c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x40));
            c.sd((c.g[SP][0] as u32).wrapping_add(0x20), c.g[RA][0]);
            c.swc1(24, (c.g[SP][0] as u32).wrapping_add(0x80));
            c.swc1(23, (c.g[SP][0] as u32).wrapping_add(0x78));
            c.swc1(22, (c.g[SP][0] as u32).wrapping_add(0x70));
            c.swc1(21, (c.g[SP][0] as u32).wrapping_add(0x68));
            c.swc1(20, (c.g[SP][0] as u32).wrapping_add(0x60));
            c.g[A1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x4));
            c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x80));
            c.g[A0][0] = (c.g[A1][0] < 0x19u64) as u64;
            let t = c.g[A0][0] == 0u64;
            c.g[S1][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x18));
            if t {
                break 'b_17f1a8;
            } else {
                'b_17ef20: {
                    'b_17eee8: {
                        'b_17ee24: {
                            'b_17ee14: {
                                'b_17ed3c: {
                                    'b_17ec64: {
                                        'b_17eb8c: {
                                            'b_17eb78: {
                                                'b_17eaa0: {
                                                    'b_17e9c8: {
                                                        'b_17e998: {
                                                            'b_17e94c: {
                                                                'b_17e93c: {
                                                                    'b_17e928: {
                                                                        'b_17e8c8: {
                                                                            'b_17e868: {
                                                                                'b_17e808: {
                                                                                    'b_17e7a8: {
                                                                                        'b_17e748: {
                                                                                            'b_17e6e8: {
                                                                                                'b_17e6b0: {
                                                                                                    'b_17e688: {
                                                                                                        c.cycles += 7;
                                                                                                        c.g[V0][0] = 0x460000;
                                                                                                        c.g[V1][0] = sx((c.g[A1][0] as u32) << 2);
                                                                                                        c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x2bb0));
                                                                                                        c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                                                                                                        c.g[A0][0] = c.lw(c.g[V1][0] as u32);
                                                                                                        let t = c.g[A0][0] as u32;
                                                                                                        match t {
0x0017e5c8 => {
if event_due(c) { deliver_event_here(c, 0x0017e5c8); } continue 'l_17e5c8;
}
0x0017e628 => {
c.cycles += 24;
c.lwc1(1, (c.g[S1][0] as u32).wrapping_add(0x30));
c.g[A1][0] = 0x460000;
c.lwc1(0, (c.g[S1][0] as u32).wrapping_add(0x34));
c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x2da8));
c.g[AT][0] = 0x3fc00000;
c.mtc1(1, 2);
c.g[A0][0] = c.g[S1][0];
c.lwc1(5, (c.g[GP][0] as u32).wrapping_sub(0x5b10));
c.mul_s(0, 0, 2);
c.g[AT][0] = 0x3f800000;
c.mtc1(1, 4);
c.mul_s(1, 1, 2);
c.lwc1(3, (c.g[GP][0] as u32).wrapping_sub(0x5b0c));
c.g[AT][0] = 0x43a00000;
c.mtc1(1, 12);
c.swc1(0, (c.g[S1][0] as u32).wrapping_add(0x3c));
c.swc1(1, (c.g[S1][0] as u32).wrapping_add(0x38));
c.swc1(4, c.g[SP][0] as u32);
c.swc1(3, (c.g[SP][0] as u32).wrapping_add(0x4));
c.swc1(5, (c.g[SP][0] as u32).wrapping_add(0xc));
c.g[AT][0] = 0x43480000;
c.mtc1(1, 13);
let t = true;
c.swc1(5, (c.g[SP][0] as u32).wrapping_add(0x8));
if t {
break 'b_17e998;
} else {
break 'b_17e688;
}
}
0x0017e688 => {
break 'b_17e688;
}
0x0017e6b0 => {
break 'b_17e6b0;
}
0x0017e6e8 => {
break 'b_17e6e8;
}
0x0017e748 => {
break 'b_17e748;
}
0x0017e7a8 => {
break 'b_17e7a8;
}
0x0017e808 => {
break 'b_17e808;
}
0x0017e868 => {
break 'b_17e868;
}
0x0017e8c8 => {
break 'b_17e8c8;
}
0x0017e928 => {
break 'b_17e928;
}
0x0017e93c => {
break 'b_17e93c;
}
0x0017e9c8 => {
break 'b_17e9c8;
}
0x0017eaa0 => {
break 'b_17eaa0;
}
0x0017eb78 => {
break 'b_17eb78;
}
0x0017eb8c => {
break 'b_17eb8c;
}
0x0017ec64 => {
break 'b_17ec64;
}
0x0017ed3c => {
break 'b_17ed3c;
}
0x0017ee14 => {
break 'b_17ee14;
}
0x0017ef20 => {
break 'b_17ef20;
}
0x0017f1a8 => {
break 'b_17f1a8;
}
_ => { c.jump_out(t, 0x0017e5c8, 0x0017f2cc); return Ok(()); }
}
                                                                                                    }
                                                                                                    c.cycles += 10;
                                                                                                    c.lwc1(1, (c.g[S1][0] as u32).wrapping_add(0x30));
                                                                                                    c.g[A1][0] = 0x460000;
                                                                                                    c.lwc1(0, (c.g[S1][0] as u32).wrapping_add(0x34));
                                                                                                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x2d90));
                                                                                                    c.g[AT][0] = 0x3fc00000;
                                                                                                    c.mtc1(1, 2);
                                                                                                    c.g[A0][0] = c.g[S1][0];
                                                                                                    c.lwc1(5, (c.g[GP][0] as u32).wrapping_sub(0x5b08));
                                                                                                    c.mul_s(0, 0, 2);
                                                                                                    c.g[AT][0] = 0x3f800000;
                                                                                                    break 'b_17e6b0;
                                                                                                }
                                                                                                c.cycles += 14;
                                                                                                c.mtc1(1, 4);
                                                                                                c.mul_s(1, 1, 2);
                                                                                                c.lwc1(3, (c.g[GP][0] as u32).wrapping_sub(0x5b04));
                                                                                                c.g[AT][0] = 0x43a00000;
                                                                                                c.mtc1(1, 12);
                                                                                                c.swc1(0, (c.g[S1][0] as u32).wrapping_add(0x3c));
                                                                                                c.swc1(1, (c.g[S1][0] as u32).wrapping_add(0x38));
                                                                                                c.swc1(4, c.g[SP][0] as u32);
                                                                                                c.swc1(3, (c.g[SP][0] as u32).wrapping_add(0x4));
                                                                                                c.swc1(5, (c.g[SP][0] as u32).wrapping_add(0xc));
                                                                                                c.g[AT][0] = 0x43480000;
                                                                                                c.mtc1(1, 13);
                                                                                                let t = true;
                                                                                                c.swc1(5, (c.g[SP][0] as u32).wrapping_add(0x8));
                                                                                                if t
                                                                                                {
                                                                                                    break 'b_17e998;
                                                                                                } else {
                                                                                                    break 'b_17e6e8;
                                                                                                }
                                                                                            }
                                                                                            c.cycles += 24;
                                                                                            c.lwc1(1, (c.g[S1][0] as u32).wrapping_add(0x30));
                                                                                            c.g[A1][0] = 0x460000;
                                                                                            c.lwc1(0, (c.g[S1][0] as u32).wrapping_add(0x34));
                                                                                            c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x2d78));
                                                                                            c.g[AT][0] = 0x3fc00000;
                                                                                            c.mtc1(
                                                                                                1,
                                                                                                2,
                                                                                            );
                                                                                            c.g[A0][0] = c.g[S1][0];
                                                                                            c.lwc1(5, (c.g[GP][0] as u32).wrapping_sub(0x5b00));
                                                                                            c.mul_s(0, 0, 2);
                                                                                            c.g[AT][0] = 0x3f800000;
                                                                                            c.mtc1(
                                                                                                1,
                                                                                                4,
                                                                                            );
                                                                                            c.mul_s(1, 1, 2);
                                                                                            c.lwc1(3, (c.g[GP][0] as u32).wrapping_sub(0x5afc));
                                                                                            c.g[AT][0] = 0x43a00000;
                                                                                            c.mtc1(
                                                                                                1,
                                                                                                12,
                                                                                            );
                                                                                            c.swc1(0, (c.g[S1][0] as u32).wrapping_add(0x3c));
                                                                                            c.swc1(1, (c.g[S1][0] as u32).wrapping_add(0x38));
                                                                                            c.swc1(4, c.g[SP][0] as u32);
                                                                                            c.swc1(3, (c.g[SP][0] as u32).wrapping_add(0x4));
                                                                                            c.swc1(5, (c.g[SP][0] as u32).wrapping_add(0xc));
                                                                                            c.g[AT][0] = 0x43480000;
                                                                                            c.mtc1(
                                                                                                1,
                                                                                                13,
                                                                                            );
                                                                                            let t =
                                                                                                true;
                                                                                            c.swc1(5, (c.g[SP][0] as u32).wrapping_add(0x8));
                                                                                            if t {
                                                                                                break 'b_17e998;
                                                                                            } else {
                                                                                                break 'b_17e748;
                                                                                            }
                                                                                        }
                                                                                        c.cycles +=
                                                                                            24;
                                                                                        c.lwc1(1, (c.g[S1][0] as u32).wrapping_add(0x30));
                                                                                        c.g[A1][0] = 0x460000;
                                                                                        c.lwc1(0, (c.g[S1][0] as u32).wrapping_add(0x34));
                                                                                        c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x2d60));
                                                                                        c.g[AT][0] = 0x3fc00000;
                                                                                        c.mtc1(
                                                                                            1, 2,
                                                                                        );
                                                                                        c.g[A0]
                                                                                            [0] = c
                                                                                            .g[S1]
                                                                                            [0];
                                                                                        c.lwc1(5, (c.g[GP][0] as u32).wrapping_sub(0x5af8));
                                                                                        c.mul_s(
                                                                                            0, 0, 2,
                                                                                        );
                                                                                        c.g[AT][0] = 0x3f800000;
                                                                                        c.mtc1(
                                                                                            1, 4,
                                                                                        );
                                                                                        c.mul_s(
                                                                                            1, 1, 2,
                                                                                        );
                                                                                        c.lwc1(3, (c.g[GP][0] as u32).wrapping_sub(0x5af4));
                                                                                        c.g[AT][0] = 0x43a00000;
                                                                                        c.mtc1(
                                                                                            1, 12,
                                                                                        );
                                                                                        c.swc1(0, (c.g[S1][0] as u32).wrapping_add(0x3c));
                                                                                        c.swc1(1, (c.g[S1][0] as u32).wrapping_add(0x38));
                                                                                        c.swc1(4, c.g[SP][0] as u32);
                                                                                        c.swc1(3, (c.g[SP][0] as u32).wrapping_add(0x4));
                                                                                        c.swc1(5, (c.g[SP][0] as u32).wrapping_add(0xc));
                                                                                        c.g[AT][0] = 0x43480000;
                                                                                        c.mtc1(
                                                                                            1, 13,
                                                                                        );
                                                                                        let t =
                                                                                            true;
                                                                                        c.swc1(5, (c.g[SP][0] as u32).wrapping_add(0x8));
                                                                                        if t {
                                                                                            break 'b_17e998;
                                                                                        } else {
                                                                                            break 'b_17e7a8;
                                                                                        }
                                                                                    }
                                                                                    c.cycles += 24;
                                                                                    c.lwc1(1, (c.g[S1][0] as u32).wrapping_add(0x30));
                                                                                    c.g[A1][0] =
                                                                                        0x460000;
                                                                                    c.lwc1(0, (c.g[S1][0] as u32).wrapping_add(0x34));
                                                                                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x2d48));
                                                                                    c.g[AT][0] =
                                                                                        0x3fc00000;
                                                                                    c.mtc1(1, 2);
                                                                                    c.g[A0][0] =
                                                                                        c.g[S1][0];
                                                                                    c.lwc1(5, (c.g[GP][0] as u32).wrapping_sub(0x5af0));
                                                                                    c.mul_s(
                                                                                        0, 0, 2,
                                                                                    );
                                                                                    c.g[AT][0] =
                                                                                        0x3f800000;
                                                                                    c.mtc1(1, 4);
                                                                                    c.mul_s(
                                                                                        1, 1, 2,
                                                                                    );
                                                                                    c.lwc1(3, (c.g[GP][0] as u32).wrapping_sub(0x5aec));
                                                                                    c.g[AT][0] =
                                                                                        0x43a00000;
                                                                                    c.mtc1(1, 12);
                                                                                    c.swc1(0, (c.g[S1][0] as u32).wrapping_add(0x3c));
                                                                                    c.swc1(1, (c.g[S1][0] as u32).wrapping_add(0x38));
                                                                                    c.swc1(
                                                                                        4,
                                                                                        c.g[SP][0]
                                                                                            as u32,
                                                                                    );
                                                                                    c.swc1(3, (c.g[SP][0] as u32).wrapping_add(0x4));
                                                                                    c.swc1(5, (c.g[SP][0] as u32).wrapping_add(0xc));
                                                                                    c.g[AT][0] =
                                                                                        0x43480000;
                                                                                    c.mtc1(1, 13);
                                                                                    let t = true;
                                                                                    c.swc1(5, (c.g[SP][0] as u32).wrapping_add(0x8));
                                                                                    if t {
                                                                                        break 'b_17e998;
                                                                                    } else {
                                                                                        break 'b_17e808;
                                                                                    }
                                                                                }
                                                                                c.cycles += 24;
                                                                                c.lwc1(1, (c.g[S1][0] as u32).wrapping_add(0x30));
                                                                                c.g[A1][0] =
                                                                                    0x460000;
                                                                                c.lwc1(0, (c.g[S1][0] as u32).wrapping_add(0x34));
                                                                                c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x2d30));
                                                                                c.g[AT][0] =
                                                                                    0x3fc00000;
                                                                                c.mtc1(1, 2);
                                                                                c.g[A0][0] =
                                                                                    c.g[S1][0];
                                                                                c.lwc1(5, (c.g[GP][0] as u32).wrapping_sub(0x5ae8));
                                                                                c.mul_s(0, 0, 2);
                                                                                c.g[AT][0] =
                                                                                    0x3f800000;
                                                                                c.mtc1(1, 4);
                                                                                c.mul_s(1, 1, 2);
                                                                                c.lwc1(3, (c.g[GP][0] as u32).wrapping_sub(0x5ae4));
                                                                                c.g[AT][0] =
                                                                                    0x43a00000;
                                                                                c.mtc1(1, 12);
                                                                                c.swc1(0, (c.g[S1][0] as u32).wrapping_add(0x3c));
                                                                                c.swc1(1, (c.g[S1][0] as u32).wrapping_add(0x38));
                                                                                c.swc1(
                                                                                    4,
                                                                                    c.g[SP][0]
                                                                                        as u32,
                                                                                );
                                                                                c.swc1(3, (c.g[SP][0] as u32).wrapping_add(0x4));
                                                                                c.swc1(5, (c.g[SP][0] as u32).wrapping_add(0xc));
                                                                                c.g[AT][0] =
                                                                                    0x43480000;
                                                                                c.mtc1(1, 13);
                                                                                let t = true;
                                                                                c.swc1(5, (c.g[SP][0] as u32).wrapping_add(0x8));
                                                                                if t {
                                                                                    break 'b_17e998;
                                                                                } else {
                                                                                    break 'b_17e868;
                                                                                }
                                                                            }
                                                                            c.cycles += 24;
                                                                            c.lwc1(
                                                                                1,
                                                                                (c.g[S1][0] as u32)
                                                                                    .wrapping_add(
                                                                                        0x30,
                                                                                    ),
                                                                            );
                                                                            c.g[A1][0] = 0x460000;
                                                                            c.lwc1(
                                                                                0,
                                                                                (c.g[S1][0] as u32)
                                                                                    .wrapping_add(
                                                                                        0x34,
                                                                                    ),
                                                                            );
                                                                            c.g[A1][0] =
                                                                                sx((c.g[A1][0]
                                                                                    as u32)
                                                                                    .wrapping_sub(
                                                                                        0x2d18,
                                                                                    ));
                                                                            c.g[AT][0] = 0x3fc00000;
                                                                            c.mtc1(1, 2);
                                                                            c.g[A0][0] = c.g[S1][0];
                                                                            c.lwc1(
                                                                                5,
                                                                                (c.g[GP][0] as u32)
                                                                                    .wrapping_sub(
                                                                                        0x5ae0,
                                                                                    ),
                                                                            );
                                                                            c.mul_s(0, 0, 2);
                                                                            c.g[AT][0] = 0x3f800000;
                                                                            c.mtc1(1, 4);
                                                                            c.mul_s(1, 1, 2);
                                                                            c.lwc1(
                                                                                3,
                                                                                (c.g[GP][0] as u32)
                                                                                    .wrapping_sub(
                                                                                        0x5adc,
                                                                                    ),
                                                                            );
                                                                            c.g[AT][0] = 0x43a00000;
                                                                            c.mtc1(1, 12);
                                                                            c.swc1(
                                                                                0,
                                                                                (c.g[S1][0] as u32)
                                                                                    .wrapping_add(
                                                                                        0x3c,
                                                                                    ),
                                                                            );
                                                                            c.swc1(
                                                                                1,
                                                                                (c.g[S1][0] as u32)
                                                                                    .wrapping_add(
                                                                                        0x38,
                                                                                    ),
                                                                            );
                                                                            c.swc1(
                                                                                4,
                                                                                c.g[SP][0] as u32,
                                                                            );
                                                                            c.swc1(
                                                                                3,
                                                                                (c.g[SP][0] as u32)
                                                                                    .wrapping_add(
                                                                                        0x4,
                                                                                    ),
                                                                            );
                                                                            c.swc1(
                                                                                5,
                                                                                (c.g[SP][0] as u32)
                                                                                    .wrapping_add(
                                                                                        0xc,
                                                                                    ),
                                                                            );
                                                                            c.g[AT][0] = 0x43480000;
                                                                            c.mtc1(1, 13);
                                                                            let t = true;
                                                                            c.swc1(
                                                                                5,
                                                                                (c.g[SP][0] as u32)
                                                                                    .wrapping_add(
                                                                                        0x8,
                                                                                    ),
                                                                            );
                                                                            if t {
                                                                                break 'b_17e998;
                                                                            } else {
                                                                                break 'b_17e8c8;
                                                                            }
                                                                        }
                                                                        c.cycles += 24;
                                                                        c.lwc1(
                                                                            1,
                                                                            (c.g[S1][0] as u32)
                                                                                .wrapping_add(0x30),
                                                                        );
                                                                        c.g[A1][0] = 0x460000;
                                                                        c.lwc1(
                                                                            0,
                                                                            (c.g[S1][0] as u32)
                                                                                .wrapping_add(0x34),
                                                                        );
                                                                        c.g[A1][0] =
                                                                            sx((c.g[A1][0] as u32)
                                                                                .wrapping_sub(
                                                                                    0x2d00,
                                                                                ));
                                                                        c.g[AT][0] = 0x3fc00000;
                                                                        c.mtc1(1, 2);
                                                                        c.g[A0][0] = c.g[S1][0];
                                                                        c.lwc1(
                                                                            5,
                                                                            (c.g[GP][0] as u32)
                                                                                .wrapping_sub(
                                                                                    0x5ad8,
                                                                                ),
                                                                        );
                                                                        c.mul_s(0, 0, 2);
                                                                        c.g[AT][0] = 0x3f800000;
                                                                        c.mtc1(1, 4);
                                                                        c.mul_s(1, 1, 2);
                                                                        c.lwc1(
                                                                            3,
                                                                            (c.g[GP][0] as u32)
                                                                                .wrapping_sub(
                                                                                    0x5ad4,
                                                                                ),
                                                                        );
                                                                        c.g[AT][0] = 0x43a00000;
                                                                        c.mtc1(1, 12);
                                                                        c.swc1(
                                                                            0,
                                                                            (c.g[S1][0] as u32)
                                                                                .wrapping_add(0x3c),
                                                                        );
                                                                        c.swc1(
                                                                            1,
                                                                            (c.g[S1][0] as u32)
                                                                                .wrapping_add(0x38),
                                                                        );
                                                                        c.swc1(
                                                                            4,
                                                                            c.g[SP][0] as u32,
                                                                        );
                                                                        c.swc1(
                                                                            3,
                                                                            (c.g[SP][0] as u32)
                                                                                .wrapping_add(0x4),
                                                                        );
                                                                        c.swc1(
                                                                            5,
                                                                            (c.g[SP][0] as u32)
                                                                                .wrapping_add(0xc),
                                                                        );
                                                                        c.g[AT][0] = 0x43480000;
                                                                        c.mtc1(1, 13);
                                                                        let t = true;
                                                                        c.swc1(
                                                                            5,
                                                                            (c.g[SP][0] as u32)
                                                                                .wrapping_add(0x8),
                                                                        );
                                                                        if t {
                                                                            break 'b_17e998;
                                                                        } else {
                                                                            break 'b_17e928;
                                                                        }
                                                                    }
                                                                    c.cycles += 5;
                                                                    c.lwc1(
                                                                        1,
                                                                        (c.g[S1][0] as u32)
                                                                            .wrapping_add(0x30),
                                                                    );
                                                                    c.g[A1][0] = 0x460000;
                                                                    c.lwc1(
                                                                        0,
                                                                        (c.g[S1][0] as u32)
                                                                            .wrapping_add(0x34),
                                                                    );
                                                                    let t = true;
                                                                    c.g[A1][0] = sx((c.g[A1][0]
                                                                        as u32)
                                                                        .wrapping_sub(0x2cf0));
                                                                    if t {
                                                                        break 'b_17e94c;
                                                                    } else {
                                                                        break 'b_17e93c;
                                                                    }
                                                                }
                                                                c.cycles += 4;
                                                                c.lwc1(
                                                                    1,
                                                                    (c.g[S1][0] as u32)
                                                                        .wrapping_add(0x30),
                                                                );
                                                                c.g[A1][0] = 0x460000;
                                                                c.lwc1(
                                                                    0,
                                                                    (c.g[S1][0] as u32)
                                                                        .wrapping_add(0x34),
                                                                );
                                                                c.g[A1][0] = sx((c.g[A1][0]
                                                                    as u32)
                                                                    .wrapping_sub(0x2cd8));
                                                                break 'b_17e94c;
                                                            }
                                                            c.cycles += 19;
                                                            c.g[AT][0] = 0x3fc00000;
                                                            c.mtc1(1, 2);
                                                            c.g[A0][0] = c.g[S1][0];
                                                            c.lwc1(
                                                                5,
                                                                (c.g[GP][0] as u32)
                                                                    .wrapping_sub(0x5ad0),
                                                            );
                                                            c.mul_s(0, 0, 2);
                                                            c.g[AT][0] = 0x3f800000;
                                                            c.mtc1(1, 4);
                                                            c.mul_s(1, 1, 2);
                                                            c.lwc1(
                                                                3,
                                                                (c.g[GP][0] as u32)
                                                                    .wrapping_sub(0x5acc),
                                                            );
                                                            c.g[AT][0] = 0x43a00000;
                                                            c.mtc1(1, 12);
                                                            c.swc1(
                                                                0,
                                                                (c.g[S1][0] as u32)
                                                                    .wrapping_add(0x3c),
                                                            );
                                                            c.swc1(
                                                                1,
                                                                (c.g[S1][0] as u32)
                                                                    .wrapping_add(0x38),
                                                            );
                                                            c.swc1(4, c.g[SP][0] as u32);
                                                            c.swc1(
                                                                3,
                                                                (c.g[SP][0] as u32)
                                                                    .wrapping_add(0x4),
                                                            );
                                                            c.swc1(
                                                                5,
                                                                (c.g[SP][0] as u32)
                                                                    .wrapping_add(0xc),
                                                            );
                                                            c.swc1(
                                                                5,
                                                                (c.g[SP][0] as u32)
                                                                    .wrapping_add(0x8),
                                                            );
                                                            c.g[AT][0] = 0x42c80000;
                                                            c.mtc1(1, 13);
                                                            break 'b_17e998;
                                                        }
                                                        c.cycles += 12;
                                                        c.ldl(
                                                            2,
                                                            (c.g[SP][0] as u32).wrapping_add(0x7),
                                                        );
                                                        c.ldr(2, c.g[SP][0] as u32);
                                                        c.ldl(
                                                            3,
                                                            (c.g[SP][0] as u32).wrapping_add(0xf),
                                                        );
                                                        c.ldr(
                                                            3,
                                                            (c.g[SP][0] as u32).wrapping_add(0x8),
                                                        );
                                                        c.sdl(
                                                            2,
                                                            (c.g[S1][0] as u32).wrapping_add(0x47),
                                                        );
                                                        c.sdr(
                                                            2,
                                                            (c.g[S1][0] as u32).wrapping_add(0x40),
                                                        );
                                                        c.sdl(
                                                            3,
                                                            (c.g[S1][0] as u32).wrapping_add(0x4f),
                                                        );
                                                        c.sdr(
                                                            3,
                                                            (c.g[S1][0] as u32).wrapping_add(0x48),
                                                        );
                                                        c.g[RA][0] = sx(0x0017e9c0);
                                                        call_ptr(c, 0x00392908, 0x0017e9c0)?;
                                                        let t = true;

                                                        if t {
                                                            break 'b_17f1a8;
                                                        } else {
                                                            break 'b_17e9c8;
                                                        }
                                                    }
                                                    c.cycles += 54;
                                                    c.lwc1(
                                                        1,
                                                        (c.g[S1][0] as u32).wrapping_add(0x30),
                                                    );
                                                    c.g[A1][0] = 0x460000;
                                                    c.lwc1(
                                                        0,
                                                        (c.g[S1][0] as u32).wrapping_add(0x34),
                                                    );
                                                    c.g[A1][0] =
                                                        sx((c.g[A1][0] as u32)
                                                            .wrapping_sub(0x2cc0));
                                                    c.g[AT][0] = 0x3fc00000;
                                                    c.mtc1(1, 2);
                                                    c.g[A0][0] = c.g[S1][0];
                                                    c.lwc1(
                                                        3,
                                                        (c.g[GP][0] as u32).wrapping_sub(0x5ac8),
                                                    );
                                                    c.mul_s(0, 0, 2);
                                                    c.lwc1(
                                                        20,
                                                        (c.g[GP][0] as u32).wrapping_sub(0x5ac4),
                                                    );
                                                    c.mul_s(1, 1, 2);
                                                    c.g[AT][0] = 0x3f800000;
                                                    c.mtc1(1, 21);
                                                    c.g[AT][0] = 0x43a00000;
                                                    c.mtc1(1, 22);
                                                    c.swc1(
                                                        0,
                                                        (c.g[S1][0] as u32).wrapping_add(0x3c),
                                                    );
                                                    c.swc1(
                                                        1,
                                                        (c.g[S1][0] as u32).wrapping_add(0x38),
                                                    );
                                                    c.swc1(
                                                        3,
                                                        (c.g[SP][0] as u32).wrapping_add(0xc),
                                                    );
                                                    c.swc1(21, c.g[SP][0] as u32);
                                                    c.swc1(
                                                        20,
                                                        (c.g[SP][0] as u32).wrapping_add(0x4),
                                                    );
                                                    c.swc1(
                                                        3,
                                                        (c.g[SP][0] as u32).wrapping_add(0x8),
                                                    );
                                                    c.g[AT][0] = 0x42c80000;
                                                    c.mtc1(1, 13);
                                                    c.ldl(2, (c.g[SP][0] as u32).wrapping_add(0x7));
                                                    c.ldr(2, c.g[SP][0] as u32);
                                                    c.ldl(3, (c.g[SP][0] as u32).wrapping_add(0xf));
                                                    c.ldr(3, (c.g[SP][0] as u32).wrapping_add(0x8));
                                                    c.sdl(
                                                        2,
                                                        (c.g[S1][0] as u32).wrapping_add(0x47),
                                                    );
                                                    c.sdr(
                                                        2,
                                                        (c.g[S1][0] as u32).wrapping_add(0x40),
                                                    );
                                                    c.sdl(
                                                        3,
                                                        (c.g[S1][0] as u32).wrapping_add(0x4f),
                                                    );
                                                    c.sdr(
                                                        3,
                                                        (c.g[S1][0] as u32).wrapping_add(0x48),
                                                    );
                                                    c.g[RA][0] = sx(0x0017ea4c);
                                                    c.mov_s(12, 22);
                                                    call_ptr(c, 0x00392908, 0x0017ea4c)?;
                                                    c.lwc1(
                                                        2,
                                                        (c.g[S1][0] as u32).wrapping_add(0x30),
                                                    );
                                                    c.lwc1(
                                                        0,
                                                        (c.g[S1][0] as u32).wrapping_add(0x34),
                                                    );
                                                    c.lwc1(
                                                        1,
                                                        (c.g[GP][0] as u32).wrapping_sub(0x5ac0),
                                                    );
                                                    c.mul_s(0, 0, 1);
                                                    c.mul_s(2, 2, 1);
                                                    c.swc1(
                                                        0,
                                                        (c.g[S1][0] as u32).wrapping_add(0x3c),
                                                    );
                                                    c.swc1(
                                                        2,
                                                        (c.g[S1][0] as u32).wrapping_add(0x38),
                                                    );
                                                    c.swc1(21, c.g[SP][0] as u32);
                                                    c.swc1(
                                                        20,
                                                        (c.g[SP][0] as u32).wrapping_add(0xc),
                                                    );
                                                    c.swc1(
                                                        20,
                                                        (c.g[SP][0] as u32).wrapping_add(0x4),
                                                    );
                                                    c.swc1(
                                                        20,
                                                        (c.g[SP][0] as u32).wrapping_add(0x8),
                                                    );
                                                    c.ldl(2, (c.g[SP][0] as u32).wrapping_add(0x7));
                                                    c.ldr(2, c.g[SP][0] as u32);
                                                    c.ldl(3, (c.g[SP][0] as u32).wrapping_add(0xf));
                                                    c.ldr(3, (c.g[SP][0] as u32).wrapping_add(0x8));
                                                    c.sdl(
                                                        2,
                                                        (c.g[S1][0] as u32).wrapping_add(0x47),
                                                    );
                                                    c.sdr(
                                                        2,
                                                        (c.g[S1][0] as u32).wrapping_add(0x40),
                                                    );
                                                    c.sdl(
                                                        3,
                                                        (c.g[S1][0] as u32).wrapping_add(0x4f),
                                                    );
                                                    c.sdr(
                                                        3,
                                                        (c.g[S1][0] as u32).wrapping_add(0x48),
                                                    );
                                                    let t = true;
                                                    c.g[A0][0] = c.g[SP][0];
                                                    if t {
                                                        break 'b_17eee8;
                                                    } else {
                                                        break 'b_17eaa0;
                                                    }
                                                }
                                                c.cycles += 54;
                                                c.lwc1(1, (c.g[S1][0] as u32).wrapping_add(0x30));
                                                c.g[A1][0] = 0x460000;
                                                c.lwc1(0, (c.g[S1][0] as u32).wrapping_add(0x34));
                                                c.g[A1][0] =
                                                    sx((c.g[A1][0] as u32).wrapping_sub(0x2ca8));
                                                c.g[AT][0] = 0x3fc00000;
                                                c.mtc1(1, 2);
                                                c.g[A0][0] = c.g[S1][0];
                                                c.lwc1(3, (c.g[GP][0] as u32).wrapping_sub(0x5abc));
                                                c.mul_s(0, 0, 2);
                                                c.lwc1(
                                                    20,
                                                    (c.g[GP][0] as u32).wrapping_sub(0x5ab8),
                                                );
                                                c.mul_s(1, 1, 2);
                                                c.g[AT][0] = 0x3f800000;
                                                c.mtc1(1, 21);
                                                c.g[AT][0] = 0x43a00000;
                                                c.mtc1(1, 22);
                                                c.swc1(0, (c.g[S1][0] as u32).wrapping_add(0x3c));
                                                c.swc1(1, (c.g[S1][0] as u32).wrapping_add(0x38));
                                                c.swc1(3, (c.g[SP][0] as u32).wrapping_add(0xc));
                                                c.swc1(21, c.g[SP][0] as u32);
                                                c.swc1(20, (c.g[SP][0] as u32).wrapping_add(0x4));
                                                c.swc1(3, (c.g[SP][0] as u32).wrapping_add(0x8));
                                                c.g[AT][0] = 0x42c80000;
                                                c.mtc1(1, 13);
                                                c.ldl(7, (c.g[SP][0] as u32).wrapping_add(0x7));
                                                c.ldr(7, c.g[SP][0] as u32);
                                                c.ldl(2, (c.g[SP][0] as u32).wrapping_add(0xf));
                                                c.ldr(2, (c.g[SP][0] as u32).wrapping_add(0x8));
                                                c.sdl(7, (c.g[S1][0] as u32).wrapping_add(0x47));
                                                c.sdr(7, (c.g[S1][0] as u32).wrapping_add(0x40));
                                                c.sdl(2, (c.g[S1][0] as u32).wrapping_add(0x4f));
                                                c.sdr(2, (c.g[S1][0] as u32).wrapping_add(0x48));
                                                c.g[RA][0] = sx(0x0017eb24);
                                                c.mov_s(12, 22);
                                                call_ptr(c, 0x00392908, 0x0017eb24)?;
                                                c.lwc1(2, (c.g[S1][0] as u32).wrapping_add(0x30));
                                                c.lwc1(0, (c.g[S1][0] as u32).wrapping_add(0x34));
                                                c.lwc1(1, (c.g[GP][0] as u32).wrapping_sub(0x5ab4));
                                                c.mul_s(0, 0, 1);
                                                c.mul_s(2, 2, 1);
                                                c.swc1(0, (c.g[S1][0] as u32).wrapping_add(0x3c));
                                                c.swc1(2, (c.g[S1][0] as u32).wrapping_add(0x38));
                                                c.swc1(21, c.g[SP][0] as u32);
                                                c.swc1(20, (c.g[SP][0] as u32).wrapping_add(0xc));
                                                c.swc1(20, (c.g[SP][0] as u32).wrapping_add(0x4));
                                                c.swc1(20, (c.g[SP][0] as u32).wrapping_add(0x8));
                                                c.ldl(7, (c.g[SP][0] as u32).wrapping_add(0x7));
                                                c.ldr(7, c.g[SP][0] as u32);
                                                c.ldl(2, (c.g[SP][0] as u32).wrapping_add(0xf));
                                                c.ldr(2, (c.g[SP][0] as u32).wrapping_add(0x8));
                                                c.sdl(7, (c.g[S1][0] as u32).wrapping_add(0x47));
                                                c.sdr(7, (c.g[S1][0] as u32).wrapping_add(0x40));
                                                c.sdl(2, (c.g[S1][0] as u32).wrapping_add(0x4f));
                                                c.sdr(2, (c.g[S1][0] as u32).wrapping_add(0x48));
                                                let t = true;
                                                c.g[A0][0] = c.g[SP][0];
                                                if t {
                                                    break 'b_17eee8;
                                                } else {
                                                    break 'b_17eb78;
                                                }
                                            }
                                            c.cycles += 5;
                                            c.lwc1(1, (c.g[S1][0] as u32).wrapping_add(0x30));
                                            c.g[A1][0] = 0x460000;
                                            c.lwc1(0, (c.g[S1][0] as u32).wrapping_add(0x34));
                                            let t = true;
                                            c.g[A1][0] =
                                                sx((c.g[A1][0] as u32).wrapping_sub(0x2c88));
                                            if t {
                                                break 'b_17ee24;
                                            } else {
                                                break 'b_17eb8c;
                                            }
                                        }
                                        c.cycles += 54;
                                        c.lwc1(1, (c.g[S1][0] as u32).wrapping_add(0x30));
                                        c.g[A1][0] = 0x460000;
                                        c.lwc1(0, (c.g[S1][0] as u32).wrapping_add(0x34));
                                        c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x2c70));
                                        c.g[AT][0] = 0x3fc00000;
                                        c.mtc1(1, 2);
                                        c.g[A0][0] = c.g[S1][0];
                                        c.lwc1(3, (c.g[GP][0] as u32).wrapping_sub(0x5ab0));
                                        c.mul_s(0, 0, 2);
                                        c.lwc1(20, (c.g[GP][0] as u32).wrapping_sub(0x5aac));
                                        c.mul_s(1, 1, 2);
                                        c.g[AT][0] = 0x3f800000;
                                        c.mtc1(1, 21);
                                        c.g[AT][0] = 0x43a00000;
                                        c.mtc1(1, 22);
                                        c.swc1(0, (c.g[S1][0] as u32).wrapping_add(0x3c));
                                        c.swc1(1, (c.g[S1][0] as u32).wrapping_add(0x38));
                                        c.swc1(3, (c.g[SP][0] as u32).wrapping_add(0xc));
                                        c.swc1(21, c.g[SP][0] as u32);
                                        c.swc1(20, (c.g[SP][0] as u32).wrapping_add(0x4));
                                        c.swc1(3, (c.g[SP][0] as u32).wrapping_add(0x8));
                                        c.g[AT][0] = 0x42c80000;
                                        c.mtc1(1, 13);
                                        c.ldl(3, (c.g[SP][0] as u32).wrapping_add(0x7));
                                        c.ldr(3, c.g[SP][0] as u32);
                                        c.ldl(6, (c.g[SP][0] as u32).wrapping_add(0xf));
                                        c.ldr(6, (c.g[SP][0] as u32).wrapping_add(0x8));
                                        c.sdl(3, (c.g[S1][0] as u32).wrapping_add(0x47));
                                        c.sdr(3, (c.g[S1][0] as u32).wrapping_add(0x40));
                                        c.sdl(6, (c.g[S1][0] as u32).wrapping_add(0x4f));
                                        c.sdr(6, (c.g[S1][0] as u32).wrapping_add(0x48));
                                        c.g[RA][0] = sx(0x0017ec10);
                                        c.mov_s(12, 22);
                                        call_ptr(c, 0x00392908, 0x0017ec10)?;
                                        c.lwc1(2, (c.g[S1][0] as u32).wrapping_add(0x30));
                                        c.lwc1(0, (c.g[S1][0] as u32).wrapping_add(0x34));
                                        c.lwc1(1, (c.g[GP][0] as u32).wrapping_sub(0x5aa8));
                                        c.mul_s(0, 0, 1);
                                        c.mul_s(2, 2, 1);
                                        c.swc1(0, (c.g[S1][0] as u32).wrapping_add(0x3c));
                                        c.swc1(2, (c.g[S1][0] as u32).wrapping_add(0x38));
                                        c.swc1(21, c.g[SP][0] as u32);
                                        c.swc1(20, (c.g[SP][0] as u32).wrapping_add(0xc));
                                        c.swc1(20, (c.g[SP][0] as u32).wrapping_add(0x4));
                                        c.swc1(20, (c.g[SP][0] as u32).wrapping_add(0x8));
                                        c.ldl(3, (c.g[SP][0] as u32).wrapping_add(0x7));
                                        c.ldr(3, c.g[SP][0] as u32);
                                        c.ldl(5, (c.g[SP][0] as u32).wrapping_add(0xf));
                                        c.ldr(5, (c.g[SP][0] as u32).wrapping_add(0x8));
                                        c.sdl(3, (c.g[S1][0] as u32).wrapping_add(0x47));
                                        c.sdr(3, (c.g[S1][0] as u32).wrapping_add(0x40));
                                        c.sdl(5, (c.g[S1][0] as u32).wrapping_add(0x4f));
                                        c.sdr(5, (c.g[S1][0] as u32).wrapping_add(0x48));
                                        let t = true;
                                        c.g[A0][0] = c.g[SP][0];
                                        if t {
                                            break 'b_17eee8;
                                        } else {
                                            break 'b_17ec64;
                                        }
                                    }
                                    c.cycles += 54;
                                    c.lwc1(1, (c.g[S1][0] as u32).wrapping_add(0x30));
                                    c.g[A1][0] = 0x460000;
                                    c.lwc1(0, (c.g[S1][0] as u32).wrapping_add(0x34));
                                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x2c60));
                                    c.g[AT][0] = 0x3fc00000;
                                    c.mtc1(1, 2);
                                    c.g[A0][0] = c.g[S1][0];
                                    c.lwc1(3, (c.g[GP][0] as u32).wrapping_sub(0x5aa4));
                                    c.mul_s(0, 0, 2);
                                    c.lwc1(20, (c.g[GP][0] as u32).wrapping_sub(0x5aa0));
                                    c.mul_s(1, 1, 2);
                                    c.g[AT][0] = 0x3f800000;
                                    c.mtc1(1, 21);
                                    c.g[AT][0] = 0x43a00000;
                                    c.mtc1(1, 22);
                                    c.swc1(0, (c.g[S1][0] as u32).wrapping_add(0x3c));
                                    c.swc1(1, (c.g[S1][0] as u32).wrapping_add(0x38));
                                    c.swc1(3, (c.g[SP][0] as u32).wrapping_add(0xc));
                                    c.swc1(21, c.g[SP][0] as u32);
                                    c.swc1(20, (c.g[SP][0] as u32).wrapping_add(0x4));
                                    c.swc1(3, (c.g[SP][0] as u32).wrapping_add(0x8));
                                    c.g[AT][0] = 0x42c80000;
                                    c.mtc1(1, 13);
                                    c.ldl(2, (c.g[SP][0] as u32).wrapping_add(0x7));
                                    c.ldr(2, c.g[SP][0] as u32);
                                    c.ldl(3, (c.g[SP][0] as u32).wrapping_add(0xf));
                                    c.ldr(3, (c.g[SP][0] as u32).wrapping_add(0x8));
                                    c.sdl(2, (c.g[S1][0] as u32).wrapping_add(0x47));
                                    c.sdr(2, (c.g[S1][0] as u32).wrapping_add(0x40));
                                    c.sdl(3, (c.g[S1][0] as u32).wrapping_add(0x4f));
                                    c.sdr(3, (c.g[S1][0] as u32).wrapping_add(0x48));
                                    c.g[RA][0] = sx(0x0017ece8);
                                    c.mov_s(12, 22);
                                    call_ptr(c, 0x00392908, 0x0017ece8)?;
                                    c.lwc1(2, (c.g[S1][0] as u32).wrapping_add(0x30));
                                    c.lwc1(0, (c.g[S1][0] as u32).wrapping_add(0x34));
                                    c.lwc1(1, (c.g[GP][0] as u32).wrapping_sub(0x5a9c));
                                    c.mul_s(0, 0, 1);
                                    c.mul_s(2, 2, 1);
                                    c.swc1(0, (c.g[S1][0] as u32).wrapping_add(0x3c));
                                    c.swc1(2, (c.g[S1][0] as u32).wrapping_add(0x38));
                                    c.swc1(21, c.g[SP][0] as u32);
                                    c.swc1(20, (c.g[SP][0] as u32).wrapping_add(0xc));
                                    c.swc1(20, (c.g[SP][0] as u32).wrapping_add(0x4));
                                    c.swc1(20, (c.g[SP][0] as u32).wrapping_add(0x8));
                                    c.ldl(2, (c.g[SP][0] as u32).wrapping_add(0x7));
                                    c.ldr(2, c.g[SP][0] as u32);
                                    c.ldl(3, (c.g[SP][0] as u32).wrapping_add(0xf));
                                    c.ldr(3, (c.g[SP][0] as u32).wrapping_add(0x8));
                                    c.sdl(2, (c.g[S1][0] as u32).wrapping_add(0x47));
                                    c.sdr(2, (c.g[S1][0] as u32).wrapping_add(0x40));
                                    c.sdl(3, (c.g[S1][0] as u32).wrapping_add(0x4f));
                                    c.sdr(3, (c.g[S1][0] as u32).wrapping_add(0x48));
                                    let t = true;
                                    c.g[A0][0] = c.g[SP][0];
                                    if t {
                                        break 'b_17eee8;
                                    } else {
                                        break 'b_17ed3c;
                                    }
                                }
                                c.cycles += 54;
                                c.lwc1(1, (c.g[S1][0] as u32).wrapping_add(0x30));
                                c.g[A1][0] = 0x460000;
                                c.lwc1(0, (c.g[S1][0] as u32).wrapping_add(0x34));
                                c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x2c40));
                                c.g[AT][0] = 0x3fc00000;
                                c.mtc1(1, 2);
                                c.g[A0][0] = c.g[S1][0];
                                c.lwc1(3, (c.g[GP][0] as u32).wrapping_sub(0x5a98));
                                c.mul_s(0, 0, 2);
                                c.lwc1(20, (c.g[GP][0] as u32).wrapping_sub(0x5a94));
                                c.mul_s(1, 1, 2);
                                c.g[AT][0] = 0x3f800000;
                                c.mtc1(1, 21);
                                c.g[AT][0] = 0x43a00000;
                                c.mtc1(1, 22);
                                c.swc1(0, (c.g[S1][0] as u32).wrapping_add(0x3c));
                                c.swc1(1, (c.g[S1][0] as u32).wrapping_add(0x38));
                                c.swc1(3, (c.g[SP][0] as u32).wrapping_add(0xc));
                                c.swc1(21, c.g[SP][0] as u32);
                                c.swc1(20, (c.g[SP][0] as u32).wrapping_add(0x4));
                                c.swc1(3, (c.g[SP][0] as u32).wrapping_add(0x8));
                                c.g[AT][0] = 0x42c80000;
                                c.mtc1(1, 13);
                                c.ldl(7, (c.g[SP][0] as u32).wrapping_add(0x7));
                                c.ldr(7, c.g[SP][0] as u32);
                                c.ldl(2, (c.g[SP][0] as u32).wrapping_add(0xf));
                                c.ldr(2, (c.g[SP][0] as u32).wrapping_add(0x8));
                                c.sdl(7, (c.g[S1][0] as u32).wrapping_add(0x47));
                                c.sdr(7, (c.g[S1][0] as u32).wrapping_add(0x40));
                                c.sdl(2, (c.g[S1][0] as u32).wrapping_add(0x4f));
                                c.sdr(2, (c.g[S1][0] as u32).wrapping_add(0x48));
                                c.g[RA][0] = sx(0x0017edc0);
                                c.mov_s(12, 22);
                                call_ptr(c, 0x00392908, 0x0017edc0)?;
                                c.lwc1(2, (c.g[S1][0] as u32).wrapping_add(0x30));
                                c.lwc1(0, (c.g[S1][0] as u32).wrapping_add(0x34));
                                c.lwc1(1, (c.g[GP][0] as u32).wrapping_sub(0x5a90));
                                c.mul_s(0, 0, 1);
                                c.mul_s(2, 2, 1);
                                c.swc1(0, (c.g[S1][0] as u32).wrapping_add(0x3c));
                                c.swc1(2, (c.g[S1][0] as u32).wrapping_add(0x38));
                                c.swc1(21, c.g[SP][0] as u32);
                                c.swc1(20, (c.g[SP][0] as u32).wrapping_add(0xc));
                                c.swc1(20, (c.g[SP][0] as u32).wrapping_add(0x4));
                                c.swc1(20, (c.g[SP][0] as u32).wrapping_add(0x8));
                                c.ldl(7, (c.g[SP][0] as u32).wrapping_add(0x7));
                                c.ldr(7, c.g[SP][0] as u32);
                                c.ldl(2, (c.g[SP][0] as u32).wrapping_add(0xf));
                                c.ldr(2, (c.g[SP][0] as u32).wrapping_add(0x8));
                                c.sdl(7, (c.g[S1][0] as u32).wrapping_add(0x47));
                                c.sdr(7, (c.g[S1][0] as u32).wrapping_add(0x40));
                                c.sdl(2, (c.g[S1][0] as u32).wrapping_add(0x4f));
                                c.sdr(2, (c.g[S1][0] as u32).wrapping_add(0x48));
                                let t = true;
                                c.g[A0][0] = c.g[SP][0];
                                if t {
                                    break 'b_17eee8;
                                } else {
                                    break 'b_17ee14;
                                }
                            }
                            c.cycles += 4;
                            c.lwc1(1, (c.g[S1][0] as u32).wrapping_add(0x30));
                            c.g[A1][0] = 0x460000;
                            c.lwc1(0, (c.g[S1][0] as u32).wrapping_add(0x34));
                            c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x2c28));
                            break 'b_17ee24;
                        }
                        c.cycles += 49;
                        c.g[AT][0] = 0x3fc00000;
                        c.mtc1(1, 2);
                        c.g[A0][0] = c.g[S1][0];
                        c.lwc1(3, (c.g[GP][0] as u32).wrapping_sub(0x5a8c));
                        c.mul_s(0, 0, 2);
                        c.lwc1(20, (c.g[GP][0] as u32).wrapping_sub(0x5a88));
                        c.mul_s(1, 1, 2);
                        c.g[AT][0] = 0x3f800000;
                        c.mtc1(1, 21);
                        c.g[AT][0] = 0x43a00000;
                        c.mtc1(1, 22);
                        c.swc1(0, (c.g[S1][0] as u32).wrapping_add(0x3c));
                        c.swc1(1, (c.g[S1][0] as u32).wrapping_add(0x38));
                        c.swc1(3, (c.g[SP][0] as u32).wrapping_add(0xc));
                        c.swc1(21, c.g[SP][0] as u32);
                        c.swc1(20, (c.g[SP][0] as u32).wrapping_add(0x4));
                        c.swc1(3, (c.g[SP][0] as u32).wrapping_add(0x8));
                        c.g[AT][0] = 0x42c80000;
                        c.mtc1(1, 13);
                        c.ldl(6, (c.g[SP][0] as u32).wrapping_add(0x7));
                        c.ldr(6, c.g[SP][0] as u32);
                        c.ldl(7, (c.g[SP][0] as u32).wrapping_add(0xf));
                        c.ldr(7, (c.g[SP][0] as u32).wrapping_add(0x8));
                        c.sdl(6, (c.g[S1][0] as u32).wrapping_add(0x47));
                        c.sdr(6, (c.g[S1][0] as u32).wrapping_add(0x40));
                        c.sdl(7, (c.g[S1][0] as u32).wrapping_add(0x4f));
                        c.sdr(7, (c.g[S1][0] as u32).wrapping_add(0x48));
                        c.g[RA][0] = sx(0x0017ee98);
                        c.mov_s(12, 22);
                        call_ptr(c, 0x00392908, 0x0017ee98)?;
                        c.lwc1(2, (c.g[S1][0] as u32).wrapping_add(0x30));
                        c.g[A0][0] = c.g[SP][0];
                        c.lwc1(0, (c.g[S1][0] as u32).wrapping_add(0x34));
                        c.lwc1(1, (c.g[GP][0] as u32).wrapping_sub(0x5a84));
                        c.mul_s(0, 0, 1);
                        c.mul_s(2, 2, 1);
                        c.swc1(0, (c.g[S1][0] as u32).wrapping_add(0x3c));
                        c.swc1(2, (c.g[S1][0] as u32).wrapping_add(0x38));
                        c.swc1(21, c.g[SP][0] as u32);
                        c.swc1(20, (c.g[SP][0] as u32).wrapping_add(0xc));
                        c.swc1(20, (c.g[SP][0] as u32).wrapping_add(0x4));
                        c.swc1(20, (c.g[SP][0] as u32).wrapping_add(0x8));
                        c.ldl(5, (c.g[SP][0] as u32).wrapping_add(0x7));
                        c.ldr(5, c.g[SP][0] as u32);
                        c.ldl(6, (c.g[SP][0] as u32).wrapping_add(0xf));
                        c.ldr(6, (c.g[SP][0] as u32).wrapping_add(0x8));
                        c.sdl(5, (c.g[S1][0] as u32).wrapping_add(0x47));
                        c.sdr(5, (c.g[S1][0] as u32).wrapping_add(0x40));
                        c.sdl(6, (c.g[S1][0] as u32).wrapping_add(0x4f));
                        c.sdr(6, (c.g[S1][0] as u32).wrapping_add(0x48));
                        break 'b_17eee8;
                    }
                    c.cycles += 14;
                    c.g[A1][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0xc8));
                    c.g[RA][0] = sx(0x0017eef4);
                    c.g[A2][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x1c14));
                    call_ptr(c, 0x00260e50, 0x0017eef4)?;
                    c.g[A1][0] = c.lw(c.g[SP][0] as u32);
                    c.g[A0][0] = c.g[S1][0];
                    c.g[AT][0] = 0x43160000;
                    c.mtc1(1, 13);
                    c.g[RA][0] = sx(0x0017ef0c);
                    c.mov_s(12, 22);
                    call_ptr(c, 0x00392908, 0x0017ef0c)?;
                    c.g[A0][0] = c.g[SP][0];
                    c.g[RA][0] = sx(0x0017ef18);
                    c.g[A1][0] = 0x2;
                    call_ptr(c, 0x00318260, 0x0017ef18)?;
                    let t = true;

                    if t {
                        break 'b_17f1a8;
                    } else {
                        break 'b_17ef20;
                    }
                }
                'b_17f0ac: {
                    'b_17f0a4: {
                        c.cycles += 95;
                        c.lwc1(1, (c.g[S1][0] as u32).wrapping_add(0x30));
                        c.g[A1][0] = 0x460000;
                        c.lwc1(0, (c.g[S1][0] as u32).wrapping_add(0x34));
                        c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x2c08));
                        c.g[AT][0] = 0x3fc00000;
                        c.mtc1(1, 2);
                        c.lwc1(3, (c.g[GP][0] as u32).wrapping_sub(0x5a80));
                        c.mul_s(0, 0, 2);
                        c.lwc1(21, (c.g[GP][0] as u32).wrapping_sub(0x5a7c));
                        c.mul_s(1, 1, 2);
                        c.g[AT][0] = 0x3f800000;
                        c.mtc1(1, 23);
                        c.g[AT][0] = 0x43a00000;
                        c.mtc1(1, 12);
                        c.swc1(0, (c.g[S1][0] as u32).wrapping_add(0x3c));
                        c.swc1(1, (c.g[S1][0] as u32).wrapping_add(0x38));
                        c.swc1(3, (c.g[SP][0] as u32).wrapping_add(0xc));
                        c.swc1(3, (c.g[SP][0] as u32).wrapping_add(0x8));
                        c.swc1(23, c.g[SP][0] as u32);
                        c.swc1(21, (c.g[SP][0] as u32).wrapping_add(0x4));
                        c.g[AT][0] = 0x42c80000;
                        c.mtc1(1, 13);
                        c.ldl(3, (c.g[SP][0] as u32).wrapping_add(0x7));
                        c.ldr(3, c.g[SP][0] as u32);
                        c.ldl(6, (c.g[SP][0] as u32).wrapping_add(0xf));
                        c.ldr(6, (c.g[SP][0] as u32).wrapping_add(0x8));
                        c.sdl(3, (c.g[S1][0] as u32).wrapping_add(0x47));
                        c.sdr(3, (c.g[S1][0] as u32).wrapping_add(0x40));
                        c.sdl(6, (c.g[S1][0] as u32).wrapping_add(0x4f));
                        c.sdr(6, (c.g[S1][0] as u32).wrapping_add(0x48));
                        c.g[RA][0] = sx(0x0017efa0);
                        c.g[A0][0] = c.g[S1][0];
                        call_ptr(c, 0x00392908, 0x0017efa0)?;
                        c.g[AT][0] = 0x43480000;
                        c.mtc1(1, 24);
                        c.lwc1(1, (c.g[S1][0] as u32).wrapping_add(0x30));
                        c.g[A1][0] = 0x4a0000;
                        c.lwc1(0, (c.g[S1][0] as u32).wrapping_add(0x34));
                        c.mov_s(13, 24);
                        c.lwc1(2, (c.g[GP][0] as u32).wrapping_sub(0x5a78));
                        c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1328));
                        c.lwc1(3, (c.g[GP][0] as u32).wrapping_sub(0x5a74));
                        c.g[A0][0] = c.g[S1][0];
                        c.mul_s(0, 0, 2);
                        c.g[AT][0] = 0x42dc0000;
                        c.mtc1(1, 20);
                        c.mul_s(1, 1, 2);
                        c.lwc1(22, (c.g[GP][0] as u32).wrapping_sub(0x5a70));
                        c.swc1(0, (c.g[S1][0] as u32).wrapping_add(0x3c));
                        c.swc1(1, (c.g[S1][0] as u32).wrapping_add(0x38));
                        c.swc1(23, c.g[SP][0] as u32);
                        c.swc1(21, (c.g[SP][0] as u32).wrapping_add(0x8));
                        c.swc1(3, (c.g[SP][0] as u32).wrapping_add(0xc));
                        c.swc1(21, (c.g[SP][0] as u32).wrapping_add(0x4));
                        c.ldl(3, (c.g[SP][0] as u32).wrapping_add(0x7));
                        c.ldr(3, c.g[SP][0] as u32);
                        c.ldl(6, (c.g[SP][0] as u32).wrapping_add(0xf));
                        c.ldr(6, (c.g[SP][0] as u32).wrapping_add(0x8));
                        c.sdl(3, (c.g[S1][0] as u32).wrapping_add(0x47));
                        c.sdr(3, (c.g[S1][0] as u32).wrapping_add(0x40));
                        c.sdl(6, (c.g[S1][0] as u32).wrapping_add(0x4f));
                        c.sdr(6, (c.g[S1][0] as u32).wrapping_add(0x48));
                        c.g[RA][0] = sx(0x0017f01c);
                        c.mov_s(12, 20);
                        call_ptr(c, 0x00391cb0, 0x0017f01c)?;
                        c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0xc8));
                        c.mov_s(13, 24);
                        c.g[A0][0] = c.g[S1][0];
                        c.mov_s(12, 22);
                        c.g[AT][0] = 0x435c0000;
                        c.mtc1(1, 24);
                        c.g[RA][0] = sx(0x0017f03c);
                        c.g[A1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x88));
                        call_ptr(c, 0x00392a60, 0x0017f03c)?;
                        c.g[A1][0] = 0x460000;
                        c.mov_s(13, 24);
                        c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x2bf8));
                        c.g[A0][0] = c.g[S1][0];
                        c.g[RA][0] = sx(0x0017f054);
                        c.mov_s(12, 20);
                        call_ptr(c, 0x00391cb0, 0x0017f054)?;
                        c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0xc8));
                        c.mov_s(13, 24);
                        c.mov_s(12, 22);
                        c.g[A0][0] = c.g[S1][0];
                        c.g[AT][0] = 0x43700000;
                        c.mtc1(1, 24);
                        c.g[RA][0] = sx(0x0017f074);
                        c.g[A1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x98));
                        call_ptr(c, 0x00392a60, 0x0017f074)?;
                        c.g[A1][0] = 0x460000;
                        c.mov_s(12, 20);
                        c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x2be8));
                        c.g[A0][0] = c.g[S1][0];
                        c.g[RA][0] = sx(0x0017f08c);
                        c.mov_s(13, 24);
                        call_ptr(c, 0x00391cb0, 0x0017f08c)?;
                        c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0xc8));
                        c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0xb4));
                        let t = c.g[V1][0] == 0u64;
                        c.g[V0][0] = 0x4a0000;
                        if t {
                            break 'b_17f0a4;
                        } else {
                            c.cycles += 2;
                            let t = true;
                            c.g[A1][0] = sx((c.g[V0][0] as u32).wrapping_add(0x12f8));
                            if t {
                                break 'b_17f0ac;
                            } else {
                                break 'b_17f0a4;
                            }
                        }
                    }
                    c.cycles += 2;
                    c.g[V0][0] = 0x4a0000;
                    c.g[A1][0] = sx((c.g[V0][0] as u32).wrapping_add(0x1330));
                    break 'b_17f0ac;
                }
                c.cycles += 63;
                c.g[AT][0] = 0x41a00000;
                c.mtc1(1, 20);
                c.g[A0][0] = c.g[S1][0];
                c.lwc1(12, (c.g[GP][0] as u32).wrapping_sub(0x5a6c));
                c.g[AT][0] = 0x43700000;
                c.mtc1(1, 13);
                c.g[AT][0] = 0x42dc0000;
                c.mtc1(1, 21);
                c.g[RA][0] = sx(0x0017f0d4);
                c.add_s(24, 24, 20);
                call_ptr(c, 0x00392a60, 0x0017f0d4)?;
                c.lwc1(22, (c.g[GP][0] as u32).wrapping_sub(0x5a68));
                c.g[A1][0] = 0x460000;
                c.mov_s(13, 24);
                c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x2bd8));
                c.g[A0][0] = c.g[S1][0];
                c.g[RA][0] = sx(0x0017f0f0);
                c.mov_s(12, 21);
                call_ptr(c, 0x00391cb0, 0x0017f0f0)?;
                c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0xc8));
                c.g[S0][0] = 0x460000;
                c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_sub(0x3068));
                c.mov_s(13, 24);
                c.g[A2][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0xa8));
                c.add_s(24, 24, 20);
                c.g[T0][0] = c.lbu((c.g[V0][0] as u32).wrapping_add(0xa9));
                c.g[A1][0] = c.g[S0][0];
                c.g[A3][0] = c.lbu((c.g[V0][0] as u32).wrapping_add(0xaa));
                c.g[T1][0] = c.g[A2][0] & 0xff;
                c.g[A2][0] = sx((c.g[A2][0] as u32) >> 24);
                c.g[A0][0] = c.g[S1][0];
                c.g[RA][0] = sx(0x0017f128);
                c.mov_s(12, 22);
                call_ptr(c, 0x001dca80, 0x0017f128)?;
                c.g[A1][0] = 0x460000;
                c.mov_s(13, 24);
                c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x2bc8));
                c.g[A0][0] = c.g[S1][0];
                c.g[RA][0] = sx(0x0017f140);
                c.mov_s(12, 21);
                call_ptr(c, 0x00391cb0, 0x0017f140)?;
                c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0xc8));
                c.mov_s(13, 24);
                c.g[A1][0] = c.g[S0][0];
                c.add_s(24, 24, 20);
                c.g[A2][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0xac));
                c.g[A0][0] = c.g[S1][0];
                c.g[T0][0] = c.lbu((c.g[V0][0] as u32).wrapping_add(0xad));
                c.mov_s(12, 22);
                c.g[A3][0] = c.lbu((c.g[V0][0] as u32).wrapping_add(0xae));
                c.g[T1][0] = c.g[A2][0] & 0xff;
                c.g[RA][0] = sx(0x0017f170);
                c.g[A2][0] = sx((c.g[A2][0] as u32) >> 24);
                call_ptr(c, 0x001dca80, 0x0017f170)?;
                c.g[A1][0] = 0x4a0000;
                c.mov_s(12, 21);
                c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1338));
                c.g[A0][0] = c.g[S1][0];
                c.g[RA][0] = sx(0x0017f188);
                c.mov_s(13, 24);
                call_ptr(c, 0x00391cb0, 0x0017f188)?;
                c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0xc8));
                c.g[A1][0] = 0x4a0000;
                c.mov_s(12, 22);
                c.mov_s(13, 24);
                c.g[A2][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0xb0));
                c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x12c0));
                c.g[RA][0] = sx(0x0017f1a8);
                c.g[A0][0] = c.g[S1][0];
                call_ptr(c, 0x001dca80, 0x0017f1a8)?;
                break 'b_17f1a8;
            }
        }
        'b_17f1e4: {
            'b_17f1e0: {
                c.cycles += 10;
                c.lwc1(0, (c.g[GP][0] as u32).wrapping_sub(0x5a64));
                c.lwc1(1, (c.g[S1][0] as u32).wrapping_add(0x30));
                c.lwc1(2, (c.g[S1][0] as u32).wrapping_add(0x34));
                c.mul_s(1, 1, 0);
                c.mul_s(2, 2, 0);
                c.swc1(1, (c.g[S1][0] as u32).wrapping_add(0x38));
                c.swc1(2, (c.g[S1][0] as u32).wrapping_add(0x3c));
                c.g[V0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x8));
                let t = (c.g[V0][0] as i64) <= 0;
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x1));
                if t {
                    break 'b_17f1e0;
                } else {
                    c.cycles += 4;
                    c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
                    c.g[V0][0] = sx((c.g[S2][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    let t = true;
                    c.g[V0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0xc));
                    if t {
                        break 'b_17f1e4;
                    } else {
                        break 'b_17f1e0;
                    }
                }
            }
            c.cycles += 1;
            c.g[V0][0] = 0u64;
            break 'b_17f1e4;
        }
        'b_17f1f8: {
            c.cycles += 2;
            let t = c.g[V0][0] == 0u64;
            c.g[A0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x238));
            if t {
                break 'b_17f1f8;
            } else {
                c.cycles += 3;
                c.g[RA][0] = sx(0x0017f1f4);
                c.g[A0][0] = sx((c.g[S2][0] as u32).wrapping_add(0x8));
                call_ptr(c, 0x002cc350, 0x0017f1f4)?;
                c.g[A0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x238));
                break 'b_17f1f8;
            }
        }
        'b_17f2a4: {
            c.cycles += 4;
            c.g[V0][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x20));
            c.g[V0][0] = c.g[V0][0] ^ 0x5;
            let t = c.g[V0][0] != 0u64;
            c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x50));
            if t {
                break 'b_17f2a4;
            } else {
                c.cycles += 39;
                c.g[RA][0] = sx(0x0017f210);
                c.g[A1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x10));
                call_ptr(c, 0x00256038, 0x0017f210)?;
                c.lwc1(1, (c.g[S1][0] as u32).wrapping_add(0x30));
                c.g[A1][0] = 0x460000;
                c.lwc1(0, (c.g[S1][0] as u32).wrapping_add(0x34));
                c.g[A0][0] = c.g[S1][0];
                c.lwc1(2, (c.g[GP][0] as u32).wrapping_sub(0x5a60));
                c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x3068));
                c.lwc1(5, (c.g[GP][0] as u32).wrapping_sub(0x5a5c));
                c.mul_s(0, 0, 2);
                c.g[AT][0] = 0x3f800000;
                c.mtc1(1, 3);
                c.mul_s(1, 1, 2);
                c.lwc1(4, (c.g[GP][0] as u32).wrapping_sub(0x5a58));
                c.g[AT][0] = 0x43a00000;
                c.mtc1(1, 12);
                c.swc1(0, (c.g[S1][0] as u32).wrapping_add(0x3c));
                c.swc1(1, (c.g[S1][0] as u32).wrapping_add(0x38));
                c.swc1(3, c.g[SP][0] as u32);
                c.swc1(5, (c.g[SP][0] as u32).wrapping_add(0x8));
                c.swc1(4, (c.g[SP][0] as u32).wrapping_add(0xc));
                c.swc1(5, (c.g[SP][0] as u32).wrapping_add(0x4));
                c.ldl(3, (c.g[SP][0] as u32).wrapping_add(0x7));
                c.ldr(3, c.g[SP][0] as u32);
                c.ldl(6, (c.g[SP][0] as u32).wrapping_add(0xf));
                c.ldr(6, (c.g[SP][0] as u32).wrapping_add(0x8));
                c.sdl(3, (c.g[S1][0] as u32).wrapping_add(0x47));
                c.sdr(3, (c.g[S1][0] as u32).wrapping_add(0x40));
                c.sdl(6, (c.g[S1][0] as u32).wrapping_add(0x4f));
                c.sdr(6, (c.g[S1][0] as u32).wrapping_add(0x48));
                c.g[AT][0] = 0x43d20000;
                c.mtc1(1, 13);
                c.g[A2][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x10));
                c.g[A3][0] = c.lbu((c.g[SP][0] as u32).wrapping_add(0x12));
                c.g[T1][0] = c.g[A2][0] & 0xff;
                c.g[T0][0] = c.lbu((c.g[SP][0] as u32).wrapping_add(0x11));
                c.g[RA][0] = sx(0x0017f2a0);
                c.g[A2][0] = sx((c.g[A2][0] as u32) >> 24);
                call_ptr(c, 0x001dca40, 0x0017f2a0)?;
                c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x50));
                break 'b_17f2a4;
            }
        }
        c.cycles += 10;
        c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x40));
        c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x30));
        c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x20));
        c.lwc1(24, (c.g[SP][0] as u32).wrapping_add(0x80));
        c.lwc1(23, (c.g[SP][0] as u32).wrapping_add(0x78));
        c.lwc1(22, (c.g[SP][0] as u32).wrapping_add(0x70));
        c.lwc1(21, (c.g[SP][0] as u32).wrapping_add(0x68));
        c.lwc1(20, (c.g[SP][0] as u32).wrapping_add(0x60));
        let t = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x90));
        c.pc = t;
        return Ok(());
    });
}

/// Native resume of `lobby_menu_render` (converted from the `entries` body): any entry
/// other than 0x0017e5c8, after an unwound callee or event.
#[allow(
    unreachable_code,
    unused_assignments,
    unused_labels,
    unused_mut,
    unused_variables
)]
fn lobby_menu_render_resume(c: &mut Cpu) {
    guest(c, |c| {
        let mut pc: u32 = c.pc;
        loop {
            match pc {
                0x0017e5c8 => {
                    c.cycles += 17;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x90));
                    c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                    c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x30));
                    c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x50));
                    c.g[S2][0] = c.g[A0][0];
                    c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x40));
                    c.sd((c.g[SP][0] as u32).wrapping_add(0x20), c.g[RA][0]);
                    c.swc1(24, (c.g[SP][0] as u32).wrapping_add(0x80));
                    c.swc1(23, (c.g[SP][0] as u32).wrapping_add(0x78));
                    c.swc1(22, (c.g[SP][0] as u32).wrapping_add(0x70));
                    c.swc1(21, (c.g[SP][0] as u32).wrapping_add(0x68));
                    c.swc1(20, (c.g[SP][0] as u32).wrapping_add(0x60));
                    c.g[A1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x4));
                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x80));
                    c.g[A0][0] = (c.g[A1][0] < 0x19u64) as u64;
                    let t = c.g[A0][0] == 0u64;
                    c.g[S1][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x18));
                    if t {
                        pc = 0x0017f1a8;
                        continue;
                    }
                    pc = 0x0017e60c;
                    continue;
                }
                0x0017e60c => {
                    c.cycles += 7;
                    c.g[V0][0] = 0x460000;
                    c.g[V1][0] = sx((c.g[A1][0] as u32) << 2);
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x2bb0));
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    c.g[A0][0] = c.lw(c.g[V1][0] as u32);
                    let t = c.g[A0][0] as u32;

                    pc = t;
                    continue;
                }
                0x0017e628 => {
                    c.cycles += 24;
                    c.lwc1(1, (c.g[S1][0] as u32).wrapping_add(0x30));
                    c.g[A1][0] = 0x460000;
                    c.lwc1(0, (c.g[S1][0] as u32).wrapping_add(0x34));
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x2da8));
                    c.g[AT][0] = 0x3fc00000;
                    c.mtc1(1, 2);
                    c.g[A0][0] = c.g[S1][0];
                    c.lwc1(5, (c.g[GP][0] as u32).wrapping_sub(0x5b10));
                    c.mul_s(0, 0, 2);
                    c.g[AT][0] = 0x3f800000;
                    c.mtc1(1, 4);
                    c.mul_s(1, 1, 2);
                    c.lwc1(3, (c.g[GP][0] as u32).wrapping_sub(0x5b0c));
                    c.g[AT][0] = 0x43a00000;
                    c.mtc1(1, 12);
                    c.swc1(0, (c.g[S1][0] as u32).wrapping_add(0x3c));
                    c.swc1(1, (c.g[S1][0] as u32).wrapping_add(0x38));
                    c.swc1(4, c.g[SP][0] as u32);
                    c.swc1(3, (c.g[SP][0] as u32).wrapping_add(0x4));
                    c.swc1(5, (c.g[SP][0] as u32).wrapping_add(0xc));
                    c.g[AT][0] = 0x43480000;
                    c.mtc1(1, 13);
                    let t = true;
                    c.swc1(5, (c.g[SP][0] as u32).wrapping_add(0x8));
                    if t {
                        pc = 0x0017e998;
                        continue;
                    }
                    pc = 0x0017e688;
                    continue;
                }
                0x0017e688 => {
                    c.cycles += 10;
                    c.lwc1(1, (c.g[S1][0] as u32).wrapping_add(0x30));
                    c.g[A1][0] = 0x460000;
                    c.lwc1(0, (c.g[S1][0] as u32).wrapping_add(0x34));
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x2d90));
                    c.g[AT][0] = 0x3fc00000;
                    c.mtc1(1, 2);
                    c.g[A0][0] = c.g[S1][0];
                    c.lwc1(5, (c.g[GP][0] as u32).wrapping_sub(0x5b08));
                    c.mul_s(0, 0, 2);
                    c.g[AT][0] = 0x3f800000;
                    pc = 0x0017e6b0;
                    continue;
                }
                0x0017e6b0 => {
                    c.cycles += 14;
                    c.mtc1(1, 4);
                    c.mul_s(1, 1, 2);
                    c.lwc1(3, (c.g[GP][0] as u32).wrapping_sub(0x5b04));
                    c.g[AT][0] = 0x43a00000;
                    c.mtc1(1, 12);
                    c.swc1(0, (c.g[S1][0] as u32).wrapping_add(0x3c));
                    c.swc1(1, (c.g[S1][0] as u32).wrapping_add(0x38));
                    c.swc1(4, c.g[SP][0] as u32);
                    c.swc1(3, (c.g[SP][0] as u32).wrapping_add(0x4));
                    c.swc1(5, (c.g[SP][0] as u32).wrapping_add(0xc));
                    c.g[AT][0] = 0x43480000;
                    c.mtc1(1, 13);
                    let t = true;
                    c.swc1(5, (c.g[SP][0] as u32).wrapping_add(0x8));
                    if t {
                        pc = 0x0017e998;
                        continue;
                    }
                    pc = 0x0017e6e8;
                    continue;
                }
                0x0017e6e8 => {
                    c.cycles += 24;
                    c.lwc1(1, (c.g[S1][0] as u32).wrapping_add(0x30));
                    c.g[A1][0] = 0x460000;
                    c.lwc1(0, (c.g[S1][0] as u32).wrapping_add(0x34));
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x2d78));
                    c.g[AT][0] = 0x3fc00000;
                    c.mtc1(1, 2);
                    c.g[A0][0] = c.g[S1][0];
                    c.lwc1(5, (c.g[GP][0] as u32).wrapping_sub(0x5b00));
                    c.mul_s(0, 0, 2);
                    c.g[AT][0] = 0x3f800000;
                    c.mtc1(1, 4);
                    c.mul_s(1, 1, 2);
                    c.lwc1(3, (c.g[GP][0] as u32).wrapping_sub(0x5afc));
                    c.g[AT][0] = 0x43a00000;
                    c.mtc1(1, 12);
                    c.swc1(0, (c.g[S1][0] as u32).wrapping_add(0x3c));
                    c.swc1(1, (c.g[S1][0] as u32).wrapping_add(0x38));
                    c.swc1(4, c.g[SP][0] as u32);
                    c.swc1(3, (c.g[SP][0] as u32).wrapping_add(0x4));
                    c.swc1(5, (c.g[SP][0] as u32).wrapping_add(0xc));
                    c.g[AT][0] = 0x43480000;
                    c.mtc1(1, 13);
                    let t = true;
                    c.swc1(5, (c.g[SP][0] as u32).wrapping_add(0x8));
                    if t {
                        pc = 0x0017e998;
                        continue;
                    }
                    pc = 0x0017e748;
                    continue;
                }
                0x0017e748 => {
                    c.cycles += 24;
                    c.lwc1(1, (c.g[S1][0] as u32).wrapping_add(0x30));
                    c.g[A1][0] = 0x460000;
                    c.lwc1(0, (c.g[S1][0] as u32).wrapping_add(0x34));
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x2d60));
                    c.g[AT][0] = 0x3fc00000;
                    c.mtc1(1, 2);
                    c.g[A0][0] = c.g[S1][0];
                    c.lwc1(5, (c.g[GP][0] as u32).wrapping_sub(0x5af8));
                    c.mul_s(0, 0, 2);
                    c.g[AT][0] = 0x3f800000;
                    c.mtc1(1, 4);
                    c.mul_s(1, 1, 2);
                    c.lwc1(3, (c.g[GP][0] as u32).wrapping_sub(0x5af4));
                    c.g[AT][0] = 0x43a00000;
                    c.mtc1(1, 12);
                    c.swc1(0, (c.g[S1][0] as u32).wrapping_add(0x3c));
                    c.swc1(1, (c.g[S1][0] as u32).wrapping_add(0x38));
                    c.swc1(4, c.g[SP][0] as u32);
                    c.swc1(3, (c.g[SP][0] as u32).wrapping_add(0x4));
                    c.swc1(5, (c.g[SP][0] as u32).wrapping_add(0xc));
                    c.g[AT][0] = 0x43480000;
                    c.mtc1(1, 13);
                    let t = true;
                    c.swc1(5, (c.g[SP][0] as u32).wrapping_add(0x8));
                    if t {
                        pc = 0x0017e998;
                        continue;
                    }
                    pc = 0x0017e7a8;
                    continue;
                }
                0x0017e7a8 => {
                    c.cycles += 24;
                    c.lwc1(1, (c.g[S1][0] as u32).wrapping_add(0x30));
                    c.g[A1][0] = 0x460000;
                    c.lwc1(0, (c.g[S1][0] as u32).wrapping_add(0x34));
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x2d48));
                    c.g[AT][0] = 0x3fc00000;
                    c.mtc1(1, 2);
                    c.g[A0][0] = c.g[S1][0];
                    c.lwc1(5, (c.g[GP][0] as u32).wrapping_sub(0x5af0));
                    c.mul_s(0, 0, 2);
                    c.g[AT][0] = 0x3f800000;
                    c.mtc1(1, 4);
                    c.mul_s(1, 1, 2);
                    c.lwc1(3, (c.g[GP][0] as u32).wrapping_sub(0x5aec));
                    c.g[AT][0] = 0x43a00000;
                    c.mtc1(1, 12);
                    c.swc1(0, (c.g[S1][0] as u32).wrapping_add(0x3c));
                    c.swc1(1, (c.g[S1][0] as u32).wrapping_add(0x38));
                    c.swc1(4, c.g[SP][0] as u32);
                    c.swc1(3, (c.g[SP][0] as u32).wrapping_add(0x4));
                    c.swc1(5, (c.g[SP][0] as u32).wrapping_add(0xc));
                    c.g[AT][0] = 0x43480000;
                    c.mtc1(1, 13);
                    let t = true;
                    c.swc1(5, (c.g[SP][0] as u32).wrapping_add(0x8));
                    if t {
                        pc = 0x0017e998;
                        continue;
                    }
                    pc = 0x0017e808;
                    continue;
                }
                0x0017e808 => {
                    c.cycles += 24;
                    c.lwc1(1, (c.g[S1][0] as u32).wrapping_add(0x30));
                    c.g[A1][0] = 0x460000;
                    c.lwc1(0, (c.g[S1][0] as u32).wrapping_add(0x34));
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x2d30));
                    c.g[AT][0] = 0x3fc00000;
                    c.mtc1(1, 2);
                    c.g[A0][0] = c.g[S1][0];
                    c.lwc1(5, (c.g[GP][0] as u32).wrapping_sub(0x5ae8));
                    c.mul_s(0, 0, 2);
                    c.g[AT][0] = 0x3f800000;
                    c.mtc1(1, 4);
                    c.mul_s(1, 1, 2);
                    c.lwc1(3, (c.g[GP][0] as u32).wrapping_sub(0x5ae4));
                    c.g[AT][0] = 0x43a00000;
                    c.mtc1(1, 12);
                    c.swc1(0, (c.g[S1][0] as u32).wrapping_add(0x3c));
                    c.swc1(1, (c.g[S1][0] as u32).wrapping_add(0x38));
                    c.swc1(4, c.g[SP][0] as u32);
                    c.swc1(3, (c.g[SP][0] as u32).wrapping_add(0x4));
                    c.swc1(5, (c.g[SP][0] as u32).wrapping_add(0xc));
                    c.g[AT][0] = 0x43480000;
                    c.mtc1(1, 13);
                    let t = true;
                    c.swc1(5, (c.g[SP][0] as u32).wrapping_add(0x8));
                    if t {
                        pc = 0x0017e998;
                        continue;
                    }
                    pc = 0x0017e868;
                    continue;
                }
                0x0017e868 => {
                    c.cycles += 24;
                    c.lwc1(1, (c.g[S1][0] as u32).wrapping_add(0x30));
                    c.g[A1][0] = 0x460000;
                    c.lwc1(0, (c.g[S1][0] as u32).wrapping_add(0x34));
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x2d18));
                    c.g[AT][0] = 0x3fc00000;
                    c.mtc1(1, 2);
                    c.g[A0][0] = c.g[S1][0];
                    c.lwc1(5, (c.g[GP][0] as u32).wrapping_sub(0x5ae0));
                    c.mul_s(0, 0, 2);
                    c.g[AT][0] = 0x3f800000;
                    c.mtc1(1, 4);
                    c.mul_s(1, 1, 2);
                    c.lwc1(3, (c.g[GP][0] as u32).wrapping_sub(0x5adc));
                    c.g[AT][0] = 0x43a00000;
                    c.mtc1(1, 12);
                    c.swc1(0, (c.g[S1][0] as u32).wrapping_add(0x3c));
                    c.swc1(1, (c.g[S1][0] as u32).wrapping_add(0x38));
                    c.swc1(4, c.g[SP][0] as u32);
                    c.swc1(3, (c.g[SP][0] as u32).wrapping_add(0x4));
                    c.swc1(5, (c.g[SP][0] as u32).wrapping_add(0xc));
                    c.g[AT][0] = 0x43480000;
                    c.mtc1(1, 13);
                    let t = true;
                    c.swc1(5, (c.g[SP][0] as u32).wrapping_add(0x8));
                    if t {
                        pc = 0x0017e998;
                        continue;
                    }
                    pc = 0x0017e8c8;
                    continue;
                }
                0x0017e8c8 => {
                    c.cycles += 24;
                    c.lwc1(1, (c.g[S1][0] as u32).wrapping_add(0x30));
                    c.g[A1][0] = 0x460000;
                    c.lwc1(0, (c.g[S1][0] as u32).wrapping_add(0x34));
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x2d00));
                    c.g[AT][0] = 0x3fc00000;
                    c.mtc1(1, 2);
                    c.g[A0][0] = c.g[S1][0];
                    c.lwc1(5, (c.g[GP][0] as u32).wrapping_sub(0x5ad8));
                    c.mul_s(0, 0, 2);
                    c.g[AT][0] = 0x3f800000;
                    c.mtc1(1, 4);
                    c.mul_s(1, 1, 2);
                    c.lwc1(3, (c.g[GP][0] as u32).wrapping_sub(0x5ad4));
                    c.g[AT][0] = 0x43a00000;
                    c.mtc1(1, 12);
                    c.swc1(0, (c.g[S1][0] as u32).wrapping_add(0x3c));
                    c.swc1(1, (c.g[S1][0] as u32).wrapping_add(0x38));
                    c.swc1(4, c.g[SP][0] as u32);
                    c.swc1(3, (c.g[SP][0] as u32).wrapping_add(0x4));
                    c.swc1(5, (c.g[SP][0] as u32).wrapping_add(0xc));
                    c.g[AT][0] = 0x43480000;
                    c.mtc1(1, 13);
                    let t = true;
                    c.swc1(5, (c.g[SP][0] as u32).wrapping_add(0x8));
                    if t {
                        pc = 0x0017e998;
                        continue;
                    }
                    pc = 0x0017e928;
                    continue;
                }
                0x0017e928 => {
                    c.cycles += 5;
                    c.lwc1(1, (c.g[S1][0] as u32).wrapping_add(0x30));
                    c.g[A1][0] = 0x460000;
                    c.lwc1(0, (c.g[S1][0] as u32).wrapping_add(0x34));
                    let t = true;
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x2cf0));
                    if t {
                        pc = 0x0017e94c;
                        continue;
                    }
                    pc = 0x0017e93c;
                    continue;
                }
                0x0017e93c => {
                    c.cycles += 4;
                    c.lwc1(1, (c.g[S1][0] as u32).wrapping_add(0x30));
                    c.g[A1][0] = 0x460000;
                    c.lwc1(0, (c.g[S1][0] as u32).wrapping_add(0x34));
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x2cd8));
                    pc = 0x0017e94c;
                    continue;
                }
                0x0017e94c => {
                    c.cycles += 19;
                    c.g[AT][0] = 0x3fc00000;
                    c.mtc1(1, 2);
                    c.g[A0][0] = c.g[S1][0];
                    c.lwc1(5, (c.g[GP][0] as u32).wrapping_sub(0x5ad0));
                    c.mul_s(0, 0, 2);
                    c.g[AT][0] = 0x3f800000;
                    c.mtc1(1, 4);
                    c.mul_s(1, 1, 2);
                    c.lwc1(3, (c.g[GP][0] as u32).wrapping_sub(0x5acc));
                    c.g[AT][0] = 0x43a00000;
                    c.mtc1(1, 12);
                    c.swc1(0, (c.g[S1][0] as u32).wrapping_add(0x3c));
                    c.swc1(1, (c.g[S1][0] as u32).wrapping_add(0x38));
                    c.swc1(4, c.g[SP][0] as u32);
                    c.swc1(3, (c.g[SP][0] as u32).wrapping_add(0x4));
                    c.swc1(5, (c.g[SP][0] as u32).wrapping_add(0xc));
                    c.swc1(5, (c.g[SP][0] as u32).wrapping_add(0x8));
                    c.g[AT][0] = 0x42c80000;
                    c.mtc1(1, 13);
                    pc = 0x0017e998;
                    continue;
                }
                0x0017e998 => {
                    c.cycles += 12;
                    c.ldl(2, (c.g[SP][0] as u32).wrapping_add(0x7));
                    c.ldr(2, c.g[SP][0] as u32);
                    c.ldl(3, (c.g[SP][0] as u32).wrapping_add(0xf));
                    c.ldr(3, (c.g[SP][0] as u32).wrapping_add(0x8));
                    c.sdl(2, (c.g[S1][0] as u32).wrapping_add(0x47));
                    c.sdr(2, (c.g[S1][0] as u32).wrapping_add(0x40));
                    c.sdl(3, (c.g[S1][0] as u32).wrapping_add(0x4f));
                    c.sdr(3, (c.g[S1][0] as u32).wrapping_add(0x48));
                    c.g[RA][0] = sx(0x0017e9c0);
                    call_ptr(c, 0x00392908, 0x0017e9c0)?;
                    let t = true;

                    if t {
                        pc = 0x0017f1a8;
                        continue;
                    }
                    pc = 0x0017e9c8;
                    continue;
                }
                0x0017e9c8 => {
                    c.cycles += 54;
                    c.lwc1(1, (c.g[S1][0] as u32).wrapping_add(0x30));
                    c.g[A1][0] = 0x460000;
                    c.lwc1(0, (c.g[S1][0] as u32).wrapping_add(0x34));
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x2cc0));
                    c.g[AT][0] = 0x3fc00000;
                    c.mtc1(1, 2);
                    c.g[A0][0] = c.g[S1][0];
                    c.lwc1(3, (c.g[GP][0] as u32).wrapping_sub(0x5ac8));
                    c.mul_s(0, 0, 2);
                    c.lwc1(20, (c.g[GP][0] as u32).wrapping_sub(0x5ac4));
                    c.mul_s(1, 1, 2);
                    c.g[AT][0] = 0x3f800000;
                    c.mtc1(1, 21);
                    c.g[AT][0] = 0x43a00000;
                    c.mtc1(1, 22);
                    c.swc1(0, (c.g[S1][0] as u32).wrapping_add(0x3c));
                    c.swc1(1, (c.g[S1][0] as u32).wrapping_add(0x38));
                    c.swc1(3, (c.g[SP][0] as u32).wrapping_add(0xc));
                    c.swc1(21, c.g[SP][0] as u32);
                    c.swc1(20, (c.g[SP][0] as u32).wrapping_add(0x4));
                    c.swc1(3, (c.g[SP][0] as u32).wrapping_add(0x8));
                    c.g[AT][0] = 0x42c80000;
                    c.mtc1(1, 13);
                    c.ldl(2, (c.g[SP][0] as u32).wrapping_add(0x7));
                    c.ldr(2, c.g[SP][0] as u32);
                    c.ldl(3, (c.g[SP][0] as u32).wrapping_add(0xf));
                    c.ldr(3, (c.g[SP][0] as u32).wrapping_add(0x8));
                    c.sdl(2, (c.g[S1][0] as u32).wrapping_add(0x47));
                    c.sdr(2, (c.g[S1][0] as u32).wrapping_add(0x40));
                    c.sdl(3, (c.g[S1][0] as u32).wrapping_add(0x4f));
                    c.sdr(3, (c.g[S1][0] as u32).wrapping_add(0x48));
                    c.g[RA][0] = sx(0x0017ea4c);
                    c.mov_s(12, 22);
                    call_ptr(c, 0x00392908, 0x0017ea4c)?;
                    c.lwc1(2, (c.g[S1][0] as u32).wrapping_add(0x30));
                    c.lwc1(0, (c.g[S1][0] as u32).wrapping_add(0x34));
                    c.lwc1(1, (c.g[GP][0] as u32).wrapping_sub(0x5ac0));
                    c.mul_s(0, 0, 1);
                    c.mul_s(2, 2, 1);
                    c.swc1(0, (c.g[S1][0] as u32).wrapping_add(0x3c));
                    c.swc1(2, (c.g[S1][0] as u32).wrapping_add(0x38));
                    c.swc1(21, c.g[SP][0] as u32);
                    c.swc1(20, (c.g[SP][0] as u32).wrapping_add(0xc));
                    c.swc1(20, (c.g[SP][0] as u32).wrapping_add(0x4));
                    c.swc1(20, (c.g[SP][0] as u32).wrapping_add(0x8));
                    c.ldl(2, (c.g[SP][0] as u32).wrapping_add(0x7));
                    c.ldr(2, c.g[SP][0] as u32);
                    c.ldl(3, (c.g[SP][0] as u32).wrapping_add(0xf));
                    c.ldr(3, (c.g[SP][0] as u32).wrapping_add(0x8));
                    c.sdl(2, (c.g[S1][0] as u32).wrapping_add(0x47));
                    c.sdr(2, (c.g[S1][0] as u32).wrapping_add(0x40));
                    c.sdl(3, (c.g[S1][0] as u32).wrapping_add(0x4f));
                    c.sdr(3, (c.g[S1][0] as u32).wrapping_add(0x48));
                    let t = true;
                    c.g[A0][0] = c.g[SP][0];
                    if t {
                        pc = 0x0017eee8;
                        continue;
                    }
                    pc = 0x0017eaa0;
                    continue;
                }
                0x0017eaa0 => {
                    c.cycles += 54;
                    c.lwc1(1, (c.g[S1][0] as u32).wrapping_add(0x30));
                    c.g[A1][0] = 0x460000;
                    c.lwc1(0, (c.g[S1][0] as u32).wrapping_add(0x34));
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x2ca8));
                    c.g[AT][0] = 0x3fc00000;
                    c.mtc1(1, 2);
                    c.g[A0][0] = c.g[S1][0];
                    c.lwc1(3, (c.g[GP][0] as u32).wrapping_sub(0x5abc));
                    c.mul_s(0, 0, 2);
                    c.lwc1(20, (c.g[GP][0] as u32).wrapping_sub(0x5ab8));
                    c.mul_s(1, 1, 2);
                    c.g[AT][0] = 0x3f800000;
                    c.mtc1(1, 21);
                    c.g[AT][0] = 0x43a00000;
                    c.mtc1(1, 22);
                    c.swc1(0, (c.g[S1][0] as u32).wrapping_add(0x3c));
                    c.swc1(1, (c.g[S1][0] as u32).wrapping_add(0x38));
                    c.swc1(3, (c.g[SP][0] as u32).wrapping_add(0xc));
                    c.swc1(21, c.g[SP][0] as u32);
                    c.swc1(20, (c.g[SP][0] as u32).wrapping_add(0x4));
                    c.swc1(3, (c.g[SP][0] as u32).wrapping_add(0x8));
                    c.g[AT][0] = 0x42c80000;
                    c.mtc1(1, 13);
                    c.ldl(7, (c.g[SP][0] as u32).wrapping_add(0x7));
                    c.ldr(7, c.g[SP][0] as u32);
                    c.ldl(2, (c.g[SP][0] as u32).wrapping_add(0xf));
                    c.ldr(2, (c.g[SP][0] as u32).wrapping_add(0x8));
                    c.sdl(7, (c.g[S1][0] as u32).wrapping_add(0x47));
                    c.sdr(7, (c.g[S1][0] as u32).wrapping_add(0x40));
                    c.sdl(2, (c.g[S1][0] as u32).wrapping_add(0x4f));
                    c.sdr(2, (c.g[S1][0] as u32).wrapping_add(0x48));
                    c.g[RA][0] = sx(0x0017eb24);
                    c.mov_s(12, 22);
                    call_ptr(c, 0x00392908, 0x0017eb24)?;
                    c.lwc1(2, (c.g[S1][0] as u32).wrapping_add(0x30));
                    c.lwc1(0, (c.g[S1][0] as u32).wrapping_add(0x34));
                    c.lwc1(1, (c.g[GP][0] as u32).wrapping_sub(0x5ab4));
                    c.mul_s(0, 0, 1);
                    c.mul_s(2, 2, 1);
                    c.swc1(0, (c.g[S1][0] as u32).wrapping_add(0x3c));
                    c.swc1(2, (c.g[S1][0] as u32).wrapping_add(0x38));
                    c.swc1(21, c.g[SP][0] as u32);
                    c.swc1(20, (c.g[SP][0] as u32).wrapping_add(0xc));
                    c.swc1(20, (c.g[SP][0] as u32).wrapping_add(0x4));
                    c.swc1(20, (c.g[SP][0] as u32).wrapping_add(0x8));
                    c.ldl(7, (c.g[SP][0] as u32).wrapping_add(0x7));
                    c.ldr(7, c.g[SP][0] as u32);
                    c.ldl(2, (c.g[SP][0] as u32).wrapping_add(0xf));
                    c.ldr(2, (c.g[SP][0] as u32).wrapping_add(0x8));
                    c.sdl(7, (c.g[S1][0] as u32).wrapping_add(0x47));
                    c.sdr(7, (c.g[S1][0] as u32).wrapping_add(0x40));
                    c.sdl(2, (c.g[S1][0] as u32).wrapping_add(0x4f));
                    c.sdr(2, (c.g[S1][0] as u32).wrapping_add(0x48));
                    let t = true;
                    c.g[A0][0] = c.g[SP][0];
                    if t {
                        pc = 0x0017eee8;
                        continue;
                    }
                    pc = 0x0017eb78;
                    continue;
                }
                0x0017eb78 => {
                    c.cycles += 5;
                    c.lwc1(1, (c.g[S1][0] as u32).wrapping_add(0x30));
                    c.g[A1][0] = 0x460000;
                    c.lwc1(0, (c.g[S1][0] as u32).wrapping_add(0x34));
                    let t = true;
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x2c88));
                    if t {
                        pc = 0x0017ee24;
                        continue;
                    }
                    pc = 0x0017eb8c;
                    continue;
                }
                0x0017eb8c => {
                    c.cycles += 54;
                    c.lwc1(1, (c.g[S1][0] as u32).wrapping_add(0x30));
                    c.g[A1][0] = 0x460000;
                    c.lwc1(0, (c.g[S1][0] as u32).wrapping_add(0x34));
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x2c70));
                    c.g[AT][0] = 0x3fc00000;
                    c.mtc1(1, 2);
                    c.g[A0][0] = c.g[S1][0];
                    c.lwc1(3, (c.g[GP][0] as u32).wrapping_sub(0x5ab0));
                    c.mul_s(0, 0, 2);
                    c.lwc1(20, (c.g[GP][0] as u32).wrapping_sub(0x5aac));
                    c.mul_s(1, 1, 2);
                    c.g[AT][0] = 0x3f800000;
                    c.mtc1(1, 21);
                    c.g[AT][0] = 0x43a00000;
                    c.mtc1(1, 22);
                    c.swc1(0, (c.g[S1][0] as u32).wrapping_add(0x3c));
                    c.swc1(1, (c.g[S1][0] as u32).wrapping_add(0x38));
                    c.swc1(3, (c.g[SP][0] as u32).wrapping_add(0xc));
                    c.swc1(21, c.g[SP][0] as u32);
                    c.swc1(20, (c.g[SP][0] as u32).wrapping_add(0x4));
                    c.swc1(3, (c.g[SP][0] as u32).wrapping_add(0x8));
                    c.g[AT][0] = 0x42c80000;
                    c.mtc1(1, 13);
                    c.ldl(3, (c.g[SP][0] as u32).wrapping_add(0x7));
                    c.ldr(3, c.g[SP][0] as u32);
                    c.ldl(6, (c.g[SP][0] as u32).wrapping_add(0xf));
                    c.ldr(6, (c.g[SP][0] as u32).wrapping_add(0x8));
                    c.sdl(3, (c.g[S1][0] as u32).wrapping_add(0x47));
                    c.sdr(3, (c.g[S1][0] as u32).wrapping_add(0x40));
                    c.sdl(6, (c.g[S1][0] as u32).wrapping_add(0x4f));
                    c.sdr(6, (c.g[S1][0] as u32).wrapping_add(0x48));
                    c.g[RA][0] = sx(0x0017ec10);
                    c.mov_s(12, 22);
                    call_ptr(c, 0x00392908, 0x0017ec10)?;
                    c.lwc1(2, (c.g[S1][0] as u32).wrapping_add(0x30));
                    c.lwc1(0, (c.g[S1][0] as u32).wrapping_add(0x34));
                    c.lwc1(1, (c.g[GP][0] as u32).wrapping_sub(0x5aa8));
                    c.mul_s(0, 0, 1);
                    c.mul_s(2, 2, 1);
                    c.swc1(0, (c.g[S1][0] as u32).wrapping_add(0x3c));
                    c.swc1(2, (c.g[S1][0] as u32).wrapping_add(0x38));
                    c.swc1(21, c.g[SP][0] as u32);
                    c.swc1(20, (c.g[SP][0] as u32).wrapping_add(0xc));
                    c.swc1(20, (c.g[SP][0] as u32).wrapping_add(0x4));
                    c.swc1(20, (c.g[SP][0] as u32).wrapping_add(0x8));
                    c.ldl(3, (c.g[SP][0] as u32).wrapping_add(0x7));
                    c.ldr(3, c.g[SP][0] as u32);
                    c.ldl(5, (c.g[SP][0] as u32).wrapping_add(0xf));
                    c.ldr(5, (c.g[SP][0] as u32).wrapping_add(0x8));
                    c.sdl(3, (c.g[S1][0] as u32).wrapping_add(0x47));
                    c.sdr(3, (c.g[S1][0] as u32).wrapping_add(0x40));
                    c.sdl(5, (c.g[S1][0] as u32).wrapping_add(0x4f));
                    c.sdr(5, (c.g[S1][0] as u32).wrapping_add(0x48));
                    let t = true;
                    c.g[A0][0] = c.g[SP][0];
                    if t {
                        pc = 0x0017eee8;
                        continue;
                    }
                    pc = 0x0017ec64;
                    continue;
                }
                0x0017ec64 => {
                    c.cycles += 54;
                    c.lwc1(1, (c.g[S1][0] as u32).wrapping_add(0x30));
                    c.g[A1][0] = 0x460000;
                    c.lwc1(0, (c.g[S1][0] as u32).wrapping_add(0x34));
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x2c60));
                    c.g[AT][0] = 0x3fc00000;
                    c.mtc1(1, 2);
                    c.g[A0][0] = c.g[S1][0];
                    c.lwc1(3, (c.g[GP][0] as u32).wrapping_sub(0x5aa4));
                    c.mul_s(0, 0, 2);
                    c.lwc1(20, (c.g[GP][0] as u32).wrapping_sub(0x5aa0));
                    c.mul_s(1, 1, 2);
                    c.g[AT][0] = 0x3f800000;
                    c.mtc1(1, 21);
                    c.g[AT][0] = 0x43a00000;
                    c.mtc1(1, 22);
                    c.swc1(0, (c.g[S1][0] as u32).wrapping_add(0x3c));
                    c.swc1(1, (c.g[S1][0] as u32).wrapping_add(0x38));
                    c.swc1(3, (c.g[SP][0] as u32).wrapping_add(0xc));
                    c.swc1(21, c.g[SP][0] as u32);
                    c.swc1(20, (c.g[SP][0] as u32).wrapping_add(0x4));
                    c.swc1(3, (c.g[SP][0] as u32).wrapping_add(0x8));
                    c.g[AT][0] = 0x42c80000;
                    c.mtc1(1, 13);
                    c.ldl(2, (c.g[SP][0] as u32).wrapping_add(0x7));
                    c.ldr(2, c.g[SP][0] as u32);
                    c.ldl(3, (c.g[SP][0] as u32).wrapping_add(0xf));
                    c.ldr(3, (c.g[SP][0] as u32).wrapping_add(0x8));
                    c.sdl(2, (c.g[S1][0] as u32).wrapping_add(0x47));
                    c.sdr(2, (c.g[S1][0] as u32).wrapping_add(0x40));
                    c.sdl(3, (c.g[S1][0] as u32).wrapping_add(0x4f));
                    c.sdr(3, (c.g[S1][0] as u32).wrapping_add(0x48));
                    c.g[RA][0] = sx(0x0017ece8);
                    c.mov_s(12, 22);
                    call_ptr(c, 0x00392908, 0x0017ece8)?;
                    c.lwc1(2, (c.g[S1][0] as u32).wrapping_add(0x30));
                    c.lwc1(0, (c.g[S1][0] as u32).wrapping_add(0x34));
                    c.lwc1(1, (c.g[GP][0] as u32).wrapping_sub(0x5a9c));
                    c.mul_s(0, 0, 1);
                    c.mul_s(2, 2, 1);
                    c.swc1(0, (c.g[S1][0] as u32).wrapping_add(0x3c));
                    c.swc1(2, (c.g[S1][0] as u32).wrapping_add(0x38));
                    c.swc1(21, c.g[SP][0] as u32);
                    c.swc1(20, (c.g[SP][0] as u32).wrapping_add(0xc));
                    c.swc1(20, (c.g[SP][0] as u32).wrapping_add(0x4));
                    c.swc1(20, (c.g[SP][0] as u32).wrapping_add(0x8));
                    c.ldl(2, (c.g[SP][0] as u32).wrapping_add(0x7));
                    c.ldr(2, c.g[SP][0] as u32);
                    c.ldl(3, (c.g[SP][0] as u32).wrapping_add(0xf));
                    c.ldr(3, (c.g[SP][0] as u32).wrapping_add(0x8));
                    c.sdl(2, (c.g[S1][0] as u32).wrapping_add(0x47));
                    c.sdr(2, (c.g[S1][0] as u32).wrapping_add(0x40));
                    c.sdl(3, (c.g[S1][0] as u32).wrapping_add(0x4f));
                    c.sdr(3, (c.g[S1][0] as u32).wrapping_add(0x48));
                    let t = true;
                    c.g[A0][0] = c.g[SP][0];
                    if t {
                        pc = 0x0017eee8;
                        continue;
                    }
                    pc = 0x0017ed3c;
                    continue;
                }
                0x0017ed3c => {
                    c.cycles += 54;
                    c.lwc1(1, (c.g[S1][0] as u32).wrapping_add(0x30));
                    c.g[A1][0] = 0x460000;
                    c.lwc1(0, (c.g[S1][0] as u32).wrapping_add(0x34));
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x2c40));
                    c.g[AT][0] = 0x3fc00000;
                    c.mtc1(1, 2);
                    c.g[A0][0] = c.g[S1][0];
                    c.lwc1(3, (c.g[GP][0] as u32).wrapping_sub(0x5a98));
                    c.mul_s(0, 0, 2);
                    c.lwc1(20, (c.g[GP][0] as u32).wrapping_sub(0x5a94));
                    c.mul_s(1, 1, 2);
                    c.g[AT][0] = 0x3f800000;
                    c.mtc1(1, 21);
                    c.g[AT][0] = 0x43a00000;
                    c.mtc1(1, 22);
                    c.swc1(0, (c.g[S1][0] as u32).wrapping_add(0x3c));
                    c.swc1(1, (c.g[S1][0] as u32).wrapping_add(0x38));
                    c.swc1(3, (c.g[SP][0] as u32).wrapping_add(0xc));
                    c.swc1(21, c.g[SP][0] as u32);
                    c.swc1(20, (c.g[SP][0] as u32).wrapping_add(0x4));
                    c.swc1(3, (c.g[SP][0] as u32).wrapping_add(0x8));
                    c.g[AT][0] = 0x42c80000;
                    c.mtc1(1, 13);
                    c.ldl(7, (c.g[SP][0] as u32).wrapping_add(0x7));
                    c.ldr(7, c.g[SP][0] as u32);
                    c.ldl(2, (c.g[SP][0] as u32).wrapping_add(0xf));
                    c.ldr(2, (c.g[SP][0] as u32).wrapping_add(0x8));
                    c.sdl(7, (c.g[S1][0] as u32).wrapping_add(0x47));
                    c.sdr(7, (c.g[S1][0] as u32).wrapping_add(0x40));
                    c.sdl(2, (c.g[S1][0] as u32).wrapping_add(0x4f));
                    c.sdr(2, (c.g[S1][0] as u32).wrapping_add(0x48));
                    c.g[RA][0] = sx(0x0017edc0);
                    c.mov_s(12, 22);
                    call_ptr(c, 0x00392908, 0x0017edc0)?;
                    c.lwc1(2, (c.g[S1][0] as u32).wrapping_add(0x30));
                    c.lwc1(0, (c.g[S1][0] as u32).wrapping_add(0x34));
                    c.lwc1(1, (c.g[GP][0] as u32).wrapping_sub(0x5a90));
                    c.mul_s(0, 0, 1);
                    c.mul_s(2, 2, 1);
                    c.swc1(0, (c.g[S1][0] as u32).wrapping_add(0x3c));
                    c.swc1(2, (c.g[S1][0] as u32).wrapping_add(0x38));
                    c.swc1(21, c.g[SP][0] as u32);
                    c.swc1(20, (c.g[SP][0] as u32).wrapping_add(0xc));
                    c.swc1(20, (c.g[SP][0] as u32).wrapping_add(0x4));
                    c.swc1(20, (c.g[SP][0] as u32).wrapping_add(0x8));
                    c.ldl(7, (c.g[SP][0] as u32).wrapping_add(0x7));
                    c.ldr(7, c.g[SP][0] as u32);
                    c.ldl(2, (c.g[SP][0] as u32).wrapping_add(0xf));
                    c.ldr(2, (c.g[SP][0] as u32).wrapping_add(0x8));
                    c.sdl(7, (c.g[S1][0] as u32).wrapping_add(0x47));
                    c.sdr(7, (c.g[S1][0] as u32).wrapping_add(0x40));
                    c.sdl(2, (c.g[S1][0] as u32).wrapping_add(0x4f));
                    c.sdr(2, (c.g[S1][0] as u32).wrapping_add(0x48));
                    let t = true;
                    c.g[A0][0] = c.g[SP][0];
                    if t {
                        pc = 0x0017eee8;
                        continue;
                    }
                    pc = 0x0017ee14;
                    continue;
                }
                0x0017ee14 => {
                    c.cycles += 4;
                    c.lwc1(1, (c.g[S1][0] as u32).wrapping_add(0x30));
                    c.g[A1][0] = 0x460000;
                    c.lwc1(0, (c.g[S1][0] as u32).wrapping_add(0x34));
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x2c28));
                    pc = 0x0017ee24;
                    continue;
                }
                0x0017ee24 => {
                    c.cycles += 49;
                    c.g[AT][0] = 0x3fc00000;
                    c.mtc1(1, 2);
                    c.g[A0][0] = c.g[S1][0];
                    c.lwc1(3, (c.g[GP][0] as u32).wrapping_sub(0x5a8c));
                    c.mul_s(0, 0, 2);
                    c.lwc1(20, (c.g[GP][0] as u32).wrapping_sub(0x5a88));
                    c.mul_s(1, 1, 2);
                    c.g[AT][0] = 0x3f800000;
                    c.mtc1(1, 21);
                    c.g[AT][0] = 0x43a00000;
                    c.mtc1(1, 22);
                    c.swc1(0, (c.g[S1][0] as u32).wrapping_add(0x3c));
                    c.swc1(1, (c.g[S1][0] as u32).wrapping_add(0x38));
                    c.swc1(3, (c.g[SP][0] as u32).wrapping_add(0xc));
                    c.swc1(21, c.g[SP][0] as u32);
                    c.swc1(20, (c.g[SP][0] as u32).wrapping_add(0x4));
                    c.swc1(3, (c.g[SP][0] as u32).wrapping_add(0x8));
                    c.g[AT][0] = 0x42c80000;
                    c.mtc1(1, 13);
                    c.ldl(6, (c.g[SP][0] as u32).wrapping_add(0x7));
                    c.ldr(6, c.g[SP][0] as u32);
                    c.ldl(7, (c.g[SP][0] as u32).wrapping_add(0xf));
                    c.ldr(7, (c.g[SP][0] as u32).wrapping_add(0x8));
                    c.sdl(6, (c.g[S1][0] as u32).wrapping_add(0x47));
                    c.sdr(6, (c.g[S1][0] as u32).wrapping_add(0x40));
                    c.sdl(7, (c.g[S1][0] as u32).wrapping_add(0x4f));
                    c.sdr(7, (c.g[S1][0] as u32).wrapping_add(0x48));
                    c.g[RA][0] = sx(0x0017ee98);
                    c.mov_s(12, 22);
                    call_ptr(c, 0x00392908, 0x0017ee98)?;
                    c.lwc1(2, (c.g[S1][0] as u32).wrapping_add(0x30));
                    c.g[A0][0] = c.g[SP][0];
                    c.lwc1(0, (c.g[S1][0] as u32).wrapping_add(0x34));
                    c.lwc1(1, (c.g[GP][0] as u32).wrapping_sub(0x5a84));
                    c.mul_s(0, 0, 1);
                    c.mul_s(2, 2, 1);
                    c.swc1(0, (c.g[S1][0] as u32).wrapping_add(0x3c));
                    c.swc1(2, (c.g[S1][0] as u32).wrapping_add(0x38));
                    c.swc1(21, c.g[SP][0] as u32);
                    c.swc1(20, (c.g[SP][0] as u32).wrapping_add(0xc));
                    c.swc1(20, (c.g[SP][0] as u32).wrapping_add(0x4));
                    c.swc1(20, (c.g[SP][0] as u32).wrapping_add(0x8));
                    c.ldl(5, (c.g[SP][0] as u32).wrapping_add(0x7));
                    c.ldr(5, c.g[SP][0] as u32);
                    c.ldl(6, (c.g[SP][0] as u32).wrapping_add(0xf));
                    c.ldr(6, (c.g[SP][0] as u32).wrapping_add(0x8));
                    c.sdl(5, (c.g[S1][0] as u32).wrapping_add(0x47));
                    c.sdr(5, (c.g[S1][0] as u32).wrapping_add(0x40));
                    c.sdl(6, (c.g[S1][0] as u32).wrapping_add(0x4f));
                    c.sdr(6, (c.g[S1][0] as u32).wrapping_add(0x48));
                    pc = 0x0017eee8;
                    continue;
                }
                0x0017eee8 => {
                    c.cycles += 14;
                    c.g[A1][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0xc8));
                    c.g[RA][0] = sx(0x0017eef4);
                    c.g[A2][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x1c14));
                    call_ptr(c, 0x00260e50, 0x0017eef4)?;
                    c.g[A1][0] = c.lw(c.g[SP][0] as u32);
                    c.g[A0][0] = c.g[S1][0];
                    c.g[AT][0] = 0x43160000;
                    c.mtc1(1, 13);
                    c.g[RA][0] = sx(0x0017ef0c);
                    c.mov_s(12, 22);
                    call_ptr(c, 0x00392908, 0x0017ef0c)?;
                    c.g[A0][0] = c.g[SP][0];
                    c.g[RA][0] = sx(0x0017ef18);
                    c.g[A1][0] = 0x2;
                    call_ptr(c, 0x00318260, 0x0017ef18)?;
                    let t = true;

                    if t {
                        pc = 0x0017f1a8;
                        continue;
                    }
                    pc = 0x0017ef20;
                    continue;
                }
                0x0017ef20 => {
                    c.cycles += 95;
                    c.lwc1(1, (c.g[S1][0] as u32).wrapping_add(0x30));
                    c.g[A1][0] = 0x460000;
                    c.lwc1(0, (c.g[S1][0] as u32).wrapping_add(0x34));
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x2c08));
                    c.g[AT][0] = 0x3fc00000;
                    c.mtc1(1, 2);
                    c.lwc1(3, (c.g[GP][0] as u32).wrapping_sub(0x5a80));
                    c.mul_s(0, 0, 2);
                    c.lwc1(21, (c.g[GP][0] as u32).wrapping_sub(0x5a7c));
                    c.mul_s(1, 1, 2);
                    c.g[AT][0] = 0x3f800000;
                    c.mtc1(1, 23);
                    c.g[AT][0] = 0x43a00000;
                    c.mtc1(1, 12);
                    c.swc1(0, (c.g[S1][0] as u32).wrapping_add(0x3c));
                    c.swc1(1, (c.g[S1][0] as u32).wrapping_add(0x38));
                    c.swc1(3, (c.g[SP][0] as u32).wrapping_add(0xc));
                    c.swc1(3, (c.g[SP][0] as u32).wrapping_add(0x8));
                    c.swc1(23, c.g[SP][0] as u32);
                    c.swc1(21, (c.g[SP][0] as u32).wrapping_add(0x4));
                    c.g[AT][0] = 0x42c80000;
                    c.mtc1(1, 13);
                    c.ldl(3, (c.g[SP][0] as u32).wrapping_add(0x7));
                    c.ldr(3, c.g[SP][0] as u32);
                    c.ldl(6, (c.g[SP][0] as u32).wrapping_add(0xf));
                    c.ldr(6, (c.g[SP][0] as u32).wrapping_add(0x8));
                    c.sdl(3, (c.g[S1][0] as u32).wrapping_add(0x47));
                    c.sdr(3, (c.g[S1][0] as u32).wrapping_add(0x40));
                    c.sdl(6, (c.g[S1][0] as u32).wrapping_add(0x4f));
                    c.sdr(6, (c.g[S1][0] as u32).wrapping_add(0x48));
                    c.g[RA][0] = sx(0x0017efa0);
                    c.g[A0][0] = c.g[S1][0];
                    call_ptr(c, 0x00392908, 0x0017efa0)?;
                    c.g[AT][0] = 0x43480000;
                    c.mtc1(1, 24);
                    c.lwc1(1, (c.g[S1][0] as u32).wrapping_add(0x30));
                    c.g[A1][0] = 0x4a0000;
                    c.lwc1(0, (c.g[S1][0] as u32).wrapping_add(0x34));
                    c.mov_s(13, 24);
                    c.lwc1(2, (c.g[GP][0] as u32).wrapping_sub(0x5a78));
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1328));
                    c.lwc1(3, (c.g[GP][0] as u32).wrapping_sub(0x5a74));
                    c.g[A0][0] = c.g[S1][0];
                    c.mul_s(0, 0, 2);
                    c.g[AT][0] = 0x42dc0000;
                    c.mtc1(1, 20);
                    c.mul_s(1, 1, 2);
                    c.lwc1(22, (c.g[GP][0] as u32).wrapping_sub(0x5a70));
                    c.swc1(0, (c.g[S1][0] as u32).wrapping_add(0x3c));
                    c.swc1(1, (c.g[S1][0] as u32).wrapping_add(0x38));
                    c.swc1(23, c.g[SP][0] as u32);
                    c.swc1(21, (c.g[SP][0] as u32).wrapping_add(0x8));
                    c.swc1(3, (c.g[SP][0] as u32).wrapping_add(0xc));
                    c.swc1(21, (c.g[SP][0] as u32).wrapping_add(0x4));
                    c.ldl(3, (c.g[SP][0] as u32).wrapping_add(0x7));
                    c.ldr(3, c.g[SP][0] as u32);
                    c.ldl(6, (c.g[SP][0] as u32).wrapping_add(0xf));
                    c.ldr(6, (c.g[SP][0] as u32).wrapping_add(0x8));
                    c.sdl(3, (c.g[S1][0] as u32).wrapping_add(0x47));
                    c.sdr(3, (c.g[S1][0] as u32).wrapping_add(0x40));
                    c.sdl(6, (c.g[S1][0] as u32).wrapping_add(0x4f));
                    c.sdr(6, (c.g[S1][0] as u32).wrapping_add(0x48));
                    c.g[RA][0] = sx(0x0017f01c);
                    c.mov_s(12, 20);
                    call_ptr(c, 0x00391cb0, 0x0017f01c)?;
                    c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0xc8));
                    c.mov_s(13, 24);
                    c.g[A0][0] = c.g[S1][0];
                    c.mov_s(12, 22);
                    c.g[AT][0] = 0x435c0000;
                    c.mtc1(1, 24);
                    c.g[RA][0] = sx(0x0017f03c);
                    c.g[A1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x88));
                    call_ptr(c, 0x00392a60, 0x0017f03c)?;
                    c.g[A1][0] = 0x460000;
                    c.mov_s(13, 24);
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x2bf8));
                    c.g[A0][0] = c.g[S1][0];
                    c.g[RA][0] = sx(0x0017f054);
                    c.mov_s(12, 20);
                    call_ptr(c, 0x00391cb0, 0x0017f054)?;
                    c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0xc8));
                    c.mov_s(13, 24);
                    c.mov_s(12, 22);
                    c.g[A0][0] = c.g[S1][0];
                    c.g[AT][0] = 0x43700000;
                    c.mtc1(1, 24);
                    c.g[RA][0] = sx(0x0017f074);
                    c.g[A1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x98));
                    call_ptr(c, 0x00392a60, 0x0017f074)?;
                    c.g[A1][0] = 0x460000;
                    c.mov_s(12, 20);
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x2be8));
                    c.g[A0][0] = c.g[S1][0];
                    c.g[RA][0] = sx(0x0017f08c);
                    c.mov_s(13, 24);
                    call_ptr(c, 0x00391cb0, 0x0017f08c)?;
                    c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0xc8));
                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0xb4));
                    let t = c.g[V1][0] == 0u64;
                    c.g[V0][0] = 0x4a0000;
                    if t {
                        pc = 0x0017f0a4;
                        continue;
                    }
                    pc = 0x0017f09c;
                    continue;
                }
                0x0017f09c => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A1][0] = sx((c.g[V0][0] as u32).wrapping_add(0x12f8));
                    if t {
                        pc = 0x0017f0ac;
                        continue;
                    }
                    pc = 0x0017f0a4;
                    continue;
                }
                0x0017f0a4 => {
                    c.cycles += 2;
                    c.g[V0][0] = 0x4a0000;
                    c.g[A1][0] = sx((c.g[V0][0] as u32).wrapping_add(0x1330));
                    pc = 0x0017f0ac;
                    continue;
                }
                0x0017f0ac => {
                    c.cycles += 63;
                    c.g[AT][0] = 0x41a00000;
                    c.mtc1(1, 20);
                    c.g[A0][0] = c.g[S1][0];
                    c.lwc1(12, (c.g[GP][0] as u32).wrapping_sub(0x5a6c));
                    c.g[AT][0] = 0x43700000;
                    c.mtc1(1, 13);
                    c.g[AT][0] = 0x42dc0000;
                    c.mtc1(1, 21);
                    c.g[RA][0] = sx(0x0017f0d4);
                    c.add_s(24, 24, 20);
                    call_ptr(c, 0x00392a60, 0x0017f0d4)?;
                    c.lwc1(22, (c.g[GP][0] as u32).wrapping_sub(0x5a68));
                    c.g[A1][0] = 0x460000;
                    c.mov_s(13, 24);
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x2bd8));
                    c.g[A0][0] = c.g[S1][0];
                    c.g[RA][0] = sx(0x0017f0f0);
                    c.mov_s(12, 21);
                    call_ptr(c, 0x00391cb0, 0x0017f0f0)?;
                    c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0xc8));
                    c.g[S0][0] = 0x460000;
                    c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_sub(0x3068));
                    c.mov_s(13, 24);
                    c.g[A2][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0xa8));
                    c.add_s(24, 24, 20);
                    c.g[T0][0] = c.lbu((c.g[V0][0] as u32).wrapping_add(0xa9));
                    c.g[A1][0] = c.g[S0][0];
                    c.g[A3][0] = c.lbu((c.g[V0][0] as u32).wrapping_add(0xaa));
                    c.g[T1][0] = c.g[A2][0] & 0xff;
                    c.g[A2][0] = sx((c.g[A2][0] as u32) >> 24);
                    c.g[A0][0] = c.g[S1][0];
                    c.g[RA][0] = sx(0x0017f128);
                    c.mov_s(12, 22);
                    call_ptr(c, 0x001dca80, 0x0017f128)?;
                    c.g[A1][0] = 0x460000;
                    c.mov_s(13, 24);
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x2bc8));
                    c.g[A0][0] = c.g[S1][0];
                    c.g[RA][0] = sx(0x0017f140);
                    c.mov_s(12, 21);
                    call_ptr(c, 0x00391cb0, 0x0017f140)?;
                    c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0xc8));
                    c.mov_s(13, 24);
                    c.g[A1][0] = c.g[S0][0];
                    c.add_s(24, 24, 20);
                    c.g[A2][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0xac));
                    c.g[A0][0] = c.g[S1][0];
                    c.g[T0][0] = c.lbu((c.g[V0][0] as u32).wrapping_add(0xad));
                    c.mov_s(12, 22);
                    c.g[A3][0] = c.lbu((c.g[V0][0] as u32).wrapping_add(0xae));
                    c.g[T1][0] = c.g[A2][0] & 0xff;
                    c.g[RA][0] = sx(0x0017f170);
                    c.g[A2][0] = sx((c.g[A2][0] as u32) >> 24);
                    call_ptr(c, 0x001dca80, 0x0017f170)?;
                    c.g[A1][0] = 0x4a0000;
                    c.mov_s(12, 21);
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1338));
                    c.g[A0][0] = c.g[S1][0];
                    c.g[RA][0] = sx(0x0017f188);
                    c.mov_s(13, 24);
                    call_ptr(c, 0x00391cb0, 0x0017f188)?;
                    c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0xc8));
                    c.g[A1][0] = 0x4a0000;
                    c.mov_s(12, 22);
                    c.mov_s(13, 24);
                    c.g[A2][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0xb0));
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x12c0));
                    c.g[RA][0] = sx(0x0017f1a8);
                    c.g[A0][0] = c.g[S1][0];
                    call_ptr(c, 0x001dca80, 0x0017f1a8)?;
                    pc = 0x0017f1a8;
                    continue;
                }
                0x0017f1a8 => {
                    c.cycles += 10;
                    c.lwc1(0, (c.g[GP][0] as u32).wrapping_sub(0x5a64));
                    c.lwc1(1, (c.g[S1][0] as u32).wrapping_add(0x30));
                    c.lwc1(2, (c.g[S1][0] as u32).wrapping_add(0x34));
                    c.mul_s(1, 1, 0);
                    c.mul_s(2, 2, 0);
                    c.swc1(1, (c.g[S1][0] as u32).wrapping_add(0x38));
                    c.swc1(2, (c.g[S1][0] as u32).wrapping_add(0x3c));
                    c.g[V0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x8));
                    let t = (c.g[V0][0] as i64) <= 0;
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x1));
                    if t {
                        pc = 0x0017f1e0;
                        continue;
                    }
                    pc = 0x0017f1d0;
                    continue;
                }
                0x0017f1d0 => {
                    c.cycles += 4;
                    c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
                    c.g[V0][0] = sx((c.g[S2][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    let t = true;
                    c.g[V0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0xc));
                    if t {
                        pc = 0x0017f1e4;
                        continue;
                    }
                    pc = 0x0017f1e0;
                    continue;
                }
                0x0017f1e0 => {
                    c.cycles += 1;
                    c.g[V0][0] = 0u64;
                    pc = 0x0017f1e4;
                    continue;
                }
                0x0017f1e4 => {
                    c.cycles += 2;
                    let t = c.g[V0][0] == 0u64;
                    c.g[A0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x238));
                    if t {
                        pc = 0x0017f1f8;
                        continue;
                    }
                    pc = 0x0017f1ec;
                    continue;
                }
                0x0017f1ec => {
                    c.cycles += 3;
                    c.g[RA][0] = sx(0x0017f1f4);
                    c.g[A0][0] = sx((c.g[S2][0] as u32).wrapping_add(0x8));
                    call_ptr(c, 0x002cc350, 0x0017f1f4)?;
                    c.g[A0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x238));
                    pc = 0x0017f1f8;
                    continue;
                }
                0x0017f1f8 => {
                    c.cycles += 4;
                    c.g[V0][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x20));
                    c.g[V0][0] = c.g[V0][0] ^ 0x5;
                    let t = c.g[V0][0] != 0u64;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x50));
                    if t {
                        pc = 0x0017f2a4;
                        continue;
                    }
                    pc = 0x0017f208;
                    continue;
                }
                0x0017f208 => {
                    c.cycles += 39;
                    c.g[RA][0] = sx(0x0017f210);
                    c.g[A1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x10));
                    call_ptr(c, 0x00256038, 0x0017f210)?;
                    c.lwc1(1, (c.g[S1][0] as u32).wrapping_add(0x30));
                    c.g[A1][0] = 0x460000;
                    c.lwc1(0, (c.g[S1][0] as u32).wrapping_add(0x34));
                    c.g[A0][0] = c.g[S1][0];
                    c.lwc1(2, (c.g[GP][0] as u32).wrapping_sub(0x5a60));
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x3068));
                    c.lwc1(5, (c.g[GP][0] as u32).wrapping_sub(0x5a5c));
                    c.mul_s(0, 0, 2);
                    c.g[AT][0] = 0x3f800000;
                    c.mtc1(1, 3);
                    c.mul_s(1, 1, 2);
                    c.lwc1(4, (c.g[GP][0] as u32).wrapping_sub(0x5a58));
                    c.g[AT][0] = 0x43a00000;
                    c.mtc1(1, 12);
                    c.swc1(0, (c.g[S1][0] as u32).wrapping_add(0x3c));
                    c.swc1(1, (c.g[S1][0] as u32).wrapping_add(0x38));
                    c.swc1(3, c.g[SP][0] as u32);
                    c.swc1(5, (c.g[SP][0] as u32).wrapping_add(0x8));
                    c.swc1(4, (c.g[SP][0] as u32).wrapping_add(0xc));
                    c.swc1(5, (c.g[SP][0] as u32).wrapping_add(0x4));
                    c.ldl(3, (c.g[SP][0] as u32).wrapping_add(0x7));
                    c.ldr(3, c.g[SP][0] as u32);
                    c.ldl(6, (c.g[SP][0] as u32).wrapping_add(0xf));
                    c.ldr(6, (c.g[SP][0] as u32).wrapping_add(0x8));
                    c.sdl(3, (c.g[S1][0] as u32).wrapping_add(0x47));
                    c.sdr(3, (c.g[S1][0] as u32).wrapping_add(0x40));
                    c.sdl(6, (c.g[S1][0] as u32).wrapping_add(0x4f));
                    c.sdr(6, (c.g[S1][0] as u32).wrapping_add(0x48));
                    c.g[AT][0] = 0x43d20000;
                    c.mtc1(1, 13);
                    c.g[A2][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x10));
                    c.g[A3][0] = c.lbu((c.g[SP][0] as u32).wrapping_add(0x12));
                    c.g[T1][0] = c.g[A2][0] & 0xff;
                    c.g[T0][0] = c.lbu((c.g[SP][0] as u32).wrapping_add(0x11));
                    c.g[RA][0] = sx(0x0017f2a0);
                    c.g[A2][0] = sx((c.g[A2][0] as u32) >> 24);
                    call_ptr(c, 0x001dca40, 0x0017f2a0)?;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x50));
                    pc = 0x0017f2a4;
                    continue;
                }
                0x0017f2a4 => {
                    c.cycles += 10;
                    c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x40));
                    c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x30));
                    c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x20));
                    c.lwc1(24, (c.g[SP][0] as u32).wrapping_add(0x80));
                    c.lwc1(23, (c.g[SP][0] as u32).wrapping_add(0x78));
                    c.lwc1(22, (c.g[SP][0] as u32).wrapping_add(0x70));
                    c.lwc1(21, (c.g[SP][0] as u32).wrapping_add(0x68));
                    c.lwc1(20, (c.g[SP][0] as u32).wrapping_add(0x60));
                    let t = c.g[RA][0] as u32;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x90));
                    c.pc = t;
                    return Ok(());
                }
                _ => {
                    c.jump_out(pc, 0x0017e5c8, 0x0017f2cc);
                    return Ok(());
                }
            }
        }
    });
}





































/// Shared tail of the three `FEUIInput_IsDirection` labels (0x17fe34,
/// 0x17fe3c, 0x17fe44): each sets `a1` to its direction code and jumps to
/// the common exit at 0x17fe68 (a tail call, so no return address is set).
pub(crate) fn feui_input_direction_tail(c: &mut Cpu, direction: u64) {
    c.cycles += 2;
    c.g[A1][0] = direction;
    c.pc = 0x0017_fe68;
    call_indirect(c, 0x0017_fe68);
}

/// `FEUIInput_IsDirection` exit with `a1 = 0x73` (label 0x17fe34).
pub fn feui_input_direction_tail_73(c: &mut Cpu) {
    feui_input_direction_tail(c, 0x73);
}

/// `FEUIInput_IsDirection` exit with `a1 = 0x74` (label 0x17fe3c).
pub fn feui_input_direction_tail_74(c: &mut Cpu) {
    feui_input_direction_tail(c, 0x74);
}

/// `FEUIInput_IsDirection` exit with `a1 = 0x75` (label 0x17fe44).
pub fn feui_input_direction_tail_75(c: &mut Cpu) {
    feui_input_direction_tail(c, 0x75);
}






#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::difftest::check;

    use crate::difftest::fakes;

    use crate::difftest::fakes::machine;

    use crate::difftest::fakes::vtable;
    use crate::difftest::fakes::FAKE;

    use crate::difftest::fill;


    use crate::difftest::Rng;
    use crate::difftest::DATA;
    use crate::difftest::GAME_GP;


    pub(crate) use crate::game::fe::feasyncfile::tests::game_globals;






    pub(crate) use crate::game::fe::feasyncfile::tests::SEEDS_16 as SEEDS_4;


    pub(crate) use crate::game::fe::fepopup::tests::base_14 as base_10;
    pub(crate) use crate::game::fe::fepopup::tests::check_all_3 as check_all_2;
    pub(crate) use crate::game::fe::fepopup::tests::AUX as AUX_2;
















    pub(crate) use crate::game::sound::bankmanager::tests::SEEDS;

    pub(crate) use crate::game::wscript::wscriptman::tests::alloc_ready;
    pub(crate) use crate::game::wscript::wscriptman::tests::clear_3 as clear;
    pub(crate) use crate::game::wscript::wscriptman::tests::dummy_world;

    use ssx3_ee as ee;




    /// A NUL-terminated ASCII string at `addr`.
    pub(crate) fn put_str(c: &mut Cpu, addr: u32, s: &str) {
        for (i, b) in s.bytes().enumerate() {
            c.bus.write8(addr + i as u32, b);
        }
        c.bus.write8(addr + s.len() as u32, 0);
    }

    // -----------------------------------------------------------------------
    // 0x17fa60 DebugMenuModule_Enter.


    // ---------------------------------------------------------- lobby menu


    #[test]
    fn debug_menu_module_v06_matches() {
        check(
            ee::s02::f_0017fb98__generated,
            debug_menu_module_v06,
            SEEDS,
            &|c, seed| {
                let mut r = machine(c, seed, 0x17fb_98, 0);
                alloc_ready(c);
                let this = DATA + 0x100;
                let world = DATA + 0x2000;
                let obj = DATA + 0x800;
                let vt = vtable(c, &mut r, &[0x10]);
                clear(c, this, 0x100);
                clear(c, obj, 0x100);
                c.bus.write32(this + 0x14, obj);
                c.bus.write32(obj, vt);
                dummy_world(c, world);
                if seed % 2 == 0 {
                    c.bus.write32(world + 4, 0);
                } else {
                    c.bus.write32(world + 4, 1);
                }
                c.g[A0][0] = sx(this);
            },
        );
    }



    // ------------------------------------------------------------------
    // Front-end input.



    /// The object most fixtures live at.
    pub(crate) const OBJ: u32 = DATA + 0x1000;

    pub(crate) const OBJ2: u32 = DATA + 0x2000;

    pub(crate) const OBJ3: u32 = DATA + 0x3000;

    pub(crate) fn w(c: &mut Cpu, at: u32, v: u32) {
        c.bus.write32(at, v);
    }

    /// The engine's size-class pool allocator: blocks up to 0x400 bytes come
    /// from per-size free lists hanging off `gp + 0x2a60..0x2a84` when the
    /// pools-ready flag at `gp + 0xdd8` is set.
    pub(crate) fn pool_allocator(c: &mut Cpu) {
        w(c, GAME_GP + 0xdd8, 0); // (re-written below as 1)
        c.bus.write32(GAME_GP + 0xdd8, 1);
        const POOLS: [(u32, u32); 7] = [
            (0x2a70, 0x800),   // 8-byte blocks
            (0x2a60, 0x2000),  // 16
            (0x2a6c, 0x32000), // 32
            (0x2a7c, 0x25800), // 64
            (0x2a84, 0x25800), // 128
            (0x2a78, 0x20000), // 256
            (0x2a68, 0x20000), // 512
        ];
        let nodes = DATA + 0x28_000;
        for (i, (slot_off, head)) in POOLS.into_iter().enumerate() {
            let pool = DATA + 0x20_000 + 0x100 * i as u32;
            let base = nodes + 0x100 * i as u32;
            for n in 0..4u32 {
                let node = base + 0x40 * n;
                w(c, node, if n == 3 { 0 } else { node + 0x40 });
            }
            c.bus.write32(pool + head, base);
            w(c, GAME_GP + slot_off, pool);
        }
    }

    // ------------------------------------------------------------- keyboard


    // ------------------------------------------------------- menus / audio






    // ------------------------------------------------------------ lobby menu



    // ---------------------------------------------------------- lobby login


    #[test]
    fn debug_menu_module_shutdown_matches() {
        check(
            ee::s02::f_0017fad0__generated,
            debug_menu_module_shutdown,
            SEEDS_4,
            &|c, seed| {
                let mut r = machine(c, seed, 0x17fa, 4);
                game_globals(c);
                c.bus.write32(GAME_GP - 0x854, DATA + 0x16_0000);
                let this = DATA;
                c.g[A0][0] = this as u64;
                let o1 = DATA + 0x2000;
                let o2 = DATA + 0x2400;
                c.bus.write32(this + 0xc, o1);
                c.bus.write32(this + 0x10, o2);
                let vt1 = vtable(c, &mut r, &[8]);
                let vt2 = vtable(c, &mut r, &[8]);
                c.bus.write32(o1, vt1);
                c.bus.write32(o2, vt2);
                c.bus.write32(
                    this + 0x20,
                    if seed % 2 == 0 { 0xff_ffff } else { seed % 4 },
                );
                c.bus.write32(
                    this + 0x1c,
                    if seed % 3 == 0 {
                        0xff_ffff
                    } else {
                        1 + seed % 4
                    },
                );
                c.bus
                    .write32(this + 0x18, if seed % 4 == 0 { 0 } else { DATA + 0x2800 });
                let vt = vtable(c, &mut r, &[0x190]);
                let m = DATA + 0x16_0000;
                c.bus.write32(m + 0x10d8, vt);
            },
        );
    }

    // --------------------------------------------------------------- lobby




    pub(crate) const DBG: u32 = DATA + 0x1_0000;

    pub(crate) const DBG_MENU: u32 = DATA + 0x1_1000;

    #[test]
    fn debug_menu_module_render_matches() {
        check_all_2(
            ee::s02::f_0017fbf0__generated,
            debug_menu_module_render,
            24,
            &|c, seed| {
                let mut r = base_10(c, seed, 0x17fb_f0, 10);
                c.g[A0][0] = sx(DBG);
                c.bus.write32(DBG + 0x14, DBG_MENU);
                c.bus.write32(DBG + 0x1c, seed % 4);
                c.bus.write32(DBG + 0x24, r.next_u32() % 0x40);
                let vt4 = vtable(c, &mut r, &[0x18, 0x1c]);
                c.bus.write32(DBG_MENU, vt4);
                // The render-settings vtable at_4 `gp-0x854 + 0x10d8` (slot 17/15/26/
                // 34/20) stays empty, so those calls go to the fakes.
                if seed % 2 == 0 {
                    let vt = vtable(c, &mut r, &[0x88, 0x8c]);
                    c.bus.write32(AUX_2 + 0x10d8, vt);
                }
            },
        );
    }


    use std::ptr::addr_of_mut;

    use crate::difftest::fakes::fake_call;
    use crate::difftest::fakes::fall_back;
    use crate::difftest::fakes::hook;
    use std::sync::atomic::AtomicUsize;

    /// Gate of the callee fakes below: they log the call and run the real
    /// body only when this magic word is not in the machine's RAM.
    pub(crate) const OC505_GATE: u32 = DATA + 0xf_e000;

    pub(crate) const OC505_MAGIC: u32 = 0x0505_6a7e;

    /// A callee fake that logs the call (and unwinds when the machine says
    /// so); the gate off runs the callee body it replaced.
    macro_rules! gated {
        ($fake:ident, $gen:path, $addr:expr) => {
            pub(crate) fn $fake(c: &mut Cpu) {
                if c.bus.read32(OC505_GATE) != OC505_MAGIC {
                    return fakes::fall_back(c, fakes::prev_cell($fake), $gen);
                }
                let ra = c.g[RA][0] as u32;
                fakes::fake(c, $addr, ra);
            }
        };
    }

    /// Installs a fake in a callee's override slot, once per process.
    macro_rules! install {
        ($slot:path, $fake:ident) => {
            fakes::hook(addr_of_mut!($slot), $fake, fakes::prev_cell($fake));
        };
    }

    gated!(
        oc505_fake_0025f150,
        ee::s06::f_0025f150__generated,
        0x0025_f150
    );

    gated!(
        oc505_fake_0025f1e0,
        ee::s06::f_0025f1e0__generated,
        0x0025_f1e0
    );

    gated!(
        oc505_fake_002ca388,
        ee::s09::f_002ca388__generated,
        0x002c_a388
    );

    gated!(
        oc505_fake_0017e558,
        ee::s02::f_0017e558__generated,
        0x0017_e558
    );

    gated!(
        oc505_fake_0017e490,
        ee::s02::f_0017e490__generated,
        0x0017_e490
    );

    gated!(
        oc505_fake_0017e4f0,
        ee::s02::f_0017e4f0__generated,
        0x0017_e4f0
    );

    gated!(
        oc505_fake_0017e418,
        ee::s02::f_0017e418__generated,
        0x0017_e418
    );

    gated!(
        oc505_fake_0017e3b8,
        ee::s02::f_0017e3b8__generated,
        0x0017_e3b8
    );

    gated!(
        oc505_fake_0017e368,
        ee::s02::f_0017e368__generated,
        0x0017_e368
    );

    gated!(
        oc505_fake_0017e2f8,
        ee::s02::f_0017e2f8__generated,
        0x0017_e2f8
    );

    gated!(
        oc505_fake_0017e290,
        ee::s02::f_0017e290__generated,
        0x0017_e290
    );

    gated!(
        oc505_fake_0017e228,
        ee::s02::f_0017e228__generated,
        0x0017_e228
    );

    gated!(
        oc505_fake_0017e1c0,
        ee::s02::f_0017e1c0__generated,
        0x0017_e1c0
    );

    gated!(
        oc505_fake_0017e030,
        ee::s02::f_0017e030__generated,
        0x0017_e030
    );

    gated!(
        oc505_fake_0017e118,
        ee::s02::f_0017e118__generated,
        0x0017_e118
    );

    gated!(
        oc505_fake_00317e50,
        ee::s10::f_00317e50__generated,
        0x0031_7e50
    );

    gated!(
        oc505_fake_00318260,
        ee::s10::f_00318260__generated,
        0x0031_8260
    );

    gated!(
        oc505_fake_00391c48,
        ee::s12::f_00391c48__generated,
        0x0039_1c48
    );

    gated!(
        oc505_fake_003929f8,
        ee::s13::f_003929f8__generated,
        0x0039_29f8
    );

    gated!(
        oc505_fake_00392b40,
        ee::s13::f_00392b40__generated,
        0x0039_2b40
    );

    /// The count callees return the test's row count (the fake logs the call
    /// as usual; the result is the count the seed picked, -1 included).
    pub(crate) fn oc505_fake_count_room(c: &mut Cpu) {
        if c.bus.read32(OC505_GATE) != OC505_MAGIC {
            return fakes::fall_back(
                c,
                fakes::prev_cell(oc505_fake_count_room),
                ee::s06::f_0025f120__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, 0x0025_f120, ra);
        c.g[V0][0] = sx(c.bus.read32(OC505_GATE + 4));
    }

    /// The occupant count callee (see [`oc505_fake_count_room`]).
    pub(crate) fn oc505_fake_count_occupants(c: &mut Cpu) {
        if c.bus.read32(OC505_GATE) != OC505_MAGIC {
            return fakes::fall_back(
                c,
                fakes::prev_cell(oc505_fake_count_occupants),
                ee::s06::f_0025f1b0__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, 0x0025_f1b0, ra);
        c.g[V0][0] = sx(c.bus.read32(OC505_GATE + 4));
    }

    /// Installs every fake in its callee's override slot.
    pub(crate) fn oc505_install_fakes() {
        install!(ee::s06::OVERRIDE_0025F120, oc505_fake_count_room);
        install!(ee::s06::OVERRIDE_0025F1B0, oc505_fake_count_occupants);
        install!(ee::s06::OVERRIDE_0025F150, oc505_fake_0025f150);
        install!(ee::s06::OVERRIDE_0025F1E0, oc505_fake_0025f1e0);
        install!(ee::s09::OVERRIDE_002CA388, oc505_fake_002ca388);
        install!(ee::s02::OVERRIDE_0017E558, oc505_fake_0017e558);
        install!(ee::s02::OVERRIDE_0017E490, oc505_fake_0017e490);
        install!(ee::s02::OVERRIDE_0017E4F0, oc505_fake_0017e4f0);
        install!(ee::s02::OVERRIDE_0017E418, oc505_fake_0017e418);
        install!(ee::s02::OVERRIDE_0017E3B8, oc505_fake_0017e3b8);
        install!(ee::s02::OVERRIDE_0017E368, oc505_fake_0017e368);
        install!(ee::s02::OVERRIDE_0017E2F8, oc505_fake_0017e2f8);
        install!(ee::s02::OVERRIDE_0017E290, oc505_fake_0017e290);
        install!(ee::s02::OVERRIDE_0017E228, oc505_fake_0017e228);
        install!(ee::s02::OVERRIDE_0017E1C0, oc505_fake_0017e1c0);
        install!(ee::s02::OVERRIDE_0017E030, oc505_fake_0017e030);
        install!(ee::s02::OVERRIDE_0017E118, oc505_fake_0017e118);
        install!(ee::s10::OVERRIDE_00317E50, oc505_fake_00317e50);
        install!(ee::s10::OVERRIDE_00318260, oc505_fake_00318260);
        install!(ee::s12::OVERRIDE_00391C48, oc505_fake_00391c48);
        install!(ee::s13::OVERRIDE_003929F8, oc505_fake_003929f8);
        install!(ee::s13::OVERRIDE_00392B40, oc505_fake_00392b40);
    }

    /// A scrambled machine with the callee gate open and an unwind picked
    /// among `calls` fake calls.
    pub(crate) fn oc505_machine(c: &mut Cpu, seed: u32, salt: u64, calls: u32) -> Rng {
        let r = machine(c, seed, salt, calls);
        c.bus.write32(OC505_GATE, OC505_MAGIC);
        r
    }















    /// Gate: the fakes below only log when this word is set in the machine's RAM.
    pub(crate) const OC506_GATE: u32 = DATA + 0x0020_0000;

    pub(crate) const OC506_MAGIC: u32 = 0x0c0c_506a;

    /// The fixture object (a page) and the vtable its list entries point at.
    pub(crate) const OC506_THIS: u32 = DATA + 0x0020_0100;

    pub(crate) const OC506_VT: u32 = DATA + 0x0020_0800;

    /// A gated fake for a callee in the function table: logs the call with
    /// [`fake_call`] when armed, otherwise runs what the slot held before.
    macro_rules! oc506_fake {
        ($fake:ident, $prev:ident, $target:expr, $generated:path) => {
            static $prev: AtomicUsize = AtomicUsize::new(0);
            fn $fake(c: &mut Cpu) {
                if c.bus.read32(OC506_GATE) != OC506_MAGIC {
                    return fall_back(c, &$prev, $generated);
                }
                fake_call(c, $target);
            }
        };
    }

    oc506_fake!(
        oc506_fake_item,
        OC506_PREV_ITEM,
        0x002c_a280,
        ee::s09::f_002ca280__generated
    );

    oc506_fake!(
        oc506_fake_page,
        OC506_PREV_PAGE,
        0x002c_aa80,
        ee::s09::f_002caa80__generated
    );

    oc506_fake!(
        oc506_fake_delete,
        OC506_PREV_DELETE,
        0x0031_7e50,
        ee::s10::f_00317e50__generated
    );

    oc506_fake!(
        oc506_fake_flag27,
        OC506_PREV_FLAG27,
        0x001e_1090,
        ee::s04::f_001e1090__generated
    );

    oc506_fake!(
        oc506_fake_free_backgrounds,
        OC506_PREV_FREE_BG,
        0x0017_abe0,
        ee::s02::f_0017abe0__generated
    );

    oc506_fake!(
        oc506_fake_get_human,
        OC506_PREV_GET_HUMAN,
        0x001a_0538,
        ee::s03::f_001a0538__generated
    );

    oc506_fake!(
        oc506_fake_get_human1,
        OC506_PREV_GET_HUMAN1,
        0x001a_0548,
        ee::s03::f_001a0548__generated
    );

    /// Install the fakes in their override slots (once per process).
    pub(crate) fn oc506_hook_all() {
        hook(
            addr_of_mut!(ee::s09::OVERRIDE_002CA280),
            oc506_fake_item,
            &OC506_PREV_ITEM,
        );
        hook(
            addr_of_mut!(ee::s09::OVERRIDE_002CAA80),
            oc506_fake_page,
            &OC506_PREV_PAGE,
        );
        hook(
            addr_of_mut!(ee::s10::OVERRIDE_00317E50),
            oc506_fake_delete,
            &OC506_PREV_DELETE,
        );
        hook(
            addr_of_mut!(ee::s04::OVERRIDE_001E1090),
            oc506_fake_flag27,
            &OC506_PREV_FLAG27,
        );
        hook(
            addr_of_mut!(ee::s02::OVERRIDE_0017ABE0),
            oc506_fake_free_backgrounds,
            &OC506_PREV_FREE_BG,
        );
        hook(
            addr_of_mut!(ee::s03::OVERRIDE_001A0538),
            oc506_fake_get_human,
            &OC506_PREV_GET_HUMAN,
        );
        hook(
            addr_of_mut!(ee::s03::OVERRIDE_001A0548),
            oc506_fake_get_human1,
            &OC506_PREV_GET_HUMAN1,
        );
    }

    /// Scrambled machine, the gate armed, and a vtable whose function is the
    /// log fake ([`FAKE`]) for the list entries' destructors.
    pub(crate) fn oc506_arm(c: &mut Cpu, seed: u32, salt: u64, calls: u32) -> Rng {
        let r = machine(c, seed, salt, calls);
        c.bus.write32(OC506_GATE, OC506_MAGIC);
        c.bus.write32(OC506_VT + 0x8, 0);
        c.bus.write32(OC506_VT + 0xc, FAKE);
        r
    }












    /// Control word of this module's gated fakes (they only act when the
    /// machine's RAM holds the magic here).
    pub(crate) const OC793_CTRL: u32 = DATA + 0x20_0000;

    pub(crate) const OC793_MAGIC: u32 = 0x4f43_7933;

    macro_rules! oc793_fakes {
        ($(($fake:ident, $prev:ident, $slot:expr, $gen:expr, $addr:expr)),* $(,)?) => {
            $(
                static $prev: AtomicUsize = AtomicUsize::new(0);
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(OC793_CTRL) != OC793_MAGIC {
                        return fakes::fall_back(c, &$prev, $gen);
                    }
                    fakes::fake_call(c, $addr);
                }
            )*
            fn oc793_install_fakes() {
                use std::ptr::addr_of_mut;
                $( fakes::hook(addr_of_mut!($slot), $fake, &$prev); )*
            }
        };
    }

    oc793_fakes!(
        (
            oc793_fake_320c48,
            OC793_PREV_320C48,
            ee::s10::OVERRIDE_00320C48,
            ee::s10::f_00320c48__generated,
            0x0032_0c48
        ),
        (
            oc793_fake_263660,
            OC793_PREV_263660,
            ee::s07::OVERRIDE_00263660,
            ee::s07::f_00263660__generated,
            0x0026_3660
        ),
        (
            oc793_fake_263998,
            OC793_PREV_263998,
            ee::s07::OVERRIDE_00263998,
            ee::s07::f_00263998__generated,
            0x0026_3998
        ),
        (
            oc793_fake_28b180,
            OC793_PREV_28B180,
            ee::s07::OVERRIDE_0028B180,
            ee::s07::f_0028b180__generated,
            0x0028_b180
        ),
        (
            oc793_fake_2a1778,
            OC793_PREV_2A1778,
            ee::s08::OVERRIDE_002A1778,
            ee::s08::f_002a1778__generated,
            0x002a_1778
        ),
        (
            oc793_fake_2a16b0,
            OC793_PREV_2A16B0,
            ee::s08::OVERRIDE_002A16B0,
            ee::s08::f_002a16b0__generated,
            0x002a_16b0
        ),
        (
            oc793_fake_374c90,
            OC793_PREV_374C90,
            ee::s12::OVERRIDE_00374C90,
            ee::s12::f_00374c90__generated,
            0x0037_4c90
        ),
        (
            oc793_fake_372b30,
            OC793_PREV_372B30,
            ee::s12::OVERRIDE_00372B30,
            ee::s12::f_00372b30__generated,
            0x0037_2b30
        ),
        (
            oc793_fake_317d70,
            OC793_PREV_317D70,
            ee::s10::OVERRIDE_00317D70,
            ee::s10::f_00317d70__generated,
            0x0031_7d70
        ),
        (
            oc793_fake_2db9c8,
            OC793_PREV_2DB9C8,
            ee::s09::OVERRIDE_002DB9C8,
            ee::s09::f_002db9c8__generated,
            0x002d_b9c8
        ),
        // Callees of the real `cFE_cFE` (0x1956f8) and `cFE_Init` helper
        // (0x2dbd10) that `FEModule_ctor` runs.
        (
            oc793_fake_231cd0,
            OC793_PREV_231CD0,
            ee::s06::OVERRIDE_00231CD0,
            ee::s06::f_00231cd0__generated,
            0x0023_1cd0
        ),
        (
            oc793_fake_15d698,
            OC793_PREV_15D698,
            ee::s01::OVERRIDE_0015D698,
            ee::s01::f_0015d698__generated,
            0x0015_d698
        ),
        (
            oc793_fake_15d700,
            OC793_PREV_15D700,
            ee::s01::OVERRIDE_0015D700,
            ee::s01::f_0015d700__generated,
            0x0015_d700
        ),
        (
            oc793_fake_19cdf0,
            OC793_PREV_19CDF0,
            ee::s03::OVERRIDE_0019CDF0,
            ee::s03::f_0019cdf0__generated,
            0x0019_cdf0
        ),
        (
            oc793_fake_1a03c0,
            OC793_PREV_1A03C0,
            ee::s03::OVERRIDE_001A03C0,
            ee::s03::f_001a03c0__generated,
            0x001a_03c0
        ),
        (
            oc793_fake_397b08,
            OC793_PREV_397B08,
            ee::s13::OVERRIDE_00397B08,
            ee::s13::f_00397b08__generated,
            0x0039_7b08
        ),
        (
            oc793_fake_3e18c8,
            OC793_PREV_3E18C8,
            ee::s14::OVERRIDE_003E18C8,
            ee::s14::f_003e18c8__generated,
            0x003e_18c8
        ),
    );

    /// A scrambled machine with the gated fakes on, `pc` at `entry`.
    pub(crate) fn oc793_machine(c: &mut Cpu, seed: u32, entry: u32, calls: u32) -> Rng {
        oc793_install_fakes();
        let r = machine(c, seed, entry as u64, calls);
        c.pc = entry;
        c.bus.write32(OC793_CTRL, OC793_MAGIC);
        r
    }

    pub(crate) const OC798_CTRL: u32 = DATA + 0x30_0000;

    pub(crate) const OC798_MAGIC: u32 = 0x0798_f4ce;

    pub(crate) const OC798_OBJ: u32 = DATA + 0x1000;

    pub(crate) fn oc798_arm(c: &mut Cpu) {
        c.bus.write32(OC798_CTRL, OC798_MAGIC);
    }

    macro_rules! oc798_fakes {
        ($(($fake:ident, $prev:ident, $slot:expr, $gen:expr, $addr:expr)),* $(,)?) => {
            $(
                static $prev: AtomicUsize = AtomicUsize::new(0);
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(OC798_CTRL) != OC798_MAGIC {
                        return fakes::fall_back(c, &$prev, $gen);
                    }
                    fakes::fake_call(c, $addr);
                }
            )*
            pub(crate) fn oc798_install_fakes() {
                use std::ptr::addr_of_mut;
                $( fakes::hook(addr_of_mut!($slot), $fake, &$prev); )*
            }
        };
    }

    oc798_fakes!(
        (
            oc798_fk_320c48,
            OC798_PREV_320C48,
            ee::s10::OVERRIDE_00320C48,
            ee::s10::f_00320c48__generated,
            0x0032_0c48
        ),
        (
            oc798_fk_365e40,
            OC798_PREV_365E40,
            ee::s12::OVERRIDE_00365E40,
            ee::s12::f_00365e40__generated,
            0x0036_5e40
        ),
        (
            oc798_fk_3b5910,
            OC798_PREV_3B5910,
            ee::s13::OVERRIDE_003B5910,
            ee::s13::f_003b5910__generated,
            0x003b_5910
        ),
    );

    use crate::difftest::elf_image;



    /// Fixture objects, in DATA+0x200000 and up (clear of the fake log at
    /// DATA+0x100000 and of the pointers the fakes return).
    pub(crate) const OC816_CTRL: u32 = DATA + 0x20_0000;

    pub(crate) const OC816_MAGIC: u32 = 0x4f43_3831;

    pub(crate) const OC816_SELF: u32 = DATA + 0x21_0000;

    pub(crate) const OC816_WORLD: u32 = DATA + 0x23_0000;

    pub(crate) const OC816_OBJ: u32 = DATA + 0x24_0000;

    pub(crate) const OC816_FONT: u32 = DATA + 0x25_0000;

    pub(crate) const OC816_GRMAN: u32 = DATA + 0x26_0000;

    pub(crate) const OC816_GRVT: u32 = DATA + 0x27_0000;

    /// Offsets in the menu object (self + 0x8000 + ..): current row and
    /// the values the rows print; `self + 0x8c10 + 8` is the active image.
    pub(crate) const OC816_SEL_ROW: u32 = 0x8000 + 0xc1c;

    pub(crate) const OC816_IMAGE: u32 = 0x8c10 + 8;

    /// Gated fakes for the callees of `DebugMenu_Render`: with the gate word
    /// written they log the call like `fakes::fake_call`; otherwise they run
    /// the body they replaced.
    macro_rules! oc816_fakes {
        ($(($fake:ident, $prev:ident, $slot:expr, $gen:expr, $addr:expr)),* $(,)?) => {
            $(
                static $prev: AtomicUsize = AtomicUsize::new(0);
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(OC816_CTRL) != OC816_MAGIC {
                        return fakes::fall_back(c, &$prev, $gen);
                    }
                    fakes::fake_call(c, $addr);
                }
            )*
            pub(crate) fn oc816_install_fakes() {
                use std::ptr::addr_of_mut;
                $( fakes::hook(addr_of_mut!($slot), $fake, &$prev); )*
            }
        };
    }

    oc816_fakes!(
        (
            oc816_fake_17ae00,
            OC816_PREV_17AE00,
            ee::s02::OVERRIDE_0017AE00,
            ee::s02::f_0017ae00__generated,
            0x0017ae00
        ),
        (
            oc816_fake_14dc80,
            OC816_PREV_14DC80,
            ee::s01::OVERRIDE_0014DC80,
            ee::s01::f_0014dc80__generated,
            0x0014dc80
        ),
        (
            oc816_fake_14dd58,
            OC816_PREV_14DD58,
            ee::s01::OVERRIDE_0014DD58,
            ee::s01::f_0014dd58__generated,
            0x0014dd58
        ),
        (
            oc816_fake_391cb0,
            OC816_PREV_391CB0,
            ee::s12::OVERRIDE_00391CB0,
            ee::s12::f_00391cb0__generated,
            0x00391cb0
        ),
        (
            oc816_fake_392a60,
            OC816_PREV_392A60,
            ee::s13::OVERRIDE_00392A60,
            ee::s13::f_00392a60__generated,
            0x00392a60
        ),
        (
            oc816_fake_145378,
            OC816_PREV_145378,
            ee::s01::OVERRIDE_00145378,
            ee::s01::f_00145378__generated,
            0x00145378
        ),
        (
            oc816_fake_145398,
            OC816_PREV_145398,
            ee::s01::OVERRIDE_00145398,
            ee::s01::f_00145398__generated,
            0x00145398
        ),
        (
            oc816_fake_145340,
            OC816_PREV_145340,
            ee::s01::OVERRIDE_00145340,
            ee::s01::f_00145340__generated,
            0x00145340
        ),
        (
            oc816_fake_1dca80,
            OC816_PREV_1DCA80,
            ee::s04::OVERRIDE_001DCA80,
            ee::s04::f_001dca80__generated,
            0x001dca80
        ),
        (
            oc816_fake_145c38,
            OC816_PREV_145C38,
            ee::s01::OVERRIDE_00145C38,
            ee::s01::f_00145c38__generated,
            0x00145c38
        ),
        (
            oc816_fake_417828,
            OC816_PREV_417828,
            ee::s15::OVERRIDE_00417828,
            ee::s15::f_00417828__generated,
            0x00417828
        ),
        (
            oc816_fake_144bc0,
            OC816_PREV_144BC0,
            ee::s01::OVERRIDE_00144BC0,
            ee::s01::f_00144bc0__generated,
            0x00144bc0
        ),
        (
            oc816_fake_14ee28,
            OC816_PREV_14EE28,
            ee::s01::OVERRIDE_0014EE28,
            ee::s01::f_0014ee28__generated,
            0x0014ee28
        ),
        (
            oc816_fake_147618,
            OC816_PREV_147618,
            ee::s01::OVERRIDE_00147618,
            ee::s01::f_00147618__generated,
            0x00147618
        ),
        (
            oc816_fake_28b180,
            OC816_PREV_28B180,
            ee::s07::OVERRIDE_0028B180,
            ee::s07::f_0028b180__generated,
            0x0028b180
        ),
        (
            oc816_fake_1dc990,
            OC816_PREV_1DC990,
            ee::s04::OVERRIDE_001DC990,
            ee::s04::f_001dc990__generated,
            0x001dc990
        ),
        (
            oc816_fake_1dca40,
            OC816_PREV_1DCA40,
            ee::s04::OVERRIDE_001DCA40,
            ee::s04::f_001dca40__generated,
            0x001dca40
        ),
        (
            oc816_fake_392908,
            OC816_PREV_392908,
            ee::s12::OVERRIDE_00392908,
            ee::s12::f_00392908__generated,
            0x00392908
        ),
        (
            oc816_fake_1dc9d0,
            OC816_PREV_1DC9D0,
            ee::s04::OVERRIDE_001DC9D0,
            ee::s04::f_001dc9d0__generated,
            0x001dc9d0
        ),
        (
            oc816_fake_3f3cc0,
            OC816_PREV_3F3CC0,
            ee::s14::OVERRIDE_003F3CC0,
            ee::s14::f_003f3cc0__generated,
            0x003f3cc0
        ),
    );

    /// `DebugMenu_Render(self)`: the active image negative (no background call)
    /// or not (only the background is drawn), each of the 15 highlighted
    /// rows (and one past them), the multiplayer and world flags, the local
    /// address call, and fake unwinds at random calls.
    #[test]
    fn oc816_debug_menu_render_matches() {
        oc816_install_fakes();
        check(
            ee::s02::f_0017c5f8__generated,
            debug_menu_render,
            480,
            &|c, seed| {
                let mut r = machine(c, seed, 0x0017_c5f8, 70);
                c.bus.write32(OC816_CTRL, OC816_MAGIC);
                let bits = r.next_u32();
                fill(c, &mut r, OC816_FONT, 0x20);
                c.bus.write32(OC816_FONT + 0x14, r.next_u32() & 0xff);
                c.bus.write32(GAME_GP.wrapping_sub(0x848), OC816_WORLD);
                c.bus.write32(OC816_WORLD + 0x80, OC816_OBJ);
                c.bus.write32(OC816_WORLD + 0x78, r.next_u32() & 0xfffff0);
                c.bus.write32(OC816_WORLD + 4, bits & 1);
                c.bus.write32(OC816_OBJ + 0x18, OC816_FONT);
                c.bus.write32(GAME_GP.wrapping_sub(0x1f38), (bits >> 1) & 1);
                c.bus.write32(GAME_GP.wrapping_sub(0x238), (bits >> 2) & 1);
                // The graphics manager's vtable slot 0x4c: a fake method, or a
                // real leaf that returns 0.
                c.bus.write32(GAME_GP.wrapping_sub(0x854), OC816_GRMAN);
                c.bus.write32(OC816_GRMAN + 0x10d8, OC816_GRVT);
                c.bus.write16(OC816_GRVT + 0x48, 0x10 * (seed % 3) as u16);
                c.bus.write32(
                    OC816_GRVT + 0x4c,
                    if (bits >> 3) & 1 == 0 {
                        fakes::FAKE + 0x4c
                    } else {
                        0x0014_06c0
                    },
                );
                fill(c, &mut r, OC816_SELF + 0x8c00, 0x10);
                let image = if (bits >> 4) % 8 == 0 {
                    0u32
                } else {
                    0xffff_ffff
                };
                c.bus.write32(OC816_SELF + OC816_IMAGE, image);
                c.bus.write32(OC816_SELF + OC816_SEL_ROW, seed % 17);
                c.bus.write32(OC816_SELF + 0x8000 + 0xc24, (bits >> 8) % 6);
                c.bus.write32(OC816_SELF + 0x8000 + 0xc30, r.next_u32());
                c.bus
                    .write32(OC816_SELF + 0x8000 + 0xc34, r.next_u32() & 0xffff);
                c.bus.write32(OC816_SELF + 0x8000 + 0xc44, (bits >> 12) % 4);
                c.g[A0][0] = sx(OC816_SELF);
            },
        );
    }

    /// `DebugMenu_StartMultiplayer`, no network session object (`0x534b30`
    /// is 0): the BE interface call and the return only.
    #[test]
    fn debug_menu_start_multiplayer_idle_matches() {
        check(
            ee::s02::f_0017d0a8__generated,
            oc817_debug_menu_start_multiplayer,
            30,
            &|c, seed| {
                let _ = fakes::machine_rt(c, seed, 0x817_0a8, 0);
                c.bus.write32(GAME_GP.wrapping_sub(0x848), DATA + 0x100);
                c.bus.write32(DATA + 0x100 + 0x78, DATA + 0x200);
                c.bus.write32(0x0053_4b30, 0);
                c.pc = 0x0017_d0a8;
            },
        );
    }

    /// `DebugMenu_StartMultiplayer` with a session object: runs the real,
    /// unported network callees (0x256038, 0x255bf8, 0x255d50, 0x256bf8), which
    /// may not be bounded by a fixture; drop this test if it spins.
    #[test]
    fn debug_menu_start_multiplayer_session_matches() {
        check(
            ee::s02::f_0017d0a8__generated,
            oc817_debug_menu_start_multiplayer,
            30,
            &|c, seed| {
                let _ = fakes::machine_rt(c, seed, 0x817_0a9, 0);
                c.bus.write32(GAME_GP.wrapping_sub(0x848), DATA + 0x100);
                c.bus.write32(DATA + 0x100 + 0x78, DATA + 0x200);
                c.bus.write32(GAME_GP.wrapping_sub(0x238), DATA + 0x1000);
                c.bus.write32(GAME_GP.wrapping_add(0x304), DATA + 0x2000);
                c.bus.write32(0x0053_4b30, DATA + 0x3000);
                c.bus.write32(0x0053_4b38, seed % 2);
                c.pc = 0x0017_d0a8;
            },
        );
    }


    /// The lobby menu object (0x1c18 bytes).
    pub(crate) const OC818_OBJ: u32 = DATA + 0x40_0000;

    /// The comm system, a channel and its vtable.
    pub(crate) const OC818_COMM: u32 = DATA + 0x41_0000;

    pub(crate) const OC818_WORLD: u32 = DATA + 0x42_0000;

    pub(crate) const OC818_LOBBY_MAN: u32 = DATA + 0x43_0000;


    pub(crate) const OC818_CHAN: u32 = DATA + 0x45_0000;

    pub(crate) const OC818_CHAN_VT: u32 = DATA + 0x46_0000;

    pub(crate) const OC818_VOIP: u32 = DATA + 0x47_0000;

    /// The gate of the callee fakes (a word in the machine's own RAM).
    pub(crate) const OC818_CTRL: u32 = DATA + 0x20_0000;

    pub(crate) const OC818_MAGIC: u32 = 0x0c81_8818;

    /// Forced results of the fakes: one word per fake at `FORCE + (addr & 0xffffc)`.
    pub(crate) const OC818_FORCE: u32 = DATA + 0x30_0000;

    pub(crate) fn oc818_w(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    /// Make the fake for `addr` return 0.
    pub(crate) fn oc818_force_zero(c: &mut Cpu, addr: u32) {
        c.bus.write32(OC818_FORCE + (addr & 0xf_fffc), 1);
    }

    /// The gated fake callee: logs the call like `fakes::fake_call`, returns
    /// 0 when its mailbox says so.
    pub(crate) fn oc818_fake_call(c: &mut Cpu, addr: u32) {
        let ra = c.g[RA][0] as u32;
        let mail = c.bus.read32(OC818_FORCE + (addr & 0xf_fffc));
        fakes::fake_call(c, addr);
        if c.pc == ra && mail == 1 {
            c.g[V0][0] = 0;
        }
    }

    macro_rules! oc818_fakes {
        ($(($fake:ident, $prev:ident, $slot:expr, $gen:expr, $addr:expr)),* $(,)?) => {
            $(
                static $prev: AtomicUsize = AtomicUsize::new(0);
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(OC818_CTRL) != OC818_MAGIC {
                        return fakes::fall_back(c, &$prev, $gen);
                    }
                    oc818_fake_call(c, $addr);
                }
            )*
            fn oc818_install_fakes() {
                use std::ptr::addr_of_mut;
                $( fakes::hook(addr_of_mut!($slot), $fake, &$prev); )*
            }
        };
    }

    oc818_fakes!(
        (
            oc818_fake_318260,
            OC818_PREV_318260,
            ee::s10::OVERRIDE_00318260,
            ee::s10::f_00318260__generated,
            0x00318260
        ),
        (
            oc818_fake_317e50,
            OC818_PREV_317E50,
            ee::s10::OVERRIDE_00317E50,
            ee::s10::f_00317e50__generated,
            0x00317e50
        ),
        (
            oc818_fake_2ca280,
            OC818_PREV_2CA280,
            ee::s09::OVERRIDE_002CA280,
            ee::s09::f_002ca280__generated,
            0x002ca280
        ),
        (
            oc818_fake_2caa80,
            OC818_PREV_2CAA80,
            ee::s09::OVERRIDE_002CAA80,
            ee::s09::f_002caa80__generated,
            0x002caa80
        ),
        (
            oc818_fake_2cc048,
            OC818_PREV_2CC048,
            ee::s09::OVERRIDE_002CC048,
            ee::s09::f_002cc048__generated,
            0x002cc048
        ),
        (
            oc818_fake_2cc3b8,
            OC818_PREV_2CC3B8,
            ee::s09::OVERRIDE_002CC3B8,
            ee::s09::f_002cc3b8__generated,
            0x002cc3b8
        ),
        (
            oc818_fake_2cc098,
            OC818_PREV_2CC098,
            ee::s09::OVERRIDE_002CC098,
            ee::s09::f_002cc098__generated,
            0x002cc098
        ),
        (
            oc818_fake_1dd0c8,
            OC818_PREV_1DD0C8,
            ee::s04::OVERRIDE_001DD0C8,
            ee::s04::f_001dd0c8__generated,
            0x001dd0c8
        ),
        (
            oc818_fake_1dcea0,
            OC818_PREV_1DCEA0,
            ee::s04::OVERRIDE_001DCEA0,
            ee::s04::f_001dcea0__generated,
            0x001dcea0
        ),
        (
            oc818_fake_1db418,
            OC818_PREV_1DB418,
            ee::s04::OVERRIDE_001DB418,
            ee::s04::f_001db418__generated,
            0x001db418
        ),
        (
            oc818_fake_1db528,
            OC818_PREV_1DB528,
            ee::s04::OVERRIDE_001DB528,
            ee::s04::f_001db528__generated,
            0x001db528
        ),
        (
            oc818_fake_1db620,
            OC818_PREV_1DB620,
            ee::s04::OVERRIDE_001DB620,
            ee::s04::f_001db620__generated,
            0x001db620
        ),
        (
            oc818_fake_25b6d8,
            OC818_PREV_25B6D8,
            ee::s06::OVERRIDE_0025B6D8,
            ee::s06::f_0025b6d8__generated,
            0x0025b6d8
        ),
        (
            oc818_fake_25d800,
            OC818_PREV_25D800,
            ee::s06::OVERRIDE_0025D800,
            ee::s06::f_0025d800__generated,
            0x0025d800
        ),
        (
            oc818_fake_232720,
            OC818_PREV_232720,
            ee::s06::OVERRIDE_00232720,
            ee::s06::f_00232720__generated,
            0x00232720
        ),
        (
            oc818_fake_25c610,
            OC818_PREV_25C610,
            ee::s06::OVERRIDE_0025C610,
            ee::s06::f_0025c610__generated,
            0x0025c610
        ),
        (
            oc818_fake_317d70,
            OC818_PREV_317D70,
            ee::s10::OVERRIDE_00317D70,
            ee::s10::f_00317d70__generated,
            0x00317d70
        ),
        (
            oc818_fake_316ef8,
            OC818_PREV_316EF8,
            ee::s10::OVERRIDE_00316EF8,
            ee::s10::f_00316ef8__generated,
            0x00316ef8
        ),
        (
            oc818_fake_3184e8,
            OC818_PREV_3184E8,
            ee::s10::OVERRIDE_003184E8,
            ee::s10::f_003184e8__generated,
            0x003184e8
        ),
        (
            oc818_fake_266d58,
            OC818_PREV_266D58,
            ee::s07::OVERRIDE_00266D58,
            ee::s07::f_00266d58__generated,
            0x00266d58
        ),
        (
            oc818_fake_266e30,
            OC818_PREV_266E30,
            ee::s07::OVERRIDE_00266E30,
            ee::s07::f_00266e30__generated,
            0x00266e30
        ),
        (
            oc818_fake_3f3cc0,
            OC818_PREV_3F3CC0,
            ee::s14::OVERRIDE_003F3CC0,
            ee::s14::f_003f3cc0__generated,
            0x003f3cc0
        ),
        (
            oc818_fake_14dc80,
            OC818_PREV_14DC80,
            ee::s01::OVERRIDE_0014DC80,
            ee::s01::f_0014dc80__generated,
            0x0014dc80
        ),
        (
            oc818_fake_14dd58,
            OC818_PREV_14DD58,
            ee::s01::OVERRIDE_0014DD58,
            ee::s01::f_0014dd58__generated,
            0x0014dd58
        ),
        (
            oc818_fake_145108,
            OC818_PREV_145108,
            ee::s01::OVERRIDE_00145108,
            ee::s01::f_00145108__generated,
            0x00145108
        ),
        (
            oc818_fake_144df0,
            OC818_PREV_144DF0,
            ee::s01::OVERRIDE_00144DF0,
            ee::s01::f_00144df0__generated,
            0x00144df0
        ),
        (
            oc818_fake_144d98,
            OC818_PREV_144D98,
            ee::s01::OVERRIDE_00144D98,
            ee::s01::f_00144d98__generated,
            0x00144d98
        ),
        (
            oc818_fake_147220,
            OC818_PREV_147220,
            ee::s01::OVERRIDE_00147220,
            ee::s01::f_00147220__generated,
            0x00147220
        ),
        (
            oc818_fake_147338,
            OC818_PREV_147338,
            ee::s01::OVERRIDE_00147338,
            ee::s01::f_00147338__generated,
            0x00147338
        ),
        (
            oc818_fake_1472c8,
            OC818_PREV_1472C8,
            ee::s01::OVERRIDE_001472C8,
            ee::s01::f_001472c8__generated,
            0x001472c8
        ),
        (
            oc818_fake_417828,
            OC818_PREV_417828,
            ee::s15::OVERRIDE_00417828,
            ee::s15::f_00417828__generated,
            0x00417828
        ),
    );

    /// The common machine: gated fakes on, the jump tables the game has in
    /// its data segment, the menu object at `OC818_OBJ`.
    pub(crate) fn oc818_machine(c: &mut Cpu, seed: u32, salt: u64, entry: u32) {
        fakes::machine(c, seed, salt, 0);
        c.pc = entry;
        c.bus.write32(OC818_CTRL, OC818_MAGIC);
        c.g[A0][0] = OC818_OBJ as u64;
        oc818_w(c, GAME_GP.wrapping_sub(0x238), OC818_COMM);
        oc818_w(c, GAME_GP.wrapping_sub(0xc8), OC818_LOBBY_MAN);
        oc818_w(c, GAME_GP.wrapping_sub(0x848), OC818_WORLD);
    }

    pub(crate) fn oc818_table(c: &mut Cpu, base: u32, targets: &[u32]) {
        for (i, t) in targets.iter().enumerate() {
            c.bus.write32(base + 4 * i as u32, *t);
        }
    }




    pub(crate) const OC818_UPDATE_STATE_TABLE: [u32; 25] = [
        0x0017_db5c,
        0x0017_db84,
        0x0017_de48,
        0x0017_dd9c,
        0x0017_de48,
        0x0017_de48,
        0x0017_dd1c,
        0x0017_de48,
        0x0017_de48,
        0x0017_de48,
        0x0017_dd38,
        0x0017_de48,
        0x0017_dd64,
        0x0017_dbb4,
        0x0017_ddb8,
        0x0017_dd00,
        0x0017_dddc,
        0x0017_dbdc,
        0x0017_dc80,
        0x0017_dc80,
        0x0017_dc5c,
        0x0017_dc38,
        0x0017_dc98,
        0x0017_dcd4,
        0x0017_dc0c,
    ];

    /// The fixture of the state machine: the state, whether a page is up
    /// (`+8`), whether `cMenuSys_IsActive` says so, the comm system's mode
    /// word and the game channel (virtual `isConnected` returning `connected`).
    pub(crate) fn oc818_update_state_fixture(c: &mut Cpu, seed: u32, state: u32, connected: u32) {
        oc818_machine(c, seed, 0x17db18, 0x0017_db18);
        oc818_table(c, 0x45_d1e0, &OC818_UPDATE_STATE_TABLE);
        let variant = seed / 27;
        oc818_w(c, OC818_OBJ + 4, state);
        oc818_w(c, OC818_OBJ + 8, variant & 1);
        if variant & 2 != 0 {
            oc818_force_zero(c, 0x002c_c098);
        }
        oc818_w(c, OC818_OBJ + 0x1c10, 0x10);
        // Never 1: that would call the real `cCommSystem_netConnConnect`.
        let mode = [3u32, 0, 4, 2, 5, 0][(seed / 2) as usize % 6];
        oc818_w(c, OC818_COMM + 0x20, mode);
        oc818_w(c, OC818_COMM + 0x40, OC818_CHAN);
        oc818_w(c, OC818_CHAN + 8, OC818_CHAN_VT);
        c.bus.write16(OC818_CHAN_VT + 0x20, (seed & 3) as u16 * 8);
        oc818_w(c, OC818_CHAN_VT + 0x24, connected);
        oc818_w(c, GAME_GP.wrapping_add(0x304), OC818_VOIP);
    }

    /// `LobbyMenu_UpdateState` over every state, with a page up and none,
    /// the menu system active and not. The game channel is never connected
    /// here (the pre-game load has its own test).
    #[test]
    fn lobby_menu_update_state_matches() {
        oc818_install_fakes();
        check(
            ee::s02::f_0017db18__generated,
            lobby_menu_update_state,
            108,
            &|c, seed| {
                let state = match seed % 27 {
                    26 => 0xffff_fff0,
                    s => s,
                };
                oc818_update_state_fixture(c, seed, state, 0x0014_06c0);
            },
        );
    }

    /// State 16 with a connected game channel: build the game comm and
    /// start the pre-game load. The real `cGameComm_construct` runs here on
    /// fake memory.
    #[test]
    fn lobby_menu_update_state_game_start_matches() {
        oc818_install_fakes();
        check(
            ee::s02::f_0017db18__generated,
            lobby_menu_update_state,
            8,
            &|c, seed| {
                oc818_update_state_fixture(c, seed, 16, fakes::FAKE);
                oc818_w(c, OC818_LOBBY_MAN + 0xb4, seed);
            },
        );
    }

    /// `LobbyMenu_StartNetRace`: host and guest, with a comm system whose
    /// only channel slot is taken so `cCommSystem_openDSockChannel` returns -1.
    #[test]
    fn lobby_menu_start_net_race_matches() {
        oc818_install_fakes();
        check(
            ee::s02::f_0017de70__generated,
            lobby_menu_start_net_race,
            20,
            &|c, seed| {
                oc818_machine(c, seed, 0x17de70, 0x0017_de70);
                oc818_w(c, OC818_COMM, 0x0090_1230);
                oc818_w(c, OC818_WORLD + 0x78, 0x1234);
                oc818_w(c, OC818_LOBBY_MAN + 0xb4, seed & 1);
                oc818_w(c, OC818_LOBBY_MAN + 0xa8, 0xc0a8_0001 ^ seed);
                oc818_w(c, OC818_LOBBY_MAN + 0xac, 0x0a00_00fe ^ (seed << 8));
            },
        );
    }

    // Fixture objects, in DATA+0x200000 and up (clear of the fakes' call log at
    // DATA+0x100000 and of the pointers the fakes return).
    pub(crate) const OC819_CTRL: u32 = DATA + 0x20_0000;

    pub(crate) const OC819_MAGIC: u32 = 0x4f43_3831;

    pub(crate) const OC819_WORLD: u32 = DATA + 0x21_0000;

    pub(crate) const OC819_VIEW: u32 = DATA + 0x22_0000;

    pub(crate) const OC819_FONT: u32 = DATA + 0x23_0000;

    pub(crate) const OC819_SELF: u32 = DATA + 0x24_0000;

    pub(crate) const OC819_LOBBY: u32 = DATA + 0x25_0000;

    pub(crate) const OC819_COMM: u32 = DATA + 0x26_0000;

    /// Gated fake callees: logged like `fakes::fake_call` while the machine's
    /// gate word is set, the body they replaced otherwise.
    macro_rules! oc819_fakes {
        ($(($fake:ident, $prev:ident, $slot:expr, $gen:expr, $addr:expr)),* $(,)?) => {
            $(
                static $prev: AtomicUsize = AtomicUsize::new(0);
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(OC819_CTRL) != OC819_MAGIC {
                        return fakes::fall_back(c, &$prev, $gen);
                    }
                    fakes::fake_call(c, $addr);
                }
            )*
            pub(crate) fn oc819_install_fakes() {
                use std::ptr::addr_of_mut;
                $( fakes::hook(addr_of_mut!($slot), $fake, &$prev); )*
            }
        };
    }

    oc819_fakes!(
        (
            oc819_fake_392908,
            OC819_PREV_392908,
            ee::s12::OVERRIDE_00392908,
            ee::s12::f_00392908__generated,
            0x0039_2908
        ),
        (
            oc819_fake_391cb0,
            OC819_PREV_391CB0,
            ee::s12::OVERRIDE_00391CB0,
            ee::s12::f_00391cb0__generated,
            0x0039_1cb0
        ),
        (
            oc819_fake_392a60,
            OC819_PREV_392A60,
            ee::s13::OVERRIDE_00392A60,
            ee::s13::f_00392a60__generated,
            0x0039_2a60
        ),
        (
            oc819_fake_1dca80,
            OC819_PREV_1DCA80,
            ee::s04::OVERRIDE_001DCA80,
            ee::s04::f_001dca80__generated,
            0x001d_ca80
        ),
        (
            oc819_fake_1dca40,
            OC819_PREV_1DCA40,
            ee::s04::OVERRIDE_001DCA40,
            ee::s04::f_001dca40__generated,
            0x001d_ca40
        ),
        (
            oc819_fake_2cc350,
            OC819_PREV_2CC350,
            ee::s09::OVERRIDE_002CC350,
            ee::s09::f_002cc350__generated,
            0x002c_c350
        ),
        (
            oc819_fake_260e50,
            OC819_PREV_260E50,
            ee::s06::OVERRIDE_00260E50,
            ee::s06::f_00260e50__generated,
            0x0026_0e50
        ),
        (
            oc819_fake_318260,
            OC819_PREV_318260,
            ee::s10::OVERRIDE_00318260,
            ee::s10::f_00318260__generated,
            0x0031_8260
        ),
    );

    /// `LobbyMenu_Render`: every lobby state (0..24 with its jump-table target,
    /// 25..27 past the table), the font at `world->+0x80->+0x18`, the menu stack
    /// (none, or its top entry), the 'Play Game' table's host flag, and the
    /// comm system in a net state other than 5. The state-5 branch (the local
    /// address, through the unported `NetConnStatus` RPC chain at 0x3f3cc0) is
    /// not reached: that callee has no slot to fake.
    #[test]
    fn lobby_menu_render_matches() {
        oc819_install_fakes();
        check(
            ee::s02::f_0017e5c8__generated,
            lobby_menu_render,
            420,
            &|c, seed| {
                elf_image(c);
                let mut r = machine(c, seed, 0x819, 24);
                c.bus.write32(OC819_CTRL, OC819_MAGIC);
                // World -> view -> font (scale at +0x30/+0x34, outputs +0x38..).
                c.bus.write32(GAME_GP.wrapping_sub(0x848), OC819_WORLD);
                c.bus.write32(OC819_WORLD + 0x80, OC819_VIEW);
                c.bus.write32(OC819_VIEW + 0x18, OC819_FONT);
                fill(c, &mut r, OC819_FONT, 0x20);
                let (scale_x, scale_y) = (r.edge_f32(), r.edge_f32());
                c.bus.write32(OC819_FONT + 0x30, scale_x);
                c.bus.write32(OC819_FONT + 0x34, scale_y);
                // The screen: state, menu stack count, entries, error code.
                fill(c, &mut r, OC819_SELF, 0x20);
                c.bus.write32(OC819_SELF + 4, seed % 28);
                let count = [0u32, 1, 2, 3, 0xffff_ffff][((seed / 28) % 5) as usize];
                c.bus.write32(OC819_SELF + 8, count);
                for i in 0..4u32 {
                    let top = if r.next_u32() % 3 == 0 {
                        0
                    } else {
                        DATA + 0x1000 * (i + 1)
                    };
                    c.bus.write32(OC819_SELF + 0xc + 4 * i, top);
                }
                let err = r.next_u32();
                c.bus.write32(OC819_SELF + 0x1c14, err);
                // The lobby manager (gp-0xc8): names, host flag, addresses, seed.
                c.bus.write32(GAME_GP.wrapping_sub(0xc8), OC819_LOBBY);
                fill(c, &mut r, OC819_LOBBY + 0x80, 0x20);
                c.bus.write32(OC819_LOBBY + 0xb4, seed % 2);
                // The comm system (gp-0x238): net state 0..4, never 5.
                c.bus.write32(GAME_GP.wrapping_sub(0x238), OC819_COMM);
                c.bus.write32(OC819_COMM + 0x20, seed % 5);
                c.g[A0][0] = sx(OC819_SELF);
                c.pc = 0x0017_e5c8;
            },
        );
    }







    use crate::difftest::put_words;

    pub(crate) use crate::game::fe::feasyncfile::tests::FAKE_ACTIVE;
    pub(crate) use crate::game::fe::feasyncfile::tests::FAKE_CONN;
    pub(crate) use crate::game::fe::feasyncfile::tests::FAKE_CONN_GATE;

    pub(crate) use crate::game::fe::feasyncfile::tests::FAKE_IS_IN_ROOM;
    pub(crate) use crate::game::fe::feasyncfile::tests::FAKE_MAGIC;

    pub(crate) use crate::game::fe::feasyncfile::tests::FAKE_MAGIC_U4;


    pub(crate) use crate::game::fe::feasyncfile::tests::SEEDS_19;
    pub(crate) use crate::game::fe::feasyncfile::tests::SEEDS_21;


    driven!(lobby_menu_dtor_generated, ee::s02::f_0017d3b0__generated);

    


    driven!(
        lobby_menu_on_lobby_event_generated,
        ee::s02::f_0017d6f0__generated
    );



    // ---------------------------------------------------------- lobby login


    driven!(
        lobby_menu_update_state_generated,
        ee::s02::f_0017db18__generated
    );

    driven!(lobby_menu_update_state_hand, lobby_menu_update_state);

    #[test]
    fn lobby_menu_update_state_events_match() {
        check_events(
            lobby_menu_update_state_generated,
            lobby_menu_update_state_hand,
            // 28 states times the 8 steering-answer combos above the
            // state digit, so every state sees every combo.
            224,
            &|c, seed| {
                let mut r = base_machine_unwind(c, seed, 0x0017_db18, 0);
                elf_image(c);
                clear_words(c, SELF, 0x710);
                comms(c);
                clear_words(c, COMMS_A, 0x100);
                clear_words(c, COMMS_B, 0x100);
                clear_words(c, LOBBY, 0x100);
                c.bus.write32(GAME_GP + 0x304, FIX + 0x2600);
                let this = SELF;
                put_words(
                    c,
                    COMMS_A + 0x80,
                    &[FIX + 0x2000, FIX + 0x2100, FIX + 0x2200],
                );
                c.bus.write32(COMMS_A + 0xb0, FIX + 0x2300);
                c.bus.write32(FAKE_CTRL, FAKE_MAGIC);
                // Steering answers come from digits above the state
                // (`seed % 28`), so every state sees both sides of each
                // answer across the seeds.
                c.bus.write32(FAKE_ACTIVE, seed / 28 % 2);
                c.bus.write32(FAKE_IS_IN_ROOM, seed / 56 % 2);
                // Channel-connected answer for the state-16 arm: down on
                // half the seeds (the live lobby word disagrees, entering
                // the arm), up on the rest (both sides create the comm).
                c.bus.write32(FAKE_CONN_GATE, FAKE_MAGIC_U4);
                c.bus.write32(FAKE_CONN, seed / 112 % 2);
                // Connect flag and the page slot (empty skips the live
                // checks, live reuses the page).
                c.bus.write32(COMMS_B + 0x20, seed / 4 % 3);
                c.bus
                    .write32(this + 8, if seed % 3 == 0 { 0 } else { FIX + 0x2500 });
                // States 0..24 run the table; 25+ return at once.
                c.bus.write32(this + 4, seed % 28);
                c.g[A0][0] = this as u64;
                c.g[RA][0] = SENTINEL_RA as u64;
                schedule(c, &mut r, seed, 0x0017_db18)
            },
        );
    }

    driven!(
        lobby_menu_start_net_race_generated,
        ee::s02::f_0017de70__generated
    );

    driven!(lobby_menu_start_net_race_hand, lobby_menu_start_net_race);

    /// `LobbyMenu_StartNetRace`: the backend race/player interfaces are
    /// built through the BELibrary dummy (vtable calls land on `FAKE`),
    /// pads and characters are assigned to the six slots, and the room's
    /// channel is opened. The fixed `0x530000` table and the room block
    /// are fixture memory.

    // --------------------------------------------------------------- lobby

    #[test]
    fn lobby_menu_start_net_race_events_match() {
        check_events(
            lobby_menu_start_net_race_generated,
            lobby_menu_start_net_race_hand,
            SEEDS_19,
            &|c, seed| {
                let mut r = base_machine_unwind(c, seed, 0x0017_de70, 0);
                clear_words(c, SELF, 0x710);
                comms(c);
                clear_words(c, COMMS_A, 0x100);
                clear_words(c, COMMS_B, 0x100);
                clear_words(c, LOBBY, 0x100);
                c.bus.write32(GAME_GP + 0x304, FIX + 0x2600);
                // The room slot and flag word in the fixed table.
                c.bus.write32(0x0053_0000 + 0x4b30, FIX + 0x2400);
                c.bus.write32(0x0053_0000 + 0x5c08, 0);
                c.bus.write32(FIX + 0x2400 + 8, FIX + 0x2500);
                c.bus.write32(FIX + 0x2400 + 0xc, 0x0400 + seed % 2);
                c.bus.write32(FIX + 0x2600, seed % 2);
                c.g[A0][0] = SELF as u64;
                c.g[RA][0] = SENTINEL_RA as u64;
                schedule(c, &mut r, seed, 0x0017_de70)
            },
        );
    }

    driven!(
        lobby_menu_init_delete_persona_page_generated,
        ee::s04::f_001dabd0__generated
    );

    driven!(
        lobby_menu_init_delete_persona_page_hand,
        crate::game::fe::festatenethelppopup::lobby_menu_init_delete_persona_page_2
    );

    driven!(
        lobby_menu_init_select_persona_page_generated,
        ee::s04::f_001dacb8__generated
    );

    driven!(
        lobby_menu_init_select_persona_page_hand,
        crate::game::fe::festatenethelppopup::lobby_menu_init_select_persona_page
    );

    driven!(
        lobby_menu_init_select_room_page_generated,
        ee::s04::f_001dae20__generated
    );

    driven!(
        lobby_menu_init_select_room_page_hand,
        crate::game::fe::festatenethelppopup::lobby_menu_init_select_room_page_2
    );

    /// The delete/select pages run fixed-count drain loops (loop
    /// bounds are constants: 4 + 4 iterations); `check_events` drives
    /// real events through both heads. Same shared fixture.
    pub(crate) fn init_loop_fixture(
        c: &mut Cpu,
        seed: u32,
        entry: u32,
    ) -> crate::difftest::events::Events {
        let mut r = base_machine_ctrl(c, seed, entry as u64);
        elf_image(c);
        install_fakes_3();
        comms(c);
        clear_words(c, COMMS_A, 0x100);
        clear_words(c, COMMS_B, 0x100);
        clear_words(c, LOBBY, 0x100);
        clear_words(c, SELF, 0x710);
        let data = FIX + 0x3000;
        clear_words(c, data, 0x10);
        c.bus.write32(FAKE_CTRL, FAKE_MAGIC3);
        c.g[A0][0] = SELF as u64;
        c.g[A1][0] = if seed / 2 % 2 == 0 { 0 } else { data } as u64;
        c.g[A2][0] = 0;
        c.g[RA][0] = SENTINEL_RA as u64;
        schedule(c, &mut r, seed, entry)
    }

    #[test]
    fn lobby_menu_init_delete_persona_page_events_match() {
        check_events(
            lobby_menu_init_delete_persona_page_generated,
            lobby_menu_init_delete_persona_page_hand,
            SEEDS_21,
            &|c, seed| init_loop_fixture(c, seed, 0x001d_abd0),
        );
    }

    #[test]
    fn lobby_menu_init_select_persona_page_events_match() {
        check_events(
            lobby_menu_init_select_persona_page_generated,
            lobby_menu_init_select_persona_page_hand,
            SEEDS_21,
            &|c, seed| init_loop_fixture(c, seed, 0x001d_acb8),
        );
    }

    #[test]
    fn lobby_menu_init_select_room_page_events_match() {
        check_events(
            lobby_menu_init_select_room_page_generated,
            lobby_menu_init_select_room_page_hand,
            SEEDS_21,
            &|c, seed| init_loop_fixture(c, seed, 0x001d_ae20),
        );
    }
    use crate::difftest::check_paths;
    use crate::difftest::events::check_events;
    use crate::difftest::events::driven;
    use crate::difftest::events::schedule;
    use crate::difftest::events::Events;
    use crate::difftest::RA as SENTINEL_RA;
    use crate::game::bx::bxstringctor::tests::alloc_base as alloc_base_bx;
    use crate::game::bx::bxstringctor::tests::be_library as be_library_bx;
    pub(crate) use crate::game::fe::feasyncfile::tests::base_machine_ctrl;
    pub(crate) use crate::game::fe::feasyncfile::tests::base_machine_unwind;


    pub(crate) use crate::game::fe::feasyncfile::tests::FAKE_CTRL;
    pub(crate) use crate::game::fe::feasyncfile::tests::FAKE_MAGIC3;



    pub(crate) const SEEDS_5: u32 = 200;

    pub(crate) const FIX: u32 = DATA + 0x1010;

    pub(crate) const SELF: u32 = DATA + 0x8010;

    pub(crate) const COMMS_A: u32 = FIX;

    pub(crate) const COMMS_B: u32 = FIX + 0x400;

    pub(crate) const LOBBY: u32 = FIX + 0x800;

    pub(crate) fn base_machine_calls(c: &mut Cpu, seed: u32, salt: u64, calls: u32) -> Rng {
        let mut r = alloc_base_bx(c, seed, salt);
        be_library_bx(c);
        if calls > 0 {
            c.bus.write32(
                crate::difftest::fakes::LOG_UNWIND_AT,
                if seed % 3 == 0 {
                    (seed / 3) % calls
                } else {
                    u32::MAX
                },
            );
        }
        fill(c, &mut r, SELF, 0x2000);
        fill(c, &mut r, FIX, 0x1000);
        r
    }

    pub(crate) fn comms(c: &mut Cpu) {
        c.bus.write32(GAME_GP.wrapping_sub(0x848), COMMS_A);
        c.bus.write32(GAME_GP.wrapping_sub(0x238), COMMS_B);
        c.bus.write32(GAME_GP.wrapping_sub(0xc8), LOBBY);
    }

    pub(crate) fn clear_words(c: &mut Cpu, base: u32, words: u32) {
        for i in 0..words {
            c.bus.write32(base + 4 * i, 0);
        }
    }

    /// `LobbyMenu_Render` fixture: every real `0x45d450` table state (plus
    /// out-of-range states) with a font fixture, rank counts and lobby
    /// presence steered; the `0x17e5c8` self-loop and `0x17f0a4` blocks are
    /// unreachable from the real table and not taken.
    pub(crate) fn fixture(c: &mut Cpu, seed: u32) {
        let _r = base_machine_calls(c, seed, 0x0017_e5c8, 0);
        elf_image(c);
        clear_words(c, SELF, 0x710);
        comms(c);
        clear_words(c, COMMS_A, 0x100);
        clear_words(c, COMMS_B, 0x100);
        clear_words(c, LOBBY, 0x100);
        let this = SELF;
        // Font behind `gp - 0x848`: block, string pointer, object.
        let font = FIX + 0x2000;
        let fontobj = FIX + 0x2100;
        c.bus.write32(COMMS_A + 0x80, font);
        c.bus.write32(font + 0x18, fontobj);
        clear_words(c, fontobj, 0x20);
        // State: all 25 real states plus out-of-range.
        let states = [
            0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22, 23,
            24, 0x19, 0xff,
        ];
        c.bus.write32(this + 4, states[(seed % 27) as usize]);
        // Rank icons: count and the first entries.
        c.bus.write32(this + 8, (seed / 3 % 3) as u32);
        c.bus
            .write32(this + 0xc, if seed / 5 % 2 == 0 { 0 } else { fontobj });
        c.bus
            .write32(this + 0x10, if seed / 7 % 2 == 0 { 0 } else { fontobj });
        // Lobby presence for the `0x17f0a4` word check.
        c.bus
            .write32(LOBBY + 0xb4, if seed / 11 % 2 == 0 { 0 } else { 1 });
        // Buddy/comm state and the auth word.
        c.bus
            .write32(COMMS_B + 0x20, if seed / 13 % 2 == 0 { 0 } else { 5 });
        c.bus.write32(this + 0x1c14, FIX + 0x2200);
        c.g[A0][0] = this as u64;
        c.g[RA][0] = SENTINEL_RA as u64;
        c.pc = 0x0017_e5c8;
    }
    #[test]
    fn lobby_menu_render_arm_totals_match() {
        const PATHS: &[u64] = &[
            47, 51, 54, 84, 92, 657, 720, 723, 750, 760, 788, 811, 873, 907, 944, 5774, 5780, 5810,
            5813, 7412, 7485, 7506, 7572, 7618, 7640, 7695, 7699, 7783, 7828, 7838, 7907, 7917,
            7993, 8025, 8047, 8121, 8152, 8210, 8249, 10158, 10193, 10348, 10381, 10413, 10487,
            10519, 10613, 10652, 14974, 15020, 15051, 15173, 15195, 15243, 15301, 15328, 15438,
            15469, 19708, 19739, 19766, 19881,
        ];
        check_paths(
            ee::s02::f_0017e5c8__generated,
            lobby_menu_render,
            SEEDS_5,
            PATHS,
            &fixture,
        );
    }



    pub(crate) const SEEDS_8: u32 = 256;

    pub(crate) const FAKE_MAGIC3_2: u32 = 0x0c11_8501;

    pub(crate) const FAKE_COUNT: u32 = FIX + 0xC04;

    pub(crate) const FAKE_STR: u32 = FIX + 0xC08;

    pub(crate) const FAKE_DATA: u32 = FIX + 0x3000;

    /// Gate helper: fall back to the real body unless the fixture magic
    /// word is set, then log the call and return to the caller.
    pub(crate) fn gate(
        c: &mut Cpu,
        slot: u32,
        prev: &'static std::sync::atomic::AtomicUsize,
        generated: fn(&mut Cpu),
    ) -> bool {
        if c.bus.read32(FAKE_CTRL) != FAKE_MAGIC3_2 {
            fakes::fall_back(c, prev, generated);
            return false;
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, slot, ra);
        true
    }

    /// `LobbyMan_GetRoomCount` with a seed-steered count: the real body
    /// counts visible rooms in the lobby list, which the test leaves
    /// cleared (always 0). The count drives the fill loop directly.
    pub(crate) fn room_count_fake(c: &mut Cpu) {
        if !gate(
            c,
            0x0025_f120,
            fakes::prev_cell(room_count_fake),
            ee::s06::f_0025f120__generated,
        ) {
            return;
        }
        if c.pc == c.g[RA][0] as u32 {
            c.g[V0][0] = c.bus.read32(FAKE_COUNT) as u64;
        }
    }

    /// `LobbyMan_GetRoomName` returning the fixture string: the real
    /// body walks the lobby list, which the test leaves cleared.
    pub(crate) fn room_name_fake(c: &mut Cpu) {
        if !gate(
            c,
            0x0025_f150,
            fakes::prev_cell(room_name_fake),
            ee::s06::f_0025f150__generated,
        ) {
            return;
        }
        if c.pc == c.g[RA][0] as u32 {
            c.g[V0][0] = c.bus.read32(FAKE_STR) as u64;
        }
    }

    /// `LobbyMan_GetRoomUserCount` (0x25f1b0) with a seed-steered count:
    /// same shape as the room-count fake. (The fellow map misnamed this
    /// `IS_ROOM_FLAGGED`; the port uses the `functions.tsv` name.)
    pub(crate) fn room_user_count_fake(c: &mut Cpu) {
        if !gate(
            c,
            0x0025_f1b0,
            fakes::prev_cell(room_user_count_fake),
            ee::s06::f_0025f1b0__generated,
        ) {
            return;
        }
        if c.pc == c.g[RA][0] as u32 {
            c.g[V0][0] = c.bus.read32(FAKE_COUNT) as u64;
        }
    }

    /// `LobbyMan_GetRoomUserName` returning the fixture string: same
    /// shape as the room-name fake.
    pub(crate) fn room_user_name_fake(c: &mut Cpu) {
        if !gate(
            c,
            0x0025_f1e0,
            fakes::prev_cell(room_user_name_fake),
            ee::s06::f_0025f1e0__generated,
        ) {
            return;
        }
        if c.pc == c.g[RA][0] as u32 {
            c.g[V0][0] = c.bus.read32(FAKE_STR) as u64;
        }
    }

    /// Fellow `LobbyMenu_*` action callees: each runs a whole login /
    /// persona / room / challenge flow over UI state the test does not
    /// build, so every fixture logs the call and returns. One fake per
    /// address, all with the same shape.
    macro_rules! action_fake {
        ($name:ident, $slot:expr, $gen:path) => {
            fn $name(c: &mut Cpu) {
                gate(c, $slot, fakes::prev_cell($name), $gen);
            }
        };
    }

    action_fake!(
        cancel_challenge_fake,
        0x0017_e558,
        ee::s02::f_0017e558__generated
    );

    action_fake!(
        accept_challenge_fake,
        0x0017_e490,
        ee::s02::f_0017e490__generated
    );

    action_fake!(
        decline_challenge_fake,
        0x0017_e4f0,
        ee::s02::f_0017e4f0__generated
    );

    action_fake!(send_chat_fake, 0x0017_e418, ee::s02::f_0017e418__generated);

    action_fake!(
        leave_occupants_fake,
        0x0017_e368,
        ee::s02::f_0017e368__generated
    );

    action_fake!(
        show_occupant_detail_fake,
        0x0017_e3b8,
        ee::s02::f_0017e3b8__generated
    );

    action_fake!(enter_room_fake, 0x0017_e2f8, ee::s02::f_0017e2f8__generated);

    action_fake!(
        delete_persona_fake,
        0x0017_e228,
        ee::s02::f_0017e228__generated
    );

    action_fake!(
        create_account_fake,
        0x0017_e030,
        ee::s02::f_0017e030__generated
    );

    action_fake!(login_fake, 0x0017_e118, ee::s02::f_0017e118__generated);

    action_fake!(
        select_persona_fake,
        0x0017_e290,
        ee::s02::f_0017e290__generated
    );

    action_fake!(
        create_persona_fake,
        0x0017_e1c0,
        ee::s02::f_0017e1c0__generated
    );

    pub(crate) fn install_fakes_3() {
        fakes::hook(
            std::ptr::addr_of_mut!(ee::s06::OVERRIDE_0025F120),
            room_count_fake,
            fakes::prev_cell(room_count_fake),
        );
        fakes::hook(
            std::ptr::addr_of_mut!(ee::s06::OVERRIDE_0025F150),
            room_name_fake,
            fakes::prev_cell(room_name_fake),
        );
        fakes::hook(
            std::ptr::addr_of_mut!(ee::s06::OVERRIDE_0025F1B0),
            room_user_count_fake,
            fakes::prev_cell(room_user_count_fake),
        );
        fakes::hook(
            std::ptr::addr_of_mut!(ee::s06::OVERRIDE_0025F1E0),
            room_user_name_fake,
            fakes::prev_cell(room_user_name_fake),
        );
        fakes::hook(
            std::ptr::addr_of_mut!(ee::s02::OVERRIDE_0017E558),
            cancel_challenge_fake,
            fakes::prev_cell(cancel_challenge_fake),
        );
        fakes::hook(
            std::ptr::addr_of_mut!(ee::s02::OVERRIDE_0017E490),
            accept_challenge_fake,
            fakes::prev_cell(accept_challenge_fake),
        );
        fakes::hook(
            std::ptr::addr_of_mut!(ee::s02::OVERRIDE_0017E4F0),
            decline_challenge_fake,
            fakes::prev_cell(decline_challenge_fake),
        );
        fakes::hook(
            std::ptr::addr_of_mut!(ee::s02::OVERRIDE_0017E418),
            send_chat_fake,
            fakes::prev_cell(send_chat_fake),
        );
        fakes::hook(
            std::ptr::addr_of_mut!(ee::s02::OVERRIDE_0017E368),
            leave_occupants_fake,
            fakes::prev_cell(leave_occupants_fake),
        );
        fakes::hook(
            std::ptr::addr_of_mut!(ee::s02::OVERRIDE_0017E3B8),
            show_occupant_detail_fake,
            fakes::prev_cell(show_occupant_detail_fake),
        );
        fakes::hook(
            std::ptr::addr_of_mut!(ee::s02::OVERRIDE_0017E2F8),
            enter_room_fake,
            fakes::prev_cell(enter_room_fake),
        );
        fakes::hook(
            std::ptr::addr_of_mut!(ee::s02::OVERRIDE_0017E228),
            delete_persona_fake,
            fakes::prev_cell(delete_persona_fake),
        );
        fakes::hook(
            std::ptr::addr_of_mut!(ee::s02::OVERRIDE_0017E030),
            create_account_fake,
            fakes::prev_cell(create_account_fake),
        );
        fakes::hook(
            std::ptr::addr_of_mut!(ee::s02::OVERRIDE_0017E118),
            login_fake,
            fakes::prev_cell(login_fake),
        );
        fakes::hook(
            std::ptr::addr_of_mut!(ee::s02::OVERRIDE_0017E290),
            select_persona_fake,
            fakes::prev_cell(select_persona_fake),
        );
        fakes::hook(
            std::ptr::addr_of_mut!(ee::s02::OVERRIDE_0017E1C0),
            create_persona_fake,
            fakes::prev_cell(create_persona_fake),
        );
    }

    driven!(
        lobby_menu_init_room_occupants_page_generated,
        ee::s04::f_001daf08__generated
    );

    driven!(
        lobby_menu_init_room_occupants_page_hand,
        crate::game::fe::festatenethelppopup::lobby_menu_init_room_occupants_page
    );

    driven!(
        lobby_menu_init_chat_page_generated,
        ee::s04::f_001db028__generated
    );

    driven!(
        lobby_menu_init_chat_page_hand,
        crate::game::fe::festatenethelppopup::lobby_menu_init_chat_page
    );

    /// `InitRoomOccupantsPage` fixture: the cleared page, a data block
    /// whose words are stored onto the page, and the second-loop trip
    /// count in `A2` (`seed % 3`). Both loops run every seed (24 fixed
    /// iterations, then `A2 + 1`).
    pub(crate) fn init_occupants_fixture(c: &mut Cpu, seed: u32, entry: u32) -> Events {
        let mut r = base_machine_cleared(c, seed, entry as u64);
        elf_image(c);
        install_fakes_3();
        comms(c);
        clear_words(c, COMMS_A, 0x100);
        clear_words(c, COMMS_B, 0x100);
        clear_words(c, LOBBY, 0x100);
        clear_words(c, FAKE_DATA, 0x10);
        c.bus.write32(FAKE_DATA, 0x1111_0000 + seed);
        c.bus.write32(FAKE_DATA + 4, 0x2222_0000 + seed);
        c.g[A0][0] = SELF as u64;
        c.g[A1][0] = FAKE_DATA as u64;
        c.g[A2][0] = (seed % 3) as u64;
        c.g[RA][0] = SENTINEL_RA as u64;
        schedule(c, &mut r, seed, entry)
    }
    #[test]
    fn lobby_menu_init_room_occupants_page_events_match() {
        check_events(
            lobby_menu_init_room_occupants_page_generated,
            lobby_menu_init_room_occupants_page_hand,
            SEEDS_8,
            &|c, seed| init_occupants_fixture(c, seed, 0x001d_af08),
        );
    }

    /// `InitChatPage` fixture: same shape as the occupants page; both
    /// loops run a fixed 14 iterations every seed.
    pub(crate) fn init_chat_fixture(c: &mut Cpu, seed: u32, entry: u32) -> Events {
        let mut r = base_machine_cleared(c, seed, entry as u64);
        elf_image(c);
        install_fakes_3();
        comms(c);
        clear_words(c, COMMS_A, 0x100);
        clear_words(c, COMMS_B, 0x100);
        clear_words(c, LOBBY, 0x100);
        clear_words(c, FAKE_DATA, 0x10);
        c.bus.write32(FAKE_DATA, 0x3333_0000 + seed);
        c.g[A0][0] = SELF as u64;
        c.g[A1][0] = FAKE_DATA as u64;
        c.g[RA][0] = SENTINEL_RA as u64;
        schedule(c, &mut r, seed, entry)
    }

    #[test]
    fn lobby_menu_init_chat_page_events_match() {
        check_events(
            lobby_menu_init_chat_page_generated,
            lobby_menu_init_chat_page_hand,
            SEEDS_8,
            &|c, seed| init_chat_fixture(c, seed, 0x001d_b028),
        );
    }

    pub(crate) const FAKE_FLAG_ID: u32 = FIX + 0xC04;

    pub(crate) const FAKE_CHAR: u32 = FIX + 0xC0C;

    pub(crate) const FAKE_INBOX: u32 = FIX + 0x3400;


    pub(crate) fn base_machine_cleared(c: &mut Cpu, seed: u32, salt: u64) -> Rng {
        let mut r = alloc_base_bx(c, seed, salt);
        be_library_bx(c);
        fill(c, &mut r, SELF, 0x2000);
        fill(c, &mut r, FIX, 0x1000);
        clear_words(c, SELF, 0x710);
        clear_words(c, FAKE_CTRL, 0x10);
        r
    }




    #[test]
    fn feui_input_direction_tail_73_matches() {
        fakes::covered(
            ee::s02::f_0017fe34__generated,
            feui_input_direction_tail_73,
            60,
            &|c, seed| {
                fakes::machine(c, seed, 0x0017_fe34, 1);
            },
        );
    }

    #[test]
    fn feui_input_direction_tail_74_matches() {
        fakes::covered(
            ee::s02::f_0017fe3c__generated,
            feui_input_direction_tail_74,
            60,
            &|c, seed| {
                fakes::machine(c, seed, 0x0017_fe3c, 1);
            },
        );
    }

    #[test]
    fn feui_input_direction_tail_75_matches() {
        fakes::covered(
            ee::s02::f_0017fe44__generated,
            feui_input_direction_tail_75,
            60,
            &|c, seed| {
                fakes::machine(c, seed, 0x0017_fe44, 1);
            },
        );
    }




}
