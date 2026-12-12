//! `src/fe/fepopupmisc.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::abi;
use crate::abi::r32;

use crate::call::call_ptr;
use crate::call::guest;

use crate::call::Callee;
use crate::call::Flow;
use crate::call::Frame;



use crate::events::back_edge_unwinds;
use crate::events::deliver_event_here;
use crate::events::event_due;

pub(crate) use crate::game::dirtysock::tagsunk::gp_8 as gp;








































pub(crate) use crate::game::main::ssxappdtor::p;
pub(crate) use crate::game::main::ssxappdtor::vtable_dtor;





use crate::guest::Addr;
use ssx3_ee as ee;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    (
        0x001e_3e30,
        ov_screen_message_center_shutdown,
        "OVScreenMessageCenter_Shutdown",
    ),
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    (
        0x001e_8098,
        ov_screen_finish_ov_update,
        "OVScreenFinishOv_Update",
    ),
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    (
        0x001e_4f70,
        ov_screen_message_center_set_row_subject,
        "OVScreenMessageCenter_SetRowSubject",
    ),
    
    
    
    (
        0x001e_5638,
        c_ov_state_view_popup_set_variant_subject,
        "cOVState_ViewPopup_SetVariantSubject",
    ),
    (0x001e_5b80, f_001e5b80, "OVScreenFreestyleStandings_Init"),
    (
        0x001e_64c8,
        ovscreen_freestyle_standings_on_activate,
        "OVScreenFreestyleStandings_OnActivate",
    ),
    (
        0x001e_6718,
        ov_screen_final_standings_transition_in,
        "OVScreenFinalStandings_TransitionIn",
    ),
    
    
    
    (
        0x001e_8200,
        ov_screen_finish_ov2_init,
        "OVScreenFinishOv2_Init",
    ),
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    (
        0x001e_58e0,
        oc1600_view_popup_show_next,
        "cOVState_ViewPopup_ShowNext",
    ),
    
    
    
    
    
    
];

// ---------------------------------------------------------------------------
// Callees and fixed addresses.

pub(crate) mod callee {

    use super::ee;
    use super::Callee;
























    pub(crate) use crate::game::fe::feasyncfile::callee::MESSAGE_CENTER_SET_FLAG;

    pub(crate) use crate::game::fe::feasyncfile::callee::OVSCREEN_MESSAGE_CENTER_DTOR;
    pub(crate) use crate::game::fe::feasyncfile::callee::OVSCREEN_PDA_TEMPLATE_CLOSE;





















    // Same-shard direct calls (`jal`, emitted by the generator as the shard's
    // readable alias).


    pub const NET_FE_STATE_GET_POPUP: Callee = Callee {
        addr: 0x001a_9c50,
        f: ee::s03::NetFEState_GetPopup,
    };


    pub const CFE_STATE_CREATE_STEP1_ON_SAVE_ACCOUNT_ANSWER: Callee = Callee {
        addr: 0x001b_91c8,
        f: ee::s03::f_001b91c8,
    };

    pub const CFE_STATE_CREATE_STEP1_ON_EDIT_DONE_POPUP_EVENT: Callee = Callee {
        addr: 0x001b_92c8,
        f: ee::s03::f_001b92c8,
    };

    pub const CFE_STATE_LOBBY_MENU_ON_CREATE_ROOM_POPUP_EVENT: Callee = Callee {
        addr: 0x001b_dcf8,
        f: ee::s03::f_001bdcf8,
    };

    pub const CFE_STATE_LOBBY_MENU_PROMPT_ROOM_PASSWORD: Callee = Callee {
        addr: 0x001b_dd60,
        f: ee::s03::f_001bdd60,
    };

    pub const CFE_STATE_ONLINE_MAIN_MENU_ON_LEAVE_POPUP_EVENT: Callee = Callee {
        addr: 0x001c_0138,
        f: ee::s03::f_001c0138,
    };

    pub const CFE_STATE_ONLINE_MAIN_MENU_ON_DISCONNECT_POPUP_EVENT: Callee = Callee {
        addr: 0x001c_0240,
        f: ee::s03::f_001c0240,
    };

    pub const CFE_STATE_NET_QUICK_MESSAGES_ON_SAVE_POPUP_EVENT: Callee = Callee {
        addr: 0x001c_2c50,
        f: ee::s03::f_001c2c50,
    };

    pub const CFE_STATE_NET_QUICK_MESSAGES_ON_RESET_POPUP_EVENT: Callee = Callee {
        addr: 0x001c_2ba8,
        f: ee::s03::f_001c2ba8,
    };

    pub const CFE_STATE_REWARD_GALLERY_V29: Callee = Callee {
        addr: 0x001d_fac8,
        f: ee::s04::cFEStateRewardGallery_v29,
    };

    pub const CFE_STATE_REWARD_GALLERY_RELEASE_TEXTURES: Callee = Callee {
        addr: 0x001d_00c0,
        f: ee::s04::cFEStateRewardGallery_ReleaseTextures,
    };


    pub const HUD_LAYOUT_ICON_TEXT: Callee = Callee {
        addr: 0x001e_92a8,
        f: ee::s04::HUD_LayoutIconText,
    };

    pub const GAME_MODULE_CTOR: Callee = Callee {
        addr: 0x0022_e968,
        f: ee::s05::GameModule_ctor,
    };

    pub const MC_MANAGER_SET_MODE: Callee = Callee {
        addr: 0x0023_d570,
        f: ee::s06::MCManager_SetMode,
    };

    pub const LOBBY_MAN_GET_ROOM_NAME: Callee = Callee {
        addr: 0x0025_f150,
        f: ee::s06::LobbyMan_GetRoomName,
    };

    pub const LOBBY_MAN_MOVE_TO_ROOM: Callee = Callee {
        addr: 0x0025_d860,
        f: ee::s06::LobbyMan_MoveToRoom,
    };

    pub const LOBBY_MAN_LOOKUP_PEER_ADDR: Callee = Callee {
        addr: 0x0025_a730,
        f: ee::s06::LobbyMan_LookupPeerAddr,
    };

    pub(crate) use crate::game::fe::debugfe::callee::EA_MEM_ALLOC_NAMED;

    pub const OPERATOR_NEW_NAMED: Callee = Callee {
        addr: 0x0031_7e30,
        f: ee::s10::f_00317e30,
    };

    pub const BUILTIN_DELETE: Callee = Callee {
        addr: 0x0031_7e50,
        f: ee::s10::f_00317e50,
    };

    pub const EA_MEM_FREE: Callee = Callee {
        addr: 0x0031_7e98,
        f: ee::s10::f_00317e98,
    };

    pub const BE_LIBRARY_GET_INTERFACE_4: Callee = Callee {
        addr: 0x0014_dd58,
        f: ee::s01::f_0014dd58,
    };

    pub const C_GAME_COMM_UPDATE: Callee = Callee {
        addr: 0x0025_70d8,
        f: ee::s06::f_002570d8,
    };

    pub const C_COMM_SYSTEM_CTOR: Callee = Callee {
        addr: 0x0025_58c0,
        f: ee::s06::f_002558c0,
    };

    pub const C_COMM_SYSTEM_DTOR: Callee = Callee {
        addr: 0x0025_59b0,
        f: ee::s06::f_002559b0,
    };

    pub const C_DSOCK_CHANNEL_CTOR: Callee = Callee {
        addr: 0x0025_6698,
        f: ee::s06::f_00256698,
    };

    pub const C_DSOCK_CHANNEL_LISTEN: Callee = Callee {
        addr: 0x0025_6860,
        f: ee::s06::f_00256860,
    };

    pub const C_DSOCK_CHANNEL_CONNECT: Callee = Callee {
        addr: 0x0025_68f8,
        f: ee::s06::f_002568f8,
    };

    pub const EA_MEMSET: Callee = Callee {
        addr: 0x003e_6448,
        f: ee::s14::f_003e6448,
    };

    pub const EA_MUTEX_INIT: Callee = Callee {
        addr: 0x003e_5698,
        f: ee::s14::f_003e5698,
    };

    pub const EA_MUTEX_DESTROY: Callee = Callee {
        addr: 0x003e_56e0,
        f: ee::s14::f_003e56e0,
    };

    pub const NET_CONN_STARTUP: Callee = Callee {
        addr: 0x003f_3b18,
        f: ee::s14::f_003f3b18,
    };

}


pub(crate) mod addr {




}

pub(crate) mod table_callee {

}

pub(crate) mod table {}

// ---------------------------------------------------------------------------
// Message center.


// ---------------------------------------------------------------------------
// FE state transition hooks: `if (on) refresh(this); return 0;`.

/// The shared shape of the four `TransitionIn` hooks below.
pub(crate) fn transition_in(c: &mut Cpu, ret: u32, refresh: Callee) -> Flow {
    c.cycles += 3;
    let frame = Frame::open(c, 0x10);
    let on = c.g[A1][0] != 0;
    frame.save_ra(c, 0);
    if on {
        c.cycles += 2;
        refresh.call(c, ret)?;
    }
    c.cycles += 4;
    frame.restore_ra(c, 0);
    c.g[V0][0] = 0;
    frame.close(c);
    Ok(())
}


// ---------------------------------------------------------------------------
// FELocale_SetFlag27.



// ---------------------------------------------------------------------------
// Message center.



// ---------------------------------------------------------------------------
// Screen activation / shutdown hooks.





/// `UISoundBase` destructor (vtable at `+0`).
pub fn ui_sound_base_dtor(c: &mut Cpu) {
    vtable_dtor(c, 0x0046_dd60, 0, 0x001e_106c);
}





// ---------------------------------------------------------------------------
// Message center and menu screens.



// ---------------------------------------------------------------------------
// Message center.


// ---------------------------------------------------------------------------
// Overlay screens.






// ---------------------------------------------------------------------------
// Small helpers.

/// The address `a + off` (32-bit guest address arithmetic).
#[inline(always)]
pub(crate) fn p_2(a: u64, off: u32) -> u32 {
    (a as u32).wrapping_add(off)
}

#[inline(always)]
pub(crate) fn lw_2(c: &mut Cpu, a: u32) -> u64 {
    Addr(a).lw(c)
}

#[inline(always)]
pub(crate) fn sw(c: &mut Cpu, a: u32, v: u64) {
    Addr(a).sw(c, v);
}

#[inline(always)]
pub(crate) fn lh(c: &mut Cpu, a: u32) -> u64 {
    Addr(a).lh(c)
}



/// `gp_2 + off` (globals).
#[inline(always)]
pub(crate) fn gp_2(c: &Cpu, off: i32) -> u32 {
    (c.g[GP][0] as u32).wrapping_add(off as u32)
}


/// The shared body of the seven reward-gallery destructors: gallery vtable,
/// release the gallery's textures, base vtable, then the UI-list destructor.
macro_rules! reward_gallery_dtor {
    ($fname:ident, $doc:expr, $a:expr, $b:expr, $c:expr) => {
        #[doc = $doc]
        pub fn $fname(c: &mut Cpu) {
            guest(c, |c| {
                c.cycles += 23;
                let frame = Frame::open(c, 0x30);
                c.g[V0][0] = 0x0047_0000;
                frame.save(c, S0, 0x20);
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x5c38));
                c.g[S0][0] = c.g[A0][0];
                frame.save(c, S1, 0x10);
                frame.save_ra(c, 0);
                c.g[S1][0] = c.g[A1][0];
                sw(c, p_2(c.g[S0][0], 8), c.g[V0][0]);
                callee::CFE_STATE_REWARD_GALLERY_V29.call(c, $a)?;
                c.g[A0][0] = c.g[S0][0];
                callee::CFE_STATE_REWARD_GALLERY_RELEASE_TEXTURES.call(c, $b)?;
                c.g[V0][0] = 0x0047_0000;
                c.g[A0][0] = c.g[S0][0];
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x2f30));
                c.g[A1][0] = c.g[S1][0];
                sw(c, p_2(c.g[S0][0], 8), c.g[V0][0]);
                call_ptr(c, 0x0039_e390, $c)?;
                frame.restore(c, S0, 0x20);
                frame.restore(c, S1, 0x10);
                frame.restore_ra(c, 0);
                frame.close(c);
                Ok(())
            })
        }
    };
}

reward_gallery_dtor!(
    cfe_state_reward_gallery_dtor,
    "`cFEStateRewardGallery_dtor` (0x1dfa10): destroy the reward-gallery screen.",
    0x001d_fa38,
    0x001d_fa40,
    0x001d_fa58
);

reward_gallery_dtor!(
    cfe_state_reward_gallery_posters_dtor,
    "`cFEStateRewardGalleryPosters_dtor` (0x1dfb28): destroy the posters screen.",
    0x001d_fb50,
    0x001d_fb58,
    0x001d_fb70
);

reward_gallery_dtor!(
    cfe_state_reward_gallery_trading_cards_dtor,
    "`cFEStateRewardGalleryTradingCards_dtor` (0x1dfbf8): destroy the trading-cards screen.",
    0x001d_fc20,
    0x001d_fc28,
    0x001d_fc40
);

reward_gallery_dtor!(
    cfe_state_reward_gallery_concept_arts_dtor,
    "`cFEStateRewardGalleryConceptArts_dtor` (0x1dfcc8): destroy the concept-arts screen.",
    0x001d_fcf0,
    0x001d_fcf8,
    0x001d_fd10
);

reward_gallery_dtor!(
    cfe_state_reward_gallery_videos_dtor,
    "`cFEStateRewardGalleryVideos_dtor` (0x1dfd98): destroy the videos screen.",
    0x001d_fdc0,
    0x001d_fdc8,
    0x001d_fde0
);

reward_gallery_dtor!(
    cfe_state_reward_gallery_toys_dtor,
    "`cFEStateRewardGalleryToys_dtor` (0x1dfe68): destroy the toys screen.",
    0x001d_fe90,
    0x001d_fe98,
    0x001d_feb0
);

reward_gallery_dtor!(
    cfe_state_reward_gallery_cheat_chars_dtor,
    "`cFEStateRewardGalleryCheatChars_dtor` (0x1dff38): destroy the cheat-characters screen.",
    0x001d_ff60,
    0x001d_ff68,
    0x001d_ff80
);
















// ---------------------------------------------------------------------------
// Overworld screens.













// ---------------------------------------------------------------------------
// Message center.






// ---------------------------------------------------------------------------
// Front-end destructors, modifiers and screen initialisation.

















// ---------------------------------------------------------------------------
// Popup / screen destructors.


/// `void OVScreenMessageCenter_Shutdown(OVScreenMessageCenter* self)`
/// (0x1e3e30): pop the screen off the message centre's stack in the
/// direction its state says, then destroy the screen itself.
pub fn ov_screen_message_center_shutdown(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 8;
        let frame = Frame::open(c, 0x20);
        let self_ = abi::arg(c, 0);
        c.g[V0][0] = 1;
        frame.save(c, S0, 0x10);
        frame.save_ra(c, 0);
        c.g[S0][0] = sx(self_);
        c.g[V1][0] = c.lw(p(self_, 0x18));
        let is_enter = c.g[V1][0] == c.g[V0][0];
        c.g[A0][0] = 7;
        let push;
        if is_enter {
            c.cycles += 2;
            c.g[A1][0] = 0;
            push = true;
        } else {
            c.cycles += 2;
            let zero = c.g[V1][0] == 0;
            c.g[A1][0] = 1;
            push = zero;
        }
        if push {
            c.cycles += 18;
            call_ptr(c, callee::MESSAGE_CENTER_SET_FLAG, 0x001e_3e68)?;
            call_ptr(c, callee::OVSCREEN_PDA_TEMPLATE_CLOSE, 0x001e_3e70)?;
            c.g[V0][0] = c.lw(gp(c, -0x69c));
            c.g[A0][0] = 0x0053_0000;
            c.g[A0][0] = sx(p(r32(c, A0), 0x66e8));
            c.g[A1][0] = 0x0044_0000;
            c.g[V0][0] = sx(r32(c, V0).wrapping_sub(1));
            c.g[A1][0] = sx(p(r32(c, A1), 0x28f0));
            c.g[V1][0] = sx(r32(c, V0) << 2);
            c.sw(gp(c, -0x69c), c.g[V0][0]);
            c.g[V1][0] = sx(r32(c, V1).wrapping_add(r32(c, A0)));
            c.g[V0][0] = c.lw(r32(c, V1));
            c.g[V0][0] = sx(r32(c, V0) << 2);
            c.g[V0][0] = sx(r32(c, V0).wrapping_add(r32(c, A1)));
            c.g[V1][0] = c.lw(r32(c, V0));
            c.sw(gp(c, -0x6a0), c.g[V1][0]);
        }
        c.cycles += 6;
        c.g[A0][0] = c.g[S0][0];
        call_ptr(c, callee::OVSCREEN_MESSAGE_CENTER_DTOR, 0x001e_3eb0)?;
        frame.restore(c, S0, 0x10);
        frame.restore_ra(c, 0);
        frame.close(c);
        Ok(())
    })
}




// ---------------------------------------------------------------------------
// `MessageCenter_RemoveMessage` (0x1e31b8): shift the inbox entries after
// `idx` down by one, carry the selection bit down with them and decrement the
// count.


// ---------------------------------------------------------------------------
// Message center.


// ---------------------------------------------------------------------------
// FE message centre.


// ---------------------------------------------------------------------------
// `MessageCenter_GetIndexInType` (0x001e2dc0).
//
// `int MessageCenter::GetIndexInType(int type, int id)`: walk the message
// type's entries to the one holding `id` and return its running index.


// ---------------------------------------------------------------------------
// `OVScreenMultiplayerStandings_Init` (0x001e8f00).
//
// `void OVScreenMultiplayerStandings::Init(self)`: build the standings and
// header widgets and hook up the audio cue.


/// `OVScreenFinishOv::Update(this)` (0x1e8098).
pub fn ov_screen_finish_ov_update(c: &mut Cpu) {
    'b_1e80fc: {
        c.cycles += 23;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x30));
        c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x10));
        c.swc1(20, (c.g[SP][0] as u32).wrapping_add(0x20));
        c.sd(c.g[SP][0] as u32, c.g[RA][0]);
        c.g[RA][0] = sx(0x001e80b0);
        c.g[S0][0] = c.g[A0][0];
        if call_ptr(c, 0x0014dc80, 0x001e80b0).is_err() {
            return;
        }
        c.g[AT][0] = 0x40400000;
        c.mtc1(1, 20);
        c.g[A0][0] = c.g[V0][0];
        c.g[RA][0] = sx(0x001e80c4);
        c.g[A1][0] = 0x1;
        if call_ptr(c, 0x0014dd58, 0x001e80c4).is_err() {
            return;
        }
        c.g[A0][0] = c.g[V0][0];
        c.g[RA][0] = sx(0x001e80d0);
        c.g[A1][0] = 0u64;
        if call_ptr(c, 0x00146e98, 0x001e80d0).is_err() {
            return;
        }
        c.g[A1][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
        c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
        c.g[A0][0] = c.lw((c.g[A1][0] as u32).wrapping_add(0x84));
        c.g[V1][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0xc));
        c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
        c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x28));
        c.g[A0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x480));
        let t = c.g[A0][0] == 0u64;

        if t {
            break 'b_1e80fc;
        } else {
            c.cycles += 2;
            c.g[AT][0] = 0x3f800000;
            c.mtc1(1, 20);
            break 'b_1e80fc;
        }
    }
    'b_1e8148: {
        c.cycles += 8;
        c.g[RA][0] = sx(0x001e8104);
        c.g[A0][0] = c.g[S0][0];
        if call_ptr(c, 0x0020e900, 0x001e8104).is_err() {
            return;
        }
        c.lwc1(0, (c.g[S0][0] as u32).wrapping_add(0x9c));
        c.lwc1(1, (c.g[GP][0] as u32).wrapping_sub(0x578c));
        c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0xa0));
        c.add_s(0, 0, 1);
        let t = c.g[V0][0] == 0u64;
        c.swc1(0, (c.g[S0][0] as u32).wrapping_add(0x9c));
        if t {
            break 'b_1e8148;
        } else {
            c.cycles += 4;
            c.c_le_s(20, 0);
            let t = !c.fcc();
            c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
            if t {
                break 'b_1e8148;
            } else {
                c.cycles += 7;
                c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x84));
                c.g[A0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x48));
                c.g[RA][0] = sx(0x001e813c);
                c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x18));
                if call_ptr(c, 0x0039f840, 0x001e813c).is_err() {
                    return;
                }
                c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                c.g[RA][0] = sx(0x001e8148);
                c.g[A0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x84));
                if call_ptr(c, 0x00231320, 0x001e8148).is_err() {
                    return;
                }
                break 'b_1e8148;
            }
        }
    }
    c.cycles += 5;
    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x10));
    c.g[RA][0] = c.ld(c.g[SP][0] as u32);
    c.lwc1(20, (c.g[SP][0] as u32).wrapping_add(0x20));
    let t = c.g[RA][0] as u32;
    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x30));
    c.pc = t;
    return;
}


// ---------------------------------------------------------------------------
// Final-standings screen.


// ---------------------------------------------------------------------------
// Message center.


// ---------------------------------------------------------------------------
// cOVState_ViewPopup_OnWidgetAction (0x00001e5800).


// ---------------------------------------------------------------------------
// cOVState_ViewPopup_GetGroupVariant (0x00001e5aa0).


// ---------------------------------------------------------------------------
// OVScreenMessageCenter_UpdateCountText (0x00001e4758).


// ---------------------------------------------------------------------------
// Message center.



/// A `gp_6`-relative global.
#[inline(always)]
pub(crate) fn gp_6(c: &Cpu, off: i32) -> u32 {
    (c.g[GP][0] as u32).wrapping_add(off as u32)
}

/// An `s32` expression of `v`.
#[inline(always)]
pub(crate) fn s32(v: u64) -> i32 {
    v as u32 as i32
}

// ---------------------------------------------------------------------------
// Functions.



// ---------------------------------------------------------------------------
// MessageCenter_Update (0x1e1458)




// gp - 0x1030: non-zero = updates off


// gp - 0x1028: group table initialised


// gp - 0x1034: clock at the last trigger


// gp + 0x2a74: object whose +0x1c is the clock




// ---------------------------------------------------------------------------
// MessageCenter_EmptyTrigger (0x1e1548)


// GetHashValue32(char*)


// cUIEngine_addScreenByHashName


// cUIScreen_playFrame


// cUIScreen_getObjectByHashName


// cUIText_setUnicodeStringByID


// UIState_ctor


// UIState_dtor
pub(crate) const NET_FE_STATE_CTOR: u32 = 0x001a_8500;

// NetFEState_ctor


// cFEStateBraggingRights_InitPlayerRows

















/// `cFEStateChatRoom_ctor_2(self)` (0x1df580): `NetFEState_ctor`, clear the
/// word at `self+0x6f8`, then the chat-room vtable at `self+8`.
pub fn cfe_state_chat_room_ctor_2(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 16;
        let frame = Frame::open(c, 0x20);
        c.g[A1][0] = 0;
        frame.save(c, S0, 0x10);
        c.g[A2][0] = 0;
        frame.save_ra(c, 0);
        c.g[S0][0] = c.g[A0][0];
        call_ptr(c, NET_FE_STATE_CTOR, 0x001d_f59c)?;
        c.g[V1][0] = 0x0046_ae58;
        c.g[V0][0] = c.g[S0][0];
        Addr(r32(c, S0).wrapping_add(0x6f8)).sw(c, 0);
        let value = c.g[V1][0];
        Addr(r32(c, S0).wrapping_add(8)).sw(c, value);
        frame.restore(c, S0, 0x10);
        frame.restore_ra(c, 0);
        frame.close(c);
        Ok(())
    });
}






























/// `OVScreenFreestyleStandings_Init` (0x001e5b80): the normal entry, converted from the generated body
/// (a `match pc` / labelled-block body: every register, cycle and call kept).
/// Any other `pc` (a resume after an unwound callee or event) runs the
/// generated body (at install: its `__generated` alias).
pub fn f_001e5b80(c: &mut Cpu) {
    // no resume points: the generated body ignores `c.pc` and always starts at the
    // entry, so every pc runs the body below (the guard is not needed).
    guest(c, |c| {
        'b_1e5bec: {
            c.cycles += 23;
            c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x260));
            c.sq(20, (c.g[SP][0] as u32).wrapping_add(0x210));
            c.g[S4][0] = c.g[A0][0];
            c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x240));
            c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x230));
            c.g[A0][0] = 0x470000;
            c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x220));
            c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x1ca0));
            c.sq(21, (c.g[SP][0] as u32).wrapping_add(0x200));
            c.sq(22, (c.g[SP][0] as u32).wrapping_add(0x1f0));
            c.sq(23, (c.g[SP][0] as u32).wrapping_add(0x1e0));
            c.sq(30, (c.g[SP][0] as u32).wrapping_add(0x1d0));
            c.sd((c.g[SP][0] as u32).wrapping_add(0x1c0), c.g[RA][0]);
            c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x250));
            c.g[RA][0] = sx(0x001e5bc0);
            c.g[S0][0] = c.lw((c.g[S4][0] as u32).wrapping_add(0x10));
            call_ptr(c, 0x00317670, 0x001e5bc0)?;
            c.g[A0][0] = c.g[S0][0];
            c.g[A2][0] = c.g[V0][0];
            c.g[A1][0] = c.g[S4][0];
            c.g[RA][0] = sx(0x001e5bd4);
            c.g[A3][0] = 0u64;
            call_ptr(c, 0x00397cc0, 0x001e5bd4)?;
            let t = c.g[V0][0] == 0u64;
            c.sw((c.g[S4][0] as u32).wrapping_add(0x40), c.g[V0][0]);
            if t {
                break 'b_1e5bec;
            } else {
                c.cycles += 4;
                c.g[A0][0] = c.g[V0][0];
                c.g[A1][0] = 0u64;
                c.g[RA][0] = sx(0x001e5bec);
                c.g[A2][0] = 0u64;
                call_ptr(c, 0x0039c870, 0x001e5bec)?;
                break 'b_1e5bec;
            }
        }
        'b_1e5c24: {
            c.cycles += 11;
            c.g[A0][0] = 0x470000;
            c.g[S0][0] = c.lw((c.g[S4][0] as u32).wrapping_add(0x10));
            c.g[RA][0] = sx(0x001e5bfc);
            c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x1c88));
            call_ptr(c, 0x00317670, 0x001e5bfc)?;
            c.g[A0][0] = c.g[S0][0];
            c.g[A2][0] = c.g[V0][0];
            c.g[A1][0] = c.g[S4][0];
            c.g[RA][0] = sx(0x001e5c10);
            c.g[A3][0] = 0u64;
            call_ptr(c, 0x00397cc0, 0x001e5c10)?;
            let t = c.g[V0][0] == 0u64;
            c.g[A1][0] = 0u64;
            if t {
                break 'b_1e5c24;
            } else {
                c.cycles += 3;
                c.g[A0][0] = c.g[V0][0];
                c.g[RA][0] = sx(0x001e5c24);
                c.g[A2][0] = 0u64;
                call_ptr(c, 0x0039c870, 0x001e5c24)?;
                break 'b_1e5c24;
            }
        }
        'b_1e5d40: {
            'b_1e5d14: {
                'b_1e5d0c: {
                    'b_1e5cfc: {
                        c.cycles += 39;
                        c.g[A0][0] = c.g[S4][0];
                        c.g[RA][0] = sx(0x001e5c30);
                        c.g[S0][0] = 0x530000;
                        call_ptr(c, 0x0020a380, 0x001e5c30)?;
                        c.g[RA][0] = sx(0x001e5c38);
                        c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x5bc8));
                        call_ptr(c, 0x0014dc80, 0x001e5c38)?;
                        c.g[A0][0] = c.g[V0][0];
                        c.g[RA][0] = sx(0x001e5c44);
                        c.g[A1][0] = 0u64;
                        call_ptr(c, 0x0014dd58, 0x001e5c44)?;
                        c.g[RA][0] = sx(0x001e5c4c);
                        c.g[S1][0] = c.g[V0][0];
                        call_ptr(c, 0x0014dc80, 0x001e5c4c)?;
                        c.g[A0][0] = c.g[V0][0];
                        c.g[RA][0] = sx(0x001e5c58);
                        c.g[A1][0] = 0x1;
                        call_ptr(c, 0x0014dd58, 0x001e5c58)?;
                        c.g[RA][0] = sx(0x001e5c60);
                        c.sw((c.g[SP][0] as u32).wrapping_add(0x190), c.g[V0][0]);
                        call_ptr(c, 0x0014dc80, 0x001e5c60)?;
                        c.g[A0][0] = c.g[V0][0];
                        c.g[RA][0] = sx(0x001e5c6c);
                        c.g[A1][0] = 0x2;
                        call_ptr(c, 0x0014dd58, 0x001e5c6c)?;
                        c.sw((c.g[SP][0] as u32).wrapping_add(0x194), c.g[V0][0]);
                        c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                        c.g[A0][0] = 0x470000;
                        c.g[S0][0] = c.lb((c.g[S0][0] as u32).wrapping_add(0x48));
                        c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x1c78));
                        c.g[S6][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0xc0));
                        c.g[V0][0] = c.lw(c.g[S6][0] as u32);
                        c.g[RA][0] = sx(0x001e5c90);
                        c.sw((c.g[SP][0] as u32).wrapping_add(0x198), c.g[V0][0]);
                        call_ptr(c, 0x00317670, 0x001e5c90)?;
                        c.g[A0][0] = c.lw((c.g[S4][0] as u32).wrapping_add(0x40));
                        c.g[RA][0] = sx(0x001e5c9c);
                        c.g[A1][0] = c.g[V0][0];
                        call_ptr(c, 0x0039d860, 0x001e5c9c)?;
                        c.g[A0][0] = c.g[S1][0];
                        c.g[RA][0] = sx(0x001e5ca8);
                        c.g[S2][0] = c.g[V0][0];
                        call_ptr(c, 0x00144bf0, 0x001e5ca8)?;
                        c.g[A1][0] = c.g[V0][0];
                        c.g[RA][0] = sx(0x001e5cb4);
                        c.g[A0][0] = c.g[SP][0];
                        call_ptr(c, 0x002c2540, 0x001e5cb4)?;
                        c.g[V0][0] = 0x2;
                        let t = c.g[S0][0] == c.g[V0][0];
                        c.g[A3][0] = 0u64;
                        if t {
                            break 'b_1e5cfc;
                        } else {
                            'b_1e5cf0: {
                                'b_1e5cdc: {
                                    c.cycles += 3;
                                    c.g[V0][0] = ((c.g[S0][0] as i64) < 3i64) as u64;
                                    let t = c.g[V0][0] == 0u64;
                                    c.g[V0][0] = 0x1;
                                    if t {
                                        break 'b_1e5cdc;
                                    } else {
                                        c.cycles += 2;
                                        let t = c.g[S0][0] == c.g[V0][0];
                                        c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                                        if t {
                                            break 'b_1e5cf0;
                                        } else {
                                            c.cycles += 2;
                                            let t = true;
                                            c.g[S0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x70));
                                            if t {
                                                break 'b_1e5d40;
                                            } else {
                                                break 'b_1e5cdc;
                                            }
                                        }
                                    }
                                }
                                c.cycles += 3;
                                c.g[V0][0] = 0x3;
                                let t = c.g[S0][0] == c.g[V0][0];
                                c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                                if t {
                                    break 'b_1e5d0c;
                                } else {
                                    c.cycles += 2;
                                    let t = true;
                                    c.g[S0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x70));
                                    if t {
                                        break 'b_1e5d40;
                                    } else {
                                        break 'b_1e5cf0;
                                    }
                                }
                            }
                            c.cycles += 3;
                            c.g[A0][0] = 0x470000;
                            let t = true;
                            c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x1c68));
                            if t {
                                break 'b_1e5d14;
                            } else {
                                break 'b_1e5cfc;
                            }
                        }
                    }
                    c.cycles += 4;
                    c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                    c.g[A0][0] = 0x470000;
                    let t = true;
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x1c58));
                    if t {
                        break 'b_1e5d14;
                    } else {
                        break 'b_1e5d0c;
                    }
                }
                c.cycles += 2;
                c.g[A0][0] = 0x470000;
                c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x1c40));
                break 'b_1e5d14;
            }
            c.cycles += 11;
            c.g[S0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x8c));
            c.g[S1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x4));
            c.g[V0][0] = c.lh((c.g[S1][0] as u32).wrapping_add(0x20));
            c.g[RA][0] = sx(0x001e5d28);
            c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[V0][0] as u32));
            call_ptr(c, 0x00317670, 0x001e5d28)?;
            c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x24));
            c.g[A0][0] = c.g[S0][0];
            let t = c.g[V1][0] as u32;
            c.g[RA][0] = sx(0x001e5d38);
            c.g[A1][0] = c.g[V0][0];
            call_ptr(c, t, 0x001e5d38)?;
            c.g[A3][0] = c.g[V0][0];
            c.g[S0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x70));
            break 'b_1e5d40;
        }
        'b_1e5de4: {
            'b_1e5dcc: {
                'b_1e5d9c: {
                    c.cycles += 19;
                    c.g[A1][0] = 0x4a0000;
                    c.g[A2][0] = c.g[SP][0];
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x2140));
                    c.g[RA][0] = sx(0x001e5d54);
                    c.g[A0][0] = c.g[S0][0];
                    call_ptr(c, 0x002c27c0, 0x001e5d54)?;
                    c.g[A0][0] = c.g[S2][0];
                    c.g[RA][0] = sx(0x001e5d60);
                    c.g[A1][0] = c.g[S0][0];
                    call_ptr(c, 0x003a0e90, 0x001e5d60)?;
                    c.g[A0][0] = 0x4a0000;
                    c.g[RA][0] = sx(0x001e5d6c);
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x2148));
                    call_ptr(c, 0x00317670, 0x001e5d6c)?;
                    c.g[A0][0] = c.lw((c.g[S4][0] as u32).wrapping_add(0x40));
                    c.g[RA][0] = sx(0x001e5d78);
                    c.g[A1][0] = c.g[V0][0];
                    call_ptr(c, 0x0039d860, 0x001e5d78)?;
                    c.g[S2][0] = c.g[V0][0];
                    c.g[V1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x198));
                    c.g[V0][0] = 0x1;
                    let t = c.g[V1][0] == c.g[V0][0];
                    c.g[V0][0] = 0x2;
                    if t {
                        break 'b_1e5d9c;
                    } else {
                        c.cycles += 2;
                        let t = c.g[V1][0] == c.g[V0][0];
                        c.g[A0][0] = 0x470000;
                        if t {
                            break 'b_1e5dcc;
                        } else {
                            c.cycles += 2;
                            let t = true;
                            c.g[A0][0] = 0x4a0000;
                            if t {
                                break 'b_1e5de4;
                            } else {
                                break 'b_1e5d9c;
                            }
                        }
                    }
                }
                c.cycles += 12;
                c.g[A0][0] = 0x470000;
                c.g[RA][0] = sx(0x001e5da8);
                c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x1c30));
                call_ptr(c, 0x00317670, 0x001e5da8)?;
                c.g[A1][0] = c.g[V0][0];
                c.g[RA][0] = sx(0x001e5db4);
                c.g[A0][0] = c.g[S2][0];
                call_ptr(c, 0x003a1000, 0x001e5db4)?;
                c.g[A1][0] = 0x4a0000;
                c.g[A0][0] = c.g[S4][0];
                c.g[RA][0] = sx(0x001e5dc4);
                c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x2150));
                call_ptr(c, 0x0039e8b8, 0x001e5dc4)?;
                let t = true;
                c.g[A0][0] = 0x4a0000;
                if t {
                    break 'b_1e5de4;
                } else {
                    break 'b_1e5dcc;
                }
            }
            c.cycles += 6;
            c.g[RA][0] = sx(0x001e5dd4);
            c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x1c18));
            call_ptr(c, 0x00317670, 0x001e5dd4)?;
            c.g[A0][0] = c.g[S2][0];
            c.g[RA][0] = sx(0x001e5de0);
            c.g[A1][0] = c.g[V0][0];
            call_ptr(c, 0x003a1000, 0x001e5de0)?;
            c.g[A0][0] = 0x4a0000;
            break 'b_1e5de4;
        }
        'b_1e5e24: {
            c.cycles += 11;
            c.g[RA][0] = sx(0x001e5dec);
            c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x2158));
            call_ptr(c, 0x00317670, 0x001e5dec)?;
            c.g[A0][0] = c.lw((c.g[S4][0] as u32).wrapping_add(0x40));
            c.g[RA][0] = sx(0x001e5df8);
            c.g[A1][0] = c.g[V0][0];
            call_ptr(c, 0x0039d860, 0x001e5df8)?;
            c.g[A0][0] = 0x530000;
            c.g[S2][0] = c.g[V0][0];
            c.g[V1][0] = sx((c.g[A0][0] as u32).wrapping_add(0x5bc8));
            c.g[V0][0] = c.lb((c.g[V1][0] as u32).wrapping_add(0x49));
            let t = c.g[V0][0] == 0u64;
            c.g[A0][0] = 0x470000;
            if t {
                break 'b_1e5e24;
            } else {
                c.cycles += 5;
                c.g[RA][0] = sx(0x001e5e18);
                c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x1c00));
                call_ptr(c, 0x00317670, 0x001e5e18)?;
                c.g[A0][0] = c.g[S2][0];
                c.g[RA][0] = sx(0x001e5e24);
                c.g[A1][0] = c.g[V0][0];
                call_ptr(c, 0x003a1000, 0x001e5e24)?;
                break 'b_1e5e24;
            }
        }
        'b_1e5e48: {
            c.cycles += 4;
            c.g[A2][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x198));
            c.g[V0][0] = 0x1;
            let t = c.g[A2][0] != c.g[V0][0];
            c.sw((c.g[SP][0] as u32).wrapping_add(0x19c), 0u64);
            if t {
                break 'b_1e5e48;
            } else {
                c.cycles += 5;
                c.g[V0][0] = c.lw((c.g[S6][0] as u32).wrapping_add(0x70));
                c.g[A3][0] = c.g[A2][0];
                c.g[V0][0] = c.g[V0][0] ^ 0x3;
                if c.g[V0][0] != 0 {
                    c.g[A3][0] = 0u64;
                }
                c.sw((c.g[SP][0] as u32).wrapping_add(0x19c), c.g[A3][0]);
                break 'b_1e5e48;
            }
        }
        'b_1e61cc: {
            c.cycles += 17;
            c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x190));
            c.g[A1][0] = 0u64;
            c.g[RA][0] = sx(0x001e5e58);
            c.g[S7][0] = 0x1;
            call_ptr(c, 0x00146e98, 0x001e5e58)?;
            c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x190));
            c.g[S0][0] = c.g[V0][0];
            c.g[A1][0] = 0x1;
            c.g[RA][0] = sx(0x001e5e6c);
            c.sw((c.g[SP][0] as u32).wrapping_add(0x1a4), 0u64);
            call_ptr(c, 0x00146e98, 0x001e5e6c)?;
            c.g[T0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x160));
            c.sw((c.g[SP][0] as u32).wrapping_add(0x1a0), c.g[V0][0]);
            c.sw((c.g[SP][0] as u32).wrapping_add(0x1b4), c.g[T0][0]);
            c.g[V0][0] = c.lw((c.g[S6][0] as u32).wrapping_add(0x10));
            c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x2));
            c.g[V0][0] = ((c.g[S7][0] as i64) < (c.g[V0][0] as i64)) as u64;
            let t = c.g[V0][0] == 0u64;
            c.g[FP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x140));
            if t {
                break 'b_1e61cc;
            } else {
                c.cycles += 17;
                c.g[V0][0] = 0x530000;
                c.g[V1][0] = sx((c.g[S0][0] as u32) << 2);
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x66d0));
                c.g[A2][0] = 0x530000;
                c.g[V0][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                c.g[A0][0] = 0x530000;
                c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_add(0x6730));
                c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x6708));
                c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[A2][0] as u32));
                c.g[A3][0] = sx((c.g[SP][0] as u32).wrapping_add(0x170));
                c.sw((c.g[SP][0] as u32).wrapping_add(0x1ac), c.g[V0][0]);
                c.g[S5][0] = c.g[FP][0];
                c.sw((c.g[SP][0] as u32).wrapping_add(0x1a8), c.g[V1][0]);
                c.sw((c.g[SP][0] as u32).wrapping_add(0x1b8), c.g[A0][0]);
                c.sw((c.g[SP][0] as u32).wrapping_add(0x1bc), 0u64);
                c.sw((c.g[SP][0] as u32).wrapping_add(0x1b0), c.g[A3][0]);
                'l_1e5ed0: loop {
                    'b_1e5f80: {
                        'b_1e5f78: {
                            'b_1e5f28: {
                                c.cycles += 18;
                                c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x1b8));
                                c.g[T0][0] = 0x470000;
                                c.g[A1][0] = sx((c.g[T0][0] as u32).wrapping_sub(0x1be8));
                                c.g[A2][0] = c.g[S7][0];
                                c.g[A0][0] = c.g[S5][0];
                                c.g[RA][0] = sx(0x001e5eec);
                                c.g[S3][0] = c.lw(c.g[V0][0] as u32);
                                call_ptr(c, 0x00417828, 0x001e5eec)?;
                                c.g[S0][0] = 0u64;
                                c.g[RA][0] = sx(0x001e5ef8);
                                c.g[A0][0] = c.g[S5][0];
                                call_ptr(c, 0x00317670, 0x001e5ef8)?;
                                c.g[A0][0] = c.lw((c.g[S4][0] as u32).wrapping_add(0x40));
                                c.g[RA][0] = sx(0x001e5f04);
                                c.g[A1][0] = c.g[V0][0];
                                call_ptr(c, 0x0039d860, 0x001e5f04)?;
                                c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x1a8));
                                c.g[A2][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x1bc));
                                c.g[V1][0] = c.lw(c.g[A0][0] as u32);
                                let t = c.g[A2][0] != c.g[V1][0];
                                c.g[S2][0] = c.g[V0][0];
                                if t {
                                    break 'b_1e5f28;
                                } else {
                                    c.cycles += 4;
                                    c.g[A3][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x1ac));
                                    c.g[S0][0] = 0x1;
                                    let t = true;
                                    c.g[V0][0] = c.lw(c.g[A3][0] as u32);
                                    if t {
                                        break 'b_1e5f78;
                                    } else {
                                        break 'b_1e5f28;
                                    }
                                }
                            }
                            c.cycles += 6;
                            c.g[T0][0] = 0x530000;
                            c.g[V0][0] = sx((c.g[T0][0] as u32).wrapping_add(0x5bc8));
                            c.g[V1][0] = c.lb((c.g[V0][0] as u32).wrapping_add(0x49));
                            c.g[V0][0] = 0x2;
                            let t = c.g[V1][0] != c.g[V0][0];
                            c.g[V0][0] = sx((c.g[S3][0] as u32) << 2);
                            if t {
                                break 'b_1e5f80;
                            } else {
                                c.cycles += 9;
                                c.g[V1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x1a0));
                                c.g[A2][0] = 0x530000;
                                c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_add(0x6730));
                                c.g[A3][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x1bc));
                                c.g[A0][0] = sx((c.g[V1][0] as u32) << 2);
                                c.g[V0][0] =
                                    sx((c.g[A0][0] as u32).wrapping_add(c.g[A2][0] as u32));
                                c.g[V1][0] = c.lw(c.g[V0][0] as u32);
                                let t = c.g[A3][0] != c.g[V1][0];
                                c.g[V0][0] = sx((c.g[S3][0] as u32) << 2);
                                if t {
                                    break 'b_1e5f80;
                                } else {
                                    c.cycles += 5;
                                    c.g[T0][0] = 0x530000;
                                    c.g[S0][0] = 0x1;
                                    c.g[T0][0] = sx((c.g[T0][0] as u32).wrapping_add(0x66d0));
                                    c.g[V1][0] =
                                        sx((c.g[A0][0] as u32).wrapping_add(c.g[T0][0] as u32));
                                    c.g[V0][0] = c.lw(c.g[V1][0] as u32);
                                    break 'b_1e5f78;
                                }
                            }
                        }
                        c.cycles += 2;
                        if c.g[V0][0] == 0 {
                            c.g[S0][0] = 0u64;
                        }
                        c.g[V0][0] = sx((c.g[S3][0] as u32) << 2);
                        break 'b_1e5f80;
                    }
                    'b_1e6030: {
                        'b_1e6004: {
                            'b_1e6000: {
                                c.cycles += 21;
                                c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x194));
                                c.g[V1][0] =
                                    sx((c.g[S6][0] as u32).wrapping_add(c.g[V0][0] as u32));
                                c.g[V0][0] = c.g[V1][0];
                                c.g[A2][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x40));
                                c.g[RA][0] = sx(0x001e5f98);
                                c.g[A1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x18));
                                call_ptr(c, 0x0014eec8, 0x001e5f98)?;
                                c.g[A1][0] = c.g[V0][0];
                                c.g[RA][0] = sx(0x001e5fa4);
                                c.g[A0][0] = c.g[S2][0];
                                call_ptr(c, 0x003a0c50, 0x001e5fa4)?;
                                c.g[A1][0] = 0x470000;
                                c.g[A2][0] = c.g[S7][0];
                                c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x1bd8));
                                c.g[RA][0] = sx(0x001e5fb8);
                                c.g[A0][0] = c.g[S5][0];
                                call_ptr(c, 0x00417828, 0x001e5fb8)?;
                                c.g[RA][0] = sx(0x001e5fc0);
                                c.g[A0][0] = c.g[S5][0];
                                call_ptr(c, 0x00317670, 0x001e5fc0)?;
                                c.g[A0][0] = c.lw((c.g[S4][0] as u32).wrapping_add(0x40));
                                c.g[RA][0] = sx(0x001e5fcc);
                                c.g[A1][0] = c.g[V0][0];
                                call_ptr(c, 0x0039d860, 0x001e5fcc)?;
                                let t = c.g[S0][0] == 0u64;
                                c.g[S2][0] = c.g[V0][0];
                                if t {
                                    break 'b_1e6000;
                                } else {
                                    c.cycles += 4;
                                    c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x198));
                                    c.g[V1][0] = 0x1;
                                    if c.g[V0][0] != c.g[V1][0] {
                                        c.g[A0][0] = c.g[S6][0];
                                        break 'b_1e6004;
                                    } else {
                                        c.cycles += 7;
                                        c.g[A2][0] = 0x4a0000;
                                        c.g[A0][0] = c.g[S2][0];
                                        c.g[RA][0] = sx(0x001e5ff4);
                                        c.g[A1][0] = sx((c.g[A2][0] as u32).wrapping_add(0x2160));
                                        call_ptr(c, 0x003a0c50, 0x001e5ff4)?;
                                        c.g[A3][0] = 0x1;
                                        let t = true;
                                        c.sw((c.g[SP][0] as u32).wrapping_add(0x1a4), c.g[A3][0]);
                                        if t {
                                            break 'b_1e6030;
                                        } else {
                                            break 'b_1e6000;
                                        }
                                    }
                                }
                            }
                            c.cycles += 1;
                            c.g[A0][0] = c.g[S6][0];
                            break 'b_1e6004;
                        }
                        c.cycles += 11;
                        c.g[A1][0] = c.g[S3][0];
                        c.g[RA][0] = sx(0x001e6010);
                        c.g[A2][0] = 0u64;
                        call_ptr(c, 0x00238590, 0x001e6010)?;
                        c.g[T0][0] = 0x4a0000;
                        c.g[A0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x160));
                        c.g[A1][0] = sx((c.g[T0][0] as u32).wrapping_add(0x2138));
                        c.g[RA][0] = sx(0x001e6024);
                        c.g[A2][0] = c.g[V0][0];
                        call_ptr(c, 0x00417828, 0x001e6024)?;
                        c.g[A0][0] = c.g[S2][0];
                        c.g[RA][0] = sx(0x001e6030);
                        c.g[A1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x160));
                        call_ptr(c, 0x003a0c50, 0x001e6030)?;
                        break 'b_1e6030;
                    }
                    'b_1e61a4: {
                        'b_1e61a0: {
                            'b_1e617c: {
                                'b_1e60a0: {
                                    c.cycles += 26;
                                    c.g[A1][0] = 0x470000;
                                    c.g[A2][0] = c.g[S7][0];
                                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x1bc8));
                                    c.g[RA][0] = sx(0x001e6044);
                                    c.g[A0][0] = c.g[S5][0];
                                    call_ptr(c, 0x00417828, 0x001e6044)?;
                                    c.g[RA][0] = sx(0x001e604c);
                                    c.g[A0][0] = c.g[S5][0];
                                    call_ptr(c, 0x00317670, 0x001e604c)?;
                                    c.g[A0][0] = c.lw((c.g[S4][0] as u32).wrapping_add(0x40));
                                    c.g[RA][0] = sx(0x001e6058);
                                    c.g[A1][0] = c.g[V0][0];
                                    call_ptr(c, 0x0039d860, 0x001e6058)?;
                                    c.g[A1][0] = 0x470000;
                                    c.g[A2][0] = c.g[S7][0];
                                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x1bb8));
                                    c.g[A0][0] = c.g[S5][0];
                                    c.g[RA][0] = sx(0x001e6070);
                                    c.g[S2][0] = c.g[V0][0];
                                    call_ptr(c, 0x00417828, 0x001e6070)?;
                                    c.g[RA][0] = sx(0x001e6078);
                                    c.g[A0][0] = c.g[S5][0];
                                    call_ptr(c, 0x00317670, 0x001e6078)?;
                                    c.g[A0][0] = c.lw((c.g[S4][0] as u32).wrapping_add(0x40));
                                    c.g[RA][0] = sx(0x001e6084);
                                    c.g[A1][0] = c.g[V0][0];
                                    call_ptr(c, 0x0039d860, 0x001e6084)?;
                                    c.g[S1][0] = c.g[V0][0];
                                    c.g[V1][0] = 0x2;
                                    c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x198));
                                    let t = c.g[V0][0] == c.g[V1][0];
                                    c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x19c));
                                    if t {
                                        break 'b_1e60a0;
                                    } else {
                                        c.cycles += 2;
                                        let t = c.g[A0][0] == 0u64;
                                        c.g[A3][0] = 0x4a0000;
                                        if t {
                                            break 'b_1e617c;
                                        } else {
                                            break 'b_1e60a0;
                                        }
                                    }
                                }
                                'b_1e60dc: {
                                    c.cycles += 2;
                                    let t = c.g[S0][0] == 0u64;
                                    c.g[A2][0] = 0x4a0000;
                                    if t {
                                        break 'b_1e60dc;
                                    } else {
                                        c.cycles += 13;
                                        c.g[A0][0] = c.g[S2][0];
                                        c.g[RA][0] = sx(0x001e60b4);
                                        c.g[A1][0] = sx((c.g[A2][0] as u32).wrapping_add(0x2160));
                                        call_ptr(c, 0x003a0c50, 0x001e60b4)?;
                                        c.g[A3][0] = 0x1;
                                        c.g[A1][0] = 0u64;
                                        c.sw((c.g[SP][0] as u32).wrapping_add(0x1a4), c.g[A3][0]);
                                        c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                                        c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x48));
                                        c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x4c));
                                        let t = c.g[V1][0] as u32;
                                        c.g[RA][0] = sx(0x001e60d4);
                                        c.g[A0][0] =
                                            sx((c.g[S1][0] as u32).wrapping_add(c.g[A0][0] as u32));
                                        call_ptr(c, t, 0x001e60d4)?;
                                        let t = true;
                                        c.g[V0][0] = c.lw((c.g[S6][0] as u32).wrapping_add(0x10));
                                        if t {
                                            break 'b_1e61a4;
                                        } else {
                                            break 'b_1e60dc;
                                        }
                                    }
                                }
                                c.cycles += 32;
                                c.g[A0][0] = c.g[S6][0];
                                c.g[A1][0] = c.g[S3][0];
                                c.g[RA][0] = sx(0x001e60ec);
                                c.g[A2][0] = 0x1;
                                call_ptr(c, 0x00238590, 0x001e60ec)?;
                                c.g[A0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x160));
                                c.g[A1][0] = sx((c.g[GP][0] as u32).wrapping_sub(0xfb8));
                                c.g[RA][0] = sx(0x001e60fc);
                                c.g[A2][0] = c.g[V0][0];
                                call_ptr(c, 0x00417828, 0x001e60fc)?;
                                c.g[A1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x160));
                                c.g[RA][0] = sx(0x001e6108);
                                c.g[A0][0] = c.g[S2][0];
                                call_ptr(c, 0x003a0c50, 0x001e6108)?;
                                c.g[A0][0] = c.g[S6][0];
                                c.g[A1][0] = c.g[S3][0];
                                c.g[RA][0] = sx(0x001e6118);
                                c.g[A2][0] = 0u64;
                                call_ptr(c, 0x00238590, 0x001e6118)?;
                                c.g[S0][0] = c.g[V0][0];
                                c.g[A1][0] = c.g[S3][0];
                                c.g[A0][0] = c.g[S6][0];
                                c.g[RA][0] = sx(0x001e612c);
                                c.g[A2][0] = 0x1;
                                call_ptr(c, 0x00238590, 0x001e612c)?;
                                c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x1b0));
                                c.g[A1][0] = sx((c.g[GP][0] as u32).wrapping_sub(0xfb8));
                                c.g[RA][0] = sx(0x001e613c);
                                c.g[A2][0] =
                                    sx((c.g[S0][0] as u32).wrapping_add(c.g[V0][0] as u32));
                                call_ptr(c, 0x00417828, 0x001e613c)?;
                                c.g[A1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x1b0));
                                c.g[RA][0] = sx(0x001e6148);
                                c.g[A0][0] = c.g[S1][0];
                                call_ptr(c, 0x003a0c50, 0x001e6148)?;
                                c.g[T0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x1a8));
                                c.g[V1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x1bc));
                                c.g[V0][0] = c.lw(c.g[T0][0] as u32);
                                if c.g[V1][0] != c.g[V0][0] {
                                    c.g[V0][0] = c.lw((c.g[S6][0] as u32).wrapping_add(0x10));
                                    break 'b_1e61a4;
                                } else {
                                    c.cycles += 3;
                                    c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x19c));
                                    let t = c.g[A0][0] == 0u64;
                                    c.g[A2][0] = 0x4a0000;
                                    if t {
                                        break 'b_1e61a0;
                                    } else {
                                        c.cycles += 5;
                                        c.g[A0][0] = c.g[S2][0];
                                        c.g[RA][0] = sx(0x001e6174);
                                        c.g[A1][0] = sx((c.g[A2][0] as u32).wrapping_add(0x2168));
                                        call_ptr(c, 0x003a0c50, 0x001e6174)?;
                                        let t = true;
                                        c.g[V0][0] = c.lw((c.g[S6][0] as u32).wrapping_add(0x10));
                                        if t {
                                            break 'b_1e61a4;
                                        } else {
                                            break 'b_1e617c;
                                        }
                                    }
                                }
                            }
                            c.cycles += 9;
                            c.g[A0][0] = c.g[S2][0];
                            c.g[RA][0] = sx(0x001e6188);
                            c.g[A1][0] = sx((c.g[A3][0] as u32).wrapping_add(0x2168));
                            call_ptr(c, 0x003a0c50, 0x001e6188)?;
                            c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                            c.g[A1][0] = 0u64;
                            c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x48));
                            c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x4c));
                            let t = c.g[V1][0] as u32;
                            c.g[RA][0] = sx(0x001e61a0);
                            c.g[A0][0] = sx((c.g[S1][0] as u32).wrapping_add(c.g[A0][0] as u32));
                            call_ptr(c, t, 0x001e61a0)?;
                            break 'b_1e61a0;
                        }
                        c.cycles += 1;
                        c.g[V0][0] = c.lw((c.g[S6][0] as u32).wrapping_add(0x10));
                        break 'b_1e61a4;
                    }
                    c.cycles += 10;
                    c.g[S7][0] = sx((c.g[S7][0] as u32).wrapping_add(0x1));
                    c.g[T0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x1b8));
                    c.g[V1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x1bc));
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x2));
                    c.g[T0][0] = sx((c.g[T0][0] as u32).wrapping_add(0x4));
                    c.g[V0][0] = ((c.g[S7][0] as i64) < (c.g[V0][0] as i64)) as u64;
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x1));
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x1b8), c.g[T0][0]);
                    let t = c.g[V0][0] != 0u64;
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x1bc), c.g[V1][0]);
                    if t {
                        if event_due(c) {
                            deliver_event_here(c, 0x001e5ed0);
                        }
                        continue 'l_1e5ed0;
                    } else {
                        break 'b_1e61cc;
                    }
                }
            }
        }
        c.cycles += 7;
        c.g[V0][0] = 0x530000;
        c.g[S1][0] = 0xffffffffffffffff;
        c.g[S5][0] = sx((c.g[V0][0] as u32).wrapping_add(0x6730));
        c.g[S0][0] = 0x1;
        c.g[S3][0] = 0x5;
        c.g[S2][0] = 0x1;
        c.g[A2][0] = 0x470000;
        'l_1e61e8: loop {
            'b_1e6260: {
                'b_1e6254: {
                    'b_1e6250: {
                        c.cycles += 15;
                        c.g[A0][0] = c.g[FP][0];
                        c.g[A1][0] = sx((c.g[A2][0] as u32).wrapping_sub(0x1ba8));
                        c.g[RA][0] = sx(0x001e61f8);
                        c.g[A2][0] = c.g[S0][0];
                        call_ptr(c, 0x00417828, 0x001e61f8)?;
                        c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x190));
                        c.g[RA][0] = sx(0x001e6204);
                        c.g[A1][0] = 0u64;
                        call_ptr(c, 0x00146e98, 0x001e6204)?;
                        c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
                        c.g[A0][0] = c.g[S3][0];
                        c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[S5][0] as u32));
                        c.g[A3][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x198));
                        c.g[V1][0] = c.lw(c.g[V0][0] as u32);
                        c.g[V0][0] = ((c.g[V1][0] as i64) < 6i64) as u64;
                        let t = c.g[A3][0] != c.g[S2][0];
                        if c.g[V0][0] != 0 {
                            c.g[A0][0] = c.g[V1][0];
                        }
                        if t {
                            break 'b_1e6250;
                        } else {
                            c.cycles += 3;
                            c.g[V0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x1));
                            let t = c.g[V0][0] != c.g[S0][0];
                            c.g[A0][0] = c.g[S4][0];
                            if t {
                                break 'b_1e6254;
                            } else {
                                c.cycles += 3;
                                c.g[T0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x1a4));
                                let t = c.g[T0][0] != 0u64;

                                if t {
                                    break 'b_1e6254;
                                } else {
                                    c.cycles += 5;
                                    c.g[S1][0] = c.g[S0][0];
                                    c.g[RA][0] = sx(0x001e6248);
                                    c.g[A1][0] = c.g[FP][0];
                                    call_ptr(c, 0x0039e948, 0x001e6248)?;
                                    let t = true;
                                    c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x1));
                                    if t {
                                        break 'b_1e6260;
                                    } else {
                                        break 'b_1e6250;
                                    }
                                }
                            }
                        }
                    }
                    c.cycles += 1;
                    c.g[A0][0] = c.g[S4][0];
                    break 'b_1e6254;
                }
                c.cycles += 3;
                c.g[RA][0] = sx(0x001e625c);
                c.g[A1][0] = c.g[FP][0];
                call_ptr(c, 0x0039e8b8, 0x001e625c)?;
                c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x1));
                break 'b_1e6260;
            }
            c.cycles += 3;
            c.g[V0][0] = ((c.g[S0][0] as i64) < 7i64) as u64;
            let t = c.g[V0][0] != 0u64;
            c.g[A2][0] = 0x470000;
            if t {
                if event_due(c) {
                    deliver_event_here(c, 0x001e61e8);
                }
                continue 'l_1e61e8;
            } else {
                'b_1e62b8: {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x19c));
                    let t = c.g[V0][0] == 0u64;
                    c.g[V1][0] = 0x470000;
                    if t {
                        break 'b_1e62b8;
                    } else {
                        c.cycles += 16;
                        c.g[A2][0] = c.g[S1][0];
                        c.g[A1][0] = sx((c.g[V1][0] as u32).wrapping_sub(0x1ba8));
                        c.g[RA][0] = sx(0x001e6288);
                        c.g[A0][0] = c.g[FP][0];
                        call_ptr(c, 0x00417828, 0x001e6288)?;
                        c.g[RA][0] = sx(0x001e6290);
                        c.g[A0][0] = c.g[FP][0];
                        call_ptr(c, 0x00317670, 0x001e6290)?;
                        c.g[A0][0] = c.lw((c.g[S4][0] as u32).wrapping_add(0x40));
                        c.g[RA][0] = sx(0x001e629c);
                        c.g[A1][0] = c.g[V0][0];
                        call_ptr(c, 0x0039d860, 0x001e629c)?;
                        c.g[A0][0] = 0x470000;
                        c.g[S0][0] = c.g[V0][0];
                        c.g[RA][0] = sx(0x001e62ac);
                        c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x1b98));
                        call_ptr(c, 0x00317670, 0x001e62ac)?;
                        c.g[A0][0] = c.g[S0][0];
                        c.g[RA][0] = sx(0x001e62b8);
                        c.g[A1][0] = c.g[V0][0];
                        call_ptr(c, 0x003a1000, 0x001e62b8)?;
                        break 'b_1e62b8;
                    }
                }
                'b_1e6384: {
                    'b_1e6380: {
                        'b_1e6324: {
                            c.cycles += 25;
                            c.g[V0][0] = 0x470000;
                            c.g[A0][0] = c.g[S4][0];
                            c.g[S1][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x1b60));
                            c.g[V0][0] = 0x470000;
                            c.g[V1][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x1b78));
                            c.ldl(6, (c.g[V1][0] as u32).wrapping_add(0x7));
                            c.ldr(6, c.g[V1][0] as u32);
                            c.ldl(7, (c.g[V1][0] as u32).wrapping_add(0xf));
                            c.ldr(7, (c.g[V1][0] as u32).wrapping_add(0x8));
                            c.g[T0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x10));
                            c.sdl(6, (c.g[SP][0] as u32).wrapping_add(0x147));
                            c.sdr(6, (c.g[SP][0] as u32).wrapping_add(0x140));
                            c.sdl(7, (c.g[SP][0] as u32).wrapping_add(0x14f));
                            c.sdr(7, (c.g[SP][0] as u32).wrapping_add(0x148));
                            c.sw((c.g[SP][0] as u32).wrapping_add(0x150), c.g[T0][0]);
                            c.g[RA][0] = sx(0x001e62fc);
                            c.g[A1][0] = c.g[S1][0];
                            call_ptr(c, 0x0039e8b8, 0x001e62fc)?;
                            c.g[V0][0] = 0x470000;
                            c.g[A0][0] = c.g[S4][0];
                            c.g[S0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x1b50));
                            c.g[RA][0] = sx(0x001e6310);
                            c.g[A1][0] = c.g[S0][0];
                            call_ptr(c, 0x0039e8b8, 0x001e6310)?;
                            c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x1a4));
                            let t = c.g[A0][0] == 0u64;
                            c.g[V0][0] = 0x2;
                            if t {
                                break 'b_1e6324;
                            } else {
                                c.cycles += 2;
                                let t = true;
                                c.sw((c.g[SP][0] as u32).wrapping_add(0x140), c.g[V0][0]);
                                if t {
                                    break 'b_1e6380;
                                } else {
                                    break 'b_1e6324;
                                }
                            }
                        }
                        c.cycles += 3;
                        c.g[A2][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x198));
                        let t = c.g[A2][0] != c.g[V0][0];
                        c.g[V0][0] = 0x440000;
                        if t {
                            break 'b_1e6384;
                        } else {
                            'b_1e6370: {
                                c.cycles += 11;
                                c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x190));
                                c.g[RA][0] = sx(0x001e633c);
                                c.g[A1][0] = 0u64;
                                call_ptr(c, 0x00146e98, 0x001e633c)?;
                                c.g[A3][0] = 0x530000;
                                c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
                                c.g[V1][0] = sx((c.g[A3][0] as u32).wrapping_add(0x6730));
                                c.g[V0][0] =
                                    sx((c.g[V0][0] as u32).wrapping_add(c.g[V1][0] as u32));
                                c.g[A0][0] = c.lw(c.g[V0][0] as u32);
                                c.g[A0][0] = ((c.g[A0][0] as i64) < 3i64) as u64;
                                if c.g[A0][0] == 0u64 {
                                    c.g[A1][0] = c.g[S0][0];
                                    break 'b_1e6370;
                                } else {
                                    c.cycles += 5;
                                    c.g[A1][0] = c.g[S1][0];
                                    c.g[RA][0] = sx(0x001e6368);
                                    c.g[A0][0] = c.g[S4][0];
                                    call_ptr(c, 0x0039e948, 0x001e6368)?;
                                    let t = true;
                                    c.g[V0][0] = 0x440000;
                                    if t {
                                        break 'b_1e6384;
                                    } else {
                                        break 'b_1e6370;
                                    }
                                }
                            }
                            c.cycles += 4;
                            c.g[RA][0] = sx(0x001e6378);
                            c.g[A0][0] = c.g[S4][0];
                            call_ptr(c, 0x0039e948, 0x001e6378)?;
                            c.g[T0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x198));
                            c.sw((c.g[SP][0] as u32).wrapping_add(0x140), c.g[T0][0]);
                            break 'b_1e6380;
                        }
                    }
                    c.cycles += 1;
                    c.g[V0][0] = 0x440000;
                    break 'b_1e6384;
                }
                c.cycles += 5;
                c.g[S3][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x1b4));
                c.g[S7][0] = sx((c.g[V0][0] as u32).wrapping_add(0x1d10));
                c.g[S1][0] = c.g[FP][0];
                c.g[S2][0] = 0u64;
                c.g[S5][0] = 0x470000;
                'l_1e6398: loop {
                    'b_1e6468: {
                        c.cycles += 13;
                        c.g[V0][0] = 0x470000;
                        c.g[A2][0] = c.g[S2][0];
                        c.g[A1][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x1b40));
                        c.g[RA][0] = sx(0x001e63ac);
                        c.g[A0][0] = c.g[S3][0];
                        call_ptr(c, 0x00417828, 0x001e63ac)?;
                        c.g[RA][0] = sx(0x001e63b4);
                        c.g[A0][0] = c.g[S3][0];
                        call_ptr(c, 0x00317670, 0x001e63b4)?;
                        c.g[A0][0] = c.lw((c.g[S4][0] as u32).wrapping_add(0x40));
                        c.g[RA][0] = sx(0x001e63c0);
                        c.g[A1][0] = c.g[V0][0];
                        call_ptr(c, 0x0039d860, 0x001e63c0)?;
                        c.g[S0][0] = c.g[V0][0];
                        let t = c.g[S0][0] == 0u64;
                        c.g[V0][0] = ((c.g[S2][0] as i64) < 5i64) as u64;
                        if t {
                            break 'b_1e6468;
                        } else {
                            'b_1e643c: {
                                c.cycles += 2;
                                if c.g[V0][0] == 0u64 {
                                    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x8));
                                    break 'b_1e643c;
                                } else {
                                    'b_1e6434: {
                                        c.cycles += 10;
                                        c.g[V0][0] = c.lw(c.g[S1][0] as u32);
                                        c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
                                        c.g[V0][0] =
                                            sx((c.g[V0][0] as u32).wrapping_add(c.g[S7][0] as u32));
                                        c.g[RA][0] = sx(0x001e63e8);
                                        c.g[A0][0] = c.lw(c.g[V0][0] as u32);
                                        call_ptr(c, 0x00317670, 0x001e63e8)?;
                                        c.g[A1][0] = c.g[V0][0];
                                        c.g[RA][0] = sx(0x001e63f4);
                                        c.g[A0][0] = c.g[S0][0];
                                        call_ptr(c, 0x003a1000, 0x001e63f4)?;
                                        if c.g[S2][0] != 0u64 {
                                            c.g[V0][0] = c.lw(c.g[S1][0] as u32);
                                            break 'b_1e6434;
                                        } else {
                                            c.cycles += 4;
                                            c.g[V1][0] =
                                                c.lw((c.g[SP][0] as u32).wrapping_add(0x140));
                                            c.g[V0][0] = 0x1;
                                            if c.g[V1][0] != c.g[V0][0] {
                                                c.g[V0][0] = c.lw(c.g[S1][0] as u32);
                                                break 'b_1e6434;
                                            } else {
                                                c.cycles += 4;
                                                c.g[V1][0] =
                                                    c.lw((c.g[S6][0] as u32).wrapping_add(0x70));
                                                c.g[V0][0] = 0x3;
                                                if c.g[V1][0] != c.g[V0][0] {
                                                    c.g[V0][0] = c.lw(c.g[S1][0] as u32);
                                                    break 'b_1e6434;
                                                } else {
                                                    c.cycles += 6;
                                                    c.g[RA][0] = sx(0x001e6424);
                                                    c.g[A0][0] =
                                                        sx((c.g[S5][0] as u32)
                                                            .wrapping_sub(0x1b30));
                                                    call_ptr(c, 0x00317670, 0x001e6424)?;
                                                    c.g[A1][0] = c.g[V0][0];
                                                    c.g[RA][0] = sx(0x001e6430);
                                                    c.g[A0][0] = c.g[S0][0];
                                                    call_ptr(c, 0x003a1000, 0x001e6430)?;
                                                    c.g[V0][0] = c.lw(c.g[S1][0] as u32);
                                                    break 'b_1e6434;
                                                }
                                            }
                                        }
                                    }
                                    c.cycles += 2;
                                    let t = true;
                                    c.sw((c.g[S0][0] as u32).wrapping_add(0x18), c.g[V0][0]);
                                    if t {
                                        break 'b_1e6468;
                                    } else {
                                        break 'b_1e643c;
                                    }
                                }
                            }
                            c.cycles += 11;
                            c.g[A1][0] = 0u64;
                            c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x48));
                            c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x4c));
                            let t = c.g[V1][0] as u32;
                            c.g[RA][0] = sx(0x001e6450);
                            c.g[A0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                            call_ptr(c, t, 0x001e6450)?;
                            c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x8));
                            c.g[A1][0] = 0x1;
                            c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x40));
                            c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x44));
                            let t = c.g[V1][0] as u32;
                            c.g[RA][0] = sx(0x001e6468);
                            c.g[A0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                            call_ptr(c, t, 0x001e6468)?;
                            break 'b_1e6468;
                        }
                    }
                    c.cycles += 4;
                    c.g[S2][0] = sx((c.g[S2][0] as u32).wrapping_add(0x1));
                    c.g[V0][0] = ((c.g[S2][0] as i64) < 5i64) as u64;
                    let t = c.g[V0][0] != 0u64;
                    c.g[S1][0] = sx((c.g[S1][0] as u32).wrapping_add(0x4));
                    if t {
                        if event_due(c) {
                            deliver_event_here(c, 0x001e6398);
                        }
                        continue 'l_1e6398;
                    } else {
                        c.cycles += 12;
                        c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x250));
                        c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x240));
                        c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x230));
                        c.lq(19, (c.g[SP][0] as u32).wrapping_add(0x220));
                        c.lq(20, (c.g[SP][0] as u32).wrapping_add(0x210));
                        c.lq(21, (c.g[SP][0] as u32).wrapping_add(0x200));
                        c.lq(22, (c.g[SP][0] as u32).wrapping_add(0x1f0));
                        c.lq(23, (c.g[SP][0] as u32).wrapping_add(0x1e0));
                        c.lq(30, (c.g[SP][0] as u32).wrapping_add(0x1d0));
                        c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x1c0));
                        let t = c.g[RA][0] as u32;
                        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x260));
                        c.pc = t;
                        return Ok(());
                    }
                }
            }
        }
    });
}

/// `OVScreenFinishOv2_Init(self)` (0x1e8200; `cOVState_BASSSP_QUAL_FINISHOV_onCreateScreen`
/// in the peak3 fork): builds the race-finish overlay screen. Adds the screen
/// by hash name to the UI engine (`self+0x10`), stores it at `self+0x40` and
/// plays its first frame, clears `self+0x9c`, flags one object (`+0x90 |= 8`),
/// then hides and re-shows the mode objects: the four result banners by the
/// game mode (`*(world+0xc0)`, unless the event type byte `0x535c10` is 6),
/// the four per-player prompts by the interface 0xd value (+0x14) and the
/// event class byte (`0x535c12`), the six rank markers (`sprintf` of a
/// format, visible only for the player's slot `table[0x536730 + 4*player]`,
/// +1), and a "no rank" marker when the slot is 6 or more. It fills the
/// score text object from a localised format string and the player's score
/// (`0x536640`), shows the other object when interface 8 has a non-negative
/// value (+0x18/+0x1c) and finally hides two result objects for a few
/// situations (class 2, a flag at the player's rider +0x480, event types 9
/// to 11, or mode 1 with +0x70 == 3). Ends by calling `0x294f78` with `0xe`.
/// The body keeps the generated block structure (labels are generated block
/// addresses); the cycle charges are the generated ones.
pub fn ov_screen_finish_ov2_init(c: &mut Cpu) {
    guest(c, |c| {
        'b_1e826c: {
            c.cycles += 23;
            c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x270));
            c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x230));
            c.g[S3][0] = c.g[A0][0];
            c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x250));
            c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x240));
            c.g[A0][0] = 0x470000;
            c.sq(20, (c.g[SP][0] as u32).wrapping_add(0x220));
            c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x1cc0));
            c.sq(21, (c.g[SP][0] as u32).wrapping_add(0x210));
            c.sq(22, (c.g[SP][0] as u32).wrapping_add(0x200));
            c.sq(23, (c.g[SP][0] as u32).wrapping_add(0x1f0));
            c.sq(30, (c.g[SP][0] as u32).wrapping_add(0x1e0));
            c.sd((c.g[SP][0] as u32).wrapping_add(0x1d0), c.g[RA][0]);
            c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x260));
            c.g[RA][0] = sx(0x001e_8240);
            c.g[S0][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0x10));
            call_ptr(c, 0x0031_7670, 0x001e_8240)?;
            c.g[A0][0] = c.g[S0][0];
            c.g[A2][0] = c.g[V0][0];
            c.g[A1][0] = c.g[S3][0];
            c.g[RA][0] = sx(0x001e_8254);
            c.g[A3][0] = 0u64;
            call_ptr(c, 0x0039_7cc0, 0x001e_8254)?;
            let t = c.g[V0][0] == 0u64;
            c.sw((c.g[S3][0] as u32).wrapping_add(0x40), c.g[V0][0]);
            if t {
                break 'b_1e826c;
            } else {
                c.cycles += 4;
                c.g[A0][0] = c.g[V0][0];
                c.g[A1][0] = 0u64;
                c.g[RA][0] = sx(0x001e_826c);
                c.g[A2][0] = 0u64;
                call_ptr(c, 0x0039_c870, 0x001e_826c)?;
                break 'b_1e826c;
            }
        }
        'b_1e82a8: {
            c.cycles += 12;
            c.g[RA][0] = sx(0x001e_8274);
            c.g[A0][0] = c.g[S3][0];
            call_ptr(c, 0x0020_a380, 0x001e_8274)?;
            c.sw((c.g[S3][0] as u32).wrapping_add(0x9c), 0u64);
            c.g[A0][0] = 0x470000;
            c.g[RA][0] = sx(0x001e_8284);
            c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x17e8));
            call_ptr(c, 0x0031_7670, 0x001e_8284)?;
            c.g[A0][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0x40));
            c.g[RA][0] = sx(0x001e_8290);
            c.g[A1][0] = c.g[V0][0];
            call_ptr(c, 0x0039_d860, 0x001e_8290)?;
            c.g[V1][0] = c.g[V0][0];
            let t = c.g[V1][0] == 0u64;

            if t {
                break 'b_1e82a8;
            } else {
                c.cycles += 3;
                c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x90));
                c.g[V0][0] = c.g[V0][0] | 0x8;
                c.sw((c.g[V1][0] as u32).wrapping_add(0x90), c.g[V0][0]);
                break 'b_1e82a8;
            }
        }
        'b_1e83c0: {
            'b_1e83bc: {
                c.cycles += 49;
                c.g[RA][0] = sx(0x001e_82b0);
                c.g[S0][0] = 0x530000;
                call_ptr(c, 0x0014_dc80, 0x001e_82b0)?;
                c.g[A0][0] = c.g[V0][0];
                c.g[RA][0] = sx(0x001e_82bc);
                c.g[A1][0] = 0u64;
                call_ptr(c, 0x0014_dd58, 0x001e_82bc)?;
                c.g[RA][0] = sx(0x001e_82c4);
                c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x5bc8));
                call_ptr(c, 0x0014_dc80, 0x001e_82c4)?;
                c.g[A0][0] = c.g[V0][0];
                c.g[RA][0] = sx(0x001e_82d0);
                c.g[A1][0] = 0x1;
                call_ptr(c, 0x0014_dd58, 0x001e_82d0)?;
                c.g[RA][0] = sx(0x001e_82d8);
                c.g[S7][0] = c.g[V0][0];
                call_ptr(c, 0x0014_dc80, 0x001e_82d8)?;
                c.g[A0][0] = c.g[V0][0];
                c.g[RA][0] = sx(0x001e_82e4);
                c.g[A1][0] = 0x8;
                call_ptr(c, 0x0014_dd58, 0x001e_82e4)?;
                c.g[RA][0] = sx(0x001e_82ec);
                c.sw((c.g[SP][0] as u32).wrapping_add(0x1c0), c.g[V0][0]);
                call_ptr(c, 0x0014_dc80, 0x001e_82ec)?;
                c.g[A0][0] = c.g[V0][0];
                c.g[RA][0] = sx(0x001e_82f8);
                c.g[A1][0] = 0xd;
                call_ptr(c, 0x0014_dd58, 0x001e_82f8)?;
                c.g[S2][0] = c.g[V0][0];
                c.g[V1][0] = 0x470000;
                c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                c.g[S6][0] = sx((c.g[V1][0] as u32).wrapping_sub(0x17d8));
                c.g[A0][0] = c.g[S3][0];
                c.g[V0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0xc0));
                c.g[A1][0] = c.g[S6][0];
                c.sw((c.g[SP][0] as u32).wrapping_add(0x1c4), c.g[V0][0]);
                c.g[RA][0] = sx(0x001e_8320);
                c.g[S1][0] = c.lb((c.g[S0][0] as u32).wrapping_add(0x48));
                call_ptr(c, 0x0039_e8b8, 0x001e_8320)?;
                c.g[V0][0] = 0x470000;
                c.g[A0][0] = c.g[S3][0];
                c.g[S5][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x17c8));
                c.g[RA][0] = sx(0x001e_8334);
                c.g[A1][0] = c.g[S5][0];
                call_ptr(c, 0x0039_e8b8, 0x001e_8334)?;
                c.g[A1][0] = 0x470000;
                c.g[A0][0] = c.g[S3][0];
                c.g[RA][0] = sx(0x001e_8344);
                c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x17b8));
                call_ptr(c, 0x0039_e8b8, 0x001e_8344)?;
                c.g[V0][0] = 0x470000;
                c.g[A0][0] = c.g[S3][0];
                c.g[S0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x17a8));
                c.g[RA][0] = sx(0x001e_8358);
                c.g[A1][0] = c.g[S0][0];
                call_ptr(c, 0x0039_e8b8, 0x001e_8358)?;
                c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x1c4));
                c.g[S4][0] = c.lw(c.g[V0][0] as u32);
                c.g[V0][0] = 0x6;
                let t = c.g[S1][0] == c.g[V0][0];
                c.g[V0][0] = 0x2;
                if t {
                    break 'b_1e83bc;
                } else {
                    'b_1e83b0: {
                        'b_1e83a0: {
                            'b_1e839c: {
                                c.cycles += 2;
                                let t = c.g[S4][0] == c.g[V0][0];
                                c.g[V0][0] = ((c.g[S4][0] as i64) < 3i64) as u64;
                                if t {
                                    break 'b_1e839c;
                                } else {
                                    'b_1e838c: {
                                        c.cycles += 2;
                                        let t = c.g[V0][0] != 0u64;
                                        c.g[V0][0] = 0x3;
                                        if t {
                                            break 'b_1e838c;
                                        } else {
                                            c.cycles += 2;
                                            let t = c.g[S4][0] == c.g[V0][0];
                                            c.g[A0][0] = c.g[S7][0];
                                            if t {
                                                break 'b_1e83b0;
                                            } else {
                                                c.cycles += 2;
                                                let t = true;

                                                if t {
                                                    break 'b_1e83c0;
                                                } else {
                                                    break 'b_1e838c;
                                                }
                                            }
                                        }
                                    }
                                    c.cycles += 2;
                                    let t = (c.g[S4][0] as i64) < 0;
                                    c.g[A1][0] = c.g[S6][0];
                                    if t {
                                        break 'b_1e83bc;
                                    } else {
                                        c.cycles += 2;
                                        let t = true;

                                        if t {
                                            break 'b_1e83a0;
                                        } else {
                                            break 'b_1e839c;
                                        }
                                    }
                                }
                            }
                            c.cycles += 1;
                            c.g[A1][0] = c.g[S5][0];
                            break 'b_1e83a0;
                        }
                        c.cycles += 4;
                        c.g[RA][0] = sx(0x001e_83a8);
                        c.g[A0][0] = c.g[S3][0];
                        call_ptr(c, 0x0039_e948, 0x001e_83a8)?;
                        let t = true;
                        c.g[A0][0] = c.g[S7][0];
                        if t {
                            break 'b_1e83c0;
                        } else {
                            break 'b_1e83b0;
                        }
                    }
                    c.cycles += 3;
                    c.g[A1][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x001e_83bc);
                    c.g[A0][0] = c.g[S3][0];
                    call_ptr(c, 0x0039_e948, 0x001e_83bc)?;
                    break 'b_1e83bc;
                }
            }
            c.cycles += 1;
            c.g[A0][0] = c.g[S7][0];
            break 'b_1e83c0;
        }
        'b_1e8448: {
            'b_1e8434: {
                'b_1e8430: {
                    c.cycles += 10;
                    c.g[RA][0] = sx(0x001e_83c8);
                    c.g[A1][0] = 0u64;
                    call_ptr(c, 0x0014_6e98, 0x001e_83c8)?;
                    c.g[S0][0] = c.g[V0][0];
                    c.g[A0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x14));
                    c.g[V0][0] = 0x530000;
                    c.g[V1][0] = sx((c.g[S0][0] as u32) << 2);
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x6730));
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    let t = c.g[A0][0] != 0u64;
                    c.g[S1][0] = c.lw(c.g[V1][0] as u32);
                    if t {
                        break 'b_1e8430;
                    } else {
                        'b_1e8410: {
                            c.cycles += 3;
                            c.g[V0][0] = 0x3;
                            let t = c.g[S4][0] == c.g[V0][0];
                            c.g[V1][0] = 0x530000;
                            if t {
                                break 'b_1e8410;
                            } else {
                                c.cycles += 5;
                                c.g[V0][0] = sx((c.g[V1][0] as u32).wrapping_add(0x5bc8));
                                c.g[A0][0] = c.lb((c.g[V0][0] as u32).wrapping_add(0x4a));
                                c.g[V1][0] = 0x4;
                                let t = c.g[A0][0] == c.g[V1][0];
                                c.g[V0][0] = 0x5;
                                if t {
                                    break 'b_1e8410;
                                } else {
                                    c.cycles += 2;
                                    let t = c.g[A0][0] != c.g[V0][0];
                                    c.g[A1][0] = 0x470000;
                                    if t {
                                        break 'b_1e8434;
                                    } else {
                                        break 'b_1e8410;
                                    }
                                }
                            }
                        }
                        c.cycles += 8;
                        c.g[V0][0] = 0x1;
                        c.g[A1][0] = 0x470000;
                        c.sw((c.g[GP][0] as u32).wrapping_sub(0xfb4), c.g[V0][0]);
                        c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x1860));
                        c.g[RA][0] = sx(0x001e_8428);
                        c.g[A0][0] = c.g[S3][0];
                        call_ptr(c, 0x0039_e948, 0x001e_8428)?;
                        let t = true;
                        c.g[V1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x14));
                        if t {
                            break 'b_1e8448;
                        } else {
                            break 'b_1e8430;
                        }
                    }
                }
                c.cycles += 1;
                c.g[A1][0] = 0x470000;
                break 'b_1e8434;
            }
            c.cycles += 5;
            c.sw((c.g[GP][0] as u32).wrapping_sub(0xfb4), 0u64);
            c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x1860));
            c.g[RA][0] = sx(0x001e_8444);
            c.g[A0][0] = c.g[S3][0];
            call_ptr(c, 0x0039_e8b8, 0x001e_8444)?;
            c.g[V1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x14));
            break 'b_1e8448;
        }
        'b_1e849c: {
            'b_1e8490: {
                'b_1e848c: {
                    c.cycles += 3;
                    c.g[V0][0] = 0x1;
                    let t = c.g[V1][0] != c.g[V0][0];
                    c.g[A1][0] = 0x4a0000;
                    if t {
                        break 'b_1e848c;
                    } else {
                        'b_1e8478: {
                            c.cycles += 3;
                            c.g[V0][0] = 0x3;
                            let t = c.g[S4][0] == c.g[V0][0];
                            c.g[A0][0] = 0x530000;
                            if t {
                                break 'b_1e8478;
                            } else {
                                c.cycles += 5;
                                c.g[V0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x5bc8));
                                c.g[V1][0] = c.lb((c.g[V0][0] as u32).wrapping_add(0x4a));
                                c.g[A0][0] = 0x5;
                                let t = c.g[V1][0] != c.g[A0][0];
                                c.g[A0][0] = c.g[S3][0];
                                if t {
                                    break 'b_1e8490;
                                } else {
                                    c.cycles += 1;
                                    c.g[A1][0] = 0x4a0000;
                                    break 'b_1e8478;
                                }
                            }
                        }
                        c.cycles += 5;
                        c.g[A0][0] = c.g[S3][0];
                        c.g[RA][0] = sx(0x001e_8484);
                        c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x2180));
                        call_ptr(c, 0x0039_e948, 0x001e_8484)?;
                        let t = true;
                        c.g[V1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x14));
                        if t {
                            break 'b_1e849c;
                        } else {
                            break 'b_1e848c;
                        }
                    }
                }
                c.cycles += 1;
                c.g[A0][0] = c.g[S3][0];
                break 'b_1e8490;
            }
            c.cycles += 3;
            c.g[RA][0] = sx(0x001e_8498);
            c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x2180));
            call_ptr(c, 0x0039_e8b8, 0x001e_8498)?;
            c.g[V1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x14));
            break 'b_1e849c;
        }
        'b_1e84f0: {
            'b_1e84e0: {
                c.cycles += 3;
                c.g[V0][0] = 0x2;
                if c.g[V1][0] != c.g[V0][0] {
                    c.g[A1][0] = 0x4a0000;
                    break 'b_1e84e0;
                } else {
                    'b_1e84c8: {
                        c.cycles += 3;
                        c.g[V0][0] = 0x3;
                        let t = c.g[S4][0] == c.g[V0][0];
                        c.g[V1][0] = 0x530000;
                        if t {
                            break 'b_1e84c8;
                        } else {
                            c.cycles += 5;
                            c.g[A0][0] = 0x5;
                            c.g[V0][0] = sx((c.g[V1][0] as u32).wrapping_add(0x5bc8));
                            c.g[V1][0] = c.lb((c.g[V0][0] as u32).wrapping_add(0x4a));
                            if c.g[V1][0] != c.g[A0][0] {
                                c.g[A1][0] = 0x4a0000;
                                break 'b_1e84e0;
                            } else {
                                break 'b_1e84c8;
                            }
                        }
                    }
                    c.cycles += 6;
                    c.g[A1][0] = 0x4a0000;
                    c.g[A0][0] = c.g[S3][0];
                    c.g[RA][0] = sx(0x001e_84d8);
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x2188));
                    call_ptr(c, 0x0039_e948, 0x001e_84d8)?;
                    let t = true;
                    c.g[V1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x14));
                    if t {
                        break 'b_1e84f0;
                    } else {
                        break 'b_1e84e0;
                    }
                }
            }
            c.cycles += 4;
            c.g[A0][0] = c.g[S3][0];
            c.g[RA][0] = sx(0x001e_84ec);
            c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x2188));
            call_ptr(c, 0x0039_e8b8, 0x001e_84ec)?;
            c.g[V1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x14));
            break 'b_1e84f0;
        }
        'b_1e8540: {
            'b_1e8530: {
                c.cycles += 3;
                c.g[V0][0] = 0x3;
                if c.g[V1][0] != c.g[V0][0] {
                    c.g[A1][0] = 0x4a0000;
                    break 'b_1e8530;
                } else {
                    'b_1e851c: {
                        c.cycles += 2;
                        let t = c.g[S4][0] == c.g[V1][0];
                        c.g[A1][0] = 0x4a0000;
                        if t {
                            break 'b_1e851c;
                        } else {
                            c.cycles += 6;
                            c.g[A0][0] = 0x530000;
                            c.g[V0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x5bc8));
                            c.g[V1][0] = c.lb((c.g[V0][0] as u32).wrapping_add(0x4a));
                            c.g[A0][0] = 0x5;
                            let t = c.g[V1][0] != c.g[A0][0];

                            if t {
                                break 'b_1e8530;
                            } else {
                                break 'b_1e851c;
                            }
                        }
                    }
                    c.cycles += 5;
                    c.g[A0][0] = c.g[S3][0];
                    c.g[RA][0] = sx(0x001e_8528);
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x2190));
                    call_ptr(c, 0x0039_e948, 0x001e_8528)?;
                    let t = true;
                    c.g[S0][0] = sx((c.g[S0][0] as u32) << 2);
                    if t {
                        break 'b_1e8540;
                    } else {
                        break 'b_1e8530;
                    }
                }
            }
            c.cycles += 4;
            c.g[A0][0] = c.g[S3][0];
            c.g[RA][0] = sx(0x001e_853c);
            c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x2190));
            call_ptr(c, 0x0039_e8b8, 0x001e_853c)?;
            c.g[S0][0] = sx((c.g[S0][0] as u32) << 2);
            break 'b_1e8540;
        }
        c.cycles += 8;
        c.g[S5][0] = (c.g[S1][0] < 0x6u64) as u64;
        c.sw((c.g[SP][0] as u32).wrapping_add(0x1c8), c.g[S0][0]);
        c.g[FP][0] = 0x4a0000;
        c.g[S0][0] = 0x1;
        c.g[S1][0] = sx((c.g[S1][0] as u32).wrapping_add(0x1));
        c.g[S6][0] = sx((c.g[SP][0] as u32).wrapping_add(0x20));
        c.g[S7][0] = sx((c.g[SP][0] as u32).wrapping_add(0xf0));
        c.g[A0][0] = c.g[SP][0];
        'l_1e8560: loop {
            'b_1e85c0: {
                c.cycles += 17;
                c.g[A1][0] = sx((c.g[FP][0] as u32).wrapping_add(0x2198));
                c.g[RA][0] = sx(0x001e_856c);
                c.g[A2][0] = c.g[S0][0];
                call_ptr(c, 0x0041_7828, 0x001e_856c)?;
                c.g[RA][0] = sx(0x001e_8574);
                c.g[A0][0] = c.g[SP][0];
                call_ptr(c, 0x0031_7670, 0x001e_8574)?;
                c.g[A0][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0x40));
                c.g[RA][0] = sx(0x001e_8580);
                c.g[A1][0] = c.g[V0][0];
                call_ptr(c, 0x0039_d860, 0x001e_8580)?;
                c.g[S2][0] = c.g[V0][0];
                c.g[A1][0] = 0u64;
                c.g[V0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x8));
                c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x48));
                c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x4c));
                let t = c.g[V1][0] as u32;
                c.g[RA][0] = sx(0x001e_859c);
                c.g[A0][0] = sx((c.g[S2][0] as u32).wrapping_add(c.g[A0][0] as u32));
                call_ptr(c, t, 0x001e_859c)?;
                if c.g[S0][0] != c.g[S1][0] {
                    c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x1));
                    break 'b_1e85c0;
                } else {
                    c.cycles += 7;
                    c.g[V0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x8));
                    c.g[A1][0] = 0x1;
                    c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x48));
                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x4c));
                    let t = c.g[V1][0] as u32;
                    c.g[RA][0] = sx(0x001e_85bc);
                    c.g[A0][0] = sx((c.g[S2][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    call_ptr(c, t, 0x001e_85bc)?;
                    c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x1));
                    break 'b_1e85c0;
                }
            }
            c.cycles += 3;
            c.g[V0][0] = ((c.g[S0][0] as i64) < 7i64) as u64;
            if c.g[V0][0] != 0u64 {
                c.g[A0][0] = c.g[SP][0];
                if event_due(c) {
                    deliver_event_here(c, 0x001e_8560);
                }
                continue 'l_1e8560;
            } else {
                'b_1e85e8: {
                    c.cycles += 2;
                    if c.g[S5][0] != 0u64 {
                        c.g[A0][0] = 0x470000;
                        break 'b_1e85e8;
                    } else {
                        c.cycles += 5;
                        c.g[A1][0] = 0x4a0000;
                        c.g[A0][0] = c.g[S3][0];
                        c.g[RA][0] = sx(0x001e_85e4);
                        c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x21a8));
                        call_ptr(c, 0x0039_e948, 0x001e_85e4)?;
                        c.g[A0][0] = 0x470000;
                        break 'b_1e85e8;
                    }
                }
                'b_1e86a8: {
                    'b_1e86a4: {
                        c.cycles += 43;
                        c.g[RA][0] = sx(0x001e_85f0);
                        c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x1798));
                        call_ptr(c, 0x0031_7670, 0x001e_85f0)?;
                        c.g[A0][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0x40));
                        c.g[RA][0] = sx(0x001e_85fc);
                        c.g[A1][0] = c.g[V0][0];
                        call_ptr(c, 0x0039_d860, 0x001e_85fc)?;
                        c.g[V1][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                        c.g[S2][0] = c.g[V0][0];
                        c.g[A0][0] = 0x470000;
                        c.g[S0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x8c));
                        c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x1768));
                        c.g[S1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x4));
                        c.g[V0][0] = c.lh((c.g[S1][0] as u32).wrapping_add(0x20));
                        c.g[RA][0] = sx(0x001e_8620);
                        c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[V0][0] as u32));
                        call_ptr(c, 0x0031_7670, 0x001e_8620)?;
                        c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x24));
                        c.g[A0][0] = c.g[S0][0];
                        let t = c.g[V1][0] as u32;
                        c.g[RA][0] = sx(0x001e_8630);
                        c.g[A1][0] = c.g[V0][0];
                        call_ptr(c, t, 0x001e_8630)?;
                        c.g[A1][0] = c.g[V0][0];
                        c.g[RA][0] = sx(0x001e_863c);
                        c.g[A0][0] = c.g[S6][0];
                        call_ptr(c, 0x002c_2508, 0x001e_863c)?;
                        c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x1c8));
                        c.g[V1][0] = 0x530000;
                        c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x6640));
                        c.g[A1][0] = c.g[S6][0];
                        c.g[V1][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[V1][0] as u32));
                        c.g[A0][0] = c.g[S7][0];
                        c.g[RA][0] = sx(0x001e_865c);
                        c.g[A2][0] = c.lw(c.g[V1][0] as u32);
                        call_ptr(c, 0x002c_26d0, 0x001e_865c)?;
                        c.g[A0][0] = c.g[S2][0];
                        c.g[RA][0] = sx(0x001e_8668);
                        c.g[A1][0] = c.g[S7][0];
                        call_ptr(c, 0x003a_0e90, 0x001e_8668)?;
                        c.g[A0][0] = 0x470000;
                        c.g[RA][0] = sx(0x001e_8674);
                        c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x1788));
                        call_ptr(c, 0x0031_7670, 0x001e_8674)?;
                        c.g[A0][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0x40));
                        c.g[RA][0] = sx(0x001e_8680);
                        c.g[A1][0] = c.g[V0][0];
                        call_ptr(c, 0x0039_d860, 0x001e_8680)?;
                        c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x1c0));
                        c.g[S2][0] = c.g[V0][0];
                        c.g[V1][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x18));
                        let t = (c.g[V1][0] as i64) >= 0;
                        c.g[A0][0] = 0u64;
                        if t {
                            break 'b_1e86a4;
                        } else {
                            c.cycles += 4;
                            c.g[V1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x1c0));
                            c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x1c));
                            let t = (c.g[V0][0] as i64) < 0;

                            if t {
                                break 'b_1e86a8;
                            } else {
                                break 'b_1e86a4;
                            }
                        }
                    }
                    c.cycles += 1;
                    c.g[A0][0] = 0x1;
                    break 'b_1e86a8;
                }
                'b_1e86e8: {
                    'b_1e86cc: {
                        c.cycles += 2;
                        let t = c.g[A0][0] == 0u64;
                        c.g[A1][0] = 0x1;
                        if t {
                            break 'b_1e86cc;
                        } else {
                            c.cycles += 7;
                            c.g[V0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x8));
                            c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x48));
                            c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x4c));
                            let t = c.g[V1][0] as u32;
                            c.g[RA][0] = sx(0x001e_86c4);
                            c.g[A0][0] = sx((c.g[S2][0] as u32).wrapping_add(c.g[A0][0] as u32));
                            call_ptr(c, t, 0x001e_86c4)?;
                            let t = true;
                            c.g[A0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                            if t {
                                break 'b_1e86e8;
                            } else {
                                break 'b_1e86cc;
                            }
                        }
                    }
                    c.cycles += 7;
                    c.g[V0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x8));
                    c.g[A1][0] = 0u64;
                    c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x48));
                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x4c));
                    let t = c.g[V1][0] as u32;
                    c.g[RA][0] = sx(0x001e_86e4);
                    c.g[A0][0] = sx((c.g[S2][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    call_ptr(c, t, 0x001e_86e4)?;
                    c.g[A0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                    break 'b_1e86e8;
                }
                'b_1e8774: {
                    'b_1e8758: {
                        'b_1e8754: {
                            c.cycles += 10;
                            c.g[V0][0] = 0x530000;
                            c.g[S0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x5bc8));
                            c.g[A1][0] = 0x2;
                            c.g[V1][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x84));
                            c.g[A2][0] = c.lb((c.g[S0][0] as u32).wrapping_add(0x49));
                            c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0xc));
                            c.g[V1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x1c8));
                            c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[V1][0] as u32));
                            let t = c.g[A2][0] == c.g[A1][0];
                            c.g[V0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x28));
                            if t {
                                break 'b_1e8754;
                            } else {
                                c.cycles += 3;
                                c.g[V0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x480));
                                if c.g[V0][0] != 0u64 {
                                    c.g[A1][0] = 0x470000;
                                    break 'b_1e8758;
                                } else {
                                    c.cycles += 4;
                                    c.g[S0][0] = c.lb((c.g[S0][0] as u32).wrapping_add(0x4a));
                                    c.g[V0][0] = 0x9;
                                    let t = c.g[S0][0] == c.g[V0][0];
                                    c.g[V0][0] = 0xa;
                                    if t {
                                        break 'b_1e8754;
                                    } else {
                                        c.cycles += 2;
                                        let t = c.g[S0][0] == c.g[V0][0];
                                        c.g[V0][0] = 0xb;
                                        if t {
                                            break 'b_1e8754;
                                        } else {
                                            c.cycles += 2;
                                            let t = c.g[S0][0] == c.g[V0][0];
                                            c.g[V0][0] = 0x1;
                                            if t {
                                                break 'b_1e8754;
                                            } else {
                                                c.cycles += 2;
                                                let t = c.g[S4][0] != c.g[V0][0];
                                                c.g[A0][0] =
                                                    c.lw((c.g[SP][0] as u32).wrapping_add(0x1c4));
                                                if t {
                                                    break 'b_1e8774;
                                                } else {
                                                    c.cycles += 4;
                                                    c.g[V0][0] = 0x3;
                                                    c.g[V1][0] = c
                                                        .lw((c.g[A0][0] as u32).wrapping_add(0x70));
                                                    let t = c.g[V1][0] != c.g[V0][0];

                                                    if t {
                                                        break 'b_1e8774;
                                                    } else {
                                                        break 'b_1e8754;
                                                    }
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                        c.cycles += 1;
                        c.g[A1][0] = 0x470000;
                        break 'b_1e8758;
                    }
                    c.cycles += 7;
                    c.g[A0][0] = c.g[S3][0];
                    c.g[RA][0] = sx(0x001e_8764);
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x1778));
                    call_ptr(c, 0x0039_e8b8, 0x001e_8764)?;
                    c.g[A1][0] = 0x4a0000;
                    c.g[A0][0] = c.g[S3][0];
                    c.g[RA][0] = sx(0x001e_8774);
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x21a0));
                    call_ptr(c, 0x0039_e8b8, 0x001e_8774)?;
                    break 'b_1e8774;
                }
                c.cycles += 17;
                c.g[RA][0] = sx(0x001e_877c);
                call_ptr(c, 0x0028_b180, 0x001e_877c)?;
                c.g[A0][0] = c.g[V0][0];
                c.g[RA][0] = sx(0x001e_8788);
                c.g[A1][0] = 0xe;
                call_ptr(c, 0x0029_4f78, 0x001e_8788)?;
                c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x260));
                c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x250));
                c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x240));
                c.lq(19, (c.g[SP][0] as u32).wrapping_add(0x230));
                c.lq(20, (c.g[SP][0] as u32).wrapping_add(0x220));
                c.lq(21, (c.g[SP][0] as u32).wrapping_add(0x210));
                c.lq(22, (c.g[SP][0] as u32).wrapping_add(0x200));
                c.lq(23, (c.g[SP][0] as u32).wrapping_add(0x1f0));
                c.lq(30, (c.g[SP][0] as u32).wrapping_add(0x1e0));
                c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x1d0));
                let t = c.g[RA][0] as u32;
                c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x270));
                c.pc = t;
                return Ok(());
            }
        }
    })
}



















/// `OVScreenMessageCenter_SetRowSubject` (0x001e4f70): the normal entry, converted from the generated body
/// (a `match pc` / labelled-block body: every register, cycle and call kept).
/// Any other `pc` (a resume after an unwound callee or event) runs the
/// generated body (at install: its `__generated` alias).
pub fn ov_screen_message_center_set_row_subject(c: &mut Cpu) {
    if c.pc != 0x001e4f70 {
        return ov_screen_message_center_set_row_subject_resume(c);
    }
    guest(c, |c| {
        'b_1e5064: {
            'b_1e5060: {
                'b_1e503c: {
                    'b_1e502c: {
                        'b_1e4ff0: {
                            c.cycles += 15;
                            c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x80));
                            c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x70));
                            c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x50));
                            c.g[S0][0] = c.g[A2][0];
                            c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x40));
                            c.g[S2][0] = c.g[A1][0];
                            c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x60));
                            c.g[S3][0] = c.g[A0][0];
                            c.sd((c.g[SP][0] as u32).wrapping_add(0x30), c.g[RA][0]);
                            c.g[S1][0] = c.g[A3][0] & 0xff;
                            c.g[A0][0] = 0x3;
                            c.g[RA][0] = sx(0x001e4fa4);
                            c.g[A1][0] = c.g[S0][0];
                            Callee {
                                addr: 0x001e2d58,
                                f: ee::s04::MessageCenter_IsMessageOfType,
                            }
                            .call(c, 0x001e4fa4)?;
                            let t = c.g[V0][0] == 0u64;
                            c.g[V1][0] = sx((c.g[S0][0] as u32).wrapping_sub(0x73));
                            if t {
                                break 'b_1e4ff0;
                            } else {
                                c.cycles += 3;
                                c.g[V0][0] = (c.g[V1][0] < 0x18u64) as u64;
                                let t = c.g[V0][0] == 0u64;
                                c.g[V0][0] = 0x470000;
                                if t {
                                    break 'b_1e5060;
                                } else {
                                    'b_1e4fe0: {
                                        c.cycles += 6;
                                        c.g[V1][0] = sx((c.g[V1][0] as u32) << 2);
                                        c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x1e20));
                                        c.g[V1][0] =
                                            sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                                        c.g[A0][0] = c.lw(c.g[V1][0] as u32);
                                        let t = c.g[A0][0] as u32;
                                        match t {
                                            0x001e4fd0 => {
                                                c.cycles += 4;
                                                c.g[A1][0] = 0x470000;
                                                c.g[A2][0] = c.g[S1][0];
                                                let t = true;
                                                c.g[A1][0] =
                                                    sx((c.g[A1][0] as u32).wrapping_sub(0x1ec0));
                                                if t {
                                                    break 'b_1e502c;
                                                } else {
                                                    break 'b_1e4fe0;
                                                }
                                            }
                                            0x001e4fe0 => {
                                                break 'b_1e4fe0;
                                            }
                                            _ => {
                                                c.jump_out(t, 0x001e4f70, 0x001e50c4);
                                                return Ok(());
                                            }
                                        }
                                    }
                                    c.cycles += 4;
                                    c.g[A1][0] = 0x470000;
                                    c.g[A2][0] = c.g[S1][0];
                                    let t = true;
                                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x1ea0));
                                    if t {
                                        break 'b_1e502c;
                                    } else {
                                        break 'b_1e4ff0;
                                    }
                                }
                            }
                        }
                        'b_1e5010: {
                            c.cycles += 5;
                            c.g[A0][0] = 0x5;
                            c.g[RA][0] = sx(0x001e4ffc);
                            c.g[A1][0] = c.g[S0][0];
                            Callee {
                                addr: 0x001e2d58,
                                f: ee::s04::MessageCenter_IsMessageOfType,
                            }
                            .call(c, 0x001e4ffc)?;
                            let t = c.g[V0][0] == 0u64;
                            c.g[A1][0] = 0x470000;
                            if t {
                                break 'b_1e5010;
                            } else {
                                c.cycles += 3;
                                c.g[A2][0] = c.g[S1][0];
                                let t = true;
                                c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x1e80));
                                if t {
                                    break 'b_1e502c;
                                } else {
                                    break 'b_1e5010;
                                }
                            }
                        }
                        c.cycles += 5;
                        c.g[A0][0] = 0x4;
                        c.g[RA][0] = sx(0x001e501c);
                        c.g[A1][0] = c.g[S0][0];
                        Callee {
                            addr: 0x001e2d58,
                            f: ee::s04::MessageCenter_IsMessageOfType,
                        }
                        .call(c, 0x001e501c)?;
                        let t = c.g[V0][0] == 0u64;
                        c.g[A1][0] = 0x470000;
                        if t {
                            break 'b_1e503c;
                        } else {
                            c.cycles += 2;
                            c.g[A2][0] = c.g[S1][0];
                            c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x1e60));
                            break 'b_1e502c;
                        }
                    }
                    c.cycles += 4;
                    c.g[RA][0] = sx(0x001e5034);
                    c.g[A0][0] = c.g[SP][0];
                    call_ptr(c, 0x00417828, 0x001e5034)?;
                    let t = true;
                    c.g[V0][0] = sx((c.g[S2][0] as u32) << 2);
                    if t {
                        break 'b_1e5064;
                    } else {
                        break 'b_1e503c;
                    }
                }
                c.cycles += 5;
                c.g[A1][0] = c.g[S0][0];
                c.g[RA][0] = sx(0x001e5048);
                c.g[A0][0] = 0x8;
                Callee {
                    addr: 0x001e2d58,
                    f: ee::s04::MessageCenter_IsMessageOfType,
                }
                .call(c, 0x001e5048)?;
                let t = c.g[V0][0] == 0u64;
                c.g[A1][0] = 0x470000;
                if t {
                    break 'b_1e5060;
                } else {
                    c.cycles += 4;
                    c.g[A2][0] = c.g[S1][0];
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x1e40));
                    c.g[RA][0] = sx(0x001e5060);
                    c.g[A0][0] = c.g[SP][0];
                    call_ptr(c, 0x00417828, 0x001e5060)?;
                    break 'b_1e5060;
                }
            }
            c.cycles += 1;
            c.g[V0][0] = sx((c.g[S2][0] as u32) << 2);
            break 'b_1e5064;
        }
        'b_1e50ac: {
            c.cycles += 5;
            c.g[V1][0] = sx((c.g[S3][0] as u32).wrapping_add(0xfc));
            c.g[S0][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
            c.g[A0][0] = c.lw(c.g[S0][0] as u32);
            if c.g[A0][0] == 0u64 {
                c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x70));
                break 'b_1e50ac;
            } else {
                c.cycles += 13;
                c.g[RA][0] = sx(0x001e5080);
                c.g[A0][0] = c.g[SP][0];
                call_ptr(c, 0x00317670, 0x001e5080)?;
                c.g[A0][0] = c.lw(c.g[S0][0] as u32);
                c.g[RA][0] = sx(0x001e508c);
                c.g[A1][0] = c.g[V0][0];
                call_ptr(c, 0x003a1000, 0x001e508c)?;
                c.g[A2][0] = c.lw(c.g[S0][0] as u32);
                c.g[A1][0] = 0x1;
                c.g[V0][0] = c.lw((c.g[A2][0] as u32).wrapping_add(0x8));
                c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x48));
                c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x4c));
                let t = c.g[V1][0] as u32;
                c.g[RA][0] = sx(0x001e50a8);
                c.g[A0][0] = sx((c.g[A2][0] as u32).wrapping_add(c.g[A0][0] as u32));
                call_ptr(c, t, 0x001e50a8)?;
                c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x70));
                break 'b_1e50ac;
            }
        }
        c.cycles += 6;
        c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x60));
        c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x50));
        c.lq(19, (c.g[SP][0] as u32).wrapping_add(0x40));
        c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x30));
        let t = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x80));
        c.pc = t;
        return Ok(());
    });
}

/// Native resume of `ov_screen_message_center_set_row_subject` (converted from the `entries` body): any entry
/// other than 0x001e4f70, after an unwound callee or event.
#[allow(
    unreachable_code,
    unused_assignments,
    unused_labels,
    unused_mut,
    unused_variables
)]
fn ov_screen_message_center_set_row_subject_resume(c: &mut Cpu) {
    guest(c, |c| {
        let mut pc: u32 = c.pc;
        loop {
            match pc {
                0x001e4f70 => {
                    c.cycles += 15;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x80));
                    c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x70));
                    c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x50));
                    c.g[S0][0] = c.g[A2][0];
                    c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x40));
                    c.g[S2][0] = c.g[A1][0];
                    c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x60));
                    c.g[S3][0] = c.g[A0][0];
                    c.sd((c.g[SP][0] as u32).wrapping_add(0x30), c.g[RA][0]);
                    c.g[S1][0] = c.g[A3][0] & 0xff;
                    c.g[A0][0] = 0x3;
                    c.g[RA][0] = sx(0x001e4fa4);
                    c.g[A1][0] = c.g[S0][0];
                    Callee {
                        addr: 0x001e2d58,
                        f: ee::s04::MessageCenter_IsMessageOfType,
                    }
                    .call(c, 0x001e4fa4)?;
                    let t = c.g[V0][0] == 0u64;
                    c.g[V1][0] = sx((c.g[S0][0] as u32).wrapping_sub(0x73));
                    if t {
                        pc = 0x001e4ff0;
                        continue;
                    }
                    pc = 0x001e4fac;
                    continue;
                }
                0x001e4fac => {
                    c.cycles += 3;
                    c.g[V0][0] = (c.g[V1][0] < 0x18u64) as u64;
                    let t = c.g[V0][0] == 0u64;
                    c.g[V0][0] = 0x470000;
                    if t {
                        pc = 0x001e5060;
                        continue;
                    }
                    pc = 0x001e4fb8;
                    continue;
                }
                0x001e4fb8 => {
                    c.cycles += 6;
                    c.g[V1][0] = sx((c.g[V1][0] as u32) << 2);
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x1e20));
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    c.g[A0][0] = c.lw(c.g[V1][0] as u32);
                    let t = c.g[A0][0] as u32;

                    pc = t;
                    continue;
                }
                0x001e4fd0 => {
                    c.cycles += 4;
                    c.g[A1][0] = 0x470000;
                    c.g[A2][0] = c.g[S1][0];
                    let t = true;
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x1ec0));
                    if t {
                        pc = 0x001e502c;
                        continue;
                    }
                    pc = 0x001e4fe0;
                    continue;
                }
                0x001e4fe0 => {
                    c.cycles += 4;
                    c.g[A1][0] = 0x470000;
                    c.g[A2][0] = c.g[S1][0];
                    let t = true;
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x1ea0));
                    if t {
                        pc = 0x001e502c;
                        continue;
                    }
                    pc = 0x001e4ff0;
                    continue;
                }
                0x001e4ff0 => {
                    c.cycles += 5;
                    c.g[A0][0] = 0x5;
                    c.g[RA][0] = sx(0x001e4ffc);
                    c.g[A1][0] = c.g[S0][0];
                    Callee {
                        addr: 0x001e2d58,
                        f: ee::s04::MessageCenter_IsMessageOfType,
                    }
                    .call(c, 0x001e4ffc)?;
                    let t = c.g[V0][0] == 0u64;
                    c.g[A1][0] = 0x470000;
                    if t {
                        pc = 0x001e5010;
                        continue;
                    }
                    pc = 0x001e5004;
                    continue;
                }
                0x001e5004 => {
                    c.cycles += 3;
                    c.g[A2][0] = c.g[S1][0];
                    let t = true;
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x1e80));
                    if t {
                        pc = 0x001e502c;
                        continue;
                    }
                    pc = 0x001e5010;
                    continue;
                }
                0x001e5010 => {
                    c.cycles += 5;
                    c.g[A0][0] = 0x4;
                    c.g[RA][0] = sx(0x001e501c);
                    c.g[A1][0] = c.g[S0][0];
                    Callee {
                        addr: 0x001e2d58,
                        f: ee::s04::MessageCenter_IsMessageOfType,
                    }
                    .call(c, 0x001e501c)?;
                    let t = c.g[V0][0] == 0u64;
                    c.g[A1][0] = 0x470000;
                    if t {
                        pc = 0x001e503c;
                        continue;
                    }
                    pc = 0x001e5024;
                    continue;
                }
                0x001e5024 => {
                    c.cycles += 2;
                    c.g[A2][0] = c.g[S1][0];
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x1e60));
                    pc = 0x001e502c;
                    continue;
                }
                0x001e502c => {
                    c.cycles += 4;
                    c.g[RA][0] = sx(0x001e5034);
                    c.g[A0][0] = c.g[SP][0];
                    call_ptr(c, 0x00417828, 0x001e5034)?;
                    let t = true;
                    c.g[V0][0] = sx((c.g[S2][0] as u32) << 2);
                    if t {
                        pc = 0x001e5064;
                        continue;
                    }
                    pc = 0x001e503c;
                    continue;
                }
                0x001e503c => {
                    c.cycles += 5;
                    c.g[A1][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x001e5048);
                    c.g[A0][0] = 0x8;
                    Callee {
                        addr: 0x001e2d58,
                        f: ee::s04::MessageCenter_IsMessageOfType,
                    }
                    .call(c, 0x001e5048)?;
                    let t = c.g[V0][0] == 0u64;
                    c.g[A1][0] = 0x470000;
                    if t {
                        pc = 0x001e5060;
                        continue;
                    }
                    pc = 0x001e5050;
                    continue;
                }
                0x001e5050 => {
                    c.cycles += 4;
                    c.g[A2][0] = c.g[S1][0];
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x1e40));
                    c.g[RA][0] = sx(0x001e5060);
                    c.g[A0][0] = c.g[SP][0];
                    call_ptr(c, 0x00417828, 0x001e5060)?;
                    pc = 0x001e5060;
                    continue;
                }
                0x001e5060 => {
                    c.cycles += 1;
                    c.g[V0][0] = sx((c.g[S2][0] as u32) << 2);
                    pc = 0x001e5064;
                    continue;
                }
                0x001e5064 => {
                    c.cycles += 5;
                    c.g[V1][0] = sx((c.g[S3][0] as u32).wrapping_add(0xfc));
                    c.g[S0][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    c.g[A0][0] = c.lw(c.g[S0][0] as u32);

                    if c.g[A0][0] == 0u64 {
                        c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x70));
                        pc = 0x001e50ac;
                        continue;
                    }
                    pc = 0x001e5078;
                    continue;
                }
                0x001e5078 => {
                    c.cycles += 13;
                    c.g[RA][0] = sx(0x001e5080);
                    c.g[A0][0] = c.g[SP][0];
                    call_ptr(c, 0x00317670, 0x001e5080)?;
                    c.g[A0][0] = c.lw(c.g[S0][0] as u32);
                    c.g[RA][0] = sx(0x001e508c);
                    c.g[A1][0] = c.g[V0][0];
                    call_ptr(c, 0x003a1000, 0x001e508c)?;
                    c.g[A2][0] = c.lw(c.g[S0][0] as u32);
                    c.g[A1][0] = 0x1;
                    c.g[V0][0] = c.lw((c.g[A2][0] as u32).wrapping_add(0x8));
                    c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x48));
                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x4c));
                    let t = c.g[V1][0] as u32;
                    c.g[RA][0] = sx(0x001e50a8);
                    c.g[A0][0] = sx((c.g[A2][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    call_ptr(c, t, 0x001e50a8)?;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x70));
                    pc = 0x001e50ac;
                    continue;
                }
                0x001e50ac => {
                    c.cycles += 6;
                    c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x60));
                    c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x50));
                    c.lq(19, (c.g[SP][0] as u32).wrapping_add(0x40));
                    c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x30));
                    let t = c.g[RA][0] as u32;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x80));
                    c.pc = t;
                    return Ok(());
                }
                _ => {
                    c.jump_out(pc, 0x001e4f70, 0x001e50c4);
                    return Ok(());
                }
            }
        }
    });
}

/// `cOVState_ViewPopup_SetVariantSubject` (0x001e5638): the normal entry, converted from the generated body
/// (a `match pc` / labelled-block body: every register, cycle and call kept).
/// Any other `pc` (a resume after an unwound callee or event) runs the
/// generated body (at install: its `__generated` alias).
pub fn c_ov_state_view_popup_set_variant_subject(c: &mut Cpu) {
    if c.pc != 0x001e5638 {
        return c_ov_state_view_popup_set_variant_subject_resume(c);
    }
    guest(c, |c| {
        'b_1e5680: {
            'b_1e566c: {
                c.cycles += 9;
                c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x60));
                c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x102c));
                c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x50));
                c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x30));
                c.g[S0][0] = c.g[A1][0];
                c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x40));
                c.g[S2][0] = c.g[A0][0];
                let t = c.g[V0][0] == 0u64;
                c.sd((c.g[SP][0] as u32).wrapping_add(0x20), c.g[RA][0]);
                if t {
                    break 'b_1e566c;
                } else {
                    c.cycles += 4;
                    c.g[RA][0] = sx(0x001e5664);
                    Callee {
                        addr: 0x001e5aa0,
                        f: ee::s04::cOVState_ViewPopup_GetGroupVariant,
                    }
                    .call(c, 0x001e5664)?;
                    let t = true;
                    c.g[S1][0] = c.g[V0][0];
                    if t {
                        break 'b_1e5680;
                    } else {
                        break 'b_1e566c;
                    }
                }
            }
            c.cycles += 5;
            c.g[RA][0] = sx(0x001e5674);
            c.g[A0][0] = c.g[S0][0];
            Callee {
                addr: 0x001e3388,
                f: ee::s04::MessageCenter_FindMessage,
            }
            .call(c, 0x001e5674)?;
            c.g[RA][0] = sx(0x001e567c);
            c.g[A0][0] = c.g[V0][0];
            Callee {
                addr: 0x001e3650,
                f: ee::s04::MessageCenter_GetMessageVariant,
            }
            .call(c, 0x001e567c)?;
            c.g[S1][0] = c.g[V0][0];
            break 'b_1e5680;
        }
        'b_1e574c: {
            'b_1e5748: {
                'b_1e5724: {
                    'b_1e5714: {
                        'b_1e56d8: {
                            c.cycles += 5;
                            c.g[A0][0] = 0x3;
                            c.g[RA][0] = sx(0x001e568c);
                            c.g[A1][0] = c.g[S0][0];
                            Callee {
                                addr: 0x001e2d58,
                                f: ee::s04::MessageCenter_IsMessageOfType,
                            }
                            .call(c, 0x001e568c)?;
                            let t = c.g[V0][0] == 0u64;
                            c.g[V1][0] = sx((c.g[S0][0] as u32).wrapping_sub(0x73));
                            if t {
                                break 'b_1e56d8;
                            } else {
                                c.cycles += 3;
                                c.g[V0][0] = (c.g[V1][0] < 0x18u64) as u64;
                                let t = c.g[V0][0] == 0u64;
                                c.g[V0][0] = 0x470000;
                                if t {
                                    break 'b_1e5748;
                                } else {
                                    'b_1e56c8: {
                                        c.cycles += 6;
                                        c.g[V1][0] = sx((c.g[V1][0] as u32) << 2);
                                        c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x1d20));
                                        c.g[V1][0] =
                                            sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                                        c.g[A0][0] = c.lw(c.g[V1][0] as u32);
                                        let t = c.g[A0][0] as u32;
                                        match t {
                                            0x001e56b8 => {
                                                c.cycles += 4;
                                                c.g[A1][0] = 0x470000;
                                                c.g[A2][0] = c.g[S1][0];
                                                let t = true;
                                                c.g[A1][0] =
                                                    sx((c.g[A1][0] as u32).wrapping_sub(0x1ec0));
                                                if t {
                                                    break 'b_1e5714;
                                                } else {
                                                    break 'b_1e56c8;
                                                }
                                            }
                                            0x001e56c8 => {
                                                break 'b_1e56c8;
                                            }
                                            _ => {
                                                c.jump_out(t, 0x001e5638, 0x001e5780);
                                                return Ok(());
                                            }
                                        }
                                    }
                                    c.cycles += 4;
                                    c.g[A1][0] = 0x470000;
                                    c.g[A2][0] = c.g[S1][0];
                                    let t = true;
                                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x1ea0));
                                    if t {
                                        break 'b_1e5714;
                                    } else {
                                        break 'b_1e56d8;
                                    }
                                }
                            }
                        }
                        'b_1e56f8: {
                            c.cycles += 5;
                            c.g[A0][0] = 0x5;
                            c.g[RA][0] = sx(0x001e56e4);
                            c.g[A1][0] = c.g[S0][0];
                            Callee {
                                addr: 0x001e2d58,
                                f: ee::s04::MessageCenter_IsMessageOfType,
                            }
                            .call(c, 0x001e56e4)?;
                            let t = c.g[V0][0] == 0u64;
                            c.g[A1][0] = 0x470000;
                            if t {
                                break 'b_1e56f8;
                            } else {
                                c.cycles += 3;
                                c.g[A2][0] = c.g[S1][0];
                                let t = true;
                                c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x1e80));
                                if t {
                                    break 'b_1e5714;
                                } else {
                                    break 'b_1e56f8;
                                }
                            }
                        }
                        c.cycles += 5;
                        c.g[A0][0] = 0x4;
                        c.g[RA][0] = sx(0x001e5704);
                        c.g[A1][0] = c.g[S0][0];
                        Callee {
                            addr: 0x001e2d58,
                            f: ee::s04::MessageCenter_IsMessageOfType,
                        }
                        .call(c, 0x001e5704)?;
                        let t = c.g[V0][0] == 0u64;
                        c.g[A1][0] = 0x470000;
                        if t {
                            break 'b_1e5724;
                        } else {
                            c.cycles += 2;
                            c.g[A2][0] = c.g[S1][0];
                            c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x1e60));
                            break 'b_1e5714;
                        }
                    }
                    c.cycles += 4;
                    c.g[RA][0] = sx(0x001e571c);
                    c.g[A0][0] = c.g[SP][0];
                    call_ptr(c, 0x00417828, 0x001e571c)?;
                    let t = true;
                    c.g[V0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x54));
                    if t {
                        break 'b_1e574c;
                    } else {
                        break 'b_1e5724;
                    }
                }
                c.cycles += 5;
                c.g[A1][0] = c.g[S0][0];
                c.g[RA][0] = sx(0x001e5730);
                c.g[A0][0] = 0x8;
                Callee {
                    addr: 0x001e2d58,
                    f: ee::s04::MessageCenter_IsMessageOfType,
                }
                .call(c, 0x001e5730)?;
                let t = c.g[V0][0] == 0u64;
                c.g[A1][0] = 0x470000;
                if t {
                    break 'b_1e5748;
                } else {
                    c.cycles += 4;
                    c.g[A2][0] = c.g[S1][0];
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x1e40));
                    c.g[RA][0] = sx(0x001e5748);
                    c.g[A0][0] = c.g[SP][0];
                    call_ptr(c, 0x00417828, 0x001e5748)?;
                    break 'b_1e5748;
                }
            }
            c.cycles += 1;
            c.g[V0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x54));
            break 'b_1e574c;
        }
        'b_1e576c: {
            c.cycles += 2;
            let t = c.g[V0][0] == 0u64;
            c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x50));
            if t {
                break 'b_1e576c;
            } else {
                c.cycles += 6;
                c.g[RA][0] = sx(0x001e575c);
                c.g[A0][0] = c.g[SP][0];
                call_ptr(c, 0x00317670, 0x001e575c)?;
                c.g[A0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x54));
                c.g[RA][0] = sx(0x001e5768);
                c.g[A1][0] = c.g[V0][0];
                call_ptr(c, 0x003a1000, 0x001e5768)?;
                c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x50));
                break 'b_1e576c;
            }
        }
        c.cycles += 5;
        c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x40));
        c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x30));
        c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x20));
        let t = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x60));
        c.pc = t;
        return Ok(());
    });
}

/// Native resume of `c_ov_state_view_popup_set_variant_subject` (converted from the `entries` body): any entry
/// other than 0x001e5638, after an unwound callee or event.
#[allow(
    unreachable_code,
    unused_assignments,
    unused_labels,
    unused_mut,
    unused_variables
)]
fn c_ov_state_view_popup_set_variant_subject_resume(c: &mut Cpu) {
    guest(c, |c| {
        let mut pc: u32 = c.pc;
        loop {
            match pc {
                0x001e5638 => {
                    c.cycles += 9;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x60));
                    c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x102c));
                    c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x50));
                    c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x30));
                    c.g[S0][0] = c.g[A1][0];
                    c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x40));
                    c.g[S2][0] = c.g[A0][0];
                    let t = c.g[V0][0] == 0u64;
                    c.sd((c.g[SP][0] as u32).wrapping_add(0x20), c.g[RA][0]);
                    if t {
                        pc = 0x001e566c;
                        continue;
                    }
                    pc = 0x001e565c;
                    continue;
                }
                0x001e565c => {
                    c.cycles += 4;
                    c.g[RA][0] = sx(0x001e5664);
                    Callee {
                        addr: 0x001e5aa0,
                        f: ee::s04::cOVState_ViewPopup_GetGroupVariant,
                    }
                    .call(c, 0x001e5664)?;
                    let t = true;
                    c.g[S1][0] = c.g[V0][0];
                    if t {
                        pc = 0x001e5680;
                        continue;
                    }
                    pc = 0x001e566c;
                    continue;
                }
                0x001e566c => {
                    c.cycles += 5;
                    c.g[RA][0] = sx(0x001e5674);
                    c.g[A0][0] = c.g[S0][0];
                    Callee {
                        addr: 0x001e3388,
                        f: ee::s04::MessageCenter_FindMessage,
                    }
                    .call(c, 0x001e5674)?;
                    c.g[RA][0] = sx(0x001e567c);
                    c.g[A0][0] = c.g[V0][0];
                    Callee {
                        addr: 0x001e3650,
                        f: ee::s04::MessageCenter_GetMessageVariant,
                    }
                    .call(c, 0x001e567c)?;
                    c.g[S1][0] = c.g[V0][0];
                    pc = 0x001e5680;
                    continue;
                }
                0x001e5680 => {
                    c.cycles += 5;
                    c.g[A0][0] = 0x3;
                    c.g[RA][0] = sx(0x001e568c);
                    c.g[A1][0] = c.g[S0][0];
                    Callee {
                        addr: 0x001e2d58,
                        f: ee::s04::MessageCenter_IsMessageOfType,
                    }
                    .call(c, 0x001e568c)?;
                    let t = c.g[V0][0] == 0u64;
                    c.g[V1][0] = sx((c.g[S0][0] as u32).wrapping_sub(0x73));
                    if t {
                        pc = 0x001e56d8;
                        continue;
                    }
                    pc = 0x001e5694;
                    continue;
                }
                0x001e5694 => {
                    c.cycles += 3;
                    c.g[V0][0] = (c.g[V1][0] < 0x18u64) as u64;
                    let t = c.g[V0][0] == 0u64;
                    c.g[V0][0] = 0x470000;
                    if t {
                        pc = 0x001e5748;
                        continue;
                    }
                    pc = 0x001e56a0;
                    continue;
                }
                0x001e56a0 => {
                    c.cycles += 6;
                    c.g[V1][0] = sx((c.g[V1][0] as u32) << 2);
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x1d20));
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    c.g[A0][0] = c.lw(c.g[V1][0] as u32);
                    let t = c.g[A0][0] as u32;

                    pc = t;
                    continue;
                }
                0x001e56b8 => {
                    c.cycles += 4;
                    c.g[A1][0] = 0x470000;
                    c.g[A2][0] = c.g[S1][0];
                    let t = true;
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x1ec0));
                    if t {
                        pc = 0x001e5714;
                        continue;
                    }
                    pc = 0x001e56c8;
                    continue;
                }
                0x001e56c8 => {
                    c.cycles += 4;
                    c.g[A1][0] = 0x470000;
                    c.g[A2][0] = c.g[S1][0];
                    let t = true;
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x1ea0));
                    if t {
                        pc = 0x001e5714;
                        continue;
                    }
                    pc = 0x001e56d8;
                    continue;
                }
                0x001e56d8 => {
                    c.cycles += 5;
                    c.g[A0][0] = 0x5;
                    c.g[RA][0] = sx(0x001e56e4);
                    c.g[A1][0] = c.g[S0][0];
                    Callee {
                        addr: 0x001e2d58,
                        f: ee::s04::MessageCenter_IsMessageOfType,
                    }
                    .call(c, 0x001e56e4)?;
                    let t = c.g[V0][0] == 0u64;
                    c.g[A1][0] = 0x470000;
                    if t {
                        pc = 0x001e56f8;
                        continue;
                    }
                    pc = 0x001e56ec;
                    continue;
                }
                0x001e56ec => {
                    c.cycles += 3;
                    c.g[A2][0] = c.g[S1][0];
                    let t = true;
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x1e80));
                    if t {
                        pc = 0x001e5714;
                        continue;
                    }
                    pc = 0x001e56f8;
                    continue;
                }
                0x001e56f8 => {
                    c.cycles += 5;
                    c.g[A0][0] = 0x4;
                    c.g[RA][0] = sx(0x001e5704);
                    c.g[A1][0] = c.g[S0][0];
                    Callee {
                        addr: 0x001e2d58,
                        f: ee::s04::MessageCenter_IsMessageOfType,
                    }
                    .call(c, 0x001e5704)?;
                    let t = c.g[V0][0] == 0u64;
                    c.g[A1][0] = 0x470000;
                    if t {
                        pc = 0x001e5724;
                        continue;
                    }
                    pc = 0x001e570c;
                    continue;
                }
                0x001e570c => {
                    c.cycles += 2;
                    c.g[A2][0] = c.g[S1][0];
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x1e60));
                    pc = 0x001e5714;
                    continue;
                }
                0x001e5714 => {
                    c.cycles += 4;
                    c.g[RA][0] = sx(0x001e571c);
                    c.g[A0][0] = c.g[SP][0];
                    call_ptr(c, 0x00417828, 0x001e571c)?;
                    let t = true;
                    c.g[V0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x54));
                    if t {
                        pc = 0x001e574c;
                        continue;
                    }
                    pc = 0x001e5724;
                    continue;
                }
                0x001e5724 => {
                    c.cycles += 5;
                    c.g[A1][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x001e5730);
                    c.g[A0][0] = 0x8;
                    Callee {
                        addr: 0x001e2d58,
                        f: ee::s04::MessageCenter_IsMessageOfType,
                    }
                    .call(c, 0x001e5730)?;
                    let t = c.g[V0][0] == 0u64;
                    c.g[A1][0] = 0x470000;
                    if t {
                        pc = 0x001e5748;
                        continue;
                    }
                    pc = 0x001e5738;
                    continue;
                }
                0x001e5738 => {
                    c.cycles += 4;
                    c.g[A2][0] = c.g[S1][0];
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x1e40));
                    c.g[RA][0] = sx(0x001e5748);
                    c.g[A0][0] = c.g[SP][0];
                    call_ptr(c, 0x00417828, 0x001e5748)?;
                    pc = 0x001e5748;
                    continue;
                }
                0x001e5748 => {
                    c.cycles += 1;
                    c.g[V0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x54));
                    pc = 0x001e574c;
                    continue;
                }
                0x001e574c => {
                    c.cycles += 2;
                    let t = c.g[V0][0] == 0u64;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x50));
                    if t {
                        pc = 0x001e576c;
                        continue;
                    }
                    pc = 0x001e5754;
                    continue;
                }
                0x001e5754 => {
                    c.cycles += 6;
                    c.g[RA][0] = sx(0x001e575c);
                    c.g[A0][0] = c.g[SP][0];
                    call_ptr(c, 0x00317670, 0x001e575c)?;
                    c.g[A0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x54));
                    c.g[RA][0] = sx(0x001e5768);
                    c.g[A1][0] = c.g[V0][0];
                    call_ptr(c, 0x003a1000, 0x001e5768)?;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x50));
                    pc = 0x001e576c;
                    continue;
                }
                0x001e576c => {
                    c.cycles += 5;
                    c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x40));
                    c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x30));
                    c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x20));
                    let t = c.g[RA][0] as u32;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x60));
                    c.pc = t;
                    return Ok(());
                }
                _ => {
                    c.jump_out(pc, 0x001e5638, 0x001e5780);
                    return Ok(());
                }
            }
        }
    });
}

/// `OVScreenFinalStandings_TransitionIn` (0x001e6718, `cOVState_FINAL_STANDINGS_onGainTransition`):
/// the final-standings overlay's gain-transition handler. Fills the standings screen's text and
/// icon widgets (location, rider names and points, trophy icons) and shows or hides them by the
/// event type in the game state (jump table at 0x46e7b0 + 4 * kind).
/// Converted from the generated body (labelled blocks: every register, cycle and call kept).
/// Any other `pc` (a resume after an unwound callee or event) runs the
/// generated body (at install: its `__generated` alias).
pub fn ov_screen_final_standings_transition_in(c: &mut Cpu) {
    if c.pc != 0x001e6718 {
        return ov_screen_final_standings_transition_in_resume(c);
    }
    guest(c, |c| 'l_1e6718: loop {
        'b_1e7528: {
            c.cycles += 15;
            c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x460));
            c.sq(22, (c.g[SP][0] as u32).wrapping_add(0x3f0));
            c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x450));
            c.g[S6][0] = c.g[A0][0];
            c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x440));
            c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x430));
            c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x420));
            c.sq(20, (c.g[SP][0] as u32).wrapping_add(0x410));
            c.sq(21, (c.g[SP][0] as u32).wrapping_add(0x400));
            c.sq(23, (c.g[SP][0] as u32).wrapping_add(0x3e0));
            c.sq(30, (c.g[SP][0] as u32).wrapping_add(0x3d0));
            c.sd((c.g[SP][0] as u32).wrapping_add(0x3c0), c.g[RA][0]);
            c.g[V0][0] = c.lw((c.g[S6][0] as u32).wrapping_add(0x9c));
            let t = c.g[V0][0] == 0u64;
            c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x450));
            if t {
                break 'b_1e7528;
            } else {
                'b_1e6868: {
                    'b_1e67e4: {
                        'b_1e67d0: {
                            c.cycles += 28;
                            c.g[RA][0] = sx(0x001e675c);
                            c.sw((c.g[S6][0] as u32).wrapping_add(0x9c), 0u64);
                            call_ptr(c, 0x0014dc80, 0x001e675c)?;
                            c.g[A0][0] = c.g[V0][0];
                            c.g[RA][0] = sx(0x001e6768);
                            c.g[A1][0] = 0x1;
                            call_ptr(c, 0x0014dd58, 0x001e6768)?;
                            c.g[RA][0] = sx(0x001e6770);
                            c.sw((c.g[SP][0] as u32).wrapping_add(0x394), c.g[V0][0]);
                            call_ptr(c, 0x0014dc80, 0x001e6770)?;
                            c.g[A0][0] = c.g[V0][0];
                            c.g[RA][0] = sx(0x001e677c);
                            c.g[A1][0] = 0u64;
                            call_ptr(c, 0x0014dd58, 0x001e677c)?;
                            c.g[RA][0] = sx(0x001e6784);
                            c.g[S1][0] = c.g[V0][0];
                            call_ptr(c, 0x0014dc80, 0x001e6784)?;
                            c.g[A0][0] = c.g[V0][0];
                            c.g[RA][0] = sx(0x001e6790);
                            c.g[A1][0] = 0x2;
                            call_ptr(c, 0x0014dd58, 0x001e6790)?;
                            c.sw((c.g[SP][0] as u32).wrapping_add(0x398), c.g[V0][0]);
                            c.g[V1][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                            c.g[V0][0] = 0x530000;
                            c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x5bc8));
                            c.g[V1][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0xc0));
                            c.sw((c.g[SP][0] as u32).wrapping_add(0x39c), c.g[V1][0]);
                            c.g[V1][0] = c.lw(c.g[V1][0] as u32);
                            c.sw((c.g[SP][0] as u32).wrapping_add(0x3a0), c.g[V1][0]);
                            c.g[A0][0] = c.lb((c.g[V0][0] as u32).wrapping_add(0x49));
                            c.sw((c.g[SP][0] as u32).wrapping_add(0x3a4), c.g[A0][0]);
                            c.g[S7][0] = c.lb((c.g[V0][0] as u32).wrapping_add(0x48));
                            let t = c.g[S7][0] == 0u64;
                            c.g[V0][0] = 0x2;
                            if t {
                                break 'b_1e67d0;
                            } else {
                                c.cycles += 3;
                                c.g[A1][0] = sx((c.g[S7][0] as u32).wrapping_sub(0x5));
                                let t = c.g[A0][0] == c.g[V0][0];
                                c.sw((c.g[SP][0] as u32).wrapping_add(0x3b4), c.g[A1][0]);
                                if t {
                                    break 'b_1e67e4;
                                } else {
                                    break 'b_1e67d0;
                                }
                            }
                        }
                        c.cycles += 5;
                        c.g[V0][0] = sx((c.g[S7][0] as u32).wrapping_sub(0x5));
                        c.sw((c.g[SP][0] as u32).wrapping_add(0x3b4), c.g[V0][0]);
                        c.g[V0][0] = (c.g[V0][0] < 0x2u64) as u64;
                        if c.g[V0][0] == 0u64 {
                            c.g[A0][0] = 0x470000;
                            break 'b_1e6868;
                        } else {
                            break 'b_1e67e4;
                        }
                    }
                    c.cycles += 33;
                    c.g[A0][0] = 0x470000;
                    c.g[RA][0] = sx(0x001e67f0);
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x1ac8));
                    call_ptr(c, 0x00317670, 0x001e67f0)?;
                    c.g[A0][0] = c.lw((c.g[S6][0] as u32).wrapping_add(0x40));
                    c.g[RA][0] = sx(0x001e67fc);
                    c.g[A1][0] = c.g[V0][0];
                    call_ptr(c, 0x0039d860, 0x001e67fc)?;
                    c.g[S0][0] = c.g[V0][0];
                    c.g[A1][0] = 0x1;
                    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x8));
                    c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x48));
                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x4c));
                    let t = c.g[V1][0] as u32;
                    c.g[RA][0] = sx(0x001e6818);
                    c.g[A0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    call_ptr(c, t, 0x001e6818)?;
                    c.ldl(6, (c.g[S0][0] as u32).wrapping_add(0x4b));
                    c.ldr(6, (c.g[S0][0] as u32).wrapping_add(0x44));
                    c.g[A3][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x4c));
                    c.sdl(6, (c.g[SP][0] as u32).wrapping_add(0x7));
                    c.sdr(6, c.g[SP][0] as u32);
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x8), c.g[A3][0]);
                    c.g[AT][0] = 0x43480000;
                    c.mtc1(1, 2);
                    c.lwc1(0, c.g[SP][0] as u32);
                    c.lwc1(1, (c.g[SP][0] as u32).wrapping_add(0x8));
                    c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0x10));
                    c.swc1(2, (c.g[SP][0] as u32).wrapping_add(0x14));
                    c.swc1(1, (c.g[SP][0] as u32).wrapping_add(0x18));
                    c.ldl(4, (c.g[SP][0] as u32).wrapping_add(0x17));
                    c.ldr(4, (c.g[SP][0] as u32).wrapping_add(0x10));
                    c.g[A1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x18));
                    c.sdl(4, (c.g[S0][0] as u32).wrapping_add(0x4b));
                    c.sdr(4, (c.g[S0][0] as u32).wrapping_add(0x44));
                    c.sw((c.g[S0][0] as u32).wrapping_add(0x4c), c.g[A1][0]);
                    c.g[A0][0] = 0x470000;
                    break 'b_1e6868;
                }
                'b_1e6934: {
                    c.cycles += 19;
                    c.g[RA][0] = sx(0x001e6870);
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x1c78));
                    call_ptr(c, 0x00317670, 0x001e6870)?;
                    c.g[A0][0] = c.lw((c.g[S6][0] as u32).wrapping_add(0x40));
                    c.g[RA][0] = sx(0x001e687c);
                    c.g[A1][0] = c.g[V0][0];
                    call_ptr(c, 0x0039d860, 0x001e687c)?;
                    c.g[S0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x20));
                    c.g[A0][0] = c.g[S1][0];
                    c.g[S2][0] = c.g[V0][0];
                    c.g[RA][0] = sx(0x001e6890);
                    c.g[S3][0] = c.g[S0][0];
                    call_ptr(c, 0x00144bf0, 0x001e6890)?;
                    c.g[A1][0] = c.g[V0][0];
                    c.g[RA][0] = sx(0x001e689c);
                    c.g[A0][0] = c.g[S0][0];
                    call_ptr(c, 0x002c2540, 0x001e689c)?;
                    c.g[V0][0] = 0x530000;
                    c.g[V1][0] = sx((c.g[V0][0] as u32).wrapping_add(0x5bc8));
                    c.g[V1][0] = c.lb((c.g[V1][0] as u32).wrapping_add(0x48));
                    c.g[V0][0] = (c.g[V1][0] < 0x6u64) as u64;
                    let t = c.g[V0][0] == 0u64;
                    c.g[A3][0] = 0u64;
                    if t {
                        break 'b_1e6934;
                    } else {
                        'b_1e690c: {
                            'b_1e6900: {
                                'b_1e68f0: {
                                    'b_1e68e0: {
                                        c.cycles += 7;
                                        c.g[V0][0] = 0x470000;
                                        c.g[V1][0] = sx((c.g[V1][0] as u32) << 2);
                                        c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x1850));
                                        c.g[V1][0] =
                                            sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                                        c.g[A0][0] = c.lw(c.g[V1][0] as u32);
                                        let t = c.g[A0][0] as u32;
                                        match t {
                                            0x001e6718 => {
                                                if event_due(c) {
                                                    deliver_event_here(c, 0x001e6718);
                                                }
                                                continue 'l_1e6718;
                                            }
                                            0x001e68d0 => {
                                                c.cycles += 4;
                                                c.g[V0][0] =
                                                    c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                                                c.g[A0][0] = 0x470000;
                                                let t = true;
                                                c.g[A0][0] =
                                                    sx((c.g[A0][0] as u32).wrapping_sub(0x1ab8));
                                                if t {
                                                    break 'b_1e690c;
                                                } else {
                                                    break 'b_1e68e0;
                                                }
                                            }
                                            0x001e68e0 => {
                                                break 'b_1e68e0;
                                            }
                                            0x001e68f0 => {
                                                break 'b_1e68f0;
                                            }
                                            0x001e6900 => {
                                                break 'b_1e6900;
                                            }
                                            0x001e6934 => {
                                                break 'b_1e6934;
                                            }
                                            _ => {
                                                c.jump_out(t, 0x001e6718, 0x001e7558);
                                                return Ok(());
                                            }
                                        }
                                    }
                                    c.cycles += 4;
                                    c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                                    c.g[A0][0] = 0x470000;
                                    let t = true;
                                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x1c68));
                                    if t {
                                        break 'b_1e690c;
                                    } else {
                                        break 'b_1e68f0;
                                    }
                                }
                                c.cycles += 4;
                                c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                                c.g[A0][0] = 0x470000;
                                let t = true;
                                c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x1c58));
                                if t {
                                    break 'b_1e690c;
                                } else {
                                    break 'b_1e6900;
                                }
                            }
                            c.cycles += 3;
                            c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                            c.g[A0][0] = 0x470000;
                            c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x1c40));
                            break 'b_1e690c;
                        }
                        c.cycles += 10;
                        c.g[S0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x8c));
                        c.g[S1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x4));
                        c.g[V0][0] = c.lh((c.g[S1][0] as u32).wrapping_add(0x20));
                        c.g[RA][0] = sx(0x001e6920);
                        c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[V0][0] as u32));
                        call_ptr(c, 0x00317670, 0x001e6920)?;
                        c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x24));
                        c.g[A0][0] = c.g[S0][0];
                        let t = c.g[V1][0] as u32;
                        c.g[RA][0] = sx(0x001e6930);
                        c.g[A1][0] = c.g[V0][0];
                        call_ptr(c, t, 0x001e6930)?;
                        c.g[A3][0] = c.g[V0][0];
                        break 'b_1e6934;
                    }
                }
                'b_1e6978: {
                    'b_1e6964: {
                        c.cycles += 4;
                        c.g[V0][0] = 0x4a0000;
                        c.g[V1][0] = 0x6;
                        let t = c.g[S7][0] != c.g[V1][0];
                        c.g[A1][0] = sx((c.g[V0][0] as u32).wrapping_add(0x2140));
                        if t {
                            break 'b_1e6964;
                        } else {
                            c.cycles += 8;
                            c.g[S0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x90));
                            c.g[A1][0] = 0x470000;
                            c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x1aa8));
                            c.g[A2][0] = c.g[S3][0];
                            c.g[RA][0] = sx(0x001e695c);
                            c.g[A0][0] = c.g[S0][0];
                            call_ptr(c, 0x002c27c0, 0x001e695c)?;
                            let t = true;
                            c.g[A1][0] = c.g[S0][0];
                            if t {
                                break 'b_1e6978;
                            } else {
                                break 'b_1e6964;
                            }
                        }
                    }
                    c.cycles += 5;
                    c.g[S0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x90));
                    c.g[A2][0] = c.g[S3][0];
                    c.g[RA][0] = sx(0x001e6974);
                    c.g[A0][0] = c.g[S0][0];
                    call_ptr(c, 0x002c27c0, 0x001e6974)?;
                    c.g[A1][0] = c.g[S0][0];
                    break 'b_1e6978;
                }
                'b_1e6a74: {
                    'b_1e6a5c: {
                        'b_1e6a40: {
                            'b_1e69b4: {
                                c.cycles += 12;
                                c.g[RA][0] = sx(0x001e6980);
                                c.g[A0][0] = c.g[S2][0];
                                call_ptr(c, 0x003a0e90, 0x001e6980)?;
                                c.g[A0][0] = 0x4a0000;
                                c.g[RA][0] = sx(0x001e698c);
                                c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x2148));
                                call_ptr(c, 0x00317670, 0x001e698c)?;
                                c.g[A0][0] = c.lw((c.g[S6][0] as u32).wrapping_add(0x40));
                                c.g[RA][0] = sx(0x001e6998);
                                c.g[A1][0] = c.g[V0][0];
                                call_ptr(c, 0x0039d860, 0x001e6998)?;
                                c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x3a4));
                                c.g[V1][0] = 0x2;
                                let t = c.g[A0][0] != c.g[V1][0];
                                c.g[S2][0] = c.g[V0][0];
                                if t {
                                    break 'b_1e69b4;
                                } else {
                                    c.cycles += 3;
                                    c.g[A0][0] = 0x470000;
                                    let t = true;
                                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x1a98));
                                    if t {
                                        break 'b_1e6a40;
                                    } else {
                                        break 'b_1e69b4;
                                    }
                                }
                            }
                            'b_1e69d0: {
                                c.cycles += 4;
                                c.g[A1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x3a4));
                                c.g[A0][0] = 0x1;
                                let t = c.g[A1][0] != c.g[A0][0];

                                if t {
                                    break 'b_1e69d0;
                                } else {
                                    c.cycles += 3;
                                    c.g[A0][0] = 0x470000;
                                    let t = true;
                                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x1a78));
                                    if t {
                                        break 'b_1e6a40;
                                    } else {
                                        break 'b_1e69d0;
                                    }
                                }
                            }
                            'b_1e6a2c: {
                                c.cycles += 2;
                                if c.g[S7][0] != 0u64 {
                                    c.g[V1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x3b4));
                                    break 'b_1e6a2c;
                                } else {
                                    'b_1e6a24: {
                                        'b_1e6a18: {
                                            c.cycles += 3;
                                            c.g[A2][0] =
                                                c.lw((c.g[SP][0] as u32).wrapping_add(0x3a0));
                                            let t = c.g[A2][0] == c.g[V1][0];
                                            c.g[V0][0] = ((c.g[A2][0] as i64) < 3i64) as u64;
                                            if t {
                                                break 'b_1e6a18;
                                            } else {
                                                'b_1e6a10: {
                                                    'b_1e69fc: {
                                                        c.cycles += 2;
                                                        let t = c.g[V0][0] == 0u64;
                                                        c.g[A3][0] = c
                                                            .lw((c.g[SP][0] as u32)
                                                                .wrapping_add(0x3a0));
                                                        if t {
                                                            break 'b_1e69fc;
                                                        } else {
                                                            c.cycles += 2;
                                                            let t = c.g[A2][0] == c.g[A0][0];
                                                            c.g[A0][0] = 0x470000;
                                                            if t {
                                                                break 'b_1e6a10;
                                                            } else {
                                                                c.cycles += 2;
                                                                let t = true;
                                                                c.g[A0][0] = 0x470000;
                                                                if t {
                                                                    break 'b_1e6a74;
                                                                } else {
                                                                    break 'b_1e69fc;
                                                                }
                                                            }
                                                        }
                                                    }
                                                    c.cycles += 3;
                                                    c.g[V0][0] = 0x3;
                                                    let t = c.g[A3][0] == c.g[V0][0];
                                                    c.g[A0][0] = 0x470000;
                                                    if t {
                                                        break 'b_1e6a24;
                                                    } else {
                                                        c.cycles += 2;
                                                        let t = true;
                                                        c.g[A0][0] = 0x470000;
                                                        if t {
                                                            break 'b_1e6a74;
                                                        } else {
                                                            break 'b_1e6a10;
                                                        }
                                                    }
                                                }
                                                c.cycles += 2;
                                                let t = true;
                                                c.g[A0][0] =
                                                    sx((c.g[A0][0] as u32).wrapping_sub(0x1a58));
                                                if t {
                                                    break 'b_1e6a40;
                                                } else {
                                                    break 'b_1e6a18;
                                                }
                                            }
                                        }
                                        c.cycles += 3;
                                        c.g[A0][0] = 0x470000;
                                        let t = true;
                                        c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x1a40));
                                        if t {
                                            break 'b_1e6a40;
                                        } else {
                                            break 'b_1e6a24;
                                        }
                                    }
                                    c.cycles += 2;
                                    let t = true;
                                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x1a28));
                                    if t {
                                        break 'b_1e6a40;
                                    } else {
                                        break 'b_1e6a2c;
                                    }
                                }
                            }
                            c.cycles += 3;
                            c.g[V0][0] = (c.g[V1][0] < 0x2u64) as u64;
                            let t = c.g[V0][0] == 0u64;
                            c.g[A0][0] = 0x470000;
                            if t {
                                break 'b_1e6a5c;
                            } else {
                                c.cycles += 2;
                                c.g[A0][0] = 0x470000;
                                c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x1a10));
                                break 'b_1e6a40;
                            }
                        }
                        c.cycles += 7;
                        c.g[RA][0] = sx(0x001e6a48);
                        call_ptr(c, 0x00317670, 0x001e6a48)?;
                        c.g[A0][0] = c.g[S2][0];
                        c.g[RA][0] = sx(0x001e6a54);
                        c.g[A1][0] = c.g[V0][0];
                        call_ptr(c, 0x003a1000, 0x001e6a54)?;
                        let t = true;
                        c.g[A0][0] = 0x470000;
                        if t {
                            break 'b_1e6a74;
                        } else {
                            break 'b_1e6a5c;
                        }
                    }
                    c.cycles += 6;
                    c.g[RA][0] = sx(0x001e6a64);
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x1a28));
                    call_ptr(c, 0x00317670, 0x001e6a64)?;
                    c.g[A0][0] = c.g[S2][0];
                    c.g[RA][0] = sx(0x001e6a70);
                    c.g[A1][0] = c.g[V0][0];
                    call_ptr(c, 0x003a1000, 0x001e6a70)?;
                    c.g[A0][0] = 0x470000;
                    break 'b_1e6a74;
                }
                'b_1e6ad4: {
                    'b_1e6abc: {
                        'b_1e6a9c: {
                            c.cycles += 7;
                            c.g[RA][0] = sx(0x001e6a7c);
                            c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x19f8));
                            call_ptr(c, 0x00317670, 0x001e6a7c)?;
                            c.g[A0][0] = c.lw((c.g[S6][0] as u32).wrapping_add(0x40));
                            c.g[RA][0] = sx(0x001e6a88);
                            c.g[A1][0] = c.g[V0][0];
                            call_ptr(c, 0x0039d860, 0x001e6a88)?;
                            let t = c.g[S7][0] == 0u64;
                            c.g[S2][0] = c.g[V0][0];
                            if t {
                                break 'b_1e6a9c;
                            } else {
                                c.cycles += 3;
                                c.g[V0][0] = 0x5;
                                let t = c.g[S7][0] != c.g[V0][0];
                                c.g[A0][0] = 0x470000;
                                if t {
                                    break 'b_1e6abc;
                                } else {
                                    break 'b_1e6a9c;
                                }
                            }
                        }
                        c.cycles += 8;
                        c.g[A0][0] = 0x470000;
                        c.g[RA][0] = sx(0x001e6aa8);
                        c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x19e8));
                        call_ptr(c, 0x00317670, 0x001e6aa8)?;
                        c.g[A0][0] = c.g[S2][0];
                        c.g[RA][0] = sx(0x001e6ab4);
                        c.g[A1][0] = c.g[V0][0];
                        call_ptr(c, 0x003a1000, 0x001e6ab4)?;
                        let t = true;
                        c.g[A1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x3b4));
                        if t {
                            break 'b_1e6ad4;
                        } else {
                            break 'b_1e6abc;
                        }
                    }
                    c.cycles += 6;
                    c.g[RA][0] = sx(0x001e6ac4);
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x19d8));
                    call_ptr(c, 0x00317670, 0x001e6ac4)?;
                    c.g[A0][0] = c.g[S2][0];
                    c.g[RA][0] = sx(0x001e6ad0);
                    c.g[A1][0] = c.g[V0][0];
                    call_ptr(c, 0x003a1000, 0x001e6ad0)?;
                    c.g[A1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x3b4));
                    break 'b_1e6ad4;
                }
                'b_1e6b20: {
                    'b_1e6af0: {
                        c.cycles += 4;
                        c.g[A0][0] = 0x6;
                        c.g[V0][0] = (c.g[A1][0] < 0x2u64) as u64;
                        let t = c.g[V0][0] == 0u64;
                        c.sw((c.g[SP][0] as u32).wrapping_add(0x3a8), c.g[A0][0]);
                        if t {
                            break 'b_1e6af0;
                        } else {
                            c.cycles += 3;
                            c.g[A2][0] = 0x2;
                            let t = true;
                            c.sw((c.g[SP][0] as u32).wrapping_add(0x3a8), c.g[A2][0]);
                            if t {
                                break 'b_1e6b20;
                            } else {
                                break 'b_1e6af0;
                            }
                        }
                    }
                    'b_1e6b1c: {
                        'b_1e6b0c: {
                            c.cycles += 2;
                            let t = c.g[S7][0] != 0u64;
                            c.g[A3][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x3a4));
                            if t {
                                break 'b_1e6b0c;
                            } else {
                                c.cycles += 5;
                                c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                                c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x84));
                                c.g[A0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0xc));
                                let t = true;
                                c.g[A0][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x78));
                                if t {
                                    break 'b_1e6b1c;
                                } else {
                                    break 'b_1e6b0c;
                                }
                            }
                        }
                        c.cycles += 4;
                        c.g[V1][0] = 0x2;
                        c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x3a8));
                        c.g[V0][0] = c.g[A3][0] ^ 0x2;
                        if c.g[V0][0] == 0 {
                            c.g[A0][0] = c.g[V1][0];
                        }
                        break 'b_1e6b1c;
                    }
                    c.cycles += 1;
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x3a8), c.g[A0][0]);
                    break 'b_1e6b20;
                }
                c.cycles += 14;
                c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x394));
                c.g[A1][0] = 0u64;
                c.g[RA][0] = sx(0x001e6b30);
                c.g[S1][0] = 0u64;
                call_ptr(c, 0x00146e98, 0x001e6b30)?;
                c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x394));
                c.g[A1][0] = 0x1;
                c.sw((c.g[SP][0] as u32).wrapping_add(0x3b0), 0u64);
                c.g[RA][0] = sx(0x001e6b44);
                c.g[FP][0] = c.g[V0][0];
                call_ptr(c, 0x00146e98, 0x001e6b44)?;
                c.g[A1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x190));
                c.sw((c.g[SP][0] as u32).wrapping_add(0x3ac), c.g[V0][0]);
                c.sw((c.g[SP][0] as u32).wrapping_add(0x3b8), c.g[A1][0]);
                c.g[S3][0] = sx((c.g[SP][0] as u32).wrapping_add(0x160));
                c.g[A2][0] = 0x530000;
                'l_1e6b58: loop {
                    'b_1e6e20: {
                        'b_1e6e1c: {
                            'b_1e6db4: {
                                c.cycles += 7;
                                c.g[V1][0] = sx((c.g[S1][0] as u32) << 2);
                                c.g[V0][0] = sx((c.g[A2][0] as u32).wrapping_add(0x6708));
                                c.g[A3][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x3a8));
                                c.g[V1][0] =
                                    sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                                c.g[A0][0] = ((c.g[S1][0] as i64) < (c.g[A3][0] as i64)) as u64;
                                let t = c.g[A0][0] == 0u64;
                                c.g[S4][0] = c.lw(c.g[V1][0] as u32);
                                if t {
                                    break 'b_1e6db4;
                                } else {
                                    'b_1e6cc0: {
                                        'b_1e6c94: {
                                            'b_1e6c2c: {
                                                'b_1e6c20: {
                                                    'b_1e6be0: {
                                                        c.cycles += 22;
                                                        c.g[S0][0] =
                                                            sx((c.g[S1][0] as u32)
                                                                .wrapping_add(0x1));
                                                        c.g[V0][0] = 0x4a0000;
                                                        c.g[A2][0] = c.g[S0][0];
                                                        c.g[A1][0] = sx((c.g[V0][0] as u32)
                                                            .wrapping_add(0x2170));
                                                        c.g[A0][0] = c.g[S3][0];
                                                        c.g[RA][0] = sx(0x001e6b90);
                                                        c.g[S5][0] = c.g[S0][0];
                                                        call_ptr(c, 0x00417828, 0x001e6b90)?;
                                                        c.g[S0][0] = 0u64;
                                                        c.g[RA][0] = sx(0x001e6b9c);
                                                        c.g[A0][0] = c.g[S3][0];
                                                        call_ptr(c, 0x00317670, 0x001e6b9c)?;
                                                        c.g[A0][0] = c
                                                            .lw((c.g[S6][0] as u32)
                                                                .wrapping_add(0x40));
                                                        c.g[RA][0] = sx(0x001e6ba8);
                                                        c.g[A1][0] = c.g[V0][0];
                                                        call_ptr(c, 0x0039d860, 0x001e6ba8)?;
                                                        c.g[A0][0] = 0x530000;
                                                        c.g[V1][0] = sx((c.g[FP][0] as u32) << 2);
                                                        c.g[A1][0] = sx((c.g[A0][0] as u32)
                                                            .wrapping_add(0x6730));
                                                        c.g[A2][0] = c.g[V1][0];
                                                        c.g[A3][0] = c.g[A0][0];
                                                        c.g[V1][0] = sx((c.g[V1][0] as u32)
                                                            .wrapping_add(c.g[A1][0] as u32));
                                                        c.g[A0][0] = c.lw(c.g[V1][0] as u32);
                                                        let t = c.g[S1][0] != c.g[A0][0];
                                                        c.g[S2][0] = c.g[V0][0];
                                                        if t {
                                                            break 'b_1e6be0;
                                                        } else {
                                                            c.cycles += 5;
                                                            c.g[A0][0] = 0x530000;
                                                            c.g[S0][0] = 0x1;
                                                            c.g[A0][0] = sx((c.g[A0][0] as u32)
                                                                .wrapping_add(0x66a8));
                                                            let t = true;
                                                            c.g[V1][0] = sx((c.g[A2][0] as u32)
                                                                .wrapping_add(c.g[A0][0] as u32));
                                                            if t {
                                                                break 'b_1e6c20;
                                                            } else {
                                                                break 'b_1e6be0;
                                                            }
                                                        }
                                                    }
                                                    c.cycles += 6;
                                                    c.g[V1][0] = 0x530000;
                                                    c.g[A0][0] = 0x2;
                                                    c.g[V1][0] =
                                                        sx((c.g[V1][0] as u32)
                                                            .wrapping_add(0x5bc8));
                                                    c.g[V0][0] = c
                                                        .lb((c.g[V1][0] as u32).wrapping_add(0x49));
                                                    if c.g[V0][0] != c.g[A0][0] {
                                                        c.g[A2][0] = c
                                                            .lw((c.g[SP][0] as u32)
                                                                .wrapping_add(0x39c));
                                                        break 'b_1e6c94;
                                                    } else {
                                                        c.cycles += 6;
                                                        c.g[V0][0] = c
                                                            .lw((c.g[SP][0] as u32)
                                                                .wrapping_add(0x3ac));
                                                        c.g[A0][0] = sx((c.g[V0][0] as u32) << 2);
                                                        c.g[V0][0] = sx((c.g[A0][0] as u32)
                                                            .wrapping_add(c.g[A1][0] as u32));
                                                        c.g[V1][0] = c.lw(c.g[V0][0] as u32);
                                                        let t = c.g[S1][0] != c.g[V1][0];
                                                        c.g[V1][0] = 0x530000;
                                                        if t {
                                                            break 'b_1e6c2c;
                                                        } else {
                                                            c.cycles += 4;
                                                            c.g[A1][0] = 0x530000;
                                                            c.g[S0][0] = 0x1;
                                                            c.g[A1][0] = sx((c.g[A1][0] as u32)
                                                                .wrapping_add(0x66a8));
                                                            c.g[V1][0] = sx((c.g[A0][0] as u32)
                                                                .wrapping_add(c.g[A1][0] as u32));
                                                            break 'b_1e6c20;
                                                        }
                                                    }
                                                }
                                                c.cycles += 3;
                                                c.g[V0][0] = c.lw(c.g[V1][0] as u32);
                                                if c.g[V0][0] == 0 {
                                                    c.g[S0][0] = 0u64;
                                                }
                                                c.g[V1][0] = 0x530000;
                                                break 'b_1e6c2c;
                                            }
                                            c.cycles += 5;
                                            c.g[A0][0] = 0x2;
                                            c.g[V1][0] =
                                                sx((c.g[V1][0] as u32).wrapping_add(0x5bc8));
                                            c.g[V0][0] =
                                                c.lb((c.g[V1][0] as u32).wrapping_add(0x49));
                                            if c.g[V0][0] != c.g[A0][0] {
                                                c.g[A2][0] =
                                                    c.lw((c.g[SP][0] as u32).wrapping_add(0x39c));
                                                break 'b_1e6c94;
                                            } else {
                                                'b_1e6c78: {
                                                    'b_1e6c60: {
                                                        c.cycles += 5;
                                                        c.g[A0][0] = sx((c.g[A3][0] as u32)
                                                            .wrapping_add(0x6730));
                                                        c.g[V0][0] = sx((c.g[A2][0] as u32)
                                                            .wrapping_add(c.g[A0][0] as u32));
                                                        c.g[V1][0] = c.lw(c.g[V0][0] as u32);
                                                        if c.g[S1][0] != c.g[V1][0] {
                                                            c.g[A1][0] = c.lw((c.g[SP][0] as u32)
                                                                .wrapping_add(0x3ac));
                                                            break 'b_1e6c60;
                                                        } else {
                                                            c.cycles += 3;
                                                            c.g[A0][0] = c.lw((c.g[SP][0] as u32)
                                                                .wrapping_add(0x394));
                                                            let t = true;
                                                            c.g[A1][0] = c.g[FP][0];
                                                            if t {
                                                                break 'b_1e6c78;
                                                            } else {
                                                                break 'b_1e6c60;
                                                            }
                                                        }
                                                    }
                                                    c.cycles += 5;
                                                    c.g[V0][0] = sx((c.g[A1][0] as u32) << 2);
                                                    c.g[V0][0] = sx((c.g[V0][0] as u32)
                                                        .wrapping_add(c.g[A0][0] as u32));
                                                    c.g[V1][0] = c.lw(c.g[V0][0] as u32);
                                                    let t = c.g[S1][0] != c.g[V1][0];
                                                    c.g[A2][0] =
                                                        c.lw(
                                                            (c.g[SP][0] as u32).wrapping_add(0x39c)
                                                        );
                                                    if t {
                                                        break 'b_1e6c94;
                                                    } else {
                                                        c.cycles += 1;
                                                        c.g[A0][0] = c
                                                            .lw((c.g[SP][0] as u32)
                                                                .wrapping_add(0x394));
                                                        break 'b_1e6c78;
                                                    }
                                                }
                                                c.cycles += 7;
                                                c.g[RA][0] = sx(0x001e6c80);
                                                call_ptr(c, 0x00146f88, 0x001e6c80)?;
                                                c.g[A0][0] = c.g[S2][0];
                                                c.g[RA][0] = sx(0x001e6c8c);
                                                c.g[A1][0] = c.g[V0][0];
                                                call_ptr(c, 0x003a0c50, 0x001e6c8c)?;
                                                let t = true;
                                                c.g[A3][0] = 0x470000;
                                                if t {
                                                    break 'b_1e6cc0;
                                                } else {
                                                    break 'b_1e6c94;
                                                }
                                            }
                                        }
                                        c.cycles += 11;
                                        c.g[V0][0] = sx((c.g[S4][0] as u32) << 2);
                                        c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x398));
                                        c.g[V1][0] =
                                            sx((c.g[A2][0] as u32).wrapping_add(c.g[V0][0] as u32));
                                        c.g[V0][0] = c.g[V1][0];
                                        c.g[A2][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x40));
                                        c.g[RA][0] = sx(0x001e6cb0);
                                        c.g[A1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x18));
                                        call_ptr(c, 0x0014eec8, 0x001e6cb0)?;
                                        c.g[A0][0] = c.g[S2][0];
                                        c.g[RA][0] = sx(0x001e6cbc);
                                        c.g[A1][0] = c.g[V0][0];
                                        call_ptr(c, 0x003a0c50, 0x001e6cbc)?;
                                        c.g[A3][0] = 0x470000;
                                        break 'b_1e6cc0;
                                    }
                                    'b_1e6d08: {
                                        c.cycles += 11;
                                        c.g[A2][0] = c.g[S5][0];
                                        c.g[A1][0] = sx((c.g[A3][0] as u32).wrapping_sub(0x19c8));
                                        c.g[RA][0] = sx(0x001e6cd0);
                                        c.g[A0][0] = c.g[S3][0];
                                        call_ptr(c, 0x00417828, 0x001e6cd0)?;
                                        c.g[RA][0] = sx(0x001e6cd8);
                                        c.g[A0][0] = c.g[S3][0];
                                        call_ptr(c, 0x00317670, 0x001e6cd8)?;
                                        c.g[A0][0] = c.lw((c.g[S6][0] as u32).wrapping_add(0x40));
                                        c.g[RA][0] = sx(0x001e6ce4);
                                        c.g[A1][0] = c.g[V0][0];
                                        call_ptr(c, 0x0039d860, 0x001e6ce4)?;
                                        let t = c.g[S0][0] == 0u64;
                                        c.g[S2][0] = c.g[V0][0];
                                        if t {
                                            break 'b_1e6d08;
                                        } else {
                                            c.cycles += 7;
                                            c.g[V0][0] = 0x4a0000;
                                            c.g[A0][0] = c.g[S2][0];
                                            c.g[RA][0] = sx(0x001e6cfc);
                                            c.g[A1][0] =
                                                sx((c.g[V0][0] as u32).wrapping_add(0x2160));
                                            call_ptr(c, 0x003a0c50, 0x001e6cfc)?;
                                            c.g[V1][0] = 0x1;
                                            let t = true;
                                            c.sw(
                                                (c.g[SP][0] as u32).wrapping_add(0x3b0),
                                                c.g[V1][0],
                                            );
                                            if t {
                                                break 'b_1e6e1c;
                                            } else {
                                                break 'b_1e6d08;
                                            }
                                        }
                                    }
                                    'b_1e6d80: {
                                        'b_1e6d18: {
                                            c.cycles += 2;
                                            let t = c.g[S7][0] == 0u64;
                                            c.g[V0][0] = 0x5;
                                            if t {
                                                break 'b_1e6d18;
                                            } else {
                                                c.cycles += 2;
                                                let t = c.g[S7][0] != c.g[V0][0];
                                                c.g[A2][0] = 0x530000;
                                                if t {
                                                    break 'b_1e6d80;
                                                } else {
                                                    break 'b_1e6d18;
                                                }
                                            }
                                        }
                                        'b_1e6d58: {
                                            'b_1e6d44: {
                                                c.cycles += 7;
                                                c.g[A0][0] = 0x530000;
                                                c.g[V0][0] = sx((c.g[S4][0] as u32) << 2);
                                                c.g[A0][0] =
                                                    sx((c.g[A0][0] as u32).wrapping_add(0x6640));
                                                c.g[V0][0] = sx((c.g[V0][0] as u32)
                                                    .wrapping_add(c.g[A0][0] as u32));
                                                c.g[V0][0] = c.lw(c.g[V0][0] as u32);
                                                let t = (c.g[V0][0] as i64) < 0;
                                                c.g[V1][0] = sx((c.g[V0][0] as u32) >> 1);
                                                if t {
                                                    break 'b_1e6d44;
                                                } else {
                                                    c.cycles += 4;
                                                    c.mtc1(2, 0);
                                                    c.cvt_s_w(0, 0);
                                                    let t = true;

                                                    if t {
                                                        break 'b_1e6d58;
                                                    } else {
                                                        break 'b_1e6d44;
                                                    }
                                                }
                                            }
                                            c.cycles += 5;
                                            c.g[V0][0] = c.g[V0][0] & 0x1;
                                            c.g[V0][0] = c.g[V0][0] | c.g[V1][0];
                                            c.mtc1(2, 0);
                                            c.cvt_s_w(0, 0);
                                            c.add_s(0, 0, 0);
                                            break 'b_1e6d58;
                                        }
                                        c.cycles += 10;
                                        c.lwc1(12, (c.g[GP][0] as u32).wrapping_sub(0x5794));
                                        c.g[RA][0] = sx(0x001e6d64);
                                        c.mul_s(12, 0, 12);
                                        call_ptr(c, 0x004139f8, 0x001e6d64)?;
                                        c.g[RA][0] = sx(0x001e6d6c);
                                        c.g[A0][0] = c.g[V0][0];
                                        call_ptr(c, 0x0020a1a8, 0x001e6d6c)?;
                                        c.g[A0][0] = c.g[S2][0];
                                        c.g[RA][0] = sx(0x001e6d78);
                                        c.g[A1][0] = c.g[V0][0];
                                        call_ptr(c, 0x003a0c50, 0x001e6d78)?;
                                        let t = true;
                                        c.g[S1][0] = c.g[S5][0];
                                        if t {
                                            break 'b_1e6e20;
                                        } else {
                                            break 'b_1e6d80;
                                        }
                                    }
                                    c.cycles += 13;
                                    c.g[V0][0] = sx((c.g[S4][0] as u32) << 2);
                                    c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_add(0x6640));
                                    c.g[A1][0] = 0x4a0000;
                                    c.g[V0][0] =
                                        sx((c.g[V0][0] as u32).wrapping_add(c.g[A2][0] as u32));
                                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x2138));
                                    c.g[A2][0] = c.lw(c.g[V0][0] as u32);
                                    c.g[RA][0] = sx(0x001e6da0);
                                    c.g[A0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x190));
                                    call_ptr(c, 0x00417828, 0x001e6da0)?;
                                    c.g[A0][0] = c.g[S2][0];
                                    c.g[RA][0] = sx(0x001e6dac);
                                    c.g[A1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x190));
                                    call_ptr(c, 0x003a0c50, 0x001e6dac)?;
                                    let t = true;
                                    c.g[S1][0] = c.g[S5][0];
                                    if t {
                                        break 'b_1e6e20;
                                    } else {
                                        break 'b_1e6db4;
                                    }
                                }
                            }
                            c.cycles += 26;
                            c.g[A3][0] = 0x4a0000;
                            c.g[S0][0] = sx((c.g[S1][0] as u32).wrapping_add(0x1));
                            c.g[A1][0] = sx((c.g[A3][0] as u32).wrapping_add(0x2170));
                            c.g[A2][0] = c.g[S0][0];
                            c.g[RA][0] = sx(0x001e6dcc);
                            c.g[A0][0] = c.g[S3][0];
                            call_ptr(c, 0x00417828, 0x001e6dcc)?;
                            c.g[S5][0] = c.g[S0][0];
                            c.g[A0][0] = c.g[S6][0];
                            c.g[RA][0] = sx(0x001e6ddc);
                            c.g[A1][0] = c.g[S3][0];
                            call_ptr(c, 0x0039e8b8, 0x001e6ddc)?;
                            c.g[V0][0] = 0x470000;
                            c.g[A2][0] = c.g[S0][0];
                            c.g[A0][0] = c.g[S3][0];
                            c.g[RA][0] = sx(0x001e6df0);
                            c.g[A1][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x19c8));
                            call_ptr(c, 0x00417828, 0x001e6df0)?;
                            c.g[A1][0] = c.g[S3][0];
                            c.g[RA][0] = sx(0x001e6dfc);
                            c.g[A0][0] = c.g[S6][0];
                            call_ptr(c, 0x0039e8b8, 0x001e6dfc)?;
                            c.g[A1][0] = 0x4a0000;
                            c.g[A0][0] = c.g[S3][0];
                            c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x2178));
                            c.g[RA][0] = sx(0x001e6e10);
                            c.g[A2][0] = c.g[S0][0];
                            call_ptr(c, 0x00417828, 0x001e6e10)?;
                            c.g[A0][0] = c.g[S6][0];
                            c.g[RA][0] = sx(0x001e6e1c);
                            c.g[A1][0] = c.g[S3][0];
                            call_ptr(c, 0x0039e8b8, 0x001e6e1c)?;
                            break 'b_1e6e1c;
                        }
                        c.cycles += 1;
                        c.g[S1][0] = c.g[S5][0];
                        break 'b_1e6e20;
                    }
                    c.cycles += 3;
                    c.g[V0][0] = ((c.g[S1][0] as i64) < 6i64) as u64;
                    let t = c.g[V0][0] != 0u64;
                    c.g[A2][0] = 0x530000;
                    if t {
                        if event_due(c) {
                            deliver_event_here(c, 0x001e6b58);
                        }
                        continue 'l_1e6b58;
                    } else {
                        'b_1e6ea4: {
                            c.cycles += 16;
                            c.g[V0][0] = 0x470000;
                            c.g[A3][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x19b8));
                            c.ldl(4, (c.g[A3][0] as u32).wrapping_add(0x7));
                            c.ldr(4, c.g[A3][0] as u32);
                            c.ldl(5, (c.g[A3][0] as u32).wrapping_add(0xf));
                            c.ldr(5, (c.g[A3][0] as u32).wrapping_add(0x8));
                            c.g[A2][0] = c.lw((c.g[A3][0] as u32).wrapping_add(0x10));
                            c.sdl(4, (c.g[SP][0] as u32).wrapping_add(0x7));
                            c.sdr(4, c.g[SP][0] as u32);
                            c.sdl(5, (c.g[SP][0] as u32).wrapping_add(0xf));
                            c.sdr(5, (c.g[SP][0] as u32).wrapping_add(0x8));
                            c.sw((c.g[SP][0] as u32).wrapping_add(0x10), c.g[A2][0]);
                            c.g[V1][0] = 0x2;
                            c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x3a4));
                            let t = c.g[V0][0] != c.g[V1][0];
                            c.g[S3][0] = 0u64;
                            if t {
                                break 'b_1e6ea4;
                            } else {
                                c.cycles += 2;
                                let t = c.g[S7][0] == 0u64;
                                c.g[V0][0] = 0x5;
                                if t {
                                    break 'b_1e6ea4;
                                } else {
                                    c.cycles += 2;
                                    let t = c.g[S7][0] == c.g[V0][0];
                                    c.g[A2][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x3ac));
                                    if t {
                                        break 'b_1e6ea4;
                                    } else {
                                        c.cycles += 10;
                                        c.g[V1][0] = 0x530000;
                                        c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x6640));
                                        c.g[A1][0] = sx((c.g[FP][0] as u32) << 2);
                                        c.g[A0][0] = sx((c.g[A2][0] as u32) << 2);
                                        c.g[A1][0] =
                                            sx((c.g[A1][0] as u32).wrapping_add(c.g[V1][0] as u32));
                                        c.g[A0][0] =
                                            sx((c.g[A0][0] as u32).wrapping_add(c.g[V1][0] as u32));
                                        c.g[V0][0] = c.lw(c.g[A1][0] as u32);
                                        c.g[V1][0] = c.lw(c.g[A0][0] as u32);
                                        c.g[V0][0] = c.g[V0][0] ^ c.g[V1][0];
                                        c.g[S3][0] = (c.g[V0][0] < 0x1u64) as u64;
                                        break 'b_1e6ea4;
                                    }
                                }
                            }
                        }
                        'b_1e7128: {
                            'b_1e7124: {
                                'b_1e702c: {
                                    c.cycles += 11;
                                    c.g[A0][0] = 0x470000;
                                    c.g[RA][0] = sx(0x001e6eb0);
                                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x19a0));
                                    call_ptr(c, 0x00317670, 0x001e6eb0)?;
                                    c.g[A0][0] = c.lw((c.g[S6][0] as u32).wrapping_add(0x40));
                                    c.g[RA][0] = sx(0x001e6ebc);
                                    c.g[A1][0] = c.g[V0][0];
                                    call_ptr(c, 0x0039d860, 0x001e6ebc)?;
                                    c.g[S2][0] = c.g[V0][0];
                                    c.g[A3][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x3a4));
                                    c.g[V0][0] = 0x2;
                                    let t = c.g[A3][0] == c.g[V0][0];
                                    c.g[V1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x3b4));
                                    if t {
                                        break 'b_1e702c;
                                    } else {
                                        'b_1e7014: {
                                            'b_1e6ffc: {
                                                'b_1e6fe0: {
                                                    'b_1e6f08: {
                                                        c.cycles += 3;
                                                        c.g[V0][0] = (c.g[V1][0] < 0x2u64) as u64;
                                                        let t = c.g[V0][0] == 0u64;
                                                        c.g[V0][0] = 0x530000;
                                                        if t {
                                                            break 'b_1e6f08;
                                                        } else {
                                                            'b_1e6f00: {
                                                                c.cycles += 6;
                                                                c.g[V1][0] =
                                                                    sx((c.g[FP][0] as u32) << 2);
                                                                c.g[V0][0] = sx((c.g[V0][0]
                                                                    as u32)
                                                                    .wrapping_add(0x6730));
                                                                c.g[V1][0] = sx((c.g[V1][0]
                                                                    as u32)
                                                                    .wrapping_add(
                                                                        c.g[V0][0] as u32,
                                                                    ));
                                                                c.g[A0][0] =
                                                                    c.lw(c.g[V1][0] as u32);
                                                                if c.g[A0][0] != 0u64 {
                                                                    c.g[A0][0] = 0x470000;
                                                                    break 'b_1e6f00;
                                                                } else {
                                                                    c.cycles += 3;
                                                                    c.g[A0][0] = 0x470000;
                                                                    let t = true;
                                                                    c.g[A0][0] = sx((c.g[A0][0]
                                                                        as u32)
                                                                        .wrapping_sub(0x1990));
                                                                    if t {
                                                                        break 'b_1e6fe0;
                                                                    } else {
                                                                        break 'b_1e6f00;
                                                                    }
                                                                }
                                                            }
                                                            c.cycles += 2;
                                                            let t = true;
                                                            c.g[A0][0] = sx((c.g[A0][0] as u32)
                                                                .wrapping_sub(0x1978));
                                                            if t {
                                                                break 'b_1e6fe0;
                                                            } else {
                                                                break 'b_1e6f08;
                                                            }
                                                        }
                                                    }
                                                    'b_1e6f84: {
                                                        c.cycles += 2;
                                                        let t = c.g[S7][0] != 0u64;
                                                        c.g[V0][0] = c
                                                            .lw((c.g[GP][0] as u32)
                                                                .wrapping_sub(0xfb4));
                                                        if t {
                                                            break 'b_1e6f84;
                                                        } else {
                                                            'b_1e6f80: {
                                                                c.cycles += 4;
                                                                c.g[A0][0] = c
                                                                    .lw((c.g[SP][0] as u32)
                                                                        .wrapping_add(0x3a0));
                                                                c.g[V0][0] = ((c.g[A0][0] as i64)
                                                                    < 3i64)
                                                                    as u64;
                                                                let t = c.g[V0][0] == 0u64;
                                                                c.g[V0][0] = 0x530000;
                                                                if t {
                                                                    break 'b_1e6f80;
                                                                } else {
                                                                    'b_1e6f60: {
                                                                        c.cycles += 7;
                                                                        c.g[A0][0] =
                                                                            sx((c.g[FP][0] as u32)
                                                                                << 2);
                                                                        c.g[V0][0] =
                                                                            sx((c.g[V0][0] as u32)
                                                                                .wrapping_add(
                                                                                    0x6730,
                                                                                ));
                                                                        c.g[A0][0] =
                                                                            sx((c.g[A0][0] as u32)
                                                                                .wrapping_add(
                                                                                    c.g[V0][0]
                                                                                        as u32,
                                                                                ));
                                                                        c.g[V1][0] =
                                                                            c.lw(c.g[A0][0] as u32);
                                                                        c.g[V1][0] = ((c.g[V1][0]
                                                                            as i64)
                                                                            < 3i64)
                                                                            as u64;
                                                                        let t = c.g[V1][0] == 0u64;
                                                                        c.g[V0][0] = 0x1;
                                                                        if t {
                                                                            break 'b_1e6f60;
                                                                        } else {
                                                                            'b_1e6f54: {
                                                                                c.cycles += 3;
                                                                                c.g[A1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x3a0));
                                                                                let t = c.g[A1][0]
                                                                                    != c.g[V0][0];
                                                                                c.sw(
                                                                                    c.g[SP][0]
                                                                                        as u32,
                                                                                    c.g[V0][0],
                                                                                );
                                                                                if t {
                                                                                    break 'b_1e6f54;
                                                                                } else {
                                                                                    c.cycles += 3;
                                                                                    c.g[A0][0] =
                                                                                        0x470000;
                                                                                    let t = true;
                                                                                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x1960));
                                                                                    if t {
                                                                                        break 'b_1e6fe0;
                                                                                    } else {
                                                                                        break 'b_1e6f54;
                                                                                    }
                                                                                }
                                                                            }
                                                                            c.cycles += 3;
                                                                            c.g[A0][0] = 0x470000;
                                                                            let t = true;
                                                                            c.g[A0][0] =
                                                                                sx((c.g[A0][0]
                                                                                    as u32)
                                                                                    .wrapping_sub(
                                                                                        0x1948,
                                                                                    ));
                                                                            if t {
                                                                                break 'b_1e6fe0;
                                                                            } else {
                                                                                break 'b_1e6f60;
                                                                            }
                                                                        }
                                                                    }
                                                                    'b_1e6f78: {
                                                                        c.cycles += 3;
                                                                        c.g[A2][0] = c.lw((c.g[SP]
                                                                            [0]
                                                                            as u32)
                                                                            .wrapping_add(0x3a0));
                                                                        if c.g[A2][0] != c.g[V0][0]
                                                                        {
                                                                            c.g[A0][0] = 0x470000;
                                                                            break 'b_1e6f78;
                                                                        } else {
                                                                            c.cycles += 3;
                                                                            c.g[A0][0] = 0x470000;
                                                                            let t = true;
                                                                            c.g[A0][0] =
                                                                                sx((c.g[A0][0]
                                                                                    as u32)
                                                                                    .wrapping_sub(
                                                                                        0x1930,
                                                                                    ));
                                                                            if t {
                                                                                break 'b_1e6fe0;
                                                                            } else {
                                                                                break 'b_1e6f78;
                                                                            }
                                                                        }
                                                                    }
                                                                    c.cycles += 2;
                                                                    let t = true;
                                                                    c.g[A0][0] = sx((c.g[A0][0]
                                                                        as u32)
                                                                        .wrapping_sub(0x1910));
                                                                    if t {
                                                                        break 'b_1e6fe0;
                                                                    } else {
                                                                        break 'b_1e6f80;
                                                                    }
                                                                }
                                                            }
                                                            c.cycles += 1;
                                                            c.g[V0][0] = c.lw((c.g[GP][0] as u32)
                                                                .wrapping_sub(0xfb4));
                                                            break 'b_1e6f84;
                                                        }
                                                    }
                                                    'b_1e6f94: {
                                                        c.cycles += 2;
                                                        let t = c.g[V0][0] == 0u64;
                                                        c.g[A0][0] = 0x470000;
                                                        if t {
                                                            break 'b_1e6f94;
                                                        } else {
                                                            c.cycles += 2;
                                                            let t = true;
                                                            c.g[A0][0] = sx((c.g[A0][0] as u32)
                                                                .wrapping_sub(0x18f8));
                                                            if t {
                                                                break 'b_1e6fe0;
                                                            } else {
                                                                break 'b_1e6f94;
                                                            }
                                                        }
                                                    }
                                                    'b_1e6fbc: {
                                                        c.cycles += 7;
                                                        c.g[V0][0] = 0x530000;
                                                        c.g[V1][0] = sx((c.g[FP][0] as u32) << 2);
                                                        c.g[V0][0] = sx((c.g[V0][0] as u32)
                                                            .wrapping_add(0x6730));
                                                        c.g[V1][0] = sx((c.g[V1][0] as u32)
                                                            .wrapping_add(c.g[V0][0] as u32));
                                                        c.g[V1][0] = c.lw(c.g[V1][0] as u32);
                                                        let t = c.g[V1][0] != 0u64;
                                                        c.g[V0][0] = 0x1;
                                                        if t {
                                                            break 'b_1e6fbc;
                                                        } else {
                                                            c.cycles += 3;
                                                            c.g[A0][0] = 0x470000;
                                                            let t = true;
                                                            c.g[A0][0] = sx((c.g[A0][0] as u32)
                                                                .wrapping_sub(0x18d8));
                                                            if t {
                                                                break 'b_1e6fe0;
                                                            } else {
                                                                break 'b_1e6fbc;
                                                            }
                                                        }
                                                    }
                                                    'b_1e6fd0: {
                                                        c.cycles += 2;
                                                        let t = c.g[V1][0] != c.g[V0][0];
                                                        c.g[V0][0] = 0x2;
                                                        if t {
                                                            break 'b_1e6fd0;
                                                        } else {
                                                            c.cycles += 3;
                                                            c.g[A0][0] = 0x470000;
                                                            let t = true;
                                                            c.g[A0][0] = sx((c.g[A0][0] as u32)
                                                                .wrapping_sub(0x18b8));
                                                            if t {
                                                                break 'b_1e6fe0;
                                                            } else {
                                                                break 'b_1e6fd0;
                                                            }
                                                        }
                                                    }
                                                    c.cycles += 2;
                                                    let t = c.g[V1][0] != c.g[V0][0];
                                                    c.g[A0][0] = 0x470000;
                                                    if t {
                                                        break 'b_1e6ffc;
                                                    } else {
                                                        c.cycles += 2;
                                                        c.g[A0][0] = 0x470000;
                                                        c.g[A0][0] = sx((c.g[A0][0] as u32)
                                                            .wrapping_sub(0x1898));
                                                        break 'b_1e6fe0;
                                                    }
                                                }
                                                c.cycles += 7;
                                                c.g[RA][0] = sx(0x001e6fe8);
                                                call_ptr(c, 0x00317670, 0x001e6fe8)?;
                                                c.g[A0][0] = c.g[S2][0];
                                                c.g[RA][0] = sx(0x001e6ff4);
                                                c.g[A1][0] = c.g[V0][0];
                                                call_ptr(c, 0x003a1000, 0x001e6ff4)?;
                                                let t = true;
                                                c.g[A3][0] =
                                                    c.lw((c.g[SP][0] as u32).wrapping_add(0x3a4));
                                                if t {
                                                    break 'b_1e7014;
                                                } else {
                                                    break 'b_1e6ffc;
                                                }
                                            }
                                            c.cycles += 6;
                                            c.g[RA][0] = sx(0x001e7004);
                                            c.g[A0][0] =
                                                sx((c.g[A0][0] as u32).wrapping_sub(0x1978));
                                            call_ptr(c, 0x00317670, 0x001e7004)?;
                                            c.g[A0][0] = c.g[S2][0];
                                            c.g[RA][0] = sx(0x001e7010);
                                            c.g[A1][0] = c.g[V0][0];
                                            call_ptr(c, 0x003a1000, 0x001e7010)?;
                                            c.g[A3][0] =
                                                c.lw((c.g[SP][0] as u32).wrapping_add(0x3a4));
                                            break 'b_1e7014;
                                        }
                                        c.cycles += 3;
                                        c.g[V0][0] = 0x1;
                                        let t = c.g[A3][0] != c.g[V0][0];
                                        c.g[A3][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x3b0));
                                        if t {
                                            break 'b_1e7128;
                                        } else {
                                            c.cycles += 3;
                                            c.g[V0][0] = 0x3;
                                            let t = true;
                                            c.sw(c.g[SP][0] as u32, c.g[V0][0]);
                                            if t {
                                                break 'b_1e7124;
                                            } else {
                                                break 'b_1e702c;
                                            }
                                        }
                                    }
                                }
                                'b_1e7078: {
                                    'b_1e705c: {
                                        c.cycles += 9;
                                        c.g[V1][0] = 0x3;
                                        c.g[A0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                                        c.sw(c.g[SP][0] as u32, c.g[V1][0]);
                                        c.g[V0][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x84));
                                        c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0xc));
                                        c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x3a4));
                                        c.g[A0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x78));
                                        if c.g[A0][0] != c.g[V0][0] {
                                            c.g[V0][0] =
                                                c.lw((c.g[S2][0] as u32).wrapping_add(0x8));
                                            break 'b_1e705c;
                                        } else {
                                            c.cycles += 2;
                                            let t = c.g[S3][0] == 0u64;
                                            c.g[A2][0] =
                                                c.lw((c.g[SP][0] as u32).wrapping_add(0x3ac));
                                            if t {
                                                break 'b_1e7078;
                                            } else {
                                                c.cycles += 1;
                                                c.g[V0][0] =
                                                    c.lw((c.g[S2][0] as u32).wrapping_add(0x8));
                                                break 'b_1e705c;
                                            }
                                        }
                                    }
                                    c.cycles += 7;
                                    c.g[A1][0] = 0u64;
                                    c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x48));
                                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x4c));
                                    let t = c.g[V1][0] as u32;
                                    c.g[RA][0] = sx(0x001e7070);
                                    c.g[A0][0] =
                                        sx((c.g[S2][0] as u32).wrapping_add(c.g[A0][0] as u32));
                                    call_ptr(c, t, 0x001e7070)?;
                                    let t = true;
                                    c.g[A3][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x3b0));
                                    if t {
                                        break 'b_1e7128;
                                    } else {
                                        break 'b_1e7078;
                                    }
                                }
                                'b_1e70d8: {
                                    'b_1e70c0: {
                                        c.cycles += 11;
                                        c.g[V1][0] = 0x530000;
                                        c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x6730));
                                        c.g[A1][0] = sx((c.g[FP][0] as u32) << 2);
                                        c.g[A0][0] = sx((c.g[A2][0] as u32) << 2);
                                        c.g[A1][0] =
                                            sx((c.g[A1][0] as u32).wrapping_add(c.g[V1][0] as u32));
                                        c.g[A0][0] =
                                            sx((c.g[A0][0] as u32).wrapping_add(c.g[V1][0] as u32));
                                        c.g[V0][0] = c.lw(c.g[A1][0] as u32);
                                        c.g[V1][0] = c.lw(c.g[A0][0] as u32);
                                        c.g[V0][0] =
                                            ((c.g[V0][0] as i64) < (c.g[V1][0] as i64)) as u64;
                                        let t = c.g[V0][0] == 0u64;
                                        c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x394));
                                        if t {
                                            break 'b_1e70c0;
                                        } else {
                                            c.cycles += 7;
                                            c.g[RA][0] = sx(0x001e70ac);
                                            c.g[A1][0] = c.g[FP][0];
                                            call_ptr(c, 0x00146f88, 0x001e70ac)?;
                                            c.g[A0][0] =
                                                c.lw((c.g[SP][0] as u32).wrapping_add(0x3b8));
                                            c.g[RA][0] = sx(0x001e70b8);
                                            c.g[A1][0] = c.g[V0][0];
                                            call_ptr(c, 0x002c2540, 0x001e70b8)?;
                                            let t = true;
                                            c.g[V0][0] =
                                                c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                                            if t {
                                                break 'b_1e70d8;
                                            } else {
                                                break 'b_1e70c0;
                                            }
                                        }
                                    }
                                    c.cycles += 6;
                                    c.g[RA][0] = sx(0x001e70c8);
                                    c.g[A1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x3ac));
                                    call_ptr(c, 0x00146f88, 0x001e70c8)?;
                                    c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x3b8));
                                    c.g[RA][0] = sx(0x001e70d4);
                                    c.g[A1][0] = c.g[V0][0];
                                    call_ptr(c, 0x002c2540, 0x001e70d4)?;
                                    c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                                    break 'b_1e70d8;
                                }
                                c.cycles += 19;
                                c.g[A0][0] = 0x470000;
                                c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x1878));
                                c.g[S0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x8c));
                                c.g[S1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x4));
                                c.g[V0][0] = c.lh((c.g[S1][0] as u32).wrapping_add(0x20));
                                c.g[RA][0] = sx(0x001e70f4);
                                c.g[S0][0] =
                                    sx((c.g[S0][0] as u32).wrapping_add(c.g[V0][0] as u32));
                                call_ptr(c, 0x00317670, 0x001e70f4)?;
                                c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x24));
                                c.g[A0][0] = c.g[S0][0];
                                let t = c.g[V1][0] as u32;
                                c.g[RA][0] = sx(0x001e7104);
                                c.g[A1][0] = c.g[V0][0];
                                call_ptr(c, t, 0x001e7104)?;
                                c.g[S0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x200));
                                c.g[A2][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x3b8));
                                c.g[A1][0] = c.g[V0][0];
                                c.g[RA][0] = sx(0x001e7118);
                                c.g[A0][0] = c.g[S0][0];
                                call_ptr(c, 0x002c26d0, 0x001e7118)?;
                                c.g[A0][0] = c.g[S2][0];
                                c.g[RA][0] = sx(0x001e7124);
                                c.g[A1][0] = c.g[S0][0];
                                call_ptr(c, 0x003a0d00, 0x001e7124)?;
                                break 'b_1e7124;
                            }
                            c.cycles += 1;
                            c.g[A3][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x3b0));
                            break 'b_1e7128;
                        }
                        'b_1e7148: {
                            c.cycles += 2;
                            let t = c.g[A3][0] == 0u64;
                            c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x3a4));
                            if t {
                                break 'b_1e7148;
                            } else {
                                c.cycles += 3;
                                c.g[V1][0] = 0x2;
                                let t = c.g[V0][0] == c.g[V1][0];
                                c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x3a4));
                                if t {
                                    break 'b_1e7148;
                                } else {
                                    c.cycles += 3;
                                    c.g[V0][0] = 0x1;
                                    if c.g[A0][0] != c.g[V0][0] {
                                        c.sw(c.g[SP][0] as u32, c.g[V1][0]);
                                        break 'b_1e7148;
                                    } else {
                                        break 'b_1e7148;
                                    }
                                }
                            }
                        }
                        'b_1e71b8: {
                            c.cycles += 19;
                            c.g[A2][0] = 0x4a0000;
                            c.g[A0][0] = c.g[S6][0];
                            c.g[A1][0] = sx((c.g[A2][0] as u32).wrapping_add(0x2180));
                            c.g[RA][0] = sx(0x001e715c);
                            c.g[S1][0] = 0u64;
                            call_ptr(c, 0x0039e8b8, 0x001e715c)?;
                            c.g[A3][0] = 0x4a0000;
                            c.g[A0][0] = c.g[S6][0];
                            c.g[RA][0] = sx(0x001e716c);
                            c.g[A1][0] = sx((c.g[A3][0] as u32).wrapping_add(0x2188));
                            call_ptr(c, 0x0039e8b8, 0x001e716c)?;
                            c.g[V0][0] = 0x4a0000;
                            c.g[A0][0] = c.g[S6][0];
                            c.g[RA][0] = sx(0x001e717c);
                            c.g[A1][0] = sx((c.g[V0][0] as u32).wrapping_add(0x2190));
                            call_ptr(c, 0x0039e8b8, 0x001e717c)?;
                            c.g[V1][0] = 0x530000;
                            c.g[V0][0] = sx((c.g[V1][0] as u32).wrapping_add(0x5bc8));
                            c.g[A0][0] = c.lb((c.g[V0][0] as u32).wrapping_add(0x49));
                            c.g[V1][0] = 0x2;
                            let t = c.g[A0][0] == c.g[V1][0];
                            c.g[A2][0] = 0x1;
                            if t {
                                break 'b_1e71b8;
                            } else {
                                c.cycles += 4;
                                c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x3b4));
                                c.g[V0][0] = (c.g[A0][0] < 0x2u64) as u64;
                                let t = c.g[V0][0] == 0u64;
                                c.g[V0][0] = 0x530000;
                                if t {
                                    break 'b_1e71b8;
                                } else {
                                    c.cycles += 5;
                                    c.g[V1][0] = sx((c.g[FP][0] as u32) << 2);
                                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x6730));
                                    c.g[V1][0] =
                                        sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                                    c.g[A0][0] = c.lw(c.g[V1][0] as u32);
                                    if c.g[A0][0] != 0 {
                                        c.g[A2][0] = 0u64;
                                    }
                                    break 'b_1e71b8;
                                }
                            }
                        }
                        'b_1e7230: {
                            c.cycles += 4;
                            c.g[A1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x3ac));
                            c.g[V0][0] = 0xffffffffffffffff;
                            let t = c.g[A1][0] == c.g[V0][0];
                            c.g[A3][0] = 0x530000;
                            if t {
                                break 'b_1e7230;
                            } else {
                                c.cycles += 5;
                                c.g[A0][0] = 0x2;
                                c.g[V0][0] = sx((c.g[A3][0] as u32).wrapping_add(0x5bc8));
                                c.g[V1][0] = c.lb((c.g[V0][0] as u32).wrapping_add(0x49));
                                let t = c.g[V1][0] != c.g[A0][0];
                                c.g[V0][0] = sx((c.g[S7][0] as u32).wrapping_sub(0x1));
                                if t {
                                    break 'b_1e7230;
                                } else {
                                    'b_1e71fc: {
                                        c.cycles += 3;
                                        c.g[V0][0] = (c.g[V0][0] < 0x3u64) as u64;
                                        let t = c.g[V0][0] != 0u64;
                                        c.g[S1][0] = 0x1;
                                        if t {
                                            break 'b_1e71fc;
                                        } else {
                                            c.cycles += 3;
                                            c.g[V0][0] = 0x5;
                                            let t = c.g[S7][0] == c.g[V0][0];
                                            c.g[V0][0] = 0x6;
                                            if t {
                                                break 'b_1e71fc;
                                            } else {
                                                c.cycles += 2;
                                                let t = c.g[S7][0] != c.g[V0][0];

                                                if t {
                                                    break 'b_1e7230;
                                                } else {
                                                    break 'b_1e71fc;
                                                }
                                            }
                                        }
                                    }
                                    c.cycles += 12;
                                    c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x3ac));
                                    c.g[V1][0] = 0x530000;
                                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x6730));
                                    c.g[A1][0] = sx((c.g[FP][0] as u32) << 2);
                                    c.g[A0][0] = sx((c.g[V0][0] as u32) << 2);
                                    c.g[A1][0] =
                                        sx((c.g[A1][0] as u32).wrapping_add(c.g[V1][0] as u32));
                                    c.g[A0][0] =
                                        sx((c.g[A0][0] as u32).wrapping_add(c.g[V1][0] as u32));
                                    c.g[V0][0] = c.lw(c.g[A1][0] as u32);
                                    c.g[V1][0] = c.lw(c.g[A0][0] as u32);
                                    c.g[V0][0] = ((c.g[V0][0] as i64) < (c.g[V1][0] as i64)) as u64;
                                    if c.g[V0][0] == 0u64 {
                                        c.g[A2][0] = 0u64;
                                        break 'b_1e7230;
                                    } else {
                                        c.cycles += 1;
                                        c.g[S1][0] = 0u64;
                                        break 'b_1e7230;
                                    }
                                }
                            }
                        }
                        'b_1e7240: {
                            c.cycles += 2;
                            let t = c.g[S3][0] == 0u64;
                            c.g[V1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x3a0));
                            if t {
                                break 'b_1e7240;
                            } else {
                                c.cycles += 2;
                                c.g[A2][0] = 0u64;
                                c.g[S1][0] = 0u64;
                                break 'b_1e7240;
                            }
                        }
                        'b_1e7394: {
                            'b_1e725c: {
                                c.cycles += 3;
                                c.g[V0][0] = 0x3;
                                let t = c.g[V1][0] == c.g[V0][0];
                                c.g[V0][0] = 0x5;
                                if t {
                                    break 'b_1e725c;
                                } else {
                                    c.cycles += 2;
                                    let t = c.g[S7][0] == c.g[V0][0];
                                    c.g[V0][0] = 0x6;
                                    if t {
                                        break 'b_1e725c;
                                    } else {
                                        c.cycles += 2;
                                        let t = c.g[S7][0] != c.g[V0][0];
                                        c.g[V0][0] = 0x8;
                                        if t {
                                            break 'b_1e7394;
                                        } else {
                                            break 'b_1e725c;
                                        }
                                    }
                                }
                            }
                            'b_1e731c: {
                                c.cycles += 2;
                                let t = c.g[A2][0] == 0u64;
                                c.g[V0][0] = 0x530000;
                                if t {
                                    break 'b_1e731c;
                                } else {
                                    'b_1e72d0: {
                                        'b_1e7294: {
                                            c.cycles += 6;
                                            c.g[V1][0] = sx((c.g[FP][0] as u32) << 2);
                                            c.g[V0][0] =
                                                sx((c.g[V0][0] as u32).wrapping_add(0x6730));
                                            c.g[V1][0] =
                                                sx((c.g[V1][0] as u32)
                                                    .wrapping_add(c.g[V0][0] as u32));
                                            c.g[V1][0] = c.lw(c.g[V1][0] as u32);
                                            let t = c.g[V1][0] != 0u64;
                                            c.g[V0][0] = 0x1;
                                            if t {
                                                break 'b_1e7294;
                                            } else {
                                                c.cycles += 6;
                                                c.g[A2][0] = 0x4a0000;
                                                c.g[A0][0] = c.g[S6][0];
                                                c.g[RA][0] = sx(0x001e728c);
                                                c.g[A1][0] =
                                                    sx((c.g[A2][0] as u32).wrapping_add(0x2180));
                                                call_ptr(c, 0x0039e948, 0x001e728c)?;
                                                let t = true;
                                                c.g[V1][0] = 0x530000;
                                                if t {
                                                    break 'b_1e72d0;
                                                } else {
                                                    break 'b_1e7294;
                                                }
                                            }
                                        }
                                        'b_1e72b4: {
                                            c.cycles += 2;
                                            let t = c.g[V1][0] != c.g[V0][0];
                                            c.g[V0][0] = 0x2;
                                            if t {
                                                break 'b_1e72b4;
                                            } else {
                                                c.cycles += 6;
                                                c.g[A3][0] = 0x4a0000;
                                                c.g[A0][0] = c.g[S6][0];
                                                c.g[RA][0] = sx(0x001e72ac);
                                                c.g[A1][0] =
                                                    sx((c.g[A3][0] as u32).wrapping_add(0x2188));
                                                call_ptr(c, 0x0039e948, 0x001e72ac)?;
                                                let t = true;
                                                c.g[V1][0] = 0x530000;
                                                if t {
                                                    break 'b_1e72d0;
                                                } else {
                                                    break 'b_1e72b4;
                                                }
                                            }
                                        }
                                        c.cycles += 2;
                                        let t = c.g[V1][0] != c.g[V0][0];
                                        c.g[V1][0] = 0x530000;
                                        if t {
                                            break 'b_1e72d0;
                                        } else {
                                            c.cycles += 5;
                                            c.g[V0][0] = 0x4a0000;
                                            c.g[A0][0] = c.g[S6][0];
                                            c.g[RA][0] = sx(0x001e72cc);
                                            c.g[A1][0] =
                                                sx((c.g[V0][0] as u32).wrapping_add(0x2190));
                                            call_ptr(c, 0x0039e948, 0x001e72cc)?;
                                            c.g[V1][0] = 0x530000;
                                            break 'b_1e72d0;
                                        }
                                    }
                                    c.cycles += 4;
                                    c.g[V0][0] = sx((c.g[V1][0] as u32).wrapping_add(0x5bc8));
                                    c.g[V1][0] = c.lb((c.g[V0][0] as u32).wrapping_add(0x49));
                                    let t = c.g[V1][0] != 0u64;
                                    c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0xfb4));
                                    if t {
                                        break 'b_1e731c;
                                    } else {
                                        c.cycles += 2;
                                        let t = c.g[V0][0] == 0u64;

                                        if t {
                                            break 'b_1e731c;
                                        } else {
                                            c.cycles += 13;
                                            c.g[A1][0] = 0x4a0000;
                                            c.g[RA][0] = sx(0x001e72f4);
                                            c.g[A0][0] =
                                                sx((c.g[A1][0] as u32).wrapping_add(0x2180));
                                            call_ptr(c, 0x00317670, 0x001e72f4)?;
                                            c.g[A0][0] =
                                                c.lw((c.g[S6][0] as u32).wrapping_add(0x40));
                                            c.g[RA][0] = sx(0x001e7300);
                                            c.g[A1][0] = c.g[V0][0];
                                            call_ptr(c, 0x0039d860, 0x001e7300)?;
                                            c.g[A0][0] = 0x470000;
                                            c.g[S0][0] = c.g[V0][0];
                                            c.g[RA][0] = sx(0x001e7310);
                                            c.g[A0][0] =
                                                sx((c.g[A0][0] as u32).wrapping_sub(0x1860));
                                            call_ptr(c, 0x00317670, 0x001e7310)?;
                                            c.g[A0][0] = c.g[S0][0];
                                            c.g[RA][0] = sx(0x001e731c);
                                            c.g[A1][0] = c.g[V0][0];
                                            call_ptr(c, 0x00399730, 0x001e731c)?;
                                            break 'b_1e731c;
                                        }
                                    }
                                }
                            }
                            'b_1e7390: {
                                c.cycles += 2;
                                let t = c.g[S1][0] == 0u64;
                                c.g[A2][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x3ac));
                                if t {
                                    break 'b_1e7390;
                                } else {
                                    'b_1e7358: {
                                        c.cycles += 7;
                                        c.g[V0][0] = 0x530000;
                                        c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x6730));
                                        c.g[V1][0] = sx((c.g[A2][0] as u32) << 2);
                                        c.g[V1][0] =
                                            sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                                        c.g[V1][0] = c.lw(c.g[V1][0] as u32);
                                        let t = c.g[V1][0] != 0u64;
                                        c.g[V0][0] = 0x1;
                                        if t {
                                            break 'b_1e7358;
                                        } else {
                                            c.cycles += 6;
                                            c.g[A3][0] = 0x4a0000;
                                            c.g[A0][0] = c.g[S6][0];
                                            c.g[RA][0] = sx(0x001e7350);
                                            c.g[A1][0] =
                                                sx((c.g[A3][0] as u32).wrapping_add(0x2180));
                                            call_ptr(c, 0x0039e948, 0x001e7350)?;
                                            let t = true;
                                            c.g[V0][0] = 0x8;
                                            if t {
                                                break 'b_1e7394;
                                            } else {
                                                break 'b_1e7358;
                                            }
                                        }
                                    }
                                    'b_1e7378: {
                                        c.cycles += 2;
                                        let t = c.g[V1][0] != c.g[V0][0];
                                        c.g[V0][0] = 0x2;
                                        if t {
                                            break 'b_1e7378;
                                        } else {
                                            c.cycles += 6;
                                            c.g[V0][0] = 0x4a0000;
                                            c.g[A0][0] = c.g[S6][0];
                                            c.g[RA][0] = sx(0x001e7370);
                                            c.g[A1][0] =
                                                sx((c.g[V0][0] as u32).wrapping_add(0x2188));
                                            call_ptr(c, 0x0039e948, 0x001e7370)?;
                                            let t = true;
                                            c.g[V0][0] = 0x8;
                                            if t {
                                                break 'b_1e7394;
                                            } else {
                                                break 'b_1e7378;
                                            }
                                        }
                                    }
                                    c.cycles += 2;
                                    let t = c.g[V1][0] != c.g[V0][0];
                                    c.g[V0][0] = 0x8;
                                    if t {
                                        break 'b_1e7394;
                                    } else {
                                        c.cycles += 4;
                                        c.g[V1][0] = 0x4a0000;
                                        c.g[A0][0] = c.g[S6][0];
                                        c.g[RA][0] = sx(0x001e7390);
                                        c.g[A1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x2190));
                                        call_ptr(c, 0x0039e948, 0x001e7390)?;
                                        break 'b_1e7390;
                                    }
                                }
                            }
                            c.cycles += 1;
                            c.g[V0][0] = 0x8;
                            break 'b_1e7394;
                        }
                        c.cycles += 7;
                        c.g[V1][0] = 0x440000;
                        c.sw((c.g[SP][0] as u32).wrapping_add(0x390), c.g[V0][0]);
                        c.g[S5][0] = sx((c.g[V1][0] as u32).wrapping_add(0x1d10));
                        c.g[S4][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x3b8));
                        c.g[S2][0] = 0u64;
                        c.g[S3][0] = c.g[SP][0];
                        c.g[S7][0] = 0x470000;
                        'l_1e73b0: loop {
                            'b_1e7518: {
                                'b_1e7514: {
                                    c.cycles += 13;
                                    c.g[A0][0] = 0x470000;
                                    c.g[A2][0] = c.g[S2][0];
                                    c.g[A1][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x1b40));
                                    c.g[RA][0] = sx(0x001e73c4);
                                    c.g[A0][0] = c.g[S4][0];
                                    call_ptr(c, 0x00417828, 0x001e73c4)?;
                                    c.g[RA][0] = sx(0x001e73cc);
                                    c.g[A0][0] = c.g[S4][0];
                                    call_ptr(c, 0x00317670, 0x001e73cc)?;
                                    c.g[A0][0] = c.lw((c.g[S6][0] as u32).wrapping_add(0x40));
                                    c.g[RA][0] = sx(0x001e73d8);
                                    c.g[A1][0] = c.g[V0][0];
                                    call_ptr(c, 0x0039d860, 0x001e73d8)?;
                                    c.g[S1][0] = c.g[V0][0];
                                    let t = c.g[S1][0] == 0u64;
                                    c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                                    if t {
                                        break 'b_1e7514;
                                    } else {
                                        'b_1e7474: {
                                            c.cycles += 7;
                                            c.g[A1][0] = 0x7;
                                            c.g[RA][0] = sx(0x001e73f0);
                                            c.g[A0][0] =
                                                c.lw((c.g[V0][0] as u32).wrapping_add(0x78));
                                            call_ptr(c, 0x0014dd58, 0x001e73f0)?;
                                            c.g[V1][0] = 0x530000;
                                            c.g[V0][0] =
                                                c.lw((c.g[V1][0] as u32).wrapping_add(0x4b30));
                                            let t = c.g[V0][0] == 0u64;
                                            c.g[V0][0] = ((c.g[S2][0] as i64) < 5i64) as u64;
                                            if t {
                                                break 'b_1e7474;
                                            } else {
                                                'b_1e7440: {
                                                    c.cycles += 2;
                                                    if (c.g[S2][0] as i64) > 0 {
                                                        c.g[V0][0] = c
                                                            .lw((c.g[S1][0] as u32)
                                                                .wrapping_add(0x8));
                                                        break 'b_1e7440;
                                                    } else {
                                                        c.cycles += 14;
                                                        c.g[V1][0] =
                                                            sx((c.g[SP][0] as u32)
                                                                .wrapping_add(0x390));
                                                        c.g[S0][0] = sx((c.g[S2][0] as u32) << 2);
                                                        c.g[S0][0] = sx((c.g[S0][0] as u32)
                                                            .wrapping_add(c.g[V1][0] as u32));
                                                        c.g[V0][0] = c.lw(c.g[S0][0] as u32);
                                                        c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
                                                        c.g[V0][0] = sx((c.g[V0][0] as u32)
                                                            .wrapping_add(c.g[S5][0] as u32));
                                                        c.g[RA][0] = sx(0x001e7428);
                                                        c.g[A0][0] = c.lw(c.g[V0][0] as u32);
                                                        call_ptr(c, 0x00317670, 0x001e7428)?;
                                                        c.g[A1][0] = c.g[V0][0];
                                                        c.g[RA][0] = sx(0x001e7434);
                                                        c.g[A0][0] = c.g[S1][0];
                                                        call_ptr(c, 0x003a1000, 0x001e7434)?;
                                                        c.g[V0][0] = c.lw(c.g[S0][0] as u32);
                                                        let t = true;
                                                        c.sw(
                                                            (c.g[S1][0] as u32).wrapping_add(0x18),
                                                            c.g[V0][0],
                                                        );
                                                        if t {
                                                            break 'b_1e7514;
                                                        } else {
                                                            break 'b_1e7440;
                                                        }
                                                    }
                                                }
                                                c.cycles += 13;
                                                c.g[A1][0] = 0u64;
                                                c.g[A0][0] =
                                                    c.lh((c.g[V0][0] as u32).wrapping_add(0x48));
                                                c.g[V1][0] =
                                                    c.lw((c.g[V0][0] as u32).wrapping_add(0x4c));
                                                let t = c.g[V1][0] as u32;
                                                c.g[RA][0] = sx(0x001e7454);
                                                c.g[A0][0] = sx((c.g[S1][0] as u32)
                                                    .wrapping_add(c.g[A0][0] as u32));
                                                call_ptr(c, t, 0x001e7454)?;
                                                c.g[V0][0] =
                                                    c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                                                c.g[A1][0] = 0x1;
                                                c.g[A0][0] =
                                                    c.lh((c.g[V0][0] as u32).wrapping_add(0x40));
                                                c.g[V1][0] =
                                                    c.lw((c.g[V0][0] as u32).wrapping_add(0x44));
                                                let t = c.g[V1][0] as u32;
                                                c.g[RA][0] = sx(0x001e746c);
                                                c.g[A0][0] = sx((c.g[S1][0] as u32)
                                                    .wrapping_add(c.g[A0][0] as u32));
                                                call_ptr(c, t, 0x001e746c)?;
                                                let t = true;
                                                c.g[S2][0] =
                                                    sx((c.g[S2][0] as u32).wrapping_add(0x1));
                                                if t {
                                                    break 'b_1e7518;
                                                } else {
                                                    break 'b_1e7474;
                                                }
                                            }
                                        }
                                        'b_1e74e8: {
                                            c.cycles += 2;
                                            if c.g[V0][0] == 0u64 {
                                                c.g[V0][0] =
                                                    c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                                                break 'b_1e74e8;
                                            } else {
                                                'b_1e74e0: {
                                                    c.cycles += 10;
                                                    c.g[V0][0] = c.lw(c.g[S3][0] as u32);
                                                    c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
                                                    c.g[V0][0] = sx((c.g[V0][0] as u32)
                                                        .wrapping_add(c.g[S5][0] as u32));
                                                    c.g[RA][0] = sx(0x001e7490);
                                                    c.g[A0][0] = c.lw(c.g[V0][0] as u32);
                                                    call_ptr(c, 0x00317670, 0x001e7490)?;
                                                    c.g[A1][0] = c.g[V0][0];
                                                    c.g[RA][0] = sx(0x001e749c);
                                                    c.g[A0][0] = c.g[S1][0];
                                                    call_ptr(c, 0x003a1000, 0x001e749c)?;
                                                    if c.g[S2][0] != 0u64 {
                                                        c.g[V0][0] = c.lw(c.g[S3][0] as u32);
                                                        break 'b_1e74e0;
                                                    } else {
                                                        c.cycles += 4;
                                                        c.g[V1][0] = c.lw(c.g[SP][0] as u32);
                                                        c.g[V0][0] = 0x1;
                                                        if c.g[V1][0] != c.g[V0][0] {
                                                            c.g[V0][0] = c.lw(c.g[S3][0] as u32);
                                                            break 'b_1e74e0;
                                                        } else {
                                                            c.cycles += 5;
                                                            c.g[A1][0] = c.lw((c.g[SP][0] as u32)
                                                                .wrapping_add(0x39c));
                                                            c.g[V0][0] = 0x3;
                                                            c.g[V1][0] = c.lw((c.g[A1][0] as u32)
                                                                .wrapping_add(0x70));
                                                            if c.g[V1][0] != c.g[V0][0] {
                                                                c.g[V0][0] =
                                                                    c.lw(c.g[S3][0] as u32);
                                                                break 'b_1e74e0;
                                                            } else {
                                                                c.cycles += 6;
                                                                c.g[RA][0] = sx(0x001e74d0);
                                                                c.g[A0][0] = sx((c.g[S7][0]
                                                                    as u32)
                                                                    .wrapping_sub(0x1b30));
                                                                call_ptr(
                                                                    c, 0x00317670, 0x001e74d0,
                                                                )?;
                                                                c.g[A1][0] = c.g[V0][0];
                                                                c.g[RA][0] = sx(0x001e74dc);
                                                                c.g[A0][0] = c.g[S1][0];
                                                                call_ptr(
                                                                    c, 0x003a1000, 0x001e74dc,
                                                                )?;
                                                                c.g[V0][0] =
                                                                    c.lw(c.g[S3][0] as u32);
                                                                break 'b_1e74e0;
                                                            }
                                                        }
                                                    }
                                                }
                                                c.cycles += 2;
                                                let t = true;
                                                c.sw(
                                                    (c.g[S1][0] as u32).wrapping_add(0x18),
                                                    c.g[V0][0],
                                                );
                                                if t {
                                                    break 'b_1e7514;
                                                } else {
                                                    break 'b_1e74e8;
                                                }
                                            }
                                        }
                                        c.cycles += 11;
                                        c.g[A1][0] = 0u64;
                                        c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x48));
                                        c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x4c));
                                        let t = c.g[V1][0] as u32;
                                        c.g[RA][0] = sx(0x001e74fc);
                                        c.g[A0][0] =
                                            sx((c.g[S1][0] as u32).wrapping_add(c.g[A0][0] as u32));
                                        call_ptr(c, t, 0x001e74fc)?;
                                        c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                                        c.g[A1][0] = 0x1;
                                        c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x40));
                                        c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x44));
                                        let t = c.g[V1][0] as u32;
                                        c.g[RA][0] = sx(0x001e7514);
                                        c.g[A0][0] =
                                            sx((c.g[S1][0] as u32).wrapping_add(c.g[A0][0] as u32));
                                        call_ptr(c, t, 0x001e7514)?;
                                        break 'b_1e7514;
                                    }
                                }
                                c.cycles += 1;
                                c.g[S2][0] = sx((c.g[S2][0] as u32).wrapping_add(0x1));
                                break 'b_1e7518;
                            }
                            c.cycles += 3;
                            c.g[V0][0] = ((c.g[S2][0] as i64) < 5i64) as u64;
                            let t = c.g[V0][0] != 0u64;
                            c.g[S3][0] = sx((c.g[S3][0] as u32).wrapping_add(0x4));
                            if t {
                                if event_due(c) {
                                    deliver_event_here(c, 0x001e73b0);
                                }
                                continue 'l_1e73b0;
                            } else {
                                c.cycles += 1;
                                c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x450));
                                break 'b_1e7528;
                            }
                        }
                    }
                }
            }
        }
        c.cycles += 12;
        c.g[V0][0] = 0u64;
        c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x440));
        c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x430));
        c.lq(19, (c.g[SP][0] as u32).wrapping_add(0x420));
        c.lq(20, (c.g[SP][0] as u32).wrapping_add(0x410));
        c.lq(21, (c.g[SP][0] as u32).wrapping_add(0x400));
        c.lq(22, (c.g[SP][0] as u32).wrapping_add(0x3f0));
        c.lq(23, (c.g[SP][0] as u32).wrapping_add(0x3e0));
        c.lq(30, (c.g[SP][0] as u32).wrapping_add(0x3d0));
        c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x3c0));
        let t = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x460));
        c.pc = t;
        return Ok(());
    });
}

/// Native resume of `ov_screen_final_standings_transition_in` (converted from the `entries` body): any entry
/// other than 0x001e6718, after an unwound callee or event.
#[allow(
    unreachable_code,
    unused_assignments,
    unused_labels,
    unused_mut,
    unused_variables
)]
fn ov_screen_final_standings_transition_in_resume(c: &mut Cpu) {
    guest(c, |c| {
        let mut pc: u32 = c.pc;
        loop {
            match pc {
                0x001e6718 => {
                    c.cycles += 15;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x460));
                    c.sq(22, (c.g[SP][0] as u32).wrapping_add(0x3f0));
                    c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x450));
                    c.g[S6][0] = c.g[A0][0];
                    c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x440));
                    c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x430));
                    c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x420));
                    c.sq(20, (c.g[SP][0] as u32).wrapping_add(0x410));
                    c.sq(21, (c.g[SP][0] as u32).wrapping_add(0x400));
                    c.sq(23, (c.g[SP][0] as u32).wrapping_add(0x3e0));
                    c.sq(30, (c.g[SP][0] as u32).wrapping_add(0x3d0));
                    c.sd((c.g[SP][0] as u32).wrapping_add(0x3c0), c.g[RA][0]);
                    c.g[V0][0] = c.lw((c.g[S6][0] as u32).wrapping_add(0x9c));
                    let t = c.g[V0][0] == 0u64;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x450));
                    if t {
                        pc = 0x001e7528;
                        continue;
                    }
                    pc = 0x001e6754;
                    continue;
                }
                0x001e6754 => {
                    c.cycles += 28;
                    c.g[RA][0] = sx(0x001e675c);
                    c.sw((c.g[S6][0] as u32).wrapping_add(0x9c), 0u64);
                    call_ptr(c, 0x0014dc80, 0x001e675c)?;
                    c.g[A0][0] = c.g[V0][0];
                    c.g[RA][0] = sx(0x001e6768);
                    c.g[A1][0] = 0x1;
                    call_ptr(c, 0x0014dd58, 0x001e6768)?;
                    c.g[RA][0] = sx(0x001e6770);
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x394), c.g[V0][0]);
                    call_ptr(c, 0x0014dc80, 0x001e6770)?;
                    c.g[A0][0] = c.g[V0][0];
                    c.g[RA][0] = sx(0x001e677c);
                    c.g[A1][0] = 0u64;
                    call_ptr(c, 0x0014dd58, 0x001e677c)?;
                    c.g[RA][0] = sx(0x001e6784);
                    c.g[S1][0] = c.g[V0][0];
                    call_ptr(c, 0x0014dc80, 0x001e6784)?;
                    c.g[A0][0] = c.g[V0][0];
                    c.g[RA][0] = sx(0x001e6790);
                    c.g[A1][0] = 0x2;
                    call_ptr(c, 0x0014dd58, 0x001e6790)?;
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x398), c.g[V0][0]);
                    c.g[V1][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                    c.g[V0][0] = 0x530000;
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x5bc8));
                    c.g[V1][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0xc0));
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x39c), c.g[V1][0]);
                    c.g[V1][0] = c.lw(c.g[V1][0] as u32);
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x3a0), c.g[V1][0]);
                    c.g[A0][0] = c.lb((c.g[V0][0] as u32).wrapping_add(0x49));
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x3a4), c.g[A0][0]);
                    c.g[S7][0] = c.lb((c.g[V0][0] as u32).wrapping_add(0x48));
                    let t = c.g[S7][0] == 0u64;
                    c.g[V0][0] = 0x2;
                    if t {
                        pc = 0x001e67d0;
                        continue;
                    }
                    pc = 0x001e67c4;
                    continue;
                }
                0x001e67c4 => {
                    c.cycles += 3;
                    c.g[A1][0] = sx((c.g[S7][0] as u32).wrapping_sub(0x5));
                    let t = c.g[A0][0] == c.g[V0][0];
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x3b4), c.g[A1][0]);
                    if t {
                        pc = 0x001e67e4;
                        continue;
                    }
                    pc = 0x001e67d0;
                    continue;
                }
                0x001e67d0 => {
                    c.cycles += 5;
                    c.g[V0][0] = sx((c.g[S7][0] as u32).wrapping_sub(0x5));
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x3b4), c.g[V0][0]);
                    c.g[V0][0] = (c.g[V0][0] < 0x2u64) as u64;

                    if c.g[V0][0] == 0u64 {
                        c.g[A0][0] = 0x470000;
                        pc = 0x001e6868;
                        continue;
                    }
                    pc = 0x001e67e4;
                    continue;
                }
                0x001e67e4 => {
                    c.cycles += 33;
                    c.g[A0][0] = 0x470000;
                    c.g[RA][0] = sx(0x001e67f0);
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x1ac8));
                    call_ptr(c, 0x00317670, 0x001e67f0)?;
                    c.g[A0][0] = c.lw((c.g[S6][0] as u32).wrapping_add(0x40));
                    c.g[RA][0] = sx(0x001e67fc);
                    c.g[A1][0] = c.g[V0][0];
                    call_ptr(c, 0x0039d860, 0x001e67fc)?;
                    c.g[S0][0] = c.g[V0][0];
                    c.g[A1][0] = 0x1;
                    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x8));
                    c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x48));
                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x4c));
                    let t = c.g[V1][0] as u32;
                    c.g[RA][0] = sx(0x001e6818);
                    c.g[A0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    call_ptr(c, t, 0x001e6818)?;
                    c.ldl(6, (c.g[S0][0] as u32).wrapping_add(0x4b));
                    c.ldr(6, (c.g[S0][0] as u32).wrapping_add(0x44));
                    c.g[A3][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x4c));
                    c.sdl(6, (c.g[SP][0] as u32).wrapping_add(0x7));
                    c.sdr(6, c.g[SP][0] as u32);
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x8), c.g[A3][0]);
                    c.g[AT][0] = 0x43480000;
                    c.mtc1(1, 2);
                    c.lwc1(0, c.g[SP][0] as u32);
                    c.lwc1(1, (c.g[SP][0] as u32).wrapping_add(0x8));
                    c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0x10));
                    c.swc1(2, (c.g[SP][0] as u32).wrapping_add(0x14));
                    c.swc1(1, (c.g[SP][0] as u32).wrapping_add(0x18));
                    c.ldl(4, (c.g[SP][0] as u32).wrapping_add(0x17));
                    c.ldr(4, (c.g[SP][0] as u32).wrapping_add(0x10));
                    c.g[A1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x18));
                    c.sdl(4, (c.g[S0][0] as u32).wrapping_add(0x4b));
                    c.sdr(4, (c.g[S0][0] as u32).wrapping_add(0x44));
                    c.sw((c.g[S0][0] as u32).wrapping_add(0x4c), c.g[A1][0]);
                    c.g[A0][0] = 0x470000;
                    pc = 0x001e6868;
                    continue;
                }
                0x001e6868 => {
                    c.cycles += 19;
                    c.g[RA][0] = sx(0x001e6870);
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x1c78));
                    call_ptr(c, 0x00317670, 0x001e6870)?;
                    c.g[A0][0] = c.lw((c.g[S6][0] as u32).wrapping_add(0x40));
                    c.g[RA][0] = sx(0x001e687c);
                    c.g[A1][0] = c.g[V0][0];
                    call_ptr(c, 0x0039d860, 0x001e687c)?;
                    c.g[S0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x20));
                    c.g[A0][0] = c.g[S1][0];
                    c.g[S2][0] = c.g[V0][0];
                    c.g[RA][0] = sx(0x001e6890);
                    c.g[S3][0] = c.g[S0][0];
                    call_ptr(c, 0x00144bf0, 0x001e6890)?;
                    c.g[A1][0] = c.g[V0][0];
                    c.g[RA][0] = sx(0x001e689c);
                    c.g[A0][0] = c.g[S0][0];
                    call_ptr(c, 0x002c2540, 0x001e689c)?;
                    c.g[V0][0] = 0x530000;
                    c.g[V1][0] = sx((c.g[V0][0] as u32).wrapping_add(0x5bc8));
                    c.g[V1][0] = c.lb((c.g[V1][0] as u32).wrapping_add(0x48));
                    c.g[V0][0] = (c.g[V1][0] < 0x6u64) as u64;
                    let t = c.g[V0][0] == 0u64;
                    c.g[A3][0] = 0u64;
                    if t {
                        pc = 0x001e6934;
                        continue;
                    }
                    pc = 0x001e68b4;
                    continue;
                }
                0x001e68b4 => {
                    c.cycles += 7;
                    c.g[V0][0] = 0x470000;
                    c.g[V1][0] = sx((c.g[V1][0] as u32) << 2);
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x1850));
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    c.g[A0][0] = c.lw(c.g[V1][0] as u32);
                    let t = c.g[A0][0] as u32;

                    pc = t;
                    continue;
                }
                0x001e68d0 => {
                    c.cycles += 4;
                    c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                    c.g[A0][0] = 0x470000;
                    let t = true;
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x1ab8));
                    if t {
                        pc = 0x001e690c;
                        continue;
                    }
                    pc = 0x001e68e0;
                    continue;
                }
                0x001e68e0 => {
                    c.cycles += 4;
                    c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                    c.g[A0][0] = 0x470000;
                    let t = true;
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x1c68));
                    if t {
                        pc = 0x001e690c;
                        continue;
                    }
                    pc = 0x001e68f0;
                    continue;
                }
                0x001e68f0 => {
                    c.cycles += 4;
                    c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                    c.g[A0][0] = 0x470000;
                    let t = true;
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x1c58));
                    if t {
                        pc = 0x001e690c;
                        continue;
                    }
                    pc = 0x001e6900;
                    continue;
                }
                0x001e6900 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                    c.g[A0][0] = 0x470000;
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x1c40));
                    pc = 0x001e690c;
                    continue;
                }
                0x001e690c => {
                    c.cycles += 10;
                    c.g[S0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x8c));
                    c.g[S1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x4));
                    c.g[V0][0] = c.lh((c.g[S1][0] as u32).wrapping_add(0x20));
                    c.g[RA][0] = sx(0x001e6920);
                    c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    call_ptr(c, 0x00317670, 0x001e6920)?;
                    c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x24));
                    c.g[A0][0] = c.g[S0][0];
                    let t = c.g[V1][0] as u32;
                    c.g[RA][0] = sx(0x001e6930);
                    c.g[A1][0] = c.g[V0][0];
                    call_ptr(c, t, 0x001e6930)?;
                    c.g[A3][0] = c.g[V0][0];
                    pc = 0x001e6934;
                    continue;
                }
                0x001e6934 => {
                    c.cycles += 4;
                    c.g[V0][0] = 0x4a0000;
                    c.g[V1][0] = 0x6;
                    let t = c.g[S7][0] != c.g[V1][0];
                    c.g[A1][0] = sx((c.g[V0][0] as u32).wrapping_add(0x2140));
                    if t {
                        pc = 0x001e6964;
                        continue;
                    }
                    pc = 0x001e6944;
                    continue;
                }
                0x001e6944 => {
                    c.cycles += 8;
                    c.g[S0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x90));
                    c.g[A1][0] = 0x470000;
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x1aa8));
                    c.g[A2][0] = c.g[S3][0];
                    c.g[RA][0] = sx(0x001e695c);
                    c.g[A0][0] = c.g[S0][0];
                    call_ptr(c, 0x002c27c0, 0x001e695c)?;
                    let t = true;
                    c.g[A1][0] = c.g[S0][0];
                    if t {
                        pc = 0x001e6978;
                        continue;
                    }
                    pc = 0x001e6964;
                    continue;
                }
                0x001e6964 => {
                    c.cycles += 5;
                    c.g[S0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x90));
                    c.g[A2][0] = c.g[S3][0];
                    c.g[RA][0] = sx(0x001e6974);
                    c.g[A0][0] = c.g[S0][0];
                    call_ptr(c, 0x002c27c0, 0x001e6974)?;
                    c.g[A1][0] = c.g[S0][0];
                    pc = 0x001e6978;
                    continue;
                }
                0x001e6978 => {
                    c.cycles += 12;
                    c.g[RA][0] = sx(0x001e6980);
                    c.g[A0][0] = c.g[S2][0];
                    call_ptr(c, 0x003a0e90, 0x001e6980)?;
                    c.g[A0][0] = 0x4a0000;
                    c.g[RA][0] = sx(0x001e698c);
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x2148));
                    call_ptr(c, 0x00317670, 0x001e698c)?;
                    c.g[A0][0] = c.lw((c.g[S6][0] as u32).wrapping_add(0x40));
                    c.g[RA][0] = sx(0x001e6998);
                    c.g[A1][0] = c.g[V0][0];
                    call_ptr(c, 0x0039d860, 0x001e6998)?;
                    c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x3a4));
                    c.g[V1][0] = 0x2;
                    let t = c.g[A0][0] != c.g[V1][0];
                    c.g[S2][0] = c.g[V0][0];
                    if t {
                        pc = 0x001e69b4;
                        continue;
                    }
                    pc = 0x001e69a8;
                    continue;
                }
                0x001e69a8 => {
                    c.cycles += 3;
                    c.g[A0][0] = 0x470000;
                    let t = true;
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x1a98));
                    if t {
                        pc = 0x001e6a40;
                        continue;
                    }
                    pc = 0x001e69b4;
                    continue;
                }
                0x001e69b4 => {
                    c.cycles += 4;
                    c.g[A1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x3a4));
                    c.g[A0][0] = 0x1;
                    let t = c.g[A1][0] != c.g[A0][0];

                    if t {
                        pc = 0x001e69d0;
                        continue;
                    }
                    pc = 0x001e69c4;
                    continue;
                }
                0x001e69c4 => {
                    c.cycles += 3;
                    c.g[A0][0] = 0x470000;
                    let t = true;
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x1a78));
                    if t {
                        pc = 0x001e6a40;
                        continue;
                    }
                    pc = 0x001e69d0;
                    continue;
                }
                0x001e69d0 => {
                    c.cycles += 2;

                    if c.g[S7][0] != 0u64 {
                        c.g[V1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x3b4));
                        pc = 0x001e6a2c;
                        continue;
                    }
                    pc = 0x001e69d8;
                    continue;
                }
                0x001e69d8 => {
                    c.cycles += 3;
                    c.g[A2][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x3a0));
                    let t = c.g[A2][0] == c.g[V1][0];
                    c.g[V0][0] = ((c.g[A2][0] as i64) < 3i64) as u64;
                    if t {
                        pc = 0x001e6a18;
                        continue;
                    }
                    pc = 0x001e69e4;
                    continue;
                }
                0x001e69e4 => {
                    c.cycles += 2;
                    let t = c.g[V0][0] == 0u64;
                    c.g[A3][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x3a0));
                    if t {
                        pc = 0x001e69fc;
                        continue;
                    }
                    pc = 0x001e69ec;
                    continue;
                }
                0x001e69ec => {
                    c.cycles += 2;
                    let t = c.g[A2][0] == c.g[A0][0];
                    c.g[A0][0] = 0x470000;
                    if t {
                        pc = 0x001e6a10;
                        continue;
                    }
                    pc = 0x001e69f4;
                    continue;
                }
                0x001e69f4 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A0][0] = 0x470000;
                    if t {
                        pc = 0x001e6a74;
                        continue;
                    }
                    pc = 0x001e69fc;
                    continue;
                }
                0x001e69fc => {
                    c.cycles += 3;
                    c.g[V0][0] = 0x3;
                    let t = c.g[A3][0] == c.g[V0][0];
                    c.g[A0][0] = 0x470000;
                    if t {
                        pc = 0x001e6a24;
                        continue;
                    }
                    pc = 0x001e6a08;
                    continue;
                }
                0x001e6a08 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A0][0] = 0x470000;
                    if t {
                        pc = 0x001e6a74;
                        continue;
                    }
                    pc = 0x001e6a10;
                    continue;
                }
                0x001e6a10 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x1a58));
                    if t {
                        pc = 0x001e6a40;
                        continue;
                    }
                    pc = 0x001e6a18;
                    continue;
                }
                0x001e6a18 => {
                    c.cycles += 3;
                    c.g[A0][0] = 0x470000;
                    let t = true;
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x1a40));
                    if t {
                        pc = 0x001e6a40;
                        continue;
                    }
                    pc = 0x001e6a24;
                    continue;
                }
                0x001e6a24 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x1a28));
                    if t {
                        pc = 0x001e6a40;
                        continue;
                    }
                    pc = 0x001e6a2c;
                    continue;
                }
                0x001e6a2c => {
                    c.cycles += 3;
                    c.g[V0][0] = (c.g[V1][0] < 0x2u64) as u64;
                    let t = c.g[V0][0] == 0u64;
                    c.g[A0][0] = 0x470000;
                    if t {
                        pc = 0x001e6a5c;
                        continue;
                    }
                    pc = 0x001e6a38;
                    continue;
                }
                0x001e6a38 => {
                    c.cycles += 2;
                    c.g[A0][0] = 0x470000;
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x1a10));
                    pc = 0x001e6a40;
                    continue;
                }
                0x001e6a40 => {
                    c.cycles += 7;
                    c.g[RA][0] = sx(0x001e6a48);
                    call_ptr(c, 0x00317670, 0x001e6a48)?;
                    c.g[A0][0] = c.g[S2][0];
                    c.g[RA][0] = sx(0x001e6a54);
                    c.g[A1][0] = c.g[V0][0];
                    call_ptr(c, 0x003a1000, 0x001e6a54)?;
                    let t = true;
                    c.g[A0][0] = 0x470000;
                    if t {
                        pc = 0x001e6a74;
                        continue;
                    }
                    pc = 0x001e6a5c;
                    continue;
                }
                0x001e6a5c => {
                    c.cycles += 6;
                    c.g[RA][0] = sx(0x001e6a64);
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x1a28));
                    call_ptr(c, 0x00317670, 0x001e6a64)?;
                    c.g[A0][0] = c.g[S2][0];
                    c.g[RA][0] = sx(0x001e6a70);
                    c.g[A1][0] = c.g[V0][0];
                    call_ptr(c, 0x003a1000, 0x001e6a70)?;
                    c.g[A0][0] = 0x470000;
                    pc = 0x001e6a74;
                    continue;
                }
                0x001e6a74 => {
                    c.cycles += 7;
                    c.g[RA][0] = sx(0x001e6a7c);
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x19f8));
                    call_ptr(c, 0x00317670, 0x001e6a7c)?;
                    c.g[A0][0] = c.lw((c.g[S6][0] as u32).wrapping_add(0x40));
                    c.g[RA][0] = sx(0x001e6a88);
                    c.g[A1][0] = c.g[V0][0];
                    call_ptr(c, 0x0039d860, 0x001e6a88)?;
                    let t = c.g[S7][0] == 0u64;
                    c.g[S2][0] = c.g[V0][0];
                    if t {
                        pc = 0x001e6a9c;
                        continue;
                    }
                    pc = 0x001e6a90;
                    continue;
                }
                0x001e6a90 => {
                    c.cycles += 3;
                    c.g[V0][0] = 0x5;
                    let t = c.g[S7][0] != c.g[V0][0];
                    c.g[A0][0] = 0x470000;
                    if t {
                        pc = 0x001e6abc;
                        continue;
                    }
                    pc = 0x001e6a9c;
                    continue;
                }
                0x001e6a9c => {
                    c.cycles += 8;
                    c.g[A0][0] = 0x470000;
                    c.g[RA][0] = sx(0x001e6aa8);
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x19e8));
                    call_ptr(c, 0x00317670, 0x001e6aa8)?;
                    c.g[A0][0] = c.g[S2][0];
                    c.g[RA][0] = sx(0x001e6ab4);
                    c.g[A1][0] = c.g[V0][0];
                    call_ptr(c, 0x003a1000, 0x001e6ab4)?;
                    let t = true;
                    c.g[A1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x3b4));
                    if t {
                        pc = 0x001e6ad4;
                        continue;
                    }
                    pc = 0x001e6abc;
                    continue;
                }
                0x001e6abc => {
                    c.cycles += 6;
                    c.g[RA][0] = sx(0x001e6ac4);
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x19d8));
                    call_ptr(c, 0x00317670, 0x001e6ac4)?;
                    c.g[A0][0] = c.g[S2][0];
                    c.g[RA][0] = sx(0x001e6ad0);
                    c.g[A1][0] = c.g[V0][0];
                    call_ptr(c, 0x003a1000, 0x001e6ad0)?;
                    c.g[A1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x3b4));
                    pc = 0x001e6ad4;
                    continue;
                }
                0x001e6ad4 => {
                    c.cycles += 4;
                    c.g[A0][0] = 0x6;
                    c.g[V0][0] = (c.g[A1][0] < 0x2u64) as u64;
                    let t = c.g[V0][0] == 0u64;
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x3a8), c.g[A0][0]);
                    if t {
                        pc = 0x001e6af0;
                        continue;
                    }
                    pc = 0x001e6ae4;
                    continue;
                }
                0x001e6ae4 => {
                    c.cycles += 3;
                    c.g[A2][0] = 0x2;
                    let t = true;
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x3a8), c.g[A2][0]);
                    if t {
                        pc = 0x001e6b20;
                        continue;
                    }
                    pc = 0x001e6af0;
                    continue;
                }
                0x001e6af0 => {
                    c.cycles += 2;
                    let t = c.g[S7][0] != 0u64;
                    c.g[A3][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x3a4));
                    if t {
                        pc = 0x001e6b0c;
                        continue;
                    }
                    pc = 0x001e6af8;
                    continue;
                }
                0x001e6af8 => {
                    c.cycles += 5;
                    c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x84));
                    c.g[A0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0xc));
                    let t = true;
                    c.g[A0][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x78));
                    if t {
                        pc = 0x001e6b1c;
                        continue;
                    }
                    pc = 0x001e6b0c;
                    continue;
                }
                0x001e6b0c => {
                    c.cycles += 4;
                    c.g[V1][0] = 0x2;
                    c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x3a8));
                    c.g[V0][0] = c.g[A3][0] ^ 0x2;
                    if c.g[V0][0] == 0 {
                        c.g[A0][0] = c.g[V1][0];
                    }
                    pc = 0x001e6b1c;
                    continue;
                }
                0x001e6b1c => {
                    c.cycles += 1;
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x3a8), c.g[A0][0]);
                    pc = 0x001e6b20;
                    continue;
                }
                0x001e6b20 => {
                    c.cycles += 14;
                    c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x394));
                    c.g[A1][0] = 0u64;
                    c.g[RA][0] = sx(0x001e6b30);
                    c.g[S1][0] = 0u64;
                    call_ptr(c, 0x00146e98, 0x001e6b30)?;
                    c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x394));
                    c.g[A1][0] = 0x1;
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x3b0), 0u64);
                    c.g[RA][0] = sx(0x001e6b44);
                    c.g[FP][0] = c.g[V0][0];
                    call_ptr(c, 0x00146e98, 0x001e6b44)?;
                    c.g[A1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x190));
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x3ac), c.g[V0][0]);
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x3b8), c.g[A1][0]);
                    c.g[S3][0] = sx((c.g[SP][0] as u32).wrapping_add(0x160));
                    c.g[A2][0] = 0x530000;
                    pc = 0x001e6b58;
                    continue;
                }
                0x001e6b58 => {
                    c.cycles += 7;
                    c.g[V1][0] = sx((c.g[S1][0] as u32) << 2);
                    c.g[V0][0] = sx((c.g[A2][0] as u32).wrapping_add(0x6708));
                    c.g[A3][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x3a8));
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    c.g[A0][0] = ((c.g[S1][0] as i64) < (c.g[A3][0] as i64)) as u64;
                    let t = c.g[A0][0] == 0u64;
                    c.g[S4][0] = c.lw(c.g[V1][0] as u32);
                    if t {
                        pc = 0x001e6db4;
                        continue;
                    }
                    pc = 0x001e6b74;
                    continue;
                }
                0x001e6b74 => {
                    c.cycles += 22;
                    c.g[S0][0] = sx((c.g[S1][0] as u32).wrapping_add(0x1));
                    c.g[V0][0] = 0x4a0000;
                    c.g[A2][0] = c.g[S0][0];
                    c.g[A1][0] = sx((c.g[V0][0] as u32).wrapping_add(0x2170));
                    c.g[A0][0] = c.g[S3][0];
                    c.g[RA][0] = sx(0x001e6b90);
                    c.g[S5][0] = c.g[S0][0];
                    call_ptr(c, 0x00417828, 0x001e6b90)?;
                    c.g[S0][0] = 0u64;
                    c.g[RA][0] = sx(0x001e6b9c);
                    c.g[A0][0] = c.g[S3][0];
                    call_ptr(c, 0x00317670, 0x001e6b9c)?;
                    c.g[A0][0] = c.lw((c.g[S6][0] as u32).wrapping_add(0x40));
                    c.g[RA][0] = sx(0x001e6ba8);
                    c.g[A1][0] = c.g[V0][0];
                    call_ptr(c, 0x0039d860, 0x001e6ba8)?;
                    c.g[A0][0] = 0x530000;
                    c.g[V1][0] = sx((c.g[FP][0] as u32) << 2);
                    c.g[A1][0] = sx((c.g[A0][0] as u32).wrapping_add(0x6730));
                    c.g[A2][0] = c.g[V1][0];
                    c.g[A3][0] = c.g[A0][0];
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[A1][0] as u32));
                    c.g[A0][0] = c.lw(c.g[V1][0] as u32);
                    let t = c.g[S1][0] != c.g[A0][0];
                    c.g[S2][0] = c.g[V0][0];
                    if t {
                        pc = 0x001e6be0;
                        continue;
                    }
                    pc = 0x001e6bcc;
                    continue;
                }
                0x001e6bcc => {
                    c.cycles += 5;
                    c.g[A0][0] = 0x530000;
                    c.g[S0][0] = 0x1;
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x66a8));
                    let t = true;
                    c.g[V1][0] = sx((c.g[A2][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    if t {
                        pc = 0x001e6c20;
                        continue;
                    }
                    pc = 0x001e6be0;
                    continue;
                }
                0x001e6be0 => {
                    c.cycles += 6;
                    c.g[V1][0] = 0x530000;
                    c.g[A0][0] = 0x2;
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x5bc8));
                    c.g[V0][0] = c.lb((c.g[V1][0] as u32).wrapping_add(0x49));

                    if c.g[V0][0] != c.g[A0][0] {
                        c.g[A2][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x39c));
                        pc = 0x001e6c94;
                        continue;
                    }
                    pc = 0x001e6bf8;
                    continue;
                }
                0x001e6bf8 => {
                    c.cycles += 6;
                    c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x3ac));
                    c.g[A0][0] = sx((c.g[V0][0] as u32) << 2);
                    c.g[V0][0] = sx((c.g[A0][0] as u32).wrapping_add(c.g[A1][0] as u32));
                    c.g[V1][0] = c.lw(c.g[V0][0] as u32);
                    let t = c.g[S1][0] != c.g[V1][0];
                    c.g[V1][0] = 0x530000;
                    if t {
                        pc = 0x001e6c2c;
                        continue;
                    }
                    pc = 0x001e6c10;
                    continue;
                }
                0x001e6c10 => {
                    c.cycles += 4;
                    c.g[A1][0] = 0x530000;
                    c.g[S0][0] = 0x1;
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x66a8));
                    c.g[V1][0] = sx((c.g[A0][0] as u32).wrapping_add(c.g[A1][0] as u32));
                    pc = 0x001e6c20;
                    continue;
                }
                0x001e6c20 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw(c.g[V1][0] as u32);
                    if c.g[V0][0] == 0 {
                        c.g[S0][0] = 0u64;
                    }
                    c.g[V1][0] = 0x530000;
                    pc = 0x001e6c2c;
                    continue;
                }
                0x001e6c2c => {
                    c.cycles += 5;
                    c.g[A0][0] = 0x2;
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x5bc8));
                    c.g[V0][0] = c.lb((c.g[V1][0] as u32).wrapping_add(0x49));

                    if c.g[V0][0] != c.g[A0][0] {
                        c.g[A2][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x39c));
                        pc = 0x001e6c94;
                        continue;
                    }
                    pc = 0x001e6c40;
                    continue;
                }
                0x001e6c40 => {
                    c.cycles += 5;
                    c.g[A0][0] = sx((c.g[A3][0] as u32).wrapping_add(0x6730));
                    c.g[V0][0] = sx((c.g[A2][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    c.g[V1][0] = c.lw(c.g[V0][0] as u32);

                    if c.g[S1][0] != c.g[V1][0] {
                        c.g[A1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x3ac));
                        pc = 0x001e6c60;
                        continue;
                    }
                    pc = 0x001e6c54;
                    continue;
                }
                0x001e6c54 => {
                    c.cycles += 3;
                    c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x394));
                    let t = true;
                    c.g[A1][0] = c.g[FP][0];
                    if t {
                        pc = 0x001e6c78;
                        continue;
                    }
                    pc = 0x001e6c60;
                    continue;
                }
                0x001e6c60 => {
                    c.cycles += 5;
                    c.g[V0][0] = sx((c.g[A1][0] as u32) << 2);
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    c.g[V1][0] = c.lw(c.g[V0][0] as u32);
                    let t = c.g[S1][0] != c.g[V1][0];
                    c.g[A2][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x39c));
                    if t {
                        pc = 0x001e6c94;
                        continue;
                    }
                    pc = 0x001e6c74;
                    continue;
                }
                0x001e6c74 => {
                    c.cycles += 1;
                    c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x394));
                    pc = 0x001e6c78;
                    continue;
                }
                0x001e6c78 => {
                    c.cycles += 7;
                    c.g[RA][0] = sx(0x001e6c80);
                    call_ptr(c, 0x00146f88, 0x001e6c80)?;
                    c.g[A0][0] = c.g[S2][0];
                    c.g[RA][0] = sx(0x001e6c8c);
                    c.g[A1][0] = c.g[V0][0];
                    call_ptr(c, 0x003a0c50, 0x001e6c8c)?;
                    let t = true;
                    c.g[A3][0] = 0x470000;
                    if t {
                        pc = 0x001e6cc0;
                        continue;
                    }
                    pc = 0x001e6c94;
                    continue;
                }
                0x001e6c94 => {
                    c.cycles += 11;
                    c.g[V0][0] = sx((c.g[S4][0] as u32) << 2);
                    c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x398));
                    c.g[V1][0] = sx((c.g[A2][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    c.g[V0][0] = c.g[V1][0];
                    c.g[A2][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x40));
                    c.g[RA][0] = sx(0x001e6cb0);
                    c.g[A1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x18));
                    call_ptr(c, 0x0014eec8, 0x001e6cb0)?;
                    c.g[A0][0] = c.g[S2][0];
                    c.g[RA][0] = sx(0x001e6cbc);
                    c.g[A1][0] = c.g[V0][0];
                    call_ptr(c, 0x003a0c50, 0x001e6cbc)?;
                    c.g[A3][0] = 0x470000;
                    pc = 0x001e6cc0;
                    continue;
                }
                0x001e6cc0 => {
                    c.cycles += 11;
                    c.g[A2][0] = c.g[S5][0];
                    c.g[A1][0] = sx((c.g[A3][0] as u32).wrapping_sub(0x19c8));
                    c.g[RA][0] = sx(0x001e6cd0);
                    c.g[A0][0] = c.g[S3][0];
                    call_ptr(c, 0x00417828, 0x001e6cd0)?;
                    c.g[RA][0] = sx(0x001e6cd8);
                    c.g[A0][0] = c.g[S3][0];
                    call_ptr(c, 0x00317670, 0x001e6cd8)?;
                    c.g[A0][0] = c.lw((c.g[S6][0] as u32).wrapping_add(0x40));
                    c.g[RA][0] = sx(0x001e6ce4);
                    c.g[A1][0] = c.g[V0][0];
                    call_ptr(c, 0x0039d860, 0x001e6ce4)?;
                    let t = c.g[S0][0] == 0u64;
                    c.g[S2][0] = c.g[V0][0];
                    if t {
                        pc = 0x001e6d08;
                        continue;
                    }
                    pc = 0x001e6cec;
                    continue;
                }
                0x001e6cec => {
                    c.cycles += 7;
                    c.g[V0][0] = 0x4a0000;
                    c.g[A0][0] = c.g[S2][0];
                    c.g[RA][0] = sx(0x001e6cfc);
                    c.g[A1][0] = sx((c.g[V0][0] as u32).wrapping_add(0x2160));
                    call_ptr(c, 0x003a0c50, 0x001e6cfc)?;
                    c.g[V1][0] = 0x1;
                    let t = true;
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x3b0), c.g[V1][0]);
                    if t {
                        pc = 0x001e6e1c;
                        continue;
                    }
                    pc = 0x001e6d08;
                    continue;
                }
                0x001e6d08 => {
                    c.cycles += 2;
                    let t = c.g[S7][0] == 0u64;
                    c.g[V0][0] = 0x5;
                    if t {
                        pc = 0x001e6d18;
                        continue;
                    }
                    pc = 0x001e6d10;
                    continue;
                }
                0x001e6d10 => {
                    c.cycles += 2;
                    let t = c.g[S7][0] != c.g[V0][0];
                    c.g[A2][0] = 0x530000;
                    if t {
                        pc = 0x001e6d80;
                        continue;
                    }
                    pc = 0x001e6d18;
                    continue;
                }
                0x001e6d18 => {
                    c.cycles += 7;
                    c.g[A0][0] = 0x530000;
                    c.g[V0][0] = sx((c.g[S4][0] as u32) << 2);
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x6640));
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    c.g[V0][0] = c.lw(c.g[V0][0] as u32);
                    let t = (c.g[V0][0] as i64) < 0;
                    c.g[V1][0] = sx((c.g[V0][0] as u32) >> 1);
                    if t {
                        pc = 0x001e6d44;
                        continue;
                    }
                    pc = 0x001e6d34;
                    continue;
                }
                0x001e6d34 => {
                    c.cycles += 4;
                    c.mtc1(2, 0);
                    c.cvt_s_w(0, 0);
                    let t = true;

                    if t {
                        pc = 0x001e6d58;
                        continue;
                    }
                    pc = 0x001e6d44;
                    continue;
                }
                0x001e6d44 => {
                    c.cycles += 5;
                    c.g[V0][0] = c.g[V0][0] & 0x1;
                    c.g[V0][0] = c.g[V0][0] | c.g[V1][0];
                    c.mtc1(2, 0);
                    c.cvt_s_w(0, 0);
                    c.add_s(0, 0, 0);
                    pc = 0x001e6d58;
                    continue;
                }
                0x001e6d58 => {
                    c.cycles += 10;
                    c.lwc1(12, (c.g[GP][0] as u32).wrapping_sub(0x5794));
                    c.g[RA][0] = sx(0x001e6d64);
                    c.mul_s(12, 0, 12);
                    call_ptr(c, 0x004139f8, 0x001e6d64)?;
                    c.g[RA][0] = sx(0x001e6d6c);
                    c.g[A0][0] = c.g[V0][0];
                    call_ptr(c, 0x0020a1a8, 0x001e6d6c)?;
                    c.g[A0][0] = c.g[S2][0];
                    c.g[RA][0] = sx(0x001e6d78);
                    c.g[A1][0] = c.g[V0][0];
                    call_ptr(c, 0x003a0c50, 0x001e6d78)?;
                    let t = true;
                    c.g[S1][0] = c.g[S5][0];
                    if t {
                        pc = 0x001e6e20;
                        continue;
                    }
                    pc = 0x001e6d80;
                    continue;
                }
                0x001e6d80 => {
                    c.cycles += 13;
                    c.g[V0][0] = sx((c.g[S4][0] as u32) << 2);
                    c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_add(0x6640));
                    c.g[A1][0] = 0x4a0000;
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[A2][0] as u32));
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x2138));
                    c.g[A2][0] = c.lw(c.g[V0][0] as u32);
                    c.g[RA][0] = sx(0x001e6da0);
                    c.g[A0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x190));
                    call_ptr(c, 0x00417828, 0x001e6da0)?;
                    c.g[A0][0] = c.g[S2][0];
                    c.g[RA][0] = sx(0x001e6dac);
                    c.g[A1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x190));
                    call_ptr(c, 0x003a0c50, 0x001e6dac)?;
                    let t = true;
                    c.g[S1][0] = c.g[S5][0];
                    if t {
                        pc = 0x001e6e20;
                        continue;
                    }
                    pc = 0x001e6db4;
                    continue;
                }
                0x001e6db4 => {
                    c.cycles += 26;
                    c.g[A3][0] = 0x4a0000;
                    c.g[S0][0] = sx((c.g[S1][0] as u32).wrapping_add(0x1));
                    c.g[A1][0] = sx((c.g[A3][0] as u32).wrapping_add(0x2170));
                    c.g[A2][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x001e6dcc);
                    c.g[A0][0] = c.g[S3][0];
                    call_ptr(c, 0x00417828, 0x001e6dcc)?;
                    c.g[S5][0] = c.g[S0][0];
                    c.g[A0][0] = c.g[S6][0];
                    c.g[RA][0] = sx(0x001e6ddc);
                    c.g[A1][0] = c.g[S3][0];
                    call_ptr(c, 0x0039e8b8, 0x001e6ddc)?;
                    c.g[V0][0] = 0x470000;
                    c.g[A2][0] = c.g[S0][0];
                    c.g[A0][0] = c.g[S3][0];
                    c.g[RA][0] = sx(0x001e6df0);
                    c.g[A1][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x19c8));
                    call_ptr(c, 0x00417828, 0x001e6df0)?;
                    c.g[A1][0] = c.g[S3][0];
                    c.g[RA][0] = sx(0x001e6dfc);
                    c.g[A0][0] = c.g[S6][0];
                    call_ptr(c, 0x0039e8b8, 0x001e6dfc)?;
                    c.g[A1][0] = 0x4a0000;
                    c.g[A0][0] = c.g[S3][0];
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x2178));
                    c.g[RA][0] = sx(0x001e6e10);
                    c.g[A2][0] = c.g[S0][0];
                    call_ptr(c, 0x00417828, 0x001e6e10)?;
                    c.g[A0][0] = c.g[S6][0];
                    c.g[RA][0] = sx(0x001e6e1c);
                    c.g[A1][0] = c.g[S3][0];
                    call_ptr(c, 0x0039e8b8, 0x001e6e1c)?;
                    pc = 0x001e6e1c;
                    continue;
                }
                0x001e6e1c => {
                    c.cycles += 1;
                    c.g[S1][0] = c.g[S5][0];
                    pc = 0x001e6e20;
                    continue;
                }
                0x001e6e20 => {
                    c.cycles += 3;
                    c.g[V0][0] = ((c.g[S1][0] as i64) < 6i64) as u64;
                    let t = c.g[V0][0] != 0u64;
                    c.g[A2][0] = 0x530000;
                    if t {
                        if back_edge_unwinds(c, 0x001e6b58) {
                            return Ok(());
                        }
                        pc = 0x001e6b58;
                        continue;
                    }
                    pc = 0x001e6e2c;
                    continue;
                }
                0x001e6e2c => {
                    c.cycles += 16;
                    c.g[V0][0] = 0x470000;
                    c.g[A3][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x19b8));
                    c.ldl(4, (c.g[A3][0] as u32).wrapping_add(0x7));
                    c.ldr(4, c.g[A3][0] as u32);
                    c.ldl(5, (c.g[A3][0] as u32).wrapping_add(0xf));
                    c.ldr(5, (c.g[A3][0] as u32).wrapping_add(0x8));
                    c.g[A2][0] = c.lw((c.g[A3][0] as u32).wrapping_add(0x10));
                    c.sdl(4, (c.g[SP][0] as u32).wrapping_add(0x7));
                    c.sdr(4, c.g[SP][0] as u32);
                    c.sdl(5, (c.g[SP][0] as u32).wrapping_add(0xf));
                    c.sdr(5, (c.g[SP][0] as u32).wrapping_add(0x8));
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x10), c.g[A2][0]);
                    c.g[V1][0] = 0x2;
                    c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x3a4));
                    let t = c.g[V0][0] != c.g[V1][0];
                    c.g[S3][0] = 0u64;
                    if t {
                        pc = 0x001e6ea4;
                        continue;
                    }
                    pc = 0x001e6e6c;
                    continue;
                }
                0x001e6e6c => {
                    c.cycles += 2;
                    let t = c.g[S7][0] == 0u64;
                    c.g[V0][0] = 0x5;
                    if t {
                        pc = 0x001e6ea4;
                        continue;
                    }
                    pc = 0x001e6e74;
                    continue;
                }
                0x001e6e74 => {
                    c.cycles += 2;
                    let t = c.g[S7][0] == c.g[V0][0];
                    c.g[A2][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x3ac));
                    if t {
                        pc = 0x001e6ea4;
                        continue;
                    }
                    pc = 0x001e6e7c;
                    continue;
                }
                0x001e6e7c => {
                    c.cycles += 10;
                    c.g[V1][0] = 0x530000;
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x6640));
                    c.g[A1][0] = sx((c.g[FP][0] as u32) << 2);
                    c.g[A0][0] = sx((c.g[A2][0] as u32) << 2);
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(c.g[V1][0] as u32));
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(c.g[V1][0] as u32));
                    c.g[V0][0] = c.lw(c.g[A1][0] as u32);
                    c.g[V1][0] = c.lw(c.g[A0][0] as u32);
                    c.g[V0][0] = c.g[V0][0] ^ c.g[V1][0];
                    c.g[S3][0] = (c.g[V0][0] < 0x1u64) as u64;
                    pc = 0x001e6ea4;
                    continue;
                }
                0x001e6ea4 => {
                    c.cycles += 11;
                    c.g[A0][0] = 0x470000;
                    c.g[RA][0] = sx(0x001e6eb0);
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x19a0));
                    call_ptr(c, 0x00317670, 0x001e6eb0)?;
                    c.g[A0][0] = c.lw((c.g[S6][0] as u32).wrapping_add(0x40));
                    c.g[RA][0] = sx(0x001e6ebc);
                    c.g[A1][0] = c.g[V0][0];
                    call_ptr(c, 0x0039d860, 0x001e6ebc)?;
                    c.g[S2][0] = c.g[V0][0];
                    c.g[A3][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x3a4));
                    c.g[V0][0] = 0x2;
                    let t = c.g[A3][0] == c.g[V0][0];
                    c.g[V1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x3b4));
                    if t {
                        pc = 0x001e702c;
                        continue;
                    }
                    pc = 0x001e6ed0;
                    continue;
                }
                0x001e6ed0 => {
                    c.cycles += 3;
                    c.g[V0][0] = (c.g[V1][0] < 0x2u64) as u64;
                    let t = c.g[V0][0] == 0u64;
                    c.g[V0][0] = 0x530000;
                    if t {
                        pc = 0x001e6f08;
                        continue;
                    }
                    pc = 0x001e6edc;
                    continue;
                }
                0x001e6edc => {
                    c.cycles += 6;
                    c.g[V1][0] = sx((c.g[FP][0] as u32) << 2);
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x6730));
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    c.g[A0][0] = c.lw(c.g[V1][0] as u32);

                    if c.g[A0][0] != 0u64 {
                        c.g[A0][0] = 0x470000;
                        pc = 0x001e6f00;
                        continue;
                    }
                    pc = 0x001e6ef4;
                    continue;
                }
                0x001e6ef4 => {
                    c.cycles += 3;
                    c.g[A0][0] = 0x470000;
                    let t = true;
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x1990));
                    if t {
                        pc = 0x001e6fe0;
                        continue;
                    }
                    pc = 0x001e6f00;
                    continue;
                }
                0x001e6f00 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x1978));
                    if t {
                        pc = 0x001e6fe0;
                        continue;
                    }
                    pc = 0x001e6f08;
                    continue;
                }
                0x001e6f08 => {
                    c.cycles += 2;
                    let t = c.g[S7][0] != 0u64;
                    c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0xfb4));
                    if t {
                        pc = 0x001e6f84;
                        continue;
                    }
                    pc = 0x001e6f10;
                    continue;
                }
                0x001e6f10 => {
                    c.cycles += 4;
                    c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x3a0));
                    c.g[V0][0] = ((c.g[A0][0] as i64) < 3i64) as u64;
                    let t = c.g[V0][0] == 0u64;
                    c.g[V0][0] = 0x530000;
                    if t {
                        pc = 0x001e6f80;
                        continue;
                    }
                    pc = 0x001e6f20;
                    continue;
                }
                0x001e6f20 => {
                    c.cycles += 7;
                    c.g[A0][0] = sx((c.g[FP][0] as u32) << 2);
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x6730));
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    c.g[V1][0] = c.lw(c.g[A0][0] as u32);
                    c.g[V1][0] = ((c.g[V1][0] as i64) < 3i64) as u64;
                    let t = c.g[V1][0] == 0u64;
                    c.g[V0][0] = 0x1;
                    if t {
                        pc = 0x001e6f60;
                        continue;
                    }
                    pc = 0x001e6f3c;
                    continue;
                }
                0x001e6f3c => {
                    c.cycles += 3;
                    c.g[A1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x3a0));
                    let t = c.g[A1][0] != c.g[V0][0];
                    c.sw(c.g[SP][0] as u32, c.g[V0][0]);
                    if t {
                        pc = 0x001e6f54;
                        continue;
                    }
                    pc = 0x001e6f48;
                    continue;
                }
                0x001e6f48 => {
                    c.cycles += 3;
                    c.g[A0][0] = 0x470000;
                    let t = true;
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x1960));
                    if t {
                        pc = 0x001e6fe0;
                        continue;
                    }
                    pc = 0x001e6f54;
                    continue;
                }
                0x001e6f54 => {
                    c.cycles += 3;
                    c.g[A0][0] = 0x470000;
                    let t = true;
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x1948));
                    if t {
                        pc = 0x001e6fe0;
                        continue;
                    }
                    pc = 0x001e6f60;
                    continue;
                }
                0x001e6f60 => {
                    c.cycles += 3;
                    c.g[A2][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x3a0));

                    if c.g[A2][0] != c.g[V0][0] {
                        c.g[A0][0] = 0x470000;
                        pc = 0x001e6f78;
                        continue;
                    }
                    pc = 0x001e6f6c;
                    continue;
                }
                0x001e6f6c => {
                    c.cycles += 3;
                    c.g[A0][0] = 0x470000;
                    let t = true;
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x1930));
                    if t {
                        pc = 0x001e6fe0;
                        continue;
                    }
                    pc = 0x001e6f78;
                    continue;
                }
                0x001e6f78 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x1910));
                    if t {
                        pc = 0x001e6fe0;
                        continue;
                    }
                    pc = 0x001e6f80;
                    continue;
                }
                0x001e6f80 => {
                    c.cycles += 1;
                    c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0xfb4));
                    pc = 0x001e6f84;
                    continue;
                }
                0x001e6f84 => {
                    c.cycles += 2;
                    let t = c.g[V0][0] == 0u64;
                    c.g[A0][0] = 0x470000;
                    if t {
                        pc = 0x001e6f94;
                        continue;
                    }
                    pc = 0x001e6f8c;
                    continue;
                }
                0x001e6f8c => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x18f8));
                    if t {
                        pc = 0x001e6fe0;
                        continue;
                    }
                    pc = 0x001e6f94;
                    continue;
                }
                0x001e6f94 => {
                    c.cycles += 7;
                    c.g[V0][0] = 0x530000;
                    c.g[V1][0] = sx((c.g[FP][0] as u32) << 2);
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x6730));
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    c.g[V1][0] = c.lw(c.g[V1][0] as u32);
                    let t = c.g[V1][0] != 0u64;
                    c.g[V0][0] = 0x1;
                    if t {
                        pc = 0x001e6fbc;
                        continue;
                    }
                    pc = 0x001e6fb0;
                    continue;
                }
                0x001e6fb0 => {
                    c.cycles += 3;
                    c.g[A0][0] = 0x470000;
                    let t = true;
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x18d8));
                    if t {
                        pc = 0x001e6fe0;
                        continue;
                    }
                    pc = 0x001e6fbc;
                    continue;
                }
                0x001e6fbc => {
                    c.cycles += 2;
                    let t = c.g[V1][0] != c.g[V0][0];
                    c.g[V0][0] = 0x2;
                    if t {
                        pc = 0x001e6fd0;
                        continue;
                    }
                    pc = 0x001e6fc4;
                    continue;
                }
                0x001e6fc4 => {
                    c.cycles += 3;
                    c.g[A0][0] = 0x470000;
                    let t = true;
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x18b8));
                    if t {
                        pc = 0x001e6fe0;
                        continue;
                    }
                    pc = 0x001e6fd0;
                    continue;
                }
                0x001e6fd0 => {
                    c.cycles += 2;
                    let t = c.g[V1][0] != c.g[V0][0];
                    c.g[A0][0] = 0x470000;
                    if t {
                        pc = 0x001e6ffc;
                        continue;
                    }
                    pc = 0x001e6fd8;
                    continue;
                }
                0x001e6fd8 => {
                    c.cycles += 2;
                    c.g[A0][0] = 0x470000;
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x1898));
                    pc = 0x001e6fe0;
                    continue;
                }
                0x001e6fe0 => {
                    c.cycles += 7;
                    c.g[RA][0] = sx(0x001e6fe8);
                    call_ptr(c, 0x00317670, 0x001e6fe8)?;
                    c.g[A0][0] = c.g[S2][0];
                    c.g[RA][0] = sx(0x001e6ff4);
                    c.g[A1][0] = c.g[V0][0];
                    call_ptr(c, 0x003a1000, 0x001e6ff4)?;
                    let t = true;
                    c.g[A3][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x3a4));
                    if t {
                        pc = 0x001e7014;
                        continue;
                    }
                    pc = 0x001e6ffc;
                    continue;
                }
                0x001e6ffc => {
                    c.cycles += 6;
                    c.g[RA][0] = sx(0x001e7004);
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x1978));
                    call_ptr(c, 0x00317670, 0x001e7004)?;
                    c.g[A0][0] = c.g[S2][0];
                    c.g[RA][0] = sx(0x001e7010);
                    c.g[A1][0] = c.g[V0][0];
                    call_ptr(c, 0x003a1000, 0x001e7010)?;
                    c.g[A3][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x3a4));
                    pc = 0x001e7014;
                    continue;
                }
                0x001e7014 => {
                    c.cycles += 3;
                    c.g[V0][0] = 0x1;
                    let t = c.g[A3][0] != c.g[V0][0];
                    c.g[A3][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x3b0));
                    if t {
                        pc = 0x001e7128;
                        continue;
                    }
                    pc = 0x001e7020;
                    continue;
                }
                0x001e7020 => {
                    c.cycles += 3;
                    c.g[V0][0] = 0x3;
                    let t = true;
                    c.sw(c.g[SP][0] as u32, c.g[V0][0]);
                    if t {
                        pc = 0x001e7124;
                        continue;
                    }
                    pc = 0x001e702c;
                    continue;
                }
                0x001e702c => {
                    c.cycles += 9;
                    c.g[V1][0] = 0x3;
                    c.g[A0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                    c.sw(c.g[SP][0] as u32, c.g[V1][0]);
                    c.g[V0][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x84));
                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0xc));
                    c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x3a4));
                    c.g[A0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x78));

                    if c.g[A0][0] != c.g[V0][0] {
                        c.g[V0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x8));
                        pc = 0x001e705c;
                        continue;
                    }
                    pc = 0x001e7050;
                    continue;
                }
                0x001e7050 => {
                    c.cycles += 2;
                    let t = c.g[S3][0] == 0u64;
                    c.g[A2][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x3ac));
                    if t {
                        pc = 0x001e7078;
                        continue;
                    }
                    pc = 0x001e7058;
                    continue;
                }
                0x001e7058 => {
                    c.cycles += 1;
                    c.g[V0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x8));
                    pc = 0x001e705c;
                    continue;
                }
                0x001e705c => {
                    c.cycles += 7;
                    c.g[A1][0] = 0u64;
                    c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x48));
                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x4c));
                    let t = c.g[V1][0] as u32;
                    c.g[RA][0] = sx(0x001e7070);
                    c.g[A0][0] = sx((c.g[S2][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    call_ptr(c, t, 0x001e7070)?;
                    let t = true;
                    c.g[A3][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x3b0));
                    if t {
                        pc = 0x001e7128;
                        continue;
                    }
                    pc = 0x001e7078;
                    continue;
                }
                0x001e7078 => {
                    c.cycles += 11;
                    c.g[V1][0] = 0x530000;
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x6730));
                    c.g[A1][0] = sx((c.g[FP][0] as u32) << 2);
                    c.g[A0][0] = sx((c.g[A2][0] as u32) << 2);
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(c.g[V1][0] as u32));
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(c.g[V1][0] as u32));
                    c.g[V0][0] = c.lw(c.g[A1][0] as u32);
                    c.g[V1][0] = c.lw(c.g[A0][0] as u32);
                    c.g[V0][0] = ((c.g[V0][0] as i64) < (c.g[V1][0] as i64)) as u64;
                    let t = c.g[V0][0] == 0u64;
                    c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x394));
                    if t {
                        pc = 0x001e70c0;
                        continue;
                    }
                    pc = 0x001e70a4;
                    continue;
                }
                0x001e70a4 => {
                    c.cycles += 7;
                    c.g[RA][0] = sx(0x001e70ac);
                    c.g[A1][0] = c.g[FP][0];
                    call_ptr(c, 0x00146f88, 0x001e70ac)?;
                    c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x3b8));
                    c.g[RA][0] = sx(0x001e70b8);
                    c.g[A1][0] = c.g[V0][0];
                    call_ptr(c, 0x002c2540, 0x001e70b8)?;
                    let t = true;
                    c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                    if t {
                        pc = 0x001e70d8;
                        continue;
                    }
                    pc = 0x001e70c0;
                    continue;
                }
                0x001e70c0 => {
                    c.cycles += 6;
                    c.g[RA][0] = sx(0x001e70c8);
                    c.g[A1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x3ac));
                    call_ptr(c, 0x00146f88, 0x001e70c8)?;
                    c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x3b8));
                    c.g[RA][0] = sx(0x001e70d4);
                    c.g[A1][0] = c.g[V0][0];
                    call_ptr(c, 0x002c2540, 0x001e70d4)?;
                    c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                    pc = 0x001e70d8;
                    continue;
                }
                0x001e70d8 => {
                    c.cycles += 19;
                    c.g[A0][0] = 0x470000;
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x1878));
                    c.g[S0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x8c));
                    c.g[S1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x4));
                    c.g[V0][0] = c.lh((c.g[S1][0] as u32).wrapping_add(0x20));
                    c.g[RA][0] = sx(0x001e70f4);
                    c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    call_ptr(c, 0x00317670, 0x001e70f4)?;
                    c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x24));
                    c.g[A0][0] = c.g[S0][0];
                    let t = c.g[V1][0] as u32;
                    c.g[RA][0] = sx(0x001e7104);
                    c.g[A1][0] = c.g[V0][0];
                    call_ptr(c, t, 0x001e7104)?;
                    c.g[S0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x200));
                    c.g[A2][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x3b8));
                    c.g[A1][0] = c.g[V0][0];
                    c.g[RA][0] = sx(0x001e7118);
                    c.g[A0][0] = c.g[S0][0];
                    call_ptr(c, 0x002c26d0, 0x001e7118)?;
                    c.g[A0][0] = c.g[S2][0];
                    c.g[RA][0] = sx(0x001e7124);
                    c.g[A1][0] = c.g[S0][0];
                    call_ptr(c, 0x003a0d00, 0x001e7124)?;
                    pc = 0x001e7124;
                    continue;
                }
                0x001e7124 => {
                    c.cycles += 1;
                    c.g[A3][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x3b0));
                    pc = 0x001e7128;
                    continue;
                }
                0x001e7128 => {
                    c.cycles += 2;
                    let t = c.g[A3][0] == 0u64;
                    c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x3a4));
                    if t {
                        pc = 0x001e7148;
                        continue;
                    }
                    pc = 0x001e7130;
                    continue;
                }
                0x001e7130 => {
                    c.cycles += 3;
                    c.g[V1][0] = 0x2;
                    let t = c.g[V0][0] == c.g[V1][0];
                    c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x3a4));
                    if t {
                        pc = 0x001e7148;
                        continue;
                    }
                    pc = 0x001e713c;
                    continue;
                }
                0x001e713c => {
                    c.cycles += 3;
                    c.g[V0][0] = 0x1;

                    if c.g[A0][0] != c.g[V0][0] {
                        c.sw(c.g[SP][0] as u32, c.g[V1][0]);
                        pc = 0x001e7148;
                        continue;
                    }
                    pc = 0x001e7148;
                    continue;
                }
                0x001e7148 => {
                    c.cycles += 19;
                    c.g[A2][0] = 0x4a0000;
                    c.g[A0][0] = c.g[S6][0];
                    c.g[A1][0] = sx((c.g[A2][0] as u32).wrapping_add(0x2180));
                    c.g[RA][0] = sx(0x001e715c);
                    c.g[S1][0] = 0u64;
                    call_ptr(c, 0x0039e8b8, 0x001e715c)?;
                    c.g[A3][0] = 0x4a0000;
                    c.g[A0][0] = c.g[S6][0];
                    c.g[RA][0] = sx(0x001e716c);
                    c.g[A1][0] = sx((c.g[A3][0] as u32).wrapping_add(0x2188));
                    call_ptr(c, 0x0039e8b8, 0x001e716c)?;
                    c.g[V0][0] = 0x4a0000;
                    c.g[A0][0] = c.g[S6][0];
                    c.g[RA][0] = sx(0x001e717c);
                    c.g[A1][0] = sx((c.g[V0][0] as u32).wrapping_add(0x2190));
                    call_ptr(c, 0x0039e8b8, 0x001e717c)?;
                    c.g[V1][0] = 0x530000;
                    c.g[V0][0] = sx((c.g[V1][0] as u32).wrapping_add(0x5bc8));
                    c.g[A0][0] = c.lb((c.g[V0][0] as u32).wrapping_add(0x49));
                    c.g[V1][0] = 0x2;
                    let t = c.g[A0][0] == c.g[V1][0];
                    c.g[A2][0] = 0x1;
                    if t {
                        pc = 0x001e71b8;
                        continue;
                    }
                    pc = 0x001e7194;
                    continue;
                }
                0x001e7194 => {
                    c.cycles += 4;
                    c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x3b4));
                    c.g[V0][0] = (c.g[A0][0] < 0x2u64) as u64;
                    let t = c.g[V0][0] == 0u64;
                    c.g[V0][0] = 0x530000;
                    if t {
                        pc = 0x001e71b8;
                        continue;
                    }
                    pc = 0x001e71a4;
                    continue;
                }
                0x001e71a4 => {
                    c.cycles += 5;
                    c.g[V1][0] = sx((c.g[FP][0] as u32) << 2);
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x6730));
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    c.g[A0][0] = c.lw(c.g[V1][0] as u32);
                    if c.g[A0][0] != 0 {
                        c.g[A2][0] = 0u64;
                    }
                    pc = 0x001e71b8;
                    continue;
                }
                0x001e71b8 => {
                    c.cycles += 4;
                    c.g[A1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x3ac));
                    c.g[V0][0] = 0xffffffffffffffff;
                    let t = c.g[A1][0] == c.g[V0][0];
                    c.g[A3][0] = 0x530000;
                    if t {
                        pc = 0x001e7230;
                        continue;
                    }
                    pc = 0x001e71c8;
                    continue;
                }
                0x001e71c8 => {
                    c.cycles += 5;
                    c.g[A0][0] = 0x2;
                    c.g[V0][0] = sx((c.g[A3][0] as u32).wrapping_add(0x5bc8));
                    c.g[V1][0] = c.lb((c.g[V0][0] as u32).wrapping_add(0x49));
                    let t = c.g[V1][0] != c.g[A0][0];
                    c.g[V0][0] = sx((c.g[S7][0] as u32).wrapping_sub(0x1));
                    if t {
                        pc = 0x001e7230;
                        continue;
                    }
                    pc = 0x001e71dc;
                    continue;
                }
                0x001e71dc => {
                    c.cycles += 3;
                    c.g[V0][0] = (c.g[V0][0] < 0x3u64) as u64;
                    let t = c.g[V0][0] != 0u64;
                    c.g[S1][0] = 0x1;
                    if t {
                        pc = 0x001e71fc;
                        continue;
                    }
                    pc = 0x001e71e8;
                    continue;
                }
                0x001e71e8 => {
                    c.cycles += 3;
                    c.g[V0][0] = 0x5;
                    let t = c.g[S7][0] == c.g[V0][0];
                    c.g[V0][0] = 0x6;
                    if t {
                        pc = 0x001e71fc;
                        continue;
                    }
                    pc = 0x001e71f4;
                    continue;
                }
                0x001e71f4 => {
                    c.cycles += 2;
                    let t = c.g[S7][0] != c.g[V0][0];

                    if t {
                        pc = 0x001e7230;
                        continue;
                    }
                    pc = 0x001e71fc;
                    continue;
                }
                0x001e71fc => {
                    c.cycles += 12;
                    c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x3ac));
                    c.g[V1][0] = 0x530000;
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x6730));
                    c.g[A1][0] = sx((c.g[FP][0] as u32) << 2);
                    c.g[A0][0] = sx((c.g[V0][0] as u32) << 2);
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(c.g[V1][0] as u32));
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(c.g[V1][0] as u32));
                    c.g[V0][0] = c.lw(c.g[A1][0] as u32);
                    c.g[V1][0] = c.lw(c.g[A0][0] as u32);
                    c.g[V0][0] = ((c.g[V0][0] as i64) < (c.g[V1][0] as i64)) as u64;

                    if c.g[V0][0] == 0u64 {
                        c.g[A2][0] = 0u64;
                        pc = 0x001e7230;
                        continue;
                    }
                    pc = 0x001e722c;
                    continue;
                }
                0x001e722c => {
                    c.cycles += 1;
                    c.g[S1][0] = 0u64;
                    pc = 0x001e7230;
                    continue;
                }
                0x001e7230 => {
                    c.cycles += 2;
                    let t = c.g[S3][0] == 0u64;
                    c.g[V1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x3a0));
                    if t {
                        pc = 0x001e7240;
                        continue;
                    }
                    pc = 0x001e7238;
                    continue;
                }
                0x001e7238 => {
                    c.cycles += 2;
                    c.g[A2][0] = 0u64;
                    c.g[S1][0] = 0u64;
                    pc = 0x001e7240;
                    continue;
                }
                0x001e7240 => {
                    c.cycles += 3;
                    c.g[V0][0] = 0x3;
                    let t = c.g[V1][0] == c.g[V0][0];
                    c.g[V0][0] = 0x5;
                    if t {
                        pc = 0x001e725c;
                        continue;
                    }
                    pc = 0x001e724c;
                    continue;
                }
                0x001e724c => {
                    c.cycles += 2;
                    let t = c.g[S7][0] == c.g[V0][0];
                    c.g[V0][0] = 0x6;
                    if t {
                        pc = 0x001e725c;
                        continue;
                    }
                    pc = 0x001e7254;
                    continue;
                }
                0x001e7254 => {
                    c.cycles += 2;
                    let t = c.g[S7][0] != c.g[V0][0];
                    c.g[V0][0] = 0x8;
                    if t {
                        pc = 0x001e7394;
                        continue;
                    }
                    pc = 0x001e725c;
                    continue;
                }
                0x001e725c => {
                    c.cycles += 2;
                    let t = c.g[A2][0] == 0u64;
                    c.g[V0][0] = 0x530000;
                    if t {
                        pc = 0x001e731c;
                        continue;
                    }
                    pc = 0x001e7264;
                    continue;
                }
                0x001e7264 => {
                    c.cycles += 6;
                    c.g[V1][0] = sx((c.g[FP][0] as u32) << 2);
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x6730));
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    c.g[V1][0] = c.lw(c.g[V1][0] as u32);
                    let t = c.g[V1][0] != 0u64;
                    c.g[V0][0] = 0x1;
                    if t {
                        pc = 0x001e7294;
                        continue;
                    }
                    pc = 0x001e727c;
                    continue;
                }
                0x001e727c => {
                    c.cycles += 6;
                    c.g[A2][0] = 0x4a0000;
                    c.g[A0][0] = c.g[S6][0];
                    c.g[RA][0] = sx(0x001e728c);
                    c.g[A1][0] = sx((c.g[A2][0] as u32).wrapping_add(0x2180));
                    call_ptr(c, 0x0039e948, 0x001e728c)?;
                    let t = true;
                    c.g[V1][0] = 0x530000;
                    if t {
                        pc = 0x001e72d0;
                        continue;
                    }
                    pc = 0x001e7294;
                    continue;
                }
                0x001e7294 => {
                    c.cycles += 2;
                    let t = c.g[V1][0] != c.g[V0][0];
                    c.g[V0][0] = 0x2;
                    if t {
                        pc = 0x001e72b4;
                        continue;
                    }
                    pc = 0x001e729c;
                    continue;
                }
                0x001e729c => {
                    c.cycles += 6;
                    c.g[A3][0] = 0x4a0000;
                    c.g[A0][0] = c.g[S6][0];
                    c.g[RA][0] = sx(0x001e72ac);
                    c.g[A1][0] = sx((c.g[A3][0] as u32).wrapping_add(0x2188));
                    call_ptr(c, 0x0039e948, 0x001e72ac)?;
                    let t = true;
                    c.g[V1][0] = 0x530000;
                    if t {
                        pc = 0x001e72d0;
                        continue;
                    }
                    pc = 0x001e72b4;
                    continue;
                }
                0x001e72b4 => {
                    c.cycles += 2;
                    let t = c.g[V1][0] != c.g[V0][0];
                    c.g[V1][0] = 0x530000;
                    if t {
                        pc = 0x001e72d0;
                        continue;
                    }
                    pc = 0x001e72bc;
                    continue;
                }
                0x001e72bc => {
                    c.cycles += 5;
                    c.g[V0][0] = 0x4a0000;
                    c.g[A0][0] = c.g[S6][0];
                    c.g[RA][0] = sx(0x001e72cc);
                    c.g[A1][0] = sx((c.g[V0][0] as u32).wrapping_add(0x2190));
                    call_ptr(c, 0x0039e948, 0x001e72cc)?;
                    c.g[V1][0] = 0x530000;
                    pc = 0x001e72d0;
                    continue;
                }
                0x001e72d0 => {
                    c.cycles += 4;
                    c.g[V0][0] = sx((c.g[V1][0] as u32).wrapping_add(0x5bc8));
                    c.g[V1][0] = c.lb((c.g[V0][0] as u32).wrapping_add(0x49));
                    let t = c.g[V1][0] != 0u64;
                    c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0xfb4));
                    if t {
                        pc = 0x001e731c;
                        continue;
                    }
                    pc = 0x001e72e0;
                    continue;
                }
                0x001e72e0 => {
                    c.cycles += 2;
                    let t = c.g[V0][0] == 0u64;

                    if t {
                        pc = 0x001e731c;
                        continue;
                    }
                    pc = 0x001e72e8;
                    continue;
                }
                0x001e72e8 => {
                    c.cycles += 13;
                    c.g[A1][0] = 0x4a0000;
                    c.g[RA][0] = sx(0x001e72f4);
                    c.g[A0][0] = sx((c.g[A1][0] as u32).wrapping_add(0x2180));
                    call_ptr(c, 0x00317670, 0x001e72f4)?;
                    c.g[A0][0] = c.lw((c.g[S6][0] as u32).wrapping_add(0x40));
                    c.g[RA][0] = sx(0x001e7300);
                    c.g[A1][0] = c.g[V0][0];
                    call_ptr(c, 0x0039d860, 0x001e7300)?;
                    c.g[A0][0] = 0x470000;
                    c.g[S0][0] = c.g[V0][0];
                    c.g[RA][0] = sx(0x001e7310);
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x1860));
                    call_ptr(c, 0x00317670, 0x001e7310)?;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x001e731c);
                    c.g[A1][0] = c.g[V0][0];
                    call_ptr(c, 0x00399730, 0x001e731c)?;
                    pc = 0x001e731c;
                    continue;
                }
                0x001e731c => {
                    c.cycles += 2;
                    let t = c.g[S1][0] == 0u64;
                    c.g[A2][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x3ac));
                    if t {
                        pc = 0x001e7390;
                        continue;
                    }
                    pc = 0x001e7324;
                    continue;
                }
                0x001e7324 => {
                    c.cycles += 7;
                    c.g[V0][0] = 0x530000;
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x6730));
                    c.g[V1][0] = sx((c.g[A2][0] as u32) << 2);
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    c.g[V1][0] = c.lw(c.g[V1][0] as u32);
                    let t = c.g[V1][0] != 0u64;
                    c.g[V0][0] = 0x1;
                    if t {
                        pc = 0x001e7358;
                        continue;
                    }
                    pc = 0x001e7340;
                    continue;
                }
                0x001e7340 => {
                    c.cycles += 6;
                    c.g[A3][0] = 0x4a0000;
                    c.g[A0][0] = c.g[S6][0];
                    c.g[RA][0] = sx(0x001e7350);
                    c.g[A1][0] = sx((c.g[A3][0] as u32).wrapping_add(0x2180));
                    call_ptr(c, 0x0039e948, 0x001e7350)?;
                    let t = true;
                    c.g[V0][0] = 0x8;
                    if t {
                        pc = 0x001e7394;
                        continue;
                    }
                    pc = 0x001e7358;
                    continue;
                }
                0x001e7358 => {
                    c.cycles += 2;
                    let t = c.g[V1][0] != c.g[V0][0];
                    c.g[V0][0] = 0x2;
                    if t {
                        pc = 0x001e7378;
                        continue;
                    }
                    pc = 0x001e7360;
                    continue;
                }
                0x001e7360 => {
                    c.cycles += 6;
                    c.g[V0][0] = 0x4a0000;
                    c.g[A0][0] = c.g[S6][0];
                    c.g[RA][0] = sx(0x001e7370);
                    c.g[A1][0] = sx((c.g[V0][0] as u32).wrapping_add(0x2188));
                    call_ptr(c, 0x0039e948, 0x001e7370)?;
                    let t = true;
                    c.g[V0][0] = 0x8;
                    if t {
                        pc = 0x001e7394;
                        continue;
                    }
                    pc = 0x001e7378;
                    continue;
                }
                0x001e7378 => {
                    c.cycles += 2;
                    let t = c.g[V1][0] != c.g[V0][0];
                    c.g[V0][0] = 0x8;
                    if t {
                        pc = 0x001e7394;
                        continue;
                    }
                    pc = 0x001e7380;
                    continue;
                }
                0x001e7380 => {
                    c.cycles += 4;
                    c.g[V1][0] = 0x4a0000;
                    c.g[A0][0] = c.g[S6][0];
                    c.g[RA][0] = sx(0x001e7390);
                    c.g[A1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x2190));
                    call_ptr(c, 0x0039e948, 0x001e7390)?;
                    pc = 0x001e7390;
                    continue;
                }
                0x001e7390 => {
                    c.cycles += 1;
                    c.g[V0][0] = 0x8;
                    pc = 0x001e7394;
                    continue;
                }
                0x001e7394 => {
                    c.cycles += 7;
                    c.g[V1][0] = 0x440000;
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x390), c.g[V0][0]);
                    c.g[S5][0] = sx((c.g[V1][0] as u32).wrapping_add(0x1d10));
                    c.g[S4][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x3b8));
                    c.g[S2][0] = 0u64;
                    c.g[S3][0] = c.g[SP][0];
                    c.g[S7][0] = 0x470000;
                    pc = 0x001e73b0;
                    continue;
                }
                0x001e73b0 => {
                    c.cycles += 13;
                    c.g[A0][0] = 0x470000;
                    c.g[A2][0] = c.g[S2][0];
                    c.g[A1][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x1b40));
                    c.g[RA][0] = sx(0x001e73c4);
                    c.g[A0][0] = c.g[S4][0];
                    call_ptr(c, 0x00417828, 0x001e73c4)?;
                    c.g[RA][0] = sx(0x001e73cc);
                    c.g[A0][0] = c.g[S4][0];
                    call_ptr(c, 0x00317670, 0x001e73cc)?;
                    c.g[A0][0] = c.lw((c.g[S6][0] as u32).wrapping_add(0x40));
                    c.g[RA][0] = sx(0x001e73d8);
                    c.g[A1][0] = c.g[V0][0];
                    call_ptr(c, 0x0039d860, 0x001e73d8)?;
                    c.g[S1][0] = c.g[V0][0];
                    let t = c.g[S1][0] == 0u64;
                    c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                    if t {
                        pc = 0x001e7514;
                        continue;
                    }
                    pc = 0x001e73e4;
                    continue;
                }
                0x001e73e4 => {
                    c.cycles += 7;
                    c.g[A1][0] = 0x7;
                    c.g[RA][0] = sx(0x001e73f0);
                    c.g[A0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x78));
                    call_ptr(c, 0x0014dd58, 0x001e73f0)?;
                    c.g[V1][0] = 0x530000;
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x4b30));
                    let t = c.g[V0][0] == 0u64;
                    c.g[V0][0] = ((c.g[S2][0] as i64) < 5i64) as u64;
                    if t {
                        pc = 0x001e7474;
                        continue;
                    }
                    pc = 0x001e7400;
                    continue;
                }
                0x001e7400 => {
                    c.cycles += 2;

                    if (c.g[S2][0] as i64) > 0 {
                        c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                        pc = 0x001e7440;
                        continue;
                    }
                    pc = 0x001e7408;
                    continue;
                }
                0x001e7408 => {
                    c.cycles += 14;
                    c.g[V1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x390));
                    c.g[S0][0] = sx((c.g[S2][0] as u32) << 2);
                    c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[V1][0] as u32));
                    c.g[V0][0] = c.lw(c.g[S0][0] as u32);
                    c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[S5][0] as u32));
                    c.g[RA][0] = sx(0x001e7428);
                    c.g[A0][0] = c.lw(c.g[V0][0] as u32);
                    call_ptr(c, 0x00317670, 0x001e7428)?;
                    c.g[A1][0] = c.g[V0][0];
                    c.g[RA][0] = sx(0x001e7434);
                    c.g[A0][0] = c.g[S1][0];
                    call_ptr(c, 0x003a1000, 0x001e7434)?;
                    c.g[V0][0] = c.lw(c.g[S0][0] as u32);
                    let t = true;
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x18), c.g[V0][0]);
                    if t {
                        pc = 0x001e7514;
                        continue;
                    }
                    pc = 0x001e7440;
                    continue;
                }
                0x001e7440 => {
                    c.cycles += 13;
                    c.g[A1][0] = 0u64;
                    c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x48));
                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x4c));
                    let t = c.g[V1][0] as u32;
                    c.g[RA][0] = sx(0x001e7454);
                    c.g[A0][0] = sx((c.g[S1][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    call_ptr(c, t, 0x001e7454)?;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    c.g[A1][0] = 0x1;
                    c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x40));
                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x44));
                    let t = c.g[V1][0] as u32;
                    c.g[RA][0] = sx(0x001e746c);
                    c.g[A0][0] = sx((c.g[S1][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    call_ptr(c, t, 0x001e746c)?;
                    let t = true;
                    c.g[S2][0] = sx((c.g[S2][0] as u32).wrapping_add(0x1));
                    if t {
                        pc = 0x001e7518;
                        continue;
                    }
                    pc = 0x001e7474;
                    continue;
                }
                0x001e7474 => {
                    c.cycles += 2;

                    if c.g[V0][0] == 0u64 {
                        c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                        pc = 0x001e74e8;
                        continue;
                    }
                    pc = 0x001e747c;
                    continue;
                }
                0x001e747c => {
                    c.cycles += 10;
                    c.g[V0][0] = c.lw(c.g[S3][0] as u32);
                    c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[S5][0] as u32));
                    c.g[RA][0] = sx(0x001e7490);
                    c.g[A0][0] = c.lw(c.g[V0][0] as u32);
                    call_ptr(c, 0x00317670, 0x001e7490)?;
                    c.g[A1][0] = c.g[V0][0];
                    c.g[RA][0] = sx(0x001e749c);
                    c.g[A0][0] = c.g[S1][0];
                    call_ptr(c, 0x003a1000, 0x001e749c)?;

                    if c.g[S2][0] != 0u64 {
                        c.g[V0][0] = c.lw(c.g[S3][0] as u32);
                        pc = 0x001e74e0;
                        continue;
                    }
                    pc = 0x001e74a4;
                    continue;
                }
                0x001e74a4 => {
                    c.cycles += 4;
                    c.g[V1][0] = c.lw(c.g[SP][0] as u32);
                    c.g[V0][0] = 0x1;

                    if c.g[V1][0] != c.g[V0][0] {
                        c.g[V0][0] = c.lw(c.g[S3][0] as u32);
                        pc = 0x001e74e0;
                        continue;
                    }
                    pc = 0x001e74b4;
                    continue;
                }
                0x001e74b4 => {
                    c.cycles += 5;
                    c.g[A1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x39c));
                    c.g[V0][0] = 0x3;
                    c.g[V1][0] = c.lw((c.g[A1][0] as u32).wrapping_add(0x70));

                    if c.g[V1][0] != c.g[V0][0] {
                        c.g[V0][0] = c.lw(c.g[S3][0] as u32);
                        pc = 0x001e74e0;
                        continue;
                    }
                    pc = 0x001e74c8;
                    continue;
                }
                0x001e74c8 => {
                    c.cycles += 6;
                    c.g[RA][0] = sx(0x001e74d0);
                    c.g[A0][0] = sx((c.g[S7][0] as u32).wrapping_sub(0x1b30));
                    call_ptr(c, 0x00317670, 0x001e74d0)?;
                    c.g[A1][0] = c.g[V0][0];
                    c.g[RA][0] = sx(0x001e74dc);
                    c.g[A0][0] = c.g[S1][0];
                    call_ptr(c, 0x003a1000, 0x001e74dc)?;
                    c.g[V0][0] = c.lw(c.g[S3][0] as u32);
                    pc = 0x001e74e0;
                    continue;
                }
                0x001e74e0 => {
                    c.cycles += 2;
                    let t = true;
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x18), c.g[V0][0]);
                    if t {
                        pc = 0x001e7514;
                        continue;
                    }
                    pc = 0x001e74e8;
                    continue;
                }
                0x001e74e8 => {
                    c.cycles += 11;
                    c.g[A1][0] = 0u64;
                    c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x48));
                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x4c));
                    let t = c.g[V1][0] as u32;
                    c.g[RA][0] = sx(0x001e74fc);
                    c.g[A0][0] = sx((c.g[S1][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    call_ptr(c, t, 0x001e74fc)?;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    c.g[A1][0] = 0x1;
                    c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x40));
                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x44));
                    let t = c.g[V1][0] as u32;
                    c.g[RA][0] = sx(0x001e7514);
                    c.g[A0][0] = sx((c.g[S1][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    call_ptr(c, t, 0x001e7514)?;
                    pc = 0x001e7514;
                    continue;
                }
                0x001e7514 => {
                    c.cycles += 1;
                    c.g[S2][0] = sx((c.g[S2][0] as u32).wrapping_add(0x1));
                    pc = 0x001e7518;
                    continue;
                }
                0x001e7518 => {
                    c.cycles += 3;
                    c.g[V0][0] = ((c.g[S2][0] as i64) < 5i64) as u64;
                    let t = c.g[V0][0] != 0u64;
                    c.g[S3][0] = sx((c.g[S3][0] as u32).wrapping_add(0x4));
                    if t {
                        if back_edge_unwinds(c, 0x001e73b0) {
                            return Ok(());
                        }
                        pc = 0x001e73b0;
                        continue;
                    }
                    pc = 0x001e7524;
                    continue;
                }
                0x001e7524 => {
                    c.cycles += 1;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x450));
                    pc = 0x001e7528;
                    continue;
                }
                0x001e7528 => {
                    c.cycles += 12;
                    c.g[V0][0] = 0u64;
                    c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x440));
                    c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x430));
                    c.lq(19, (c.g[SP][0] as u32).wrapping_add(0x420));
                    c.lq(20, (c.g[SP][0] as u32).wrapping_add(0x410));
                    c.lq(21, (c.g[SP][0] as u32).wrapping_add(0x400));
                    c.lq(22, (c.g[SP][0] as u32).wrapping_add(0x3f0));
                    c.lq(23, (c.g[SP][0] as u32).wrapping_add(0x3e0));
                    c.lq(30, (c.g[SP][0] as u32).wrapping_add(0x3d0));
                    c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x3c0));
                    let t = c.g[RA][0] as u32;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x460));
                    c.pc = t;
                    return Ok(());
                }
                _ => {
                    c.jump_out(pc, 0x001e6718, 0x001e7558);
                    return Ok(());
                }
            }
        }
    });
}






















// The four message posts below are structural ports: the generated labelled
// blocks are kept as they are (every `lq` restore and cycle charge sits on the
// path it does in the generated body), with the calls through `Callee` and the
// unwind checks through `?`. Each one's game-level meaning is in its doc
// comment; the block nesting is the generated one.


















/// `sw reg, addr` (the low word of a GPR).
pub(crate) fn oc969_sw_reg(c: &mut Cpu, addr: u32, reg: usize) {
    let v = c.g[reg][0];
    Addr(addr).sw(c, v);
}

/// `cOVState_HEAT_STANDINGS_onGainFocus` (0x001e64c8): the freestyle standings
/// overlay's focus hook. Runs the base focus handler, then pulses the rider's
/// heat rank (clamped to 6) and the run count as two text pulses, and plays
/// menu sound 0xe.
pub fn ovscreen_freestyle_standings_on_activate(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 60;
        let frame = Frame::open(c, 0x70);
        frame.save(c, S2, 0x40);
        frame.save(c, S0, 0x60);
        frame.save(c, S1, 0x50);
        frame.save(c, S3, 0x30);
        frame.save_ra(c, 0x20);
        c.g[S2][0] = c.g[A0][0];
        call_ptr(c, 0x0039_e4c0, 0x001e_64e8)?;
        c.g[V0][0] = Addr((c.g[GP][0] as u32).wrapping_sub(0x848)).lw(c);
        c.g[S0][0] = Addr((c.g[V0][0] as u32).wrapping_add(0xc0)).lw(c);
        call_ptr(c, 0x0014_dc80, 0x001e_64f4)?;
        c.g[A0][0] = c.g[V0][0];
        c.g[A1][0] = 0x1;
        call_ptr(c, 0x0014_dd58, 0x001e_6500)?;
        c.g[S3][0] = Addr(c.g[S0][0] as u32).lw(c);
        c.g[A1][0] = 0;
        c.g[A0][0] = c.g[V0][0];
        call_ptr(c, 0x0014_6e98, 0x001e_6510)?;
        c.g[V1][0] = 0x53_0000;
        c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
        c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x6730));
        c.g[A2][0] = 6;
        c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[V1][0] as u32));
        c.g[A1][0] = 0x47_0000;
        c.g[S0][0] = Addr(c.g[V0][0] as u32).lw(c);
        c.g[A0][0] = c.g[SP][0];
        c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x1be8));
        c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x1));
        c.g[V0][0] = ((c.g[S0][0] as i64) < 7) as u64;
        if c.g[V0][0] == 0 {
            c.g[S0][0] = c.g[A2][0];
        }
        c.g[A2][0] = c.g[S0][0];
        call_ptr(c, 0x0041_7828, 0x001e_6548)?;
        c.g[S1][0] = 0x47_0000;
        c.g[A1][0] = c.g[SP][0];
        c.g[S1][0] = sx((c.g[S1][0] as u32).wrapping_sub(0x1b18));
        c.g[A0][0] = c.g[S2][0];
        c.g[A2][0] = c.g[S1][0];
        call_ptr(c, 0x0020_a6f0, 0x001e_6560)?;
        c.g[A1][0] = 0x47_0000;
        c.g[A3][0] = c.g[S0][0];
        c.g[A0][0] = c.g[SP][0];
        c.g[A2][0] = c.g[S3][0];
        c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x1b00));
        call_ptr(c, 0x0041_7828, 0x001e_6578)?;
        c.g[A0][0] = c.g[S2][0];
        c.g[A2][0] = c.g[S1][0];
        c.g[A1][0] = c.g[SP][0];
        call_ptr(c, 0x0020_a6f0, 0x001e_6588)?;
        call_ptr(c, 0x0028_b180, 0x001e_6590)?;
        c.g[A0][0] = c.g[V0][0];
        c.g[A1][0] = 0xe;
        call_ptr(c, 0x0029_4f78, 0x001e_659c)?;
        frame.restore(c, S0, 0x60);
        frame.restore(c, S1, 0x50);
        frame.restore(c, S2, 0x40);
        frame.restore(c, S3, 0x30);
        frame.restore_ra(c, 0x20);
        frame.close(c);
        Ok(())
    })
}



















































































































































/// `void cOVState_ViewPopup_ShowNext(self)` (0x001e58e0): for the current popup message group, takes the next message in the group (or the first unread one of the inbox, marking it read) and shows it; otherwise calls the widget method at +0x8c of the owner (close/refresh).
#[allow(unused_assignments, unused_variables, unused_labels, unreachable_code)]
pub fn oc1600_view_popup_show_next(c: &mut Cpu) {
    guest(c, |c| {
        'b_1e5a04: {
            'b_1e59e4: {
                'b_1e59d4: {
                    'b_1e5984: {
                        c.cycles += 21;
                        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x40));
                        c.g[V1][0] = 0x18;
                        c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x20));
                        c.g[A1][0] = 0x4c0000;
                        c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x30));
                        c.g[S1][0] = c.g[A0][0];
                        c.sd((c.g[SP][0] as u32).wrapping_add(0x10), c.g[RA][0]);
                        c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x6c08));
                        c.g[A3][0] = 0x14;
                        c.g[A0][0] = 0x440000;
                        c.g[T0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x68));
                        c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x1630));
                        c.g[A2][0] = 0x4;
                        c.mult(0, 3, 8, 3);
                        c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[A1][0] as u32));
                        c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x4));
                        c.mult(0, 2, 2, 7);
                        c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                        c.g[V1][0] = c.lw(c.g[V0][0] as u32);
                        let t = c.g[V1][0] != c.g[A2][0];

                        if t {
                            break 'b_1e5984;
                        } else {
                            'b_1e5974: {
                                c.cycles += 6;
                                c.g[RA][0] = sx(0x001e593c);
                                c.g[A0][0] = c.g[T0][0];
                                Callee {
                                    addr: 0x001e34d8,
                                    f: ee::s04::MessageCenter_GetNextInGroup,
                                }
                                .call(c, 0x001e593c)?;
                                c.g[V1][0] = c.g[V0][0];
                                c.g[V0][0] = 0xffffffffffffffff;
                                if c.g[V1][0] != c.g[V0][0] {
                                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x6c));
                                    break 'b_1e5974;
                                } else {
                                    c.cycles += 10;
                                    c.g[A3][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x20));
                                    c.g[A1][0] = c.g[S1][0];
                                    c.g[A2][0] = 0x14;
                                    c.g[V0][0] = c.lw((c.g[A3][0] as u32).wrapping_add(0x8));
                                    c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x88));
                                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x8c));
                                    let t = c.g[V1][0] as u32;
                                    c.g[RA][0] = sx(0x001e596c);
                                    c.g[A0][0] =
                                        sx((c.g[A3][0] as u32).wrapping_add(c.g[A0][0] as u32));
                                    call_ptr(c, t, 0x001e596c)?;
                                    let t = true;
                                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x30));
                                    if t {
                                        break 'b_1e5a04;
                                    } else {
                                        break 'b_1e5974;
                                    }
                                }
                            }
                            c.cycles += 4;
                            c.g[A0][0] = c.g[S1][0];
                            c.sw((c.g[S1][0] as u32).wrapping_add(0x68), c.g[V1][0]);
                            let t = true;
                            c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x1));
                            if t {
                                break 'b_1e59d4;
                            } else {
                                break 'b_1e5984;
                            }
                        }
                    }
                    c.cycles += 4;
                    c.g[RA][0] = sx(0x001e598c);
                    Callee {
                        addr: 0x001e3408,
                        f: ee::s04::MessageCenter_GetUnreadCount,
                    }
                    .call(c, 0x001e598c)?;
                    if (c.g[V0][0] as i64) <= 0 {
                        c.g[A3][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x20));
                        break 'b_1e59e4;
                    } else {
                        c.cycles += 16;
                        c.g[RA][0] = sx(0x001e599c);
                        Callee {
                            addr: 0x001e39f8,
                            f: ee::s04::MessageCenter_GetInbox,
                        }
                        .call(c, 0x001e599c)?;
                        c.g[A0][0] = c.g[SP][0];
                        c.g[RA][0] = sx(0x001e59a8);
                        c.g[S0][0] = c.g[V0][0];
                        Callee {
                            addr: 0x001e3460,
                            f: ee::s04::MessageCenter_GetFirstUnread,
                        }
                        .call(c, 0x001e59a8)?;
                        c.sw((c.g[S1][0] as u32).wrapping_add(0x68), c.g[V0][0]);
                        c.g[V1][0] = 0x1;
                        c.g[A0][0] = c.lw(c.g[SP][0] as u32);
                        c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0xc8));
                        c.g[V1][0] = sx((c.g[V1][0] as u32) << ((c.g[A0][0] as u32) & 31));
                        c.g[V0][0] = c.g[V0][0] | c.g[V1][0];
                        c.g[RA][0] = sx(0x001e59c8);
                        c.sw((c.g[S0][0] as u32).wrapping_add(0xc8), c.g[V0][0]);
                        Callee {
                            addr: 0x001e33e8,
                            f: ee::s04::MessageCenter_GetMessageCount,
                        }
                        .call(c, 0x001e59c8)?;
                        c.g[V1][0] = c.lw(c.g[SP][0] as u32);
                        c.g[A0][0] = c.g[S1][0];
                        c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(c.g[V1][0] as u32));
                        break 'b_1e59d4;
                    }
                }
                c.cycles += 4;
                c.g[RA][0] = sx(0x001e59dc);
                c.sw((c.g[S1][0] as u32).wrapping_add(0x6c), c.g[V0][0]);
                Callee {
                    addr: 0x001e5428,
                    f: ee::s04::cOVState_ViewPopup_ShowMessage,
                }
                .call(c, 0x001e59dc)?;
                let t = true;
                c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x30));
                if t {
                    break 'b_1e5a04;
                } else {
                    break 'b_1e59e4;
                }
            }
            c.cycles += 8;
            c.g[A1][0] = c.g[S1][0];
            c.g[A2][0] = 0x14;
            c.g[V0][0] = c.lw((c.g[A3][0] as u32).wrapping_add(0x8));
            c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x88));
            c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x8c));
            let t = c.g[V1][0] as u32;
            c.g[RA][0] = sx(0x001e5a00);
            c.g[A0][0] = sx((c.g[A3][0] as u32).wrapping_add(c.g[A0][0] as u32));
            call_ptr(c, t, 0x001e5a00)?;
            c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x30));
            break 'b_1e5a04;
        }
        c.cycles += 4;
        c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x20));
        c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x10));
        let t = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x40));
        c.pc = t;
        return Ok(());
    });
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::difftest::check;
    use crate::difftest::fakes::machine;



    use crate::difftest::DATA;
    use crate::difftest::GAME_GP;

    pub(crate) use crate::game::main::gamemode::tests::SEEDS;

    use crate::difftest::fakes;

    use crate::difftest::fakes::FAKE;



    use crate::difftest::Rng;



























    pub(crate) use crate::game::fe::feasyncfile::tests::be_library_9 as be_library_8;

    pub(crate) use crate::game::fe::feasyncfile::tests::check_all;


    pub(crate) use crate::game::fe::feasyncfile::tests::env;

    pub(crate) use crate::game::fe::feasyncfile::tests::game_globals;


    pub(crate) use crate::game::fe::feasyncfile::tests::gpat;













    pub(crate) use crate::game::fe::feasyncfile::tests::w32;







    pub(crate) use crate::game::fe::feasyncfile::tests::RIDER;

    pub(crate) use crate::game::fe::feasyncfile::tests::RMAN;



















    pub(crate) use crate::game::main::ssxappdtor::tests::dtor_case;










    use ssx3_ee as ee;



    // -------------------------------------------------------- message center



    // ------------------------------------------------------------- screens





    #[test]
    fn ui_sound_base_dtor_matches() {
        dtor_case(ee::s04::f_001e1048__generated, ui_sound_base_dtor, 0x1e1048);
    }



    // ------------------------------------------------------- message center


    // ------------------------------------------------------ overlay screens





    /// The `cBXString` static-empty-string marker (the value the string dtor
    /// compares against before touching the heap).
    pub(crate) const EMPTY_STRING: u32 = 0x0048_dcd4;

    /// Scrambled registers, the fake hooks, a game-like `gp_2`, and the BELibrary
    /// singleton replaced by a zeroed dummy (so `cBE_getBE` takes its cheap
    /// path).
    pub(crate) fn setup(c: &mut Cpu, seed: u32, salt: u64) -> Rng {
        let r = machine(c, seed, salt, 0);
        c.bus.write32(GAME_GP.wrapping_sub(0x1f04), DATA + 0x1000);
        c.bus.write32(GAME_GP.wrapping_sub(0x1efc), 0);
        r
    }


    /// One test per reward-gallery destructor.
    macro_rules! dtor_test {
        ($tname:ident, $addr:expr, $gen:expr, $hand:expr) => {
            #[test]
            fn $tname() {
                check($gen, $hand, 100, &|c, seed| {
                    let _r = setup(c, seed, $addr);
                    c.g[A0][0] = DATA as u64;
                    c.g[A1][0] = 0;
                    c.bus.write32(DATA + 0x78, 0);
                    c.bus.write32(DATA + 0x8ec, 0xffff_ffff);
                });
            }
        };
    }


    dtor_test!(
        cfe_state_reward_gallery_dtor_matches,
        0x1dfa10,
        ssx3_ee::s04::f_001dfa10__generated,
        cfe_state_reward_gallery_dtor
    );

    dtor_test!(
        cfe_state_reward_gallery_posters_dtor_matches,
        0x1dfb28,
        ssx3_ee::s04::f_001dfb28__generated,
        cfe_state_reward_gallery_posters_dtor
    );

    dtor_test!(
        cfe_state_reward_gallery_trading_cards_dtor_matches,
        0x1dfbf8,
        ssx3_ee::s04::f_001dfbf8__generated,
        cfe_state_reward_gallery_trading_cards_dtor
    );

    dtor_test!(
        cfe_state_reward_gallery_concept_arts_dtor_matches,
        0x1dfcc8,
        ssx3_ee::s04::f_001dfcc8__generated,
        cfe_state_reward_gallery_concept_arts_dtor
    );

    dtor_test!(
        cfe_state_reward_gallery_videos_dtor_matches,
        0x1dfd98,
        ssx3_ee::s04::f_001dfd98__generated,
        cfe_state_reward_gallery_videos_dtor
    );

    dtor_test!(
        cfe_state_reward_gallery_toys_dtor_matches,
        0x1dfe68,
        ssx3_ee::s04::f_001dfe68__generated,
        cfe_state_reward_gallery_toys_dtor
    );

    dtor_test!(
        cfe_state_reward_gallery_cheat_chars_dtor_matches,
        0x1dff38,
        ssx3_ee::s04::f_001dff38__generated,
        cfe_state_reward_gallery_cheat_chars_dtor
    );





    // ------------------------------------------------------------------
    // Message center.






    pub(crate) fn wb(c: &mut Cpu, a: u32, v: u8) {
        c.bus.write8(a, v);
    }




    // -----------------------------------------------------------------------
    // Message center, interrupt table, tags.





    #[test]
    fn ov_screen_message_center_shutdown_matches() {
        check(
            ee::s04::f_001e3e30__generated,
            ov_screen_message_center_shutdown,
            SEEDS,
            &|c, seed| {
                machine(c, seed, 0x1e3e, 0);
                env(c);
                let this = DATA + 0x400;
                w32(c, this + 0x18, [0, 1, 2, 0x7fff_ffff][(seed % 4) as usize]);
                w32(c, gpat(-0x69c), 4);
                c.g[A0][0] = sx(this);
            },
        );
    }

    // ------------------------------------------------------------------
    // UI / lobby.



    // -------------------------------------------------- final standings init



    // --------------------------------------------------------- message center


    // -------------------------------------------------- FE state constructor.

    // ----------------------------------------------------------- Message centre.




    #[test]
    fn ov_screen_finish_ov_update_matches() {
        check_all(
            ee::s04::f_001e8098__generated,
            ov_screen_finish_ov_update,
            SEEDS,
            &|c, seed| {
                let mut r = machine(c, seed, 0x1e80, 3);
                game_globals(c);
                be_library_8(c, &mut r);
                c.bus.write32(GAME_GP - 0x578c, 0.05f32.to_bits());
                let this = DATA;
                c.g[A0][0] = this as u64;
                c.bus.write32(this + 0x9c, r.f32(4.0));
                c.bus.write32(this + 0xa0, (seed % 2) as u32);
                c.bus.write32(RIDER + 0x480, (seed % 3 == 0) as u32);
                c.bus.write32(RMAN + 0x48, DATA + 0x15_0000);
            },
        );
    }






    // ------------------------------------------------------ message center






    // ------------------------------------------------ MessageCenter_EmptyTrigger


    pub(crate) use crate::game::fe::uitemplatemap::tests::OC797_CTRL;
    pub(crate) use crate::game::fe::uitemplatemap::tests::OC797_MAGIC;
    pub(crate) use crate::game::sound::bankmanager::tests::OC782_CTRL;
    pub(crate) use crate::game::sound::bankmanager::tests::OC782_MAGIC;
    use std::sync::atomic::AtomicUsize;

    /// Gated fakes for the callees that have an override slot. `mode` 1: a
    /// call whose bit (`log index & 15`) is set in the mask word returns 0;
    /// mode 2: returns -1 (the fakes alone return non-zero pointers).
    macro_rules! oc782_fakes {
        ($(($fake:ident, $prev:ident, $slot:expr, $gen:expr, $addr:expr, $mode:expr)),* $(,)?) => {
            $(
                static $prev: AtomicUsize = AtomicUsize::new(0);
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(OC782_CTRL) != OC782_MAGIC {
                        return fakes::fall_back(c, &$prev, $gen);
                    }
                    let n = c.bus.read32(fakes::LOG_COUNT);
                    fakes::fake_call(c, $addr);
                    if $mode != 0
                        && c.pc >> 16 != 0xdead
                        && c.bus.read32(OC782_CTRL + 4) >> (n & 15) & 1 != 0
                    {
                        c.g[V0][0] = if $mode == 1 { 0 } else { !0u64 };
                    }
                }
            )*
            pub(crate) fn oc782_install_fakes() {
                use std::ptr::addr_of_mut;
                $( fakes::hook(addr_of_mut!($slot), $fake, &$prev); )*
            }
        };
    }

    oc782_fakes!(
        (
            oc782_fake_0014dc80,
            OC782_PREV_0014DC80,
            ee::s01::OVERRIDE_0014DC80,
            ee::s01::f_0014dc80__generated,
            0x0014_dc80,
            0
        ),
        (
            oc782_fake_0014dd58,
            OC782_PREV_0014DD58,
            ee::s01::OVERRIDE_0014DD58,
            ee::s01::f_0014dd58__generated,
            0x0014_dd58,
            0
        ),
        (
            oc782_fake_00152ba8,
            OC782_PREV_00152BA8,
            ee::s01::OVERRIDE_00152BA8,
            ee::s01::f_00152ba8__generated,
            0x0015_2ba8,
            0
        ),
        (
            oc782_fake_0014ad28,
            OC782_PREV_0014AD28,
            ee::s01::OVERRIDE_0014AD28,
            ee::s01::f_0014ad28__generated,
            0x0014_ad28,
            0
        ),
        (
            oc782_fake_0014bdb8,
            OC782_PREV_0014BDB8,
            ee::s01::OVERRIDE_0014BDB8,
            ee::s01::f_0014bdb8__generated,
            0x0014_bdb8,
            0
        ),
        (
            oc782_fake_0014d988,
            OC782_PREV_0014D988,
            ee::s01::OVERRIDE_0014D988,
            ee::s01::f_0014d988__generated,
            0x0014_d988,
            0
        ),
        (
            oc782_fake_0014d998,
            OC782_PREV_0014D998,
            ee::s01::OVERRIDE_0014D998,
            ee::s01::f_0014d998__generated,
            0x0014_d998,
            0
        ),
        (
            oc782_fake_0019cce8,
            OC782_PREV_0019CCE8,
            ee::s03::OVERRIDE_0019CCE8,
            ee::s03::f_0019cce8__generated,
            0x0019_cce8,
            2
        ),
        (
            oc782_fake_0019dc20,
            OC782_PREV_0019DC20,
            ee::s03::OVERRIDE_0019DC20,
            ee::s03::f_0019dc20__generated,
            0x0019_dc20,
            0
        ),
        (
            oc782_fake_0019cd38,
            OC782_PREV_0019CD38,
            ee::s03::OVERRIDE_0019CD38,
            ee::s03::f_0019cd38__generated,
            0x0019_cd38,
            0
        ),
        (
            oc782_fake_001d9308,
            OC782_PREV_001D9308,
            ee::s04::OVERRIDE_001D9308,
            ee::s04::f_001d9308__generated,
            0x001d_9308,
            0
        ),
        (
            oc782_fake_00227f80,
            OC782_PREV_00227F80,
            ee::s05::OVERRIDE_00227F80,
            ee::s05::f_00227f80__generated,
            0x0022_7f80,
            0
        ),
        (
            oc782_fake_0023c8f0,
            OC782_PREV_0023C8F0,
            ee::s06::OVERRIDE_0023C8F0,
            ee::s06::f_0023c8f0__generated,
            0x0023_c8f0,
            0
        ),
        (
            oc782_fake_0023caa0,
            OC782_PREV_0023CAA0,
            ee::s06::OVERRIDE_0023CAA0,
            ee::s06::f_0023caa0__generated,
            0x0023_caa0,
            0
        ),
        (
            oc782_fake_00241aa0,
            OC782_PREV_00241AA0,
            ee::s06::OVERRIDE_00241AA0,
            ee::s06::f_00241aa0__generated,
            0x0024_1aa0,
            0
        ),
        (
            oc782_fake_00241d40,
            OC782_PREV_00241D40,
            ee::s06::OVERRIDE_00241D40,
            ee::s06::f_00241d40__generated,
            0x0024_1d40,
            0
        ),
        (
            oc782_fake_002c2540,
            OC782_PREV_002C2540,
            ee::s08::OVERRIDE_002C2540,
            ee::s08::f_002c2540__generated,
            0x002c_2540,
            0
        ),
        (
            oc782_fake_002c26d0,
            OC782_PREV_002C26D0,
            ee::s08::OVERRIDE_002C26D0,
            ee::s08::f_002c26d0__generated,
            0x002c_26d0,
            0
        ),
        (
            oc782_fake_002b4070,
            OC782_PREV_002B4070,
            ee::s08::OVERRIDE_002B4070,
            ee::s08::f_002b4070__generated,
            0x002b_4070,
            0
        ),
        (
            oc782_fake_002b49e0,
            OC782_PREV_002B49E0,
            ee::s08::OVERRIDE_002B49E0,
            ee::s08::f_002b49e0__generated,
            0x002b_49e0,
            0
        ),
        (
            oc782_fake_002b4af0,
            OC782_PREV_002B4AF0,
            ee::s08::OVERRIDE_002B4AF0,
            ee::s08::f_002b4af0__generated,
            0x002b_4af0,
            0
        ),
        (
            oc782_fake_002ade88,
            OC782_PREV_002ADE88,
            ee::s08::OVERRIDE_002ADE88,
            ee::s08::f_002ade88__generated,
            0x002a_de88,
            0
        ),
        (
            oc782_fake_002e4578,
            OC782_PREV_002E4578,
            ee::s09::OVERRIDE_002E4578,
            ee::s09::f_002e4578__generated,
            0x002e_4578,
            0
        ),
        (
            oc782_fake_00317670,
            OC782_PREV_00317670,
            ee::s10::OVERRIDE_00317670,
            ee::s10::f_00317670__generated,
            0x0031_7670,
            0
        ),
        (
            oc782_fake_00317e30,
            OC782_PREV_00317E30,
            ee::s10::OVERRIDE_00317E30,
            ee::s10::f_00317e30__generated,
            0x0031_7e30,
            0
        ),
        (
            oc782_fake_00397140,
            OC782_PREV_00397140,
            ee::s13::OVERRIDE_00397140,
            ee::s13::f_00397140__generated,
            0x0039_7140,
            1
        ),
        (
            oc782_fake_0039d860,
            OC782_PREV_0039D860,
            ee::s13::OVERRIDE_0039D860,
            ee::s13::f_0039d860__generated,
            0x0039_d860,
            1
        ),
        (
            oc782_fake_0039fcc8,
            OC782_PREV_0039FCC8,
            ee::s13::OVERRIDE_0039FCC8,
            ee::s13::f_0039fcc8__generated,
            0x0039_fcc8,
            0
        ),
    );


    pub(crate) fn oc797_arm(c: &mut Cpu) {
        c.bus.write32(OC797_CTRL, OC797_MAGIC);
    }


    use crate::difftest::elf_image;

    use crate::difftest::fakes::machine_rt as machine_m2;
    use crate::difftest::fresh;
    use crate::difftest::run_generated;
    use crate::difftest::SP as TEST_SP;


    use std::ptr::addr_of_mut;














    pub(crate) const SEEDS_11: u32 = 240;

    /// Gate word of this module's gated fakes (its own word in the machine).
    pub(crate) const CTRL: u32 = DATA + 0x7e_0000;

    pub(crate) const MAGIC: u32 = 0x4f43_3948;

    /// Forced-result mailboxes: one word per fake address at `MAIL + (addr & 0xffc)`.
    pub(crate) const MAIL: u32 = DATA + 0x7f_0000;

    /// Fixture objects, clear of the fakes' pointers (`DATA..DATA+0x40000`)
    /// and of the call log (`DATA+0x100000`).
    pub(crate) const SELF: u32 = DATA + 0x50_0000;






    pub(crate) const DEF_VT: u32 = DATA + 0x50_3200;




    /// A zeroed buffer: the empty hash name the gp globals point at.
    pub(crate) const NAME: u32 = DATA + 0x51_0000;





    pub(crate) fn oc948_mail(addr: u32) -> u32 {
        MAIL + (addr & 0xffc)
    }


    /// The fake callee: logs the call, then returns the forced result of
    /// its mailbox unless it unwound.
    pub(crate) fn oc948_fake_call(c: &mut Cpu, addr: u32) {
        let ra = c.g[RA][0] as u32;
        let mail = c.bus.read32(oc948_mail(addr));
        fakes::fake_call(c, addr);
        if c.pc == ra && mail != 0 {
            c.g[V0][0] = (mail - 3) as u64;
        }
    }

    /// The miss hook of this module's machines (targets outside the table).
    pub(crate) fn oc948_miss(c: &mut Cpu, target: u32) {
        oc948_fake_call(c, target)
    }

    /// Gated fakes for the callees with override slots: with the gate off they
    /// run the body they replaced.
    macro_rules! oc948_fakes {
        ($(($fake:ident, $prev:ident, $slot:expr, $gen:expr, $addr:expr)),* $(,)?) => {
            $(
                static $prev: AtomicUsize = AtomicUsize::new(0);
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(CTRL) != MAGIC {
                        return fakes::fall_back(c, &$prev, $gen);
                    }
                    oc948_fake_call(c, $addr);
                }
            )*
            fn oc948_install() {
                use std::ptr::addr_of_mut;
                $( fakes::hook(addr_of_mut!($slot), $fake, &$prev); )*
            }
        };
    }

    oc948_fakes!(
        (
            oc948_fake_397cc0,
            OC948_PREV_397CC0,
            ee::s13::OVERRIDE_00397CC0,
            ee::s13::f_00397cc0__generated,
            0x0039_7cc0
        ),
        (
            oc948_fake_39c870,
            OC948_PREV_39C870,
            ee::s13::OVERRIDE_0039C870,
            ee::s13::f_0039c870__generated,
            0x0039_c870
        ),
        (
            oc948_fake_39d860,
            OC948_PREV_39D860,
            ee::s13::OVERRIDE_0039D860,
            ee::s13::f_0039d860__generated,
            0x0039_d860
        ),
        (
            oc948_fake_3a1000,
            OC948_PREV_3A1000,
            ee::s13::OVERRIDE_003A1000,
            ee::s13::f_003a1000__generated,
            0x003a_1000
        ),
        (
            oc948_fake_39e2a0,
            OC948_PREV_39E2A0,
            ee::s13::OVERRIDE_0039E2A0,
            ee::s13::f_0039e2a0__generated,
            0x0039_e2a0
        ),
        (
            oc948_fake_39e390,
            OC948_PREV_39E390,
            ee::s13::OVERRIDE_0039E390,
            ee::s13::f_0039e390__generated,
            0x0039_e390
        ),
        (
            oc948_fake_1a8500,
            OC948_PREV_1A8500,
            ee::s03::OVERRIDE_001A8500,
            ee::s03::f_001a8500__generated,
            0x001a_8500
        ),
        (
            oc948_fake_1926f0,
            OC948_PREV_1926F0,
            ee::s02::OVERRIDE_001926F0,
            ee::s02::f_001926f0__generated,
            0x0019_26f0
        ),
    );

    /// Scrambled machine with this module's fakes hooked and its gate open.
    pub(crate) fn oc948_machine(
        c: &mut Cpu,
        seed: u32,
        salt: u64,
        calls: u32,
    ) -> crate::difftest::Rng {
        oc948_install();
        let r = machine(c, seed, salt, calls);
        c.hooks.miss = oc948_miss;
        c.bus.write32(CTRL, MAGIC);
        // The data the callees read through gp: the hash names and the
        // default sound object (`gp+0x2968`, a vtable pointer).
        c.bus.write32(GAME_GP.wrapping_sub(0x1bb0), NAME);
        c.bus.write32(GAME_GP.wrapping_sub(0x1bac), NAME);
        c.bus.write32(GAME_GP + 0x2968, DEF_VT);
        r
    }









    #[test]
    fn cfe_state_chat_room_ctor_2_matches() {
        check(
            ee::s04::f_001df580__generated,
            cfe_state_chat_room_ctor_2,
            SEEDS_11,
            &|c, seed| {
                let _ = oc948_machine(c, seed, 0x001d_f580, 1);
                c.g[A0][0] = SELF as u64;
            },
        );
    }


































    /// Control word of this module's gated fakes (own gate, own magic).
    pub(crate) const OC955_CTRL: u32 = DATA + 0xe_8000;

    pub(crate) const OC955_MAGIC: u32 = 0x0955_f00d;

    /// What the `BENewPlayerInt_GetHumanRider` fake returns for argument 0 and 1.
    pub(crate) const OC955_HUMAN: u32 = OC955_CTRL + 0x20;

    /// What the two `UIEngine_CreateScreen` fake calls return.
    pub(crate) const OC955_SCREEN: u32 = OC955_CTRL + 0x28;

    /// The n-th `UIScreen_FindObject` call that finds nothing.
    pub(crate) const OC955_MISSING: u32 = OC955_CTRL + 0x30;

    /// Per-target call counters of the fakes.
    pub(crate) const OC955_COUNTS: u32 = OC955_CTRL + 0x400;

    pub(crate) const OC955_SELF: u32 = DATA + 0x1000;

    pub(crate) const OC955_WORLD: u32 = DATA + 0x2000;

    pub(crate) const OC955_SETUP: u32 = DATA + 0x3000;

    /// Found UI objects: two of them, `0x200` apart, sharing one vtable.
    pub(crate) const OC955_OBJ: u32 = DATA + 0x4000;

    pub(crate) const OC955_VT: u32 = DATA + 0x4800;

    pub(crate) const OC955_SCREEN_OBJ: u32 = DATA + 0x5000;

    pub(crate) const OC955_TARGETS: [u32; 19] = [
        0x0014_4bf0,
        0x0014_6e98,
        0x0014_dc80,
        0x0014_dd58,
        0x0014_eec8,
        0x0020_a380,
        0x0023_8590,
        0x002c_2540,
        0x002c_27c0,
        0x0031_7670,
        0x0039_7cc0,
        0x0039_c870,
        0x0039_d860,
        0x0039_e8b8,
        0x0039_e948,
        0x003a_0c50,
        0x003a_0e90,
        0x003a_1000,
        0x0041_7828,
    ];

    /// Logged fake with scripted results: the human rider ids, the created
    /// screens (or none) and the objects `UIScreen_FindObject` finds.
    pub(crate) fn oc955_fake(c: &mut Cpu, target: u32) {
        let ra = c.g[RA][0] as u32;
        let a1 = c.g[A1][0] as u32;
        let idx = OC955_TARGETS.iter().position(|&t| t == target).unwrap() as u32;
        let n = c.bus.read32(OC955_COUNTS + 4 * idx);
        c.bus.write32(OC955_COUNTS + 4 * idx, n + 1);
        fakes::fake(c, target, ra);
        if c.pc != ra {
            return;
        }
        match target {
            0x0014_6e98 => {
                let v = c.bus.read32(OC955_HUMAN + 4 * (a1 & 1));
                c.g[V0][0] = v as u64;
            }
            0x0039_7cc0 => {
                let v = c.bus.read32(OC955_SCREEN + 4 * n.min(1));
                c.g[V0][0] = v as u64;
            }
            0x0039_d860 => {
                let miss = c.bus.read32(OC955_MISSING);
                c.g[V0][0] = if n == miss {
                    0
                } else {
                    (OC955_OBJ + 0x200 * (n & 1)) as u64
                };
            }
            _ => {}
        }
    }

    macro_rules! oc955_gated {
        ($name:ident, $prev:ident, $addr:expr, $gen:path) => {
            static $prev: AtomicUsize = AtomicUsize::new(0);
            fn $name(c: &mut Cpu) {
                if c.bus.read32(OC955_CTRL) != OC955_MAGIC {
                    return fakes::fall_back(c, &$prev, $gen);
                }
                oc955_fake(c, $addr);
            }
        };
    }

    oc955_gated!(
        oc955_f_144bf0,
        OC955_P_144BF0,
        0x0014_4bf0,
        ee::s01::f_00144bf0__generated
    );

    oc955_gated!(
        oc955_f_146e98,
        OC955_P_146E98,
        0x0014_6e98,
        ee::s01::f_00146e98__generated
    );

    oc955_gated!(
        oc955_f_14dc80,
        OC955_P_14DC80,
        0x0014_dc80,
        ee::s01::f_0014dc80__generated
    );

    oc955_gated!(
        oc955_f_14dd58,
        OC955_P_14DD58,
        0x0014_dd58,
        ee::s01::f_0014dd58__generated
    );

    oc955_gated!(
        oc955_f_14eec8,
        OC955_P_14EEC8,
        0x0014_eec8,
        ee::s01::f_0014eec8__generated
    );

    oc955_gated!(
        oc955_f_20a380,
        OC955_P_20A380,
        0x0020_a380,
        ee::s05::f_0020a380__generated
    );

    oc955_gated!(
        oc955_f_238590,
        OC955_P_238590,
        0x0023_8590,
        ee::s06::f_00238590__generated
    );

    oc955_gated!(
        oc955_f_2c2540,
        OC955_P_2C2540,
        0x002c_2540,
        ee::s08::f_002c2540__generated
    );

    oc955_gated!(
        oc955_f_2c27c0,
        OC955_P_2C27C0,
        0x002c_27c0,
        ee::s08::f_002c27c0__generated
    );

    oc955_gated!(
        oc955_f_317670,
        OC955_P_317670,
        0x0031_7670,
        ee::s10::f_00317670__generated
    );

    oc955_gated!(
        oc955_f_397cc0,
        OC955_P_397CC0,
        0x0039_7cc0,
        ee::s13::f_00397cc0__generated
    );

    oc955_gated!(
        oc955_f_39c870,
        OC955_P_39C870,
        0x0039_c870,
        ee::s13::f_0039c870__generated
    );

    oc955_gated!(
        oc955_f_39d860,
        OC955_P_39D860,
        0x0039_d860,
        ee::s13::f_0039d860__generated
    );

    oc955_gated!(
        oc955_f_39e8b8,
        OC955_P_39E8B8,
        0x0039_e8b8,
        ee::s13::f_0039e8b8__generated
    );

    oc955_gated!(
        oc955_f_39e948,
        OC955_P_39E948,
        0x0039_e948,
        ee::s13::f_0039e948__generated
    );

    oc955_gated!(
        oc955_f_3a0c50,
        OC955_P_3A0C50,
        0x003a_0c50,
        ee::s13::f_003a0c50__generated
    );

    oc955_gated!(
        oc955_f_3a0e90,
        OC955_P_3A0E90,
        0x003a_0e90,
        ee::s13::f_003a0e90__generated
    );

    oc955_gated!(
        oc955_f_3a1000,
        OC955_P_3A1000,
        0x003a_1000,
        ee::s13::f_003a1000__generated
    );

    oc955_gated!(
        oc955_f_417828,
        OC955_P_417828,
        0x0041_7828,
        ee::s15::f_00417828__generated
    );

    pub(crate) fn oc955_install_fakes() {
        fakes::hook(
            addr_of_mut!(ee::s01::OVERRIDE_00144BF0),
            oc955_f_144bf0,
            &OC955_P_144BF0,
        );
        fakes::hook(
            addr_of_mut!(ee::s01::OVERRIDE_00146E98),
            oc955_f_146e98,
            &OC955_P_146E98,
        );
        fakes::hook(
            addr_of_mut!(ee::s01::OVERRIDE_0014DC80),
            oc955_f_14dc80,
            &OC955_P_14DC80,
        );
        fakes::hook(
            addr_of_mut!(ee::s01::OVERRIDE_0014DD58),
            oc955_f_14dd58,
            &OC955_P_14DD58,
        );
        fakes::hook(
            addr_of_mut!(ee::s01::OVERRIDE_0014EEC8),
            oc955_f_14eec8,
            &OC955_P_14EEC8,
        );
        fakes::hook(
            addr_of_mut!(ee::s05::OVERRIDE_0020A380),
            oc955_f_20a380,
            &OC955_P_20A380,
        );
        fakes::hook(
            addr_of_mut!(ee::s06::OVERRIDE_00238590),
            oc955_f_238590,
            &OC955_P_238590,
        );
        fakes::hook(
            addr_of_mut!(ee::s08::OVERRIDE_002C2540),
            oc955_f_2c2540,
            &OC955_P_2C2540,
        );
        fakes::hook(
            addr_of_mut!(ee::s08::OVERRIDE_002C27C0),
            oc955_f_2c27c0,
            &OC955_P_2C27C0,
        );
        fakes::hook(
            addr_of_mut!(ee::s10::OVERRIDE_00317670),
            oc955_f_317670,
            &OC955_P_317670,
        );
        fakes::hook(
            addr_of_mut!(ee::s13::OVERRIDE_00397CC0),
            oc955_f_397cc0,
            &OC955_P_397CC0,
        );
        fakes::hook(
            addr_of_mut!(ee::s13::OVERRIDE_0039C870),
            oc955_f_39c870,
            &OC955_P_39C870,
        );
        fakes::hook(
            addr_of_mut!(ee::s13::OVERRIDE_0039D860),
            oc955_f_39d860,
            &OC955_P_39D860,
        );
        fakes::hook(
            addr_of_mut!(ee::s13::OVERRIDE_0039E8B8),
            oc955_f_39e8b8,
            &OC955_P_39E8B8,
        );
        fakes::hook(
            addr_of_mut!(ee::s13::OVERRIDE_0039E948),
            oc955_f_39e948,
            &OC955_P_39E948,
        );
        fakes::hook(
            addr_of_mut!(ee::s13::OVERRIDE_003A0C50),
            oc955_f_3a0c50,
            &OC955_P_3A0C50,
        );
        fakes::hook(
            addr_of_mut!(ee::s13::OVERRIDE_003A0E90),
            oc955_f_3a0e90,
            &OC955_P_3A0E90,
        );
        fakes::hook(
            addr_of_mut!(ee::s13::OVERRIDE_003A1000),
            oc955_f_3a1000,
            &OC955_P_3A1000,
        );
        fakes::hook(
            addr_of_mut!(ee::s15::OVERRIDE_00417828),
            oc955_f_417828,
            &OC955_P_417828,
        );
    }

    pub(crate) fn oc955_w(c: &mut Cpu, addr: u32, v: u32) {
        c.bus.write32(addr, v);
    }

    /// The seed picks the standings screen's inputs: the race state (1 = race
    /// result, 2 = final), the event mode byte, the 2-player flag, the
    /// winner flag, the AI count, the standing tables, the two human riders,
    /// whether a screen is created, which object lookup fails.
    pub(crate) fn oc955_setup(c: &mut Cpu, seed: u32, calls: u32) {
        oc955_install_fakes();
        fakes::machine(c, seed, 0x1e5b80, calls);
        elf_image(c);
        let h = fakes::mix(seed as u64 * 0x9e37 + 5);
        let pick = |shift: u32, n: u32| ((h >> shift) as u32) % n;
        oc955_w(c, OC955_CTRL, OC955_MAGIC);
        c.pc = 0x001e_5b80;
        c.g[A0][0] = OC955_SELF as u64;
        oc955_w(c, OC955_SELF + 0x10, DATA + 0x6000);
        // world: setup pointer at +0xc0, localisation object at +0x8c.
        oc955_w(c, crate::difftest::GAME_GP.wrapping_sub(0x848), OC955_WORLD);
        oc955_w(c, OC955_WORLD + 0xc0, OC955_SETUP);
        oc955_w(c, OC955_WORLD + 0x8c, OC955_SCREEN_OBJ);
        oc955_w(c, OC955_SCREEN_OBJ + 4, OC955_OBJ);
        for i in 0..0x80u32 {
            let w = fakes::mix(h + i as u64) as u32;
            oc955_w(c, OC955_SETUP + 4 * i, w & 7);
        }
        oc955_w(c, OC955_SETUP, pick(0, 4));
        oc955_w(c, OC955_SETUP + 0x10, pick(4, 6));
        oc955_w(
            c,
            OC955_SETUP + 0x70,
            if pick(8, 2) == 0 { 3 } else { pick(9, 3) },
        );
        // the race globals (mode byte +0x48, flag +0x49; standing tables)
        c.bus.write8(0x0053_5bc8 + 0x48, pick(11, 4) as u8);
        c.bus.write8(0x0053_5bc8 + 0x49, pick(13, 3) as u8);
        for i in 0..8u32 {
            oc955_w(c, 0x0053_6708 + 4 * i, (i + pick(15, 8)) % 8);
            oc955_w(c, 0x0053_6730 + 4 * i, pick(18 + i, 7));
            oc955_w(c, 0x0053_66d0 + 4 * i, pick(30 + i, 2));
        }
        oc955_w(c, OC955_HUMAN, pick(20, 3));
        oc955_w(c, OC955_HUMAN + 4, pick(22, 3));
        let none = pick(24, 5) == 0;
        oc955_w(c, OC955_SCREEN, if none { 0 } else { OC955_SCREEN_OBJ });
        oc955_w(
            c,
            OC955_SCREEN + 4,
            if pick(26, 5) == 0 {
                0
            } else {
                OC955_SCREEN_OBJ
            },
        );
        oc955_w(
            c,
            OC955_MISSING,
            if pick(28, 4) == 0 {
                pick(33, 40)
            } else {
                0x7fff_ffff
            },
        );
        // objects: [+4] self, [+8] vtable; vtable methods are machine fakes.
        for i in 0..2u32 {
            let o = OC955_OBJ + 0x200 * i;
            oc955_w(c, o + 4, OC955_OBJ);
            oc955_w(c, o + 8, OC955_VT);
        }
        for (k, off) in [0x24u32, 0x44, 0x4c].into_iter().enumerate() {
            oc955_w(c, OC955_VT + off, FAKE + 0x10 * (k as u32 + 1));
        }
        c.bus.write16(OC955_OBJ + 0x20, 0);
    }

    /// `OVScreenFreestyleStandings_Init(self)`: builds the standings screen:
    /// two screens, the title from the event mode, the result rows (names,
    /// points, bonus, totals), the position marker, the hint buttons.
    #[test]
    fn ov_screen_freestyle_standings_init_matches() {
        check(
            ee::s04::f_001e5b80__generated,
            f_001e5b80,
            600,
            &|c, seed| oc955_setup(c, seed, 150),
        );
    }

    /// The fixture reaches many distinct paths of the generated body.
    #[test]
    fn ov_screen_freestyle_standings_init_paths() {
        let mut seen = std::collections::BTreeSet::new();
        for seed in 0..600 {
            let mut c = fresh();
            oc955_setup(&mut c, seed, 0);
            let before = c.cycles;
            ee::s04::f_001e5b80__generated(&mut c);
            seen.insert(c.cycles - before);
        }
        assert!(seen.len() >= 40, "paths {} {seen:?}", seen.len());
    }

    /// Gate word of this module's callee fakes (machine RAM, never
    /// `DATA+0x100000`), and the mailbox of the results they force.
    pub(crate) const OC956_CTRL: u32 = DATA + 0x0020_0000;

    pub(crate) const OC956_MAGIC: u32 = 0x0956_c0de;

    pub(crate) const OC956_BOX: u32 = DATA + 0x0020_0100;

    pub(crate) const OC956_BOX_SCREEN: u32 = 0;

    pub(crate) const OC956_BOX_FIRST_OBJ: u32 = 1;

    pub(crate) const OC956_BOX_OBJ: u32 = 2;

    pub(crate) const OC956_BOX_IF8: u32 = 3;

    pub(crate) const OC956_BOX_IFD: u32 = 4;

    pub(crate) const OC956_BOX_PLAYER: u32 = 5;

    pub(crate) const OC956_BOX_OBJ_CALLS: u32 = 6;

    // Fixture layout (inside DATA..DATA+0xfffff, above the fakes' pointers).
    pub(crate) const OC956_SELF: u32 = DATA + 0x8_0000;

    pub(crate) const OC956_SCREEN: u32 = DATA + 0x8_0200;

    pub(crate) const OC956_OBJ: u32 = DATA + 0x8_0300;

    pub(crate) const OC956_OBJ_VT: u32 = DATA + 0x8_0400;

    pub(crate) const OC956_IF8: u32 = DATA + 0x8_0500;

    pub(crate) const OC956_IFD: u32 = DATA + 0x8_0600;

    pub(crate) const OC956_WORLD: u32 = DATA + 0x8_0700;

    pub(crate) const OC956_GAME: u32 = DATA + 0x8_0800;

    pub(crate) const OC956_RIDERS: u32 = DATA + 0x8_0900;

    pub(crate) const OC956_MODE: u32 = DATA + 0x8_0b00;

    pub(crate) const OC956_LOC: u32 = DATA + 0x8_0c00;

    pub(crate) const OC956_LOC_VT: u32 = DATA + 0x8_0d00;

    pub(crate) const OC956_RIDER: u32 = DATA + 0x8_1000;

    pub(crate) const OC956_G_EVENT: u32 = 0x0053_5bc8;

    pub(crate) const OC956_G_SLOTS: u32 = 0x0053_6730;

    pub(crate) const OC956_G_SCORES: u32 = 0x0053_6640;

    /// A fake call that forces the results the body dereferences: the screen
    /// (397cc0), the object lookups (39d860: the first may be null, the rest
    /// are the shared object), interfaces 8 and 0xd (14dd58) and the player
    /// (146e98). Everything else returns the fake's hash pointer.
    pub(crate) fn oc956_fake_call(c: &mut Cpu, target: u32) {
        let ret = c.g[RA][0] as u32;
        let a1 = c.g[A1][0] as u32;
        fakes::fake_call(c, target);
        if c.pc != ret {
            return;
        }
        let slot = |k: u32| OC956_BOX + 4 * k;
        let v = match target {
            0x0039_7cc0 => Some(c.bus.read32(slot(OC956_BOX_SCREEN))),
            0x0039_d860 => {
                let n = c.bus.read32(slot(OC956_BOX_OBJ_CALLS));
                c.bus.write32(slot(OC956_BOX_OBJ_CALLS), n + 1);
                let k = if n == 0 {
                    OC956_BOX_FIRST_OBJ
                } else {
                    OC956_BOX_OBJ
                };
                Some(c.bus.read32(slot(k)))
            }
            0x0014_dd58 if a1 == 8 => Some(c.bus.read32(slot(OC956_BOX_IF8))),
            0x0014_dd58 if a1 == 0xd => Some(c.bus.read32(slot(OC956_BOX_IFD))),
            0x0014_6e98 => Some(c.bus.read32(slot(OC956_BOX_PLAYER))),
            _ => None,
        };
        if let Some(v) = v {
            c.g[V0][0] = v as u64;
        }
    }

    pub(crate) fn oc956_fake_317670(c: &mut Cpu) {
        if c.bus.read32(OC956_CTRL) != OC956_MAGIC {
            return fakes::fall_back(
                c,
                fakes::prev_cell(oc956_fake_317670),
                ee::s10::f_00317670__generated,
            );
        }
        oc956_fake_call(c, 0x0031_7670);
    }

    pub(crate) fn oc956_fake_397cc0(c: &mut Cpu) {
        if c.bus.read32(OC956_CTRL) != OC956_MAGIC {
            return fakes::fall_back(
                c,
                fakes::prev_cell(oc956_fake_397cc0),
                ee::s13::f_00397cc0__generated,
            );
        }
        oc956_fake_call(c, 0x0039_7cc0);
    }

    pub(crate) fn oc956_fake_39c870(c: &mut Cpu) {
        if c.bus.read32(OC956_CTRL) != OC956_MAGIC {
            return fakes::fall_back(
                c,
                fakes::prev_cell(oc956_fake_39c870),
                ee::s13::f_0039c870__generated,
            );
        }
        oc956_fake_call(c, 0x0039_c870);
    }

    pub(crate) fn oc956_fake_20a380(c: &mut Cpu) {
        if c.bus.read32(OC956_CTRL) != OC956_MAGIC {
            return fakes::fall_back(
                c,
                fakes::prev_cell(oc956_fake_20a380),
                ee::s05::f_0020a380__generated,
            );
        }
        oc956_fake_call(c, 0x0020_a380);
    }

    pub(crate) fn oc956_fake_39d860(c: &mut Cpu) {
        if c.bus.read32(OC956_CTRL) != OC956_MAGIC {
            return fakes::fall_back(
                c,
                fakes::prev_cell(oc956_fake_39d860),
                ee::s13::f_0039d860__generated,
            );
        }
        oc956_fake_call(c, 0x0039_d860);
    }

    pub(crate) fn oc956_fake_14dc80(c: &mut Cpu) {
        if c.bus.read32(OC956_CTRL) != OC956_MAGIC {
            return fakes::fall_back(
                c,
                fakes::prev_cell(oc956_fake_14dc80),
                ee::s01::f_0014dc80__generated,
            );
        }
        oc956_fake_call(c, 0x0014_dc80);
    }

    pub(crate) fn oc956_fake_14dd58(c: &mut Cpu) {
        if c.bus.read32(OC956_CTRL) != OC956_MAGIC {
            return fakes::fall_back(
                c,
                fakes::prev_cell(oc956_fake_14dd58),
                ee::s01::f_0014dd58__generated,
            );
        }
        oc956_fake_call(c, 0x0014_dd58);
    }

    pub(crate) fn oc956_fake_39e8b8(c: &mut Cpu) {
        if c.bus.read32(OC956_CTRL) != OC956_MAGIC {
            return fakes::fall_back(
                c,
                fakes::prev_cell(oc956_fake_39e8b8),
                ee::s13::f_0039e8b8__generated,
            );
        }
        oc956_fake_call(c, 0x0039_e8b8);
    }

    pub(crate) fn oc956_fake_39e948(c: &mut Cpu) {
        if c.bus.read32(OC956_CTRL) != OC956_MAGIC {
            return fakes::fall_back(
                c,
                fakes::prev_cell(oc956_fake_39e948),
                ee::s13::f_0039e948__generated,
            );
        }
        oc956_fake_call(c, 0x0039_e948);
    }

    pub(crate) fn oc956_fake_146e98(c: &mut Cpu) {
        if c.bus.read32(OC956_CTRL) != OC956_MAGIC {
            return fakes::fall_back(
                c,
                fakes::prev_cell(oc956_fake_146e98),
                ee::s01::f_00146e98__generated,
            );
        }
        oc956_fake_call(c, 0x0014_6e98);
    }

    pub(crate) fn oc956_fake_417828(c: &mut Cpu) {
        if c.bus.read32(OC956_CTRL) != OC956_MAGIC {
            return fakes::fall_back(
                c,
                fakes::prev_cell(oc956_fake_417828),
                ee::s15::f_00417828__generated,
            );
        }
        oc956_fake_call(c, 0x0041_7828);
    }

    pub(crate) fn oc956_fake_2c2508(c: &mut Cpu) {
        if c.bus.read32(OC956_CTRL) != OC956_MAGIC {
            return fakes::fall_back(
                c,
                fakes::prev_cell(oc956_fake_2c2508),
                ee::s08::f_002c2508__generated,
            );
        }
        oc956_fake_call(c, 0x002c_2508);
    }

    pub(crate) fn oc956_fake_2c26d0(c: &mut Cpu) {
        if c.bus.read32(OC956_CTRL) != OC956_MAGIC {
            return fakes::fall_back(
                c,
                fakes::prev_cell(oc956_fake_2c26d0),
                ee::s08::f_002c26d0__generated,
            );
        }
        oc956_fake_call(c, 0x002c_26d0);
    }

    pub(crate) fn oc956_fake_3a0e90(c: &mut Cpu) {
        if c.bus.read32(OC956_CTRL) != OC956_MAGIC {
            return fakes::fall_back(
                c,
                fakes::prev_cell(oc956_fake_3a0e90),
                ee::s13::f_003a0e90__generated,
            );
        }
        oc956_fake_call(c, 0x003a_0e90);
    }

    pub(crate) fn oc956_fake_294f78(c: &mut Cpu) {
        if c.bus.read32(OC956_CTRL) != OC956_MAGIC {
            return fakes::fall_back(
                c,
                fakes::prev_cell(oc956_fake_294f78),
                ee::s08::f_00294f78__generated,
            );
        }
        oc956_fake_call(c, 0x0029_4f78);
    }

    pub(crate) fn oc956_fake_28b180(c: &mut Cpu) {
        if c.bus.read32(OC956_CTRL) != OC956_MAGIC {
            return fakes::fall_back(
                c,
                fakes::prev_cell(oc956_fake_28b180),
                ee::s07::f_0028b180__generated,
            );
        }
        oc956_fake_call(c, 0x0028_b180);
    }

    pub(crate) fn oc956_install() {
        fakes::hook(
            std::ptr::addr_of_mut!(ee::s10::OVERRIDE_00317670),
            oc956_fake_317670,
            fakes::prev_cell(oc956_fake_317670),
        );
        fakes::hook(
            std::ptr::addr_of_mut!(ee::s13::OVERRIDE_00397CC0),
            oc956_fake_397cc0,
            fakes::prev_cell(oc956_fake_397cc0),
        );
        fakes::hook(
            std::ptr::addr_of_mut!(ee::s13::OVERRIDE_0039C870),
            oc956_fake_39c870,
            fakes::prev_cell(oc956_fake_39c870),
        );
        fakes::hook(
            std::ptr::addr_of_mut!(ee::s05::OVERRIDE_0020A380),
            oc956_fake_20a380,
            fakes::prev_cell(oc956_fake_20a380),
        );
        fakes::hook(
            std::ptr::addr_of_mut!(ee::s13::OVERRIDE_0039D860),
            oc956_fake_39d860,
            fakes::prev_cell(oc956_fake_39d860),
        );
        fakes::hook(
            std::ptr::addr_of_mut!(ee::s01::OVERRIDE_0014DC80),
            oc956_fake_14dc80,
            fakes::prev_cell(oc956_fake_14dc80),
        );
        fakes::hook(
            std::ptr::addr_of_mut!(ee::s01::OVERRIDE_0014DD58),
            oc956_fake_14dd58,
            fakes::prev_cell(oc956_fake_14dd58),
        );
        fakes::hook(
            std::ptr::addr_of_mut!(ee::s13::OVERRIDE_0039E8B8),
            oc956_fake_39e8b8,
            fakes::prev_cell(oc956_fake_39e8b8),
        );
        fakes::hook(
            std::ptr::addr_of_mut!(ee::s13::OVERRIDE_0039E948),
            oc956_fake_39e948,
            fakes::prev_cell(oc956_fake_39e948),
        );
        fakes::hook(
            std::ptr::addr_of_mut!(ee::s01::OVERRIDE_00146E98),
            oc956_fake_146e98,
            fakes::prev_cell(oc956_fake_146e98),
        );
        fakes::hook(
            std::ptr::addr_of_mut!(ee::s15::OVERRIDE_00417828),
            oc956_fake_417828,
            fakes::prev_cell(oc956_fake_417828),
        );
        fakes::hook(
            std::ptr::addr_of_mut!(ee::s08::OVERRIDE_002C2508),
            oc956_fake_2c2508,
            fakes::prev_cell(oc956_fake_2c2508),
        );
        fakes::hook(
            std::ptr::addr_of_mut!(ee::s08::OVERRIDE_002C26D0),
            oc956_fake_2c26d0,
            fakes::prev_cell(oc956_fake_2c26d0),
        );
        fakes::hook(
            std::ptr::addr_of_mut!(ee::s13::OVERRIDE_003A0E90),
            oc956_fake_3a0e90,
            fakes::prev_cell(oc956_fake_3a0e90),
        );
        fakes::hook(
            std::ptr::addr_of_mut!(ee::s08::OVERRIDE_00294F78),
            oc956_fake_294f78,
            fakes::prev_cell(oc956_fake_294f78),
        );
        fakes::hook(
            std::ptr::addr_of_mut!(ee::s07::OVERRIDE_0028B180),
            oc956_fake_28b180,
            fakes::prev_cell(oc956_fake_28b180),
        );
    }

    pub(crate) fn oc956_w(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    /// The overlay state with random mode, event bytes, interface values,
    /// player slot and score tables; `seed` also picks null first object /
    /// null screen cases. `calls` bounds the call index at which a fake unwinds.
    pub(crate) fn oc956_fix(c: &mut Cpu, seed: u32, calls: u32) {
        oc956_install();
        let mut r: Rng = fakes::machine(c, seed, 0x956, calls);
        oc956_w(c, OC956_CTRL, OC956_MAGIC);
        c.g[A0][0] = OC956_SELF as u64;

        // The world (gp-0x848): game mode, localisation, riders.
        oc956_w(c, GAME_GP.wrapping_sub(0x848), OC956_WORLD);
        oc956_w(c, OC956_WORLD + 0xc0, OC956_MODE);
        oc956_w(c, OC956_WORLD + 0x8c, OC956_LOC);
        oc956_w(c, OC956_WORLD + 0x84, OC956_GAME);
        oc956_w(c, OC956_GAME + 0xc, OC956_RIDERS);
        let mode = r.next_u32() % 5;
        oc956_w(c, OC956_MODE, mode);
        let m70 = if r.next_u32() & 1 != 0 {
            3
        } else {
            r.next_u32() % 5
        };
        oc956_w(c, OC956_MODE + 0x70, m70);
        oc956_w(c, OC956_LOC + 4, OC956_LOC_VT);
        c.bus.write16(OC956_LOC_VT + 0x20, 0);
        oc956_w(c, OC956_LOC_VT + 0x24, FAKE + 0x50);
        for i in 0..8u32 {
            let rider = OC956_RIDER + 0x600 * i;
            oc956_w(c, OC956_RIDERS + 4 * i + 0x28, rider);
            let flag = if r.next_u32() % 3 == 0 {
                0
            } else {
                r.next_u32() | 1
            };
            oc956_w(c, rider + 0x480, flag);
        }

        // Event bytes and the per-player tables.
        let ev48 = if r.next_u32() % 3 == 0 {
            6
        } else {
            r.next_u32() % 6
        };
        let b49 = if r.next_u32() % 3 == 0 {
            2
        } else {
            r.next_u32() % 4
        };
        let b4a = [4u8, 5, 9, 10, 11, 0, 3, 5][(r.next_u32() % 8) as usize];
        c.bus.write8(OC956_G_EVENT + 0x48, ev48 as u8);
        c.bus.write8(OC956_G_EVENT + 0x49, b49 as u8);
        c.bus.write8(OC956_G_EVENT + 0x4a, b4a);
        for i in 0..8u32 {
            let slot = r.next_u32() % 9;
            oc956_w(c, OC956_G_SLOTS + 4 * i, slot);
            let score = r.next_u32();
            oc956_w(c, OC956_G_SCORES + 4 * i, score);
        }

        // Interfaces 8 (two ints, either may be negative) and 0xd (+0x14: 0..4).
        let neg = |r: &mut Rng| {
            if r.next_u32() & 1 != 0 {
                r.next_u32() | 0x8000_0000
            } else {
                r.next_u32() & 0x7fff_ffff
            }
        };
        let (n18, n1c) = (neg(&mut r), neg(&mut r));
        oc956_w(c, OC956_IF8 + 0x18, n18);
        oc956_w(c, OC956_IF8 + 0x1c, n1c);
        oc956_w(c, OC956_IFD + 0x14, r.next_u32() % 5);

        // The screen and its objects (one vtable slot +0x4c, delta +0x48).
        oc956_w(c, OC956_OBJ + 8, OC956_OBJ_VT);
        c.bus.write16(OC956_OBJ_VT + 0x48, 0);
        oc956_w(c, OC956_OBJ_VT + 0x4c, FAKE + 0x40);
        oc956_w(c, OC956_OBJ + 0x90, r.next_u32() & 0xf0);

        // Forced results.
        let box_ = |k: u32| OC956_BOX + 4 * k;
        oc956_w(
            c,
            box_(OC956_BOX_SCREEN),
            if seed % 7 == 0 { 0 } else { OC956_SCREEN },
        );
        oc956_w(
            c,
            box_(OC956_BOX_FIRST_OBJ),
            if seed % 6 == 0 { 0 } else { OC956_OBJ },
        );
        oc956_w(c, box_(OC956_BOX_OBJ), OC956_OBJ);
        oc956_w(c, box_(OC956_BOX_IF8), OC956_IF8);
        oc956_w(c, box_(OC956_BOX_IFD), OC956_IFD);
        let player = r.next_u32() % 8;
        oc956_w(c, box_(OC956_BOX_PLAYER), player);
    }

    /// The finish overlay's init matches the generated body: every mode and
    /// event byte combination, the rank markers, and unwinds inside the calls.
    #[test]
    fn ov_screen_finish_ov2_init_matches() {
        fakes::covered(
            ee::s04::f_001e8200__generated,
            ov_screen_finish_ov2_init,
            200,
            &|c, seed| oc956_fix(c, seed, 70),
        );
    }

    /// The fixture reaches many distinct paths (total cycle costs of the
    /// generated body over the seeds, no unwinds).
    #[test]
    fn ov_screen_finish_ov2_init_paths() {
        let mut seen = std::collections::BTreeSet::new();
        for seed in 0..400u32 {
            let mut c = fresh();
            oc956_fix(&mut c, seed, 0);
            let before = c.cycles;
            run_generated(&mut c, ee::s04::f_001e8200__generated);
            seen.insert(c.cycles - before);
        }
        assert!(seen.len() >= 20, "only {} paths: {seen:?}", seen.len());
    }




    /// The fixture's control words: the gate of the fakes, the answer of the
    /// flag query, and the BE progress counter chain the peak flag reads.
    pub(crate) const OC958_CTRL: u32 = DATA + 0x28_0000;

    pub(crate) const OC958_GATE: u32 = OC958_CTRL;

    pub(crate) const OC958_FLAG: u32 = OC958_CTRL + 0x10;

    pub(crate) const OC958_MAGIC: u32 = 0x4f43_3938;

    pub(crate) const OC958_WORLD: u32 = DATA + 0x1000;

    pub(crate) const OC958_BE: u32 = DATA + 0x1100;

    pub(crate) const OC958_COUNTER_PTR: u32 = DATA + 0x1200;

    /// The fake callee: logs like the plain fake; `MessageCenter_IsFlagSet`
    /// answers with the fixture's flag word, `StrHash` with its argument.
    pub(crate) fn oc958_hook(c: &mut Cpu, target: u32) {
        let a0 = c.g[A0][0];
        let ra = c.g[RA][0] as u32;
        let flag = c.bus.read32(OC958_FLAG);
        fakes::fake_call(c, target);
        if c.pc != ra {
            return;
        }
        match target {
            0x001e_3a30 => c.g[V0][0] = flag as u64,
            0x0031_7670 => c.g[V0][0] = a0,
            _ => {}
        }
    }

    macro_rules! oc958_fakes {
        ($(($fake:ident, $prev:ident, $slot:expr, $gen:expr, $addr:expr)),* $(,)?) => {
            $(
                static $prev: AtomicUsize = AtomicUsize::new(0);
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(OC958_GATE) != OC958_MAGIC {
                        return fakes::fall_back(c, &$prev, $gen);
                    }
                    oc958_hook(c, $addr);
                }
            )*
            pub(crate) fn oc958_install_fakes() {
                $( fakes::hook(addr_of_mut!($slot), $fake, &$prev); )*
            }
        };
    }

    oc958_fakes!(
        (
            oc958_fk_1e3a30,
            OC958_PREV_1E3A30,
            ee::s04::OVERRIDE_001E3A30,
            ee::s04::f_001e3a30__generated,
            0x001e_3a30
        ),
        (
            oc958_fk_1e3a78,
            OC958_PREV_1E3A78,
            ee::s04::OVERRIDE_001E3A78,
            ee::s04::f_001e3a78__generated,
            0x001e_3a78
        ),
        (
            oc958_fk_317670,
            OC958_PREV_317670,
            ee::s10::OVERRIDE_00317670,
            ee::s10::f_00317670__generated,
            0x0031_7670
        ),
    );

    /// Distinct cycle totals of the generated body over `seeds` fixtures (no
    /// unwinds): at least `min` paths must be taken.
    pub(crate) fn oc958_paths(
        generated: fn(&mut Cpu),
        seeds: u32,
        min: usize,
        setup: &dyn Fn(&mut Cpu, u32),
    ) {
        let mut seen = std::collections::BTreeSet::new();
        for seed in 0..seeds {
            let mut c = fresh();
            setup(&mut c, seed);
            let before = c.cycles;
            run_generated(&mut c, generated);
            seen.insert(c.cycles - before);
        }
        assert!(seen.len() >= min, "only {} paths: {seen:?}", seen.len());
    }

    // ---------------------------------------------------------------------
    // MessageCenter_MatchCharacter
    // ---------------------------------------------------------------------

    pub(crate) fn oc958_match_fixture(c: &mut Cpu, seed: u32) {
        let _ = machine(c, seed, 0x1e1a30, 0);
        elf_image(c);
        c.pc = 0x001e_1a30;
        c.g[A0][0] = (seed % 14) as u64;
        c.g[A1][0] = ((seed / 14) % 12) as u64;
    }


    #[test]
    fn message_center_match_character_paths() {
        oc958_paths(
            ee::s04::f_001e1a30__generated,
            14 * 12,
            3,
            &oc958_match_fixture,
        );
    }

    // ---------------------------------------------------------------------
    // MessageCenter_GetCharacterFlagId
    // ---------------------------------------------------------------------

    pub(crate) fn oc958_flag_id_fixture(c: &mut Cpu, seed: u32) {
        let _ = machine(c, seed, 0x1e2b38, 0);
        elf_image(c);
        c.pc = 0x001e_2b38;
        c.g[A0][0] = (seed % 14) as u64;
    }


    #[test]
    fn message_center_get_character_flag_id_paths() {
        oc958_paths(
            ee::s04::f_001e2b38__generated,
            28,
            2,
            &oc958_flag_id_fixture,
        );
    }

    // ---------------------------------------------------------------------
    // MessageCenter_GetSenderNameHash
    // ---------------------------------------------------------------------

    pub(crate) fn oc958_sender_fixture(c: &mut Cpu, seed: u32, gate: bool, calls: u32) {
        let _ = machine(c, seed, 0x1e2ea0, calls);
        elf_image(c);
        oc958_install_fakes();
        if gate {
            c.bus.write32(OC958_GATE, OC958_MAGIC);
        }
        c.pc = 0x001e_2ea0;
        c.g[A0][0] = (seed % 16) as u64;
    }



    #[test]
    fn message_center_get_sender_name_hash_paths() {
        oc958_paths(ee::s04::f_001e2ea0__generated, 16, 3, &|c, seed| {
            oc958_sender_fixture(c, seed, true, 0)
        });
    }

    // ---------------------------------------------------------------------
    // MessageCenter_SetPeakEventFlag
    // ---------------------------------------------------------------------

    /// Progress counter 0 / 5 / 12 (proceed, skip, proceed), event 0..13
    /// (6..11 through the table), set-flag argument, flag query answer.
    pub(crate) fn oc958_peak_fixture(c: &mut Cpu, seed: u32, calls: u32) {
        let _ = machine(c, seed, 0x1e1dd0, calls);
        elf_image(c);
        oc958_install_fakes();
        c.bus.write32(OC958_GATE, OC958_MAGIC);
        c.bus.write32(OC958_FLAG, (seed / 84) % 2);
        c.bus.write32(GAME_GP_WORLD, OC958_WORLD);
        c.bus.write32(OC958_WORLD + 0x84, OC958_BE);
        c.bus.write32(OC958_BE + 0x28, OC958_COUNTER_PTR);
        c.bus
            .write32(OC958_COUNTER_PTR, [0, 5, 12][(seed % 3) as usize]);
        c.pc = 0x001e_1dd0;
        c.g[A1][0] = ((seed / 3) % 14) as u64;
        c.g[A2][0] = ((seed / 42) % 2) as u64;
    }

    pub(crate) const GAME_GP_WORLD: u32 = crate::difftest::GAME_GP.wrapping_sub(0x848);


    #[test]
    fn message_center_set_peak_event_flag_paths() {
        oc958_paths(ee::s04::f_001e1dd0__generated, 336, 6, &|c, seed| {
            oc958_peak_fixture(c, seed, 0)
        });
    }

    /// Gate word of this module's fakes (in each machine's own RAM), the
    /// per-fake call counters (+0x20) and result mailboxes (+0x100).
    pub(crate) const OC959_CTRL: u32 = DATA + 0x2e_0000;

    pub(crate) const OC959_MAGIC: u32 = 0x0959_0959;

    /// A fake callee: logs the call like `fakes::fake`, then returns `mail - 1`
    /// when the fixture put `mail` (non-zero) in this fake's mailbox for this
    /// call number (16 calls, then wraps).
    pub(crate) fn oc959_fake_call(c: &mut Cpu, addr: u32, idx: u32) {
        let ra = c.g[RA][0] as u32;
        let n = c.bus.read32(OC959_CTRL + 0x20 + 4 * idx);
        c.bus.write32(OC959_CTRL + 0x20 + 4 * idx, n + 1);
        let mail = c.bus.read32(OC959_CTRL + 0x100 + 0x40 * idx + 4 * (n & 15));
        fakes::fake(c, addr, ra);
        if c.pc == ra && mail != 0 {
            c.g[V0][0] = (mail - 1) as u64;
        }
    }

    macro_rules! oc959_fakes {
        ($(($fake:ident, $prev:ident, $slot:expr, $gen:expr, $addr:expr, $idx:expr)),* $(,)?) => {
            $(
                static $prev: AtomicUsize = AtomicUsize::new(0);
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(OC959_CTRL) != OC959_MAGIC {
                        return fakes::fall_back(c, &$prev, $gen);
                    }
                    oc959_fake_call(c, $addr, $idx);
                }
            )*
            fn oc959_install_fakes() {
                $( fakes::hook(addr_of_mut!($slot), $fake, &$prev); )*
            }
        };
    }

    oc959_fakes!(
        (
            oc959_fake_is_type,
            OC959_PREV_IS_TYPE,
            ee::s04::OVERRIDE_001E2D58,
            ee::s04::f_001e2d58__generated,
            0x001e2d58,
            0
        ),
        (
            oc959_fake_msg_id,
            OC959_PREV_MSG_ID,
            ee::s04::OVERRIDE_001E3620,
            ee::s04::f_001e3620__generated,
            0x001e3620,
            1
        ),
        (
            oc959_fake_msg_variant,
            OC959_PREV_MSG_VARIANT,
            ee::s04::OVERRIDE_001E3650,
            ee::s04::f_001e3650__generated,
            0x001e3650,
            2
        ),
        (
            oc959_fake_inbox,
            OC959_PREV_INBOX,
            ee::s04::OVERRIDE_001E39F8,
            ee::s04::f_001e39f8__generated,
            0x001e39f8,
            3
        ),
        (
            oc959_fake_is_flag,
            OC959_PREV_IS_FLAG,
            ee::s04::OVERRIDE_001E3A30,
            ee::s04::f_001e3a30__generated,
            0x001e3a30,
            4
        ),
        (
            oc959_fake_set_flag,
            OC959_PREV_SET_FLAG,
            ee::s04::OVERRIDE_001E3A78,
            ee::s04::f_001e3a78__generated,
            0x001e3a78,
            5
        ),
        (
            oc959_fake_find_msg,
            OC959_PREV_FIND_MSG,
            ee::s04::OVERRIDE_001E3388,
            ee::s04::f_001e3388__generated,
            0x001e3388,
            6
        ),
        (
            oc959_fake_open_popup,
            OC959_PREV_OPEN_POPUP,
            ee::s04::OVERRIDE_001E50C8,
            ee::s04::f_001e50c8__generated,
            0x001e50c8,
            7
        ),
        (
            oc959_fake_delete_msg,
            OC959_PREV_DELETE_MSG,
            ee::s04::OVERRIDE_001E5148,
            ee::s04::f_001e5148__generated,
            0x001e5148,
            8
        ),
        (
            oc959_fake_count_group,
            OC959_PREV_COUNT_GROUP,
            ee::s04::OVERRIDE_001E2BB8,
            ee::s04::f_001e2bb8__generated,
            0x001e2bb8,
            9
        ),
        (
            oc959_fake_group_variant,
            OC959_PREV_GROUP_VARIANT,
            ee::s04::OVERRIDE_001E5AA0,
            ee::s04::f_001e5aa0__generated,
            0x001e5aa0,
            10
        ),
        (
            oc959_fake_msg_count,
            OC959_PREV_MSG_COUNT,
            ee::s04::OVERRIDE_001E33E8,
            ee::s04::f_001e33e8__generated,
            0x001e33e8,
            11
        ),
        (
            oc959_fake_update_text,
            OC959_PREV_UPDATE_TEXT,
            ee::s04::OVERRIDE_001E4458,
            ee::s04::f_001e4458__generated,
            0x001e4458,
            12
        ),
        (
            oc959_fake_scroll_arrows,
            OC959_PREV_SCROLL_ARROWS,
            ee::s04::OVERRIDE_001E4658,
            ee::s04::f_001e4658__generated,
            0x001e4658,
            13
        ),
        (
            oc959_fake_refresh_list,
            OC959_PREV_REFRESH_LIST,
            ee::s04::OVERRIDE_001E48B0,
            ee::s04::f_001e48b0__generated,
            0x001e48b0,
            14
        ),
    );

    /// Mailbox of fake `idx` for call number `n`: the fake returns `value`.
    pub(crate) fn oc959_mail(c: &mut Cpu, idx: u32, n: u32, value: u32) {
        c.bus
            .write32(OC959_CTRL + 0x100 + 0x40 * idx + 4 * n, value + 1);
    }

    /// Fakes on, and a seed-dependent result for each faked callee call.
    pub(crate) fn oc959_gate(c: &mut Cpu, seed: u32) {
        oc959_install_fakes();
        c.bus.write32(OC959_CTRL, OC959_MAGIC);
        for idx in 0..15u32 {
            for n in 0..8u32 {
                let bit = (crate::difftest::fakes::mix((seed * 31 + idx * 7 + n) as u64) >> 5) & 1;
                oc959_mail(c, idx, n, bit as u32);
            }
        }
    }

    pub(crate) const OC959_SELF: u32 = DATA + 0x1000;

    pub(crate) const OC959_EVENT: u32 = DATA + 0x2000;

    pub(crate) const OC959_SUB: u32 = DATA + 0x3000;

    pub(crate) const OC959_VT: u32 = DATA + 0x4000;

    pub(crate) const OC959_WIDGET: u32 = DATA + 0x5000;

    pub(crate) const OC959_OUT: u32 = DATA + 0x6000;

    pub(crate) const FAKE_2: u32 = 0x0060_0000;

    /// The message-center screen object: sub-object at +0x144 (inbox view with
    /// the first-row offset byte at +0x95), eight widgets at +0xfc (each with a
    /// vtable whose slots 0x28/0x48 hold a call target), flags and sound ids.
    pub(crate) fn oc959_screen(c: &mut Cpu, r: &mut Rng, seed: u32) {
        let s = OC959_SELF;
        c.bus.write32(s + 0x144, OC959_SUB);
        c.bus.write8(OC959_SUB + 0x95, (r.next_u32() % 4) as u8);
        c.bus.write32(s + 0x10, OC959_SUB + 0x100);
        c.bus.write32(s + 0x17c, OC959_SUB + 0x200);
        c.bus.write32(s + 0x170, seed % 2);
        c.bus.write32(s + 0x174, seed % 3);
        c.bus.write32(OC959_EVENT + 0x18, r.next_u32() % 40);
        c.bus.write32(OC959_VT + 0x28, FAKE_2);
        c.bus.write32(OC959_VT + 0x2c, FAKE_2 + 0x10);
        c.bus.write32(OC959_VT + 0x48, FAKE_2 + 0x20);
        c.bus.write32(OC959_VT + 0x4c, FAKE_2 + 0x30);
        for i in 0..8u32 {
            let w = OC959_WIDGET + 0x100 * i;
            c.bus.write32(s + 0xfc + 4 * i, w);
            c.bus.write32(w + 8, OC959_VT);
        }
    }



    /// Distinct cycle totals of the generated body (no unwinds).
    pub(crate) fn oc959_paths(
        g: fn(&mut Cpu),
        seeds: u32,
        min: usize,
        setup: &dyn Fn(&mut Cpu, u32),
    ) {
        let mut seen = std::collections::BTreeSet::new();
        for seed in 0..seeds {
            let mut c = fresh();
            setup(&mut c, seed);
            let before = c.cycles;
            run_generated(&mut c, g);
            seen.insert(c.cycles - before);
        }
        assert!(seen.len() >= min, "only {} paths: {seen:?}", seen.len());
    }

    #[test]
    fn ov_screen_message_center_on_widget_notify_paths() {
        oc959_paths(ee::s04::f_001e4578__generated, 96, 4, &|c, seed| {
            let mut r = machine_m2(c, seed, 0x1e4578, 0);
            elf_image(c);
            oc959_screen(c, &mut r, seed);
            oc959_gate(c, seed);
            c.pc = 0x001e_4578;
            c.g[A0][0] = sx(OC959_SELF);
            c.g[A2][0] = (seed % 12) as u64;
        });
    }

    /// Message ids around the 0x73..0x8a table (and outside it) with the four
    /// type checks (3, 5, 4, 8) answered by the real `IsMessageOfType`.
    pub(crate) fn oc959_subject_fixture(c: &mut Cpu, seed: u32, entry: u32, salt: u64) -> Rng {
        let mut r = machine_m2(c, seed, salt, 0);
        elf_image(c);
        oc959_screen(c, &mut r, seed);
        oc959_gate(c, seed);
        c.pc = entry;
        r
    }

    #[test]
    fn ov_screen_message_center_set_row_subject_matches() {
        check(
            ee::s04::f_001e4f70__generated,
            ov_screen_message_center_set_row_subject,
            192,
            &|c, seed| {
                oc959_subject_fixture(c, seed, 0x001e_4f70, 0x1e4f70);
                c.g[A0][0] = sx(OC959_SELF);
                c.g[A1][0] = (seed % 8) as u64;
                c.g[A2][0] = (0x6c + seed / 8 % 32) as u64;
                c.g[A3][0] = (seed % 5) as u64;
            },
        );
    }

    #[test]
    fn c_ov_state_view_popup_set_variant_subject_matches() {
        check(
            ee::s04::f_001e5638__generated,
            c_ov_state_view_popup_set_variant_subject,
            192,
            &|c, seed| {
                oc959_subject_fixture(c, seed, 0x001e_5638, 0x1e5638);
                c.bus
                    .write32(OC959_SELF + 0x54, if seed % 3 == 0 { 0 } else { OC959_OUT });
                c.g[A0][0] = sx(OC959_SELF);
                c.g[A1][0] = (0x6c + seed / 2 % 32) as u64;
            },
        );
    }

    /// The fakes' gate word and its magic (each machine of a diff gets its own).
    pub(crate) const OC960_CTRL: u32 = DATA + 0x2f_0000;

    pub(crate) const OC960_MAGIC: u32 = 0x4f43_3936;

    /// Forced results: entry `i` is `{flag, value}` (i = index in the `oc960_fakes!` table).
    pub(crate) const OC960_MBOX: u32 = DATA + 0x2f_0100;

    /// "Pointer soup": words that are either small numbers or pointers back into the soup, so
    /// chains of loads from fixture data stay inside readable memory.
    pub(crate) const OC960_SOUP: u32 = DATA + 0x4000;

    pub(crate) const OC960_SOUP_BYTES: u32 = 0x1000;

    macro_rules! oc960_fakes {
        ($install:ident; $(($idx:expr, $fake:ident, $prev:ident, $slot:expr, $gen:expr, $addr:expr)),* $(,)?) => {
            $(
                static $prev: AtomicUsize = AtomicUsize::new(0);
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(OC960_CTRL) != OC960_MAGIC {
                        return fakes::fall_back(c, &$prev, $gen);
                    }
                    oc960_fake_call(c, $idx, $addr);
                }
            )*
            pub(crate) fn $install() {
                use std::ptr::addr_of_mut;
                $( fakes::hook(addr_of_mut!($slot), $fake, &$prev); )*
            }
        };
    }

    /// A logged fake call; the result is the forced one of mailbox `idx`, else a pointer into
    /// the soup picked by the call's hash.
    pub(crate) fn oc960_fake_call(c: &mut Cpu, idx: u32, addr: u32) {
        let ra = c.g[RA][0] as u32;
        fakes::fake_call(c, addr);
        if c.pc != ra {
            return;
        }
        let mb = OC960_MBOX + 8 * idx;
        if c.bus.read32(mb) != 0 {
            c.g[V0][0] = sx(c.bus.read32(mb + 4));
        } else {
            c.g[V0][0] = (OC960_SOUP + (c.g[V0][0] as u32 & (OC960_SOUP_BYTES - 4))) as u64;
        }
    }

    /// Force the result of the fake at table index `idx`.
    pub(crate) fn oc960_force(c: &mut Cpu, idx: u32, v: u32) {
        c.bus.write32(OC960_MBOX + 8 * idx, 1);
        c.bus.write32(OC960_MBOX + 8 * idx + 4, v);
    }

    oc960_fakes!(
        oc960_install_fakes;
        (0, oc960_fake_0014dc80, OC960_PREV_0014DC80, ee::s01::OVERRIDE_0014DC80, ee::s01::f_0014dc80__generated, 0x0014_dc80),
        (1, oc960_fake_0014dd58, OC960_PREV_0014DD58, ee::s01::OVERRIDE_0014DD58, ee::s01::f_0014dd58__generated, 0x0014_dd58),
        (2, oc960_fake_00317670, OC960_PREV_00317670, ee::s10::OVERRIDE_00317670, ee::s10::f_00317670__generated, 0x0031_7670),
        (3, oc960_fake_00397cc0, OC960_PREV_00397CC0, ee::s13::OVERRIDE_00397CC0, ee::s13::f_00397cc0__generated, 0x0039_7cc0),
        (4, oc960_fake_0039c870, OC960_PREV_0039C870, ee::s13::OVERRIDE_0039C870, ee::s13::f_0039c870__generated, 0x0039_c870),
        (5, oc960_fake_0020a380, OC960_PREV_0020A380, ee::s05::OVERRIDE_0020A380, ee::s05::f_0020a380__generated, 0x0020_a380),
        (6, oc960_fake_0039e948, OC960_PREV_0039E948, ee::s13::OVERRIDE_0039E948, ee::s13::f_0039e948__generated, 0x0039_e948),
        (7, oc960_fake_0039e8b8, OC960_PREV_0039E8B8, ee::s13::OVERRIDE_0039E8B8, ee::s13::f_0039e8b8__generated, 0x0039_e8b8),
        (8, oc960_fake_0028b180, OC960_PREV_0028B180, ee::s07::OVERRIDE_0028B180, ee::s07::f_0028b180__generated, 0x0028_b180),
        (9, oc960_fake_00294f78, OC960_PREV_00294F78, ee::s08::OVERRIDE_00294F78, ee::s08::f_00294f78__generated, 0x0029_4f78),
        (10, oc960_fake_0039d860, OC960_PREV_0039D860, ee::s13::OVERRIDE_0039D860, ee::s13::f_0039d860__generated, 0x0039_d860),
        (11, oc960_fake_002c2540, OC960_PREV_002C2540, ee::s08::OVERRIDE_002C2540, ee::s08::f_002c2540__generated, 0x002c_2540),
        (12, oc960_fake_00144bf0, OC960_PREV_00144BF0, ee::s01::OVERRIDE_00144BF0, ee::s01::f_00144bf0__generated, 0x0014_4bf0),
        (13, oc960_fake_002c27c0, OC960_PREV_002C27C0, ee::s08::OVERRIDE_002C27C0, ee::s08::f_002c27c0__generated, 0x002c_27c0),
        (14, oc960_fake_003a0e90, OC960_PREV_003A0E90, ee::s13::OVERRIDE_003A0E90, ee::s13::f_003a0e90__generated, 0x003a_0e90),
        (15, oc960_fake_00146e98, OC960_PREV_00146E98, ee::s01::OVERRIDE_00146E98, ee::s01::f_00146e98__generated, 0x0014_6e98),
        (16, oc960_fake_00417828, OC960_PREV_00417828, ee::s15::OVERRIDE_00417828, ee::s15::f_00417828__generated, 0x0041_7828),
        (17, oc960_fake_00146f88, OC960_PREV_00146F88, ee::s01::OVERRIDE_00146F88, ee::s01::f_00146f88__generated, 0x0014_6f88),
        (18, oc960_fake_0014eec8, OC960_PREV_0014EEC8, ee::s01::OVERRIDE_0014EEC8, ee::s01::f_0014eec8__generated, 0x0014_eec8),
        (19, oc960_fake_0020a1a8, OC960_PREV_0020A1A8, ee::s05::OVERRIDE_0020A1A8, ee::s05::f_0020a1a8__generated, 0x0020_a1a8),
        (20, oc960_fake_004139f8, OC960_PREV_004139F8, ee::s15::OVERRIDE_004139F8, ee::s15::f_004139f8__generated, 0x0041_39f8),
        (21, oc960_fake_002c26d0, OC960_PREV_002C26D0, ee::s08::OVERRIDE_002C26D0, ee::s08::f_002c26d0__generated, 0x002c_26d0),
        (22, oc960_fake_003a0d00, OC960_PREV_003A0D00, ee::s13::OVERRIDE_003A0D00, ee::s13::f_003a0d00__generated, 0x003a_0d00),
        (23, oc960_fake_00399730, OC960_PREV_00399730, ee::s13::OVERRIDE_00399730, ee::s13::f_00399730__generated, 0x0039_9730),
        (24, oc960_fake_003a0c50, OC960_PREV_003A0C50, ee::s13::OVERRIDE_003A0C50, ee::s13::f_003a0c50__generated, 0x003a_0c50),
        (25, oc960_fake_003a1000, OC960_PREV_003A1000, ee::s13::OVERRIDE_003A1000, ee::s13::f_003a1000__generated, 0x003a_1000),
    );

    /// Gate open, the soup filled (half small numbers 0..8, half soup pointers).
    pub(crate) fn oc960_open(c: &mut Cpu, r: &mut crate::difftest::Rng) {
        c.bus.write32(OC960_CTRL, OC960_MAGIC);
        for i in 0..OC960_SOUP_BYTES / 4 {
            let w = r.next_u32();
            let v = if w & 1 == 0 {
                (w >> 8) % 8
            } else {
                OC960_SOUP + ((w >> 8) & (OC960_SOUP_BYTES - 4))
            };
            c.bus.write32(OC960_SOUP + 4 * i, v);
        }
    }

    /// `OVScreenFinalStandings_TransitionIn(self)`: the pending flag at `+0x9c` (clear: nothing
    /// to do), the event kind bytes at 0x535bc8 + 0x48 / 0x49 (selecting the jump-table arm and
    /// the rider / location branches), the soup for the world / rider-interface chains.
    #[test]
    fn ov_screen_final_standings_transition_in_matches() {
        oc960_install_fakes();
        fakes::covered(
            ee::s04::f_001e6718__generated,
            ov_screen_final_standings_transition_in,
            400,
            &|c, seed| {
                let mut r = machine(c, seed, 0x1e6718, 40);
                elf_image(c);
                oc960_open(c, &mut r);
                let this = DATA + 0x1000;
                c.bus
                    .write32(this + 0x9c, if seed % 7 == 0 { 0 } else { 1 });
                c.bus.write32(this + 0x40, OC960_SOUP + 0x80);
                let world = OC960_SOUP + 0x400;
                c.bus.write32(GAME_GP - 0x848, world);
                c.bus.write32(
                    GAME_GP - 0xfb4,
                    if seed % 3 == 0 { 0 } else { OC960_SOUP + 0x300 },
                );
                c.bus.write8(0x0053_5bc8 + 0x48, (seed % 8) as u8);
                c.bus.write8(0x0053_5bc8 + 0x49, ((seed / 8) % 4) as u8);
                if seed % 5 == 0 {
                    oc960_force(c, 10, 0);
                }
                c.g[A0][0] = sx(this);
                c.pc = 0x001e_6718;
            },
        );
    }















    /// Control block of this module's callee fakes (machine RAM, so parallel
    /// tests do not see each other): the gate word, per-fake call counters,
    /// the per-call result mailboxes and the output words of the fakes that
    /// fill an out parameter.
    pub(crate) const OC962_CTRL: u32 = DATA + 0x20_0000;

    pub(crate) const OC962_MAGIC: u32 = 0x0962_c0de;

    // Fixture objects (above the region the fakes' default result pointers
    // fall in, DATA..DATA+0x3fff0).
    pub(crate) const OC962_SELF: u32 = DATA + 0x4_0000;

    pub(crate) const OC962_WORLD: u32 = DATA + 0x4_0400;

    pub(crate) const OC962_WIDGET: u32 = DATA + 0x4_0800;

    pub(crate) const OC962_WIDGET_VT: u32 = DATA + 0x4_0900;

    pub(crate) const OC962_IFACE8: u32 = DATA + 0x4_0a00;

    pub(crate) const OC962_IFACED: u32 = DATA + 0x4_0a40;

    pub(crate) const OC962_MODE: u32 = DATA + 0x4_0a80;

    pub(crate) const OC962_WCHAIN1: u32 = DATA + 0x4_0b00;

    pub(crate) const OC962_WCHAIN2: u32 = DATA + 0x4_0b80;

    pub(crate) const OC962_RIDER: u32 = DATA + 0x4_0c00;

    pub(crate) const OC962_NETP: u32 = DATA + 0x4_0d00;

    pub(crate) const OC962_NETQ: u32 = DATA + 0x4_0d40;

    pub(crate) const OC962_TEXT: u32 = DATA + 0x4_6000;

    pub(crate) const OC962_SCALE: u32 = DATA + 0x4_6100;

    pub(crate) const OC962_PTR: u32 = DATA + 0x4_6140;

    pub(crate) const OC962_COL: u32 = DATA + 0x4_6180;

    pub(crate) const OC962_OUTP: u32 = DATA + 0x4_61c0;

    pub(crate) const OC962_TABLE: u32 = DATA + 0x4_6200;

    pub(crate) const OC962_G: u32 = DATA + 0x4_6800;

    pub(crate) const OC962_RS: u32 = DATA + 0x4_6900;

    pub(crate) const OC962_FONT: u32 = DATA + 0x4_7000;

    pub(crate) const OC962_FONTOBJ: u32 = DATA + 0x4_7200;

    pub(crate) const OC962_TABLE2: u32 = DATA + 0x4_7400;

    pub(crate) const OC962_STR: u32 = DATA + 0x4_7800;

    pub(crate) const OC962_RECT: u32 = DATA + 0x4_7900;

    // Fake indices.
    pub(crate) const FK_ON_ACTIVATE: u32 = 0;

    pub(crate) const FK_GET_BE: u32 = 1;

    pub(crate) const FK_GET_INTERFACE: u32 = 2;

    pub(crate) const FK_HUMAN_RIDER: u32 = 3;

    pub(crate) const FK_SPRINTF: u32 = 4;

    pub(crate) const FK_PLAY_ANIM: u32 = 5;

    pub(crate) const FK_STR_HASH: u32 = 6;

    pub(crate) const FK_FIND_OBJECT: u32 = 7;

    pub(crate) const FK_SET_TEXT_ID: u32 = 8;

    pub(crate) const FK_NAV_BUTTONS: u32 = 9;

    pub(crate) const FK_AUDIO: u32 = 10;

    pub(crate) const FK_FE_SOUND: u32 = 11;

    pub(crate) const FK_MIN_SEC: u32 = 12;

    pub(crate) const FK_OV_INIT: u32 = 13;

    pub(crate) const FK_CREATE_SCREEN: u32 = 14;

    pub(crate) const FK_START_THREAD: u32 = 15;

    pub(crate) const FK_HIDE: u32 = 16;

    pub(crate) const FK_SHOW: u32 = 17;

    pub(crate) const FK_SET_STRING: u32 = 18;

    pub(crate) const FK_FIXUNS: u32 = 19;

    pub(crate) const FK_DRAW_TEXT: u32 = 20;

    pub(crate) const FK_MEASURE: u32 = 21;

    pub(crate) const FK_COLOR_ROT: u32 = 22;

    pub(crate) const FK_ELEM_POS: u32 = 23;

    pub(crate) const FK_ELEM_SCALE: u32 = 24;

    pub(crate) const FK_ALIGN: u32 = 25;

    pub(crate) const FK_ELEM_COLOR: u32 = 26;

    pub(crate) const FK_ELEM_SIZE: u32 = 27;

    pub(crate) const FK_FIELD27C: u32 = 28;

    /// A fake callee: logs the call like `fakes::fake`, then (unless it
    /// unwound) returns `mail - 1` when the fixture put `mail` (non-zero) in
    /// this fake's mailbox for this call number (16 calls, then wraps), and
    /// copies `out` fixture words to the pointer in `a1` (callees that fill
    /// an out parameter).
    pub(crate) fn oc962_fake_call(c: &mut Cpu, addr: u32, idx: u32, out: u32) {
        let ra = c.g[RA][0] as u32;
        let a1 = c.g[A1][0] as u32;
        let n = c.bus.read32(OC962_CTRL + 0x20 + 4 * idx);
        c.bus.write32(OC962_CTRL + 0x20 + 4 * idx, n + 1);
        let mail = c.bus.read32(OC962_CTRL + 0x100 + 0x40 * idx + 4 * (n & 15));
        fakes::fake(c, addr, ra);
        if c.pc == ra {
            if mail != 0 {
                c.g[V0][0] = (mail - 1) as u64;
            }
            for i in 0..out {
                let w = c.bus.read32(OC962_CTRL + 0x1000 + 0x20 * idx + 4 * i);
                c.bus.write32(a1.wrapping_add(4 * i), w);
            }
        }
    }

    macro_rules! oc962_fakes {
        ($(($fake:ident, $prev:ident, $slot:expr, $gen:expr, $addr:expr, $idx:expr, $out:expr)),* $(,)?) => {
            $(
                static $prev: AtomicUsize = AtomicUsize::new(0);
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(OC962_CTRL) != OC962_MAGIC {
                        return fakes::fall_back(c, &$prev, $gen);
                    }
                    oc962_fake_call(c, $addr, $idx, $out);
                }
            )*
            fn oc962_install_fakes() {
                $( fakes::hook(addr_of_mut!($slot), $fake, &$prev); )*
            }
        };
    }

    oc962_fakes!(
        (
            oc962_fake_on_activate,
            OC962_PREV_ON_ACTIVATE,
            ee::s13::OVERRIDE_0039E4C0,
            ee::s13::f_0039e4c0__generated,
            0x0039_e4c0,
            FK_ON_ACTIVATE,
            0
        ),
        (
            oc962_fake_get_be,
            OC962_PREV_GET_BE,
            ee::s01::OVERRIDE_0014DC80,
            ee::s01::f_0014dc80__generated,
            0x0014_dc80,
            FK_GET_BE,
            0
        ),
        (
            oc962_fake_get_interface,
            OC962_PREV_GET_INTERFACE,
            ee::s01::OVERRIDE_0014DD58,
            ee::s01::f_0014dd58__generated,
            0x0014_dd58,
            FK_GET_INTERFACE,
            0
        ),
        (
            oc962_fake_human_rider,
            OC962_PREV_HUMAN_RIDER,
            ee::s01::OVERRIDE_00146E98,
            ee::s01::f_00146e98__generated,
            0x0014_6e98,
            FK_HUMAN_RIDER,
            0
        ),
        (
            oc962_fake_sprintf,
            OC962_PREV_SPRINTF,
            ee::s15::OVERRIDE_00417828,
            ee::s15::f_00417828__generated,
            0x0041_7828,
            FK_SPRINTF,
            0
        ),
        (
            oc962_fake_play_anim,
            OC962_PREV_PLAY_ANIM,
            ee::s05::OVERRIDE_0020A6F0,
            ee::s05::f_0020a6f0__generated,
            0x0020_a6f0,
            FK_PLAY_ANIM,
            0
        ),
        (
            oc962_fake_str_hash,
            OC962_PREV_STR_HASH,
            ee::s10::OVERRIDE_00317670,
            ee::s10::f_00317670__generated,
            0x0031_7670,
            FK_STR_HASH,
            0
        ),
        (
            oc962_fake_find_object,
            OC962_PREV_FIND_OBJECT,
            ee::s13::OVERRIDE_0039D860,
            ee::s13::f_0039d860__generated,
            0x0039_d860,
            FK_FIND_OBJECT,
            0
        ),
        (
            oc962_fake_set_text_id,
            OC962_PREV_SET_TEXT_ID,
            ee::s13::OVERRIDE_003A1000,
            ee::s13::f_003a1000__generated,
            0x003a_1000,
            FK_SET_TEXT_ID,
            0
        ),
        (
            oc962_fake_nav_buttons,
            OC962_PREV_NAV_BUTTONS,
            ee::s13::OVERRIDE_003A1310,
            ee::s13::f_003a1310__generated,
            0x003a_1310,
            FK_NAV_BUTTONS,
            0
        ),
        (
            oc962_fake_audio,
            OC962_PREV_AUDIO,
            ee::s07::OVERRIDE_0028B180,
            ee::s07::f_0028b180__generated,
            0x0028_b180,
            FK_AUDIO,
            0
        ),
        (
            oc962_fake_fe_sound,
            OC962_PREV_FE_SOUND,
            ee::s08::OVERRIDE_00294F78,
            ee::s08::f_00294f78__generated,
            0x0029_4f78,
            FK_FE_SOUND,
            0
        ),
        (
            oc962_fake_min_sec,
            OC962_PREV_MIN_SEC,
            ee::s05::OVERRIDE_0020A1A8,
            ee::s05::f_0020a1a8__generated,
            0x0020_a1a8,
            FK_MIN_SEC,
            0
        ),
        (
            oc962_fake_ov_init,
            OC962_PREV_OV_INIT,
            ee::s05::OVERRIDE_0020A380,
            ee::s05::f_0020a380__generated,
            0x0020_a380,
            FK_OV_INIT,
            0
        ),
        (
            oc962_fake_create_screen,
            OC962_PREV_CREATE_SCREEN,
            ee::s13::OVERRIDE_00397CC0,
            ee::s13::f_00397cc0__generated,
            0x0039_7cc0,
            FK_CREATE_SCREEN,
            0
        ),
        (
            oc962_fake_start_thread,
            OC962_PREV_START_THREAD,
            ee::s13::OVERRIDE_0039C870,
            ee::s13::f_0039c870__generated,
            0x0039_c870,
            FK_START_THREAD,
            0
        ),
        (
            oc962_fake_hide,
            OC962_PREV_HIDE,
            ee::s13::OVERRIDE_0039E8B8,
            ee::s13::f_0039e8b8__generated,
            0x0039_e8b8,
            FK_HIDE,
            0
        ),
        (
            oc962_fake_show,
            OC962_PREV_SHOW,
            ee::s13::OVERRIDE_0039E948,
            ee::s13::f_0039e948__generated,
            0x0039_e948,
            FK_SHOW,
            0
        ),
        (
            oc962_fake_set_string,
            OC962_PREV_SET_STRING,
            ee::s13::OVERRIDE_003A0C50,
            ee::s13::f_003a0c50__generated,
            0x003a_0c50,
            FK_SET_STRING,
            0
        ),
        (
            oc962_fake_fixuns,
            OC962_PREV_FIXUNS,
            ee::s15::OVERRIDE_004139F8,
            ee::s15::f_004139f8__generated,
            0x0041_39f8,
            FK_FIXUNS,
            0
        ),
        (
            oc962_fake_draw_text,
            OC962_PREV_DRAW_TEXT,
            ee::s12::OVERRIDE_00391E30,
            ee::s12::f_00391e30__generated,
            0x0039_1e30,
            FK_DRAW_TEXT,
            0
        ),
        (
            oc962_fake_measure,
            OC962_PREV_MEASURE,
            ee::s12::OVERRIDE_003921F0,
            ee::s12::f_003921f0__generated,
            0x0039_21f0,
            FK_MEASURE,
            0
        ),
        (
            oc962_fake_color_rot,
            OC962_PREV_COLOR_ROT,
            ee::s04::OVERRIDE_001E91D0,
            ee::s04::f_001e91d0__generated,
            0x001e_91d0,
            FK_COLOR_ROT,
            4
        ),
        (
            oc962_fake_elem_pos,
            OC962_PREV_ELEM_POS,
            ee::s04::OVERRIDE_001E91F8,
            ee::s04::f_001e91f8__generated,
            0x001e_91f8,
            FK_ELEM_POS,
            2
        ),
        (
            oc962_fake_elem_scale,
            OC962_PREV_ELEM_SCALE,
            ee::s04::OVERRIDE_001E9290,
            ee::s04::f_001e9290__generated,
            0x001e_9290,
            FK_ELEM_SCALE,
            2
        ),
        (
            oc962_fake_align,
            OC962_PREV_ALIGN,
            ee::s04::OVERRIDE_001F10F8,
            ee::s04::f_001f10f8__generated,
            0x001f_10f8,
            FK_ALIGN,
            2
        ),
        (
            oc962_fake_elem_color,
            OC962_PREV_ELEM_COLOR,
            ee::s04::OVERRIDE_001E91A8,
            ee::s04::f_001e91a8__generated,
            0x001e_91a8,
            FK_ELEM_COLOR,
            4
        ),
        (
            oc962_fake_elem_size,
            OC962_PREV_ELEM_SIZE,
            ee::s04::OVERRIDE_001E9220,
            ee::s04::f_001e9220__generated,
            0x001e_9220,
            FK_ELEM_SIZE,
            2
        ),
        (
            oc962_fake_field27c,
            OC962_PREV_FIELD27C,
            ee::s01::OVERRIDE_00146D98,
            ee::s01::f_00146d98__generated,
            0x0014_6d98,
            FK_FIELD27C,
            0
        ),
    );

    /// Mailbox word of fake `idx` for call number `n`: the fake returns `value`.
    pub(crate) fn oc962_mail(c: &mut Cpu, idx: u32, n: u32, value: u32) {
        c.bus.write32(
            OC962_CTRL + 0x100 + 0x40 * idx + 4 * n,
            value.wrapping_add(1),
        );
    }

    /// The words an out-parameter fake copies to its `a1` buffer.
    pub(crate) fn oc962_out(c: &mut Cpu, idx: u32, words: &[u32]) {
        for (i, w) in words.iter().enumerate() {
            c.bus
                .write32(OC962_CTRL + 0x1000 + 0x20 * idx + 4 * i as u32, *w);
        }
    }

    /// A machine with the game image (constants, tables), this module's
    /// fakes switched on and the out-parameter words of the HUD element
    /// getters filled with plausible floats.
    pub(crate) fn oc962_machine(c: &mut Cpu, seed: u32, salt: u64, calls: u32) -> Rng {
        oc962_install_fakes();
        let mut r = machine(c, seed, salt, calls);
        elf_image(c);
        c.bus.write32(OC962_CTRL, OC962_MAGIC);
        let pos = [r.f32(600.0), r.f32(400.0)];
        oc962_out(c, FK_ELEM_POS, &pos);
        let scale = [
            1.0f32.to_bits() ^ (seed & 1) * 0x40_0000,
            (0.5f32 + (seed % 4) as f32 * 0.25).to_bits(),
        ];
        oc962_out(c, FK_ELEM_SCALE, &scale);
        // A positive wrap width: with zero font tables every glyph is 0 wide, so
        // the string always fits and `Font_FindLineBreakW` returns 0 at its end
        // (a width <= 0 makes it return its own start and the wrap loop spin).
        let size = [(200.0f32 + (seed % 5) as f32 * 50.0).to_bits(), r.f32(40.0)];
        oc962_out(c, FK_ELEM_SIZE, &size);
        let align = [r.f32(600.0), r.f32(400.0)];
        oc962_out(c, FK_ALIGN, &align);
        let col = [r.f32(1.0), r.f32(1.0), r.f32(1.0), r.f32(1.0)];
        oc962_out(c, FK_ELEM_COLOR, &col);
        let rot = [r.f32(1.0), r.f32(1.0), r.f32(1.0), r.f32(1.0)];
        oc962_out(c, FK_COLOR_ROT, &rot);
        r
    }

    /// The widget the fakes' find-object results point at: a vtable whose
    /// slots 0x40/0x44 (set visible flag pair) and 0x48/0x4c are fake methods.
    pub(crate) fn oc962_widget(c: &mut Cpu, widget: u32, vt: u32) {
        c.bus.write32(widget + 8, vt);
        c.bus.write16(vt + 0x40, 0x10);
        c.bus.write32(vt + 0x44, FAKE + 0x10);
        c.bus.write16(vt + 0x48, 0x20);
        c.bus.write32(vt + 0x4c, FAKE + 0x20);
    }

    /// Distinct cycle totals of the generated body over `seeds` fixtures (no
    /// unwinds): at least `min` paths must be taken.
    pub(crate) fn oc962_paths(
        generated: fn(&mut Cpu),
        seeds: u32,
        min: usize,
        setup: &dyn Fn(&mut Cpu, u32),
    ) {
        let mut seen = std::collections::BTreeSet::new();
        for seed in 0..seeds {
            let mut c = fresh();
            setup(&mut c, seed);
            let before = c.cycles;
            run_generated(&mut c, generated);
            seen.insert(c.cycles - before);
        }
        assert!(seen.len() >= min, "only {} paths: {seen:?}", seen.len());
    }

    // ---------------------------------------------------------------------
    // OVScreenFinalStandings_OnActivate
    // ---------------------------------------------------------------------

    /// Mode bytes (player count / game mode: every comparison of the
    /// first/second ranking flags), the ranking table, network on/off with the
    /// comm object present or missing, and find-object results that are null
    /// or a widget.
    pub(crate) fn oc962_standings_fixture(c: &mut Cpu, seed: u32, calls: u32) {
        let mut r = oc962_machine(c, seed, 0x1e75d0, calls);
        c.g[A0][0] = sx(OC962_SELF);
        c.bus.write32(OC962_SELF + 0x40, DATA + 0x4_0200);
        c.bus
            .write8(0x0053_5bc8 + 0x49, if seed % 4 == 3 { 0 } else { 2 });
        c.bus.write8(0x0053_5bc8 + 0x48, ((seed / 4) % 8) as u8);
        for i in 0..4 {
            c.bus.write32(0x0053_6730 + 4 * i, r.next_u32() % 6);
            oc962_mail(c, FK_HUMAN_RIDER, i, (seed / 8 + i) % 4);
        }
        c.bus
            .write32(0x0053_4b30, if (seed / 32) % 2 == 0 { 0 } else { 1 });
        c.bus.write32(GAME_GP.wrapping_sub(0x848), OC962_WORLD);
        c.bus.write32(OC962_WORLD + 0x78, DATA + 0x4_0100);
        c.bus.write32(
            GAME_GP.wrapping_sub(0x204),
            if seed % 5 == 0 { 0 } else { OC962_NETP },
        );
        c.bus
            .write32(OC962_NETP, if (seed / 5) % 4 == 0 { 0 } else { OC962_NETQ });
        oc962_widget(c, OC962_WIDGET, OC962_WIDGET_VT);
        let null_at = seed % 7;
        for n in 0..4 {
            oc962_mail(
                c,
                FK_FIND_OBJECT,
                n,
                if n == null_at { 0 } else { OC962_WIDGET },
            );
        }
    }


    /// The fixtures reach many different paths of the generated body.
    #[test]
    fn ov_screen_final_standings_on_activate_paths() {
        oc962_paths(ee::s04::f_001e75d0__generated, 160, 8, &|c, seed| {
            oc962_standings_fixture(c, seed, 0)
        });
    }

    // ---------------------------------------------------------------------
    // OVScreenFinishOv_Init
    // ---------------------------------------------------------------------

    /// Interfaces 8 and 0xd as fixture objects (rank flags, mode selector),
    /// the world chain to the rider record, the mode bytes and ranking table.
    pub(crate) fn oc962_finish_fixture(c: &mut Cpu, seed: u32, calls: u32) {
        let mut r = oc962_machine(c, seed, 0x1e7bb0, calls);
        c.g[A0][0] = sx(OC962_SELF);
        c.bus.write32(OC962_SELF + 0x10, DATA + 0x4_0100);
        let pl = seed % 4;
        oc962_mail(c, FK_HUMAN_RIDER, 0, pl);
        oc962_mail(c, FK_GET_INTERFACE, 2, OC962_IFACE8);
        oc962_mail(c, FK_GET_INTERFACE, 3, OC962_IFACED);
        c.bus.write32(
            OC962_IFACE8 + 0x18,
            if seed % 3 == 0 { 0xffff_ffff } else { 2 },
        );
        c.bus.write32(
            OC962_IFACE8 + 0x1c,
            if seed % 5 < 2 { 0xffff_ffff } else { 1 },
        );
        c.bus.write32(OC962_IFACED + 0x14, (seed / 3) % 5);
        c.bus.write32(GAME_GP.wrapping_sub(0x848), OC962_WORLD);
        c.bus.write32(OC962_WORLD + 0xc0, OC962_MODE);
        c.bus.write32(
            OC962_MODE,
            if (seed / 15) % 3 == 0 {
                3
            } else {
                (seed / 15) % 5
            },
        );
        c.bus.write32(OC962_WORLD + 0x84, OC962_WCHAIN1);
        c.bus.write32(OC962_WCHAIN1 + 0xc, OC962_WCHAIN2);
        for off in 0..4 {
            c.bus.write32(OC962_WCHAIN2 + 0x28 + 4 * off, OC962_RIDER);
        }
        c.bus
            .write32(OC962_RIDER + 0x480, if (seed / 7) % 2 == 0 { 0 } else { 1 });
        c.bus
            .write8(0x0053_5bc8 + 0x49, if (seed / 4) % 3 == 0 { 2 } else { 0 });
        c.bus.write8(
            0x0053_5bc8 + 0x4a,
            [4u8, 6, 7, 8, 1, 3][((seed / 9) % 6) as usize],
        );
        for i in 0..4 {
            c.bus.write32(0x0053_6730 + 4 * i, r.next_u32() % 8);
            c.bus.write32(
                0x0053_6640 + 4 * i,
                if (seed + i) % 3 == 0 {
                    0x8000_0000 | r.next_u32()
                } else {
                    r.next_u32() % 100_000
                },
            );
        }
        c.bus.write32(GAME_GP.wrapping_sub(0xfb4), r.next_u32());
        oc962_widget(c, OC962_WIDGET, OC962_WIDGET_VT);
        let null_at = seed % 6;
        if seed % 4 == 1 {
            oc962_mail(c, FK_CREATE_SCREEN, 0, 0);
        }
        for n in 0..16 {
            oc962_mail(
                c,
                FK_FIND_OBJECT,
                n,
                if n == null_at { 0 } else { OC962_WIDGET },
            );
        }
    }


    #[test]
    fn ov_screen_finish_ov_init_paths() {
        oc962_paths(ee::s04::f_001e7bb0__generated, 200, 8, &|c, seed| {
            oc962_finish_fixture(c, seed, 0)
        });
    }

    // ---------------------------------------------------------------------
    // HUD_DrawTextLerpW
    // ---------------------------------------------------------------------

    /// Arguments: the text struct, the element table (random flag bytes), two
    /// element indices, optional scale / offset / colour pointers, the
    /// stack arguments (0x7f = "use the element's value" selectors) and the
    /// blend factor in f12.
    pub(crate) fn oc962_lerp_fixture(c: &mut Cpu, seed: u32, calls: u32) {
        let mut r = oc962_machine(c, seed, 0x1f25e0, calls);
        c.bus.write32(OC962_TEXT + 0x30, r.f32(2.0));
        c.bus.write32(OC962_TEXT + 0x34, r.f32(2.0));
        for i in 0..0x100 {
            c.bus.write32(OC962_TABLE + 4 * i, r.next_u32());
        }
        c.bus.write32(OC962_SCALE, r.f32(2.0));
        c.bus.write32(OC962_SCALE + 4, r.f32(2.0));
        c.bus.write32(OC962_PTR, r.f32(50.0));
        c.bus.write32(OC962_PTR + 4, r.f32(50.0));
        for i in 0..4 {
            c.bus.write32(OC962_COL + 4 * i, r.f32(1.0));
        }
        c.bus.write32(GAME_GP.wrapping_sub(0x854), OC962_G);
        c.bus.write32(OC962_G + 0xe84, OC962_RS);
        c.bus.write32(OC962_RS + 8, r.next_u32());
        c.g[A0][0] = sx(OC962_SELF);
        c.g[A1][0] = sx(OC962_TEXT);
        c.g[A2][0] = sx(OC962_TABLE);
        c.g[A3][0] = (seed % 4) as u64;
        c.g[T0][0] = ((seed / 4) % 4) as u64;
        c.g[T1][0] = sx(r.next_u32());
        c.g[T2][0] = sx(r.next_u32());
        c.g[T3][0] = if seed % 3 == 0 { 0 } else { sx(OC962_SCALE) };
        let sel = |x: u32| if x % 2 == 0 { 0x7f } else { x % 4 };
        c.bus.write32(TEST_SP + 0x18, sel(seed / 3));
        c.bus.write32(TEST_SP + 0x20, sel(seed / 5 + 1));
        c.bus
            .write32(TEST_SP, if (seed / 7) % 2 == 0 { 0 } else { OC962_PTR });
        c.bus.write32(
            TEST_SP + 8,
            if (seed / 11) % 2 == 0 { 0 } else { OC962_COL },
        );
        c.bus.write32(
            TEST_SP + 0x10,
            if (seed / 13) % 2 == 0 { 0 } else { OC962_OUTP },
        );
        c.f[12] = if seed % 7 == 0 {
            0
        } else {
            r.f32(1.0) & 0x7fff_ffff
        };
    }

    #[test]
    fn hud_draw_text_lerp_w_paths() {
        oc962_paths(ee::s04::f_001f25e0__generated, 200, 6, &|c, seed| {
            oc962_lerp_fixture(c, seed, 0)
        });
    }

    // ---------------------------------------------------------------------
    // HUD_DrawWrappedTextW
    // ---------------------------------------------------------------------

    /// A short wide string (spaces to break at, empty or null variants), the
    /// font object, the element table and the flag / rect arguments.
    pub(crate) fn oc962_wrapped_fixture(c: &mut Cpu, seed: u32, calls: u32) {
        let mut r = oc962_machine(c, seed, 0x1f2db0, calls);
        c.bus.write32(OC962_SELF + 0x428, OC962_FONT);
        c.bus.write32(OC962_FONT + 0x30, r.f32(2.0));
        c.bus.write32(OC962_FONT + 0x34, r.f32(2.0));
        c.bus.write32(OC962_FONTOBJ + 0x14, r.next_u32() % 40);
        c.bus.write32(OC962_FONTOBJ + 0x34, r.f32(30.0));
        c.bus.write32(OC962_FONTOBJ + 0x38, r.f32(30.0));
        c.bus.write32(OC962_FONTOBJ + 0x3c, r.f32(30.0));
        for i in 0..0x100 {
            c.bus.write32(OC962_TABLE2 + 4 * i, r.next_u32());
        }
        let text: &[u16] = match seed % 4 {
            0 => &[0x61, 0x62, 0x20, 0x63, 0x64, 0],
            1 => &[0x41, 0x20, 0x42, 0x20, 0x43, 0x20, 0x44, 0x20, 0x45, 0],
            2 => &[0x78, 0],
            _ => &[0x61, 0x62, 0x63, 0],
        };
        for (i, ch) in text.iter().enumerate() {
            c.bus.write16(OC962_STR + 2 * i as u32, *ch);
        }
        c.bus.write32(GAME_GP.wrapping_sub(0x854), OC962_G);
        c.bus.write32(OC962_G + 0xe84, OC962_RS);
        c.bus.write32(OC962_RS + 8, r.next_u32());
        c.g[A0][0] = sx(OC962_SELF);
        c.g[A1][0] = sx(OC962_FONTOBJ);
        c.g[A2][0] = sx(OC962_TABLE2);
        c.g[A3][0] = ((seed / 4) % 4) as u64;
        c.g[T0][0] = if seed % 11 == 4 { 0 } else { sx(OC962_STR) };
        c.g[T1][0] = ((seed / 3) % 4) as u64;
        c.g[T2][0] = if (seed / 7) % 2 == 0 {
            0
        } else {
            sx(OC962_RECT)
        };
    }

    #[test]
    fn hud_draw_wrapped_text_w_paths() {
        oc962_paths(ee::s04::f_001f2db0__generated, 160, 5, &|c, seed| {
            oc962_wrapped_fixture(c, seed, 0)
        });
    }

    // ---------------------------------------------------------------------
    // cFEStateLodge_OnWidgetCreated
    // ---------------------------------------------------------------------

    /// Hash of the created widget's name; the hash fake returns it for call
    /// number `k` (the k-th name comparison matches), or never (`k == 10`).
    pub(crate) fn oc962_lodge_fixture(c: &mut Cpu, seed: u32, calls: u32) {
        let _r = oc962_machine(c, seed, 0x1f3840, calls);
        const NAME_HASH: u32 = 0x1234_5678;
        let k = seed % 11;
        c.bus.write32(OC962_WIDGET + 0x38, NAME_HASH);
        oc962_widget(c, OC962_WIDGET, OC962_WIDGET_VT);
        c.g[A1][0] = sx(OC962_WIDGET);
        for n in 0..11 {
            if n == k {
                oc962_mail(c, FK_STR_HASH, n, NAME_HASH);
            }
        }
        let lvl = [0u32, 16, 17, 18, 19, 20, 21, 25][((seed / 11) % 8) as usize];
        oc962_mail(c, FK_FIELD27C, 0, lvl);
    }

    #[test]
    fn c_fe_state_lodge_on_widget_created_paths() {
        oc962_paths(ee::s04::f_001f3840__generated, 176, 11, &|c, seed| {
            oc962_lodge_fixture(c, seed, 0)
        });
    }































    /// Gate word of this module's callee fakes: only this module's test
    /// machines set it, so every other test falls through to the body.
    pub(crate) const OC969_GATE: u32 = DATA + 0xf_6900;

    pub(crate) const OC969_MAGIC: u32 = 0x0969_6a7e;

    /// Mailbox words: word i (when non-zero) is the result of callee fake i;
    /// `OC969_NULL` makes the result 0.
    pub(crate) const OC969_MBX: u32 = DATA + 0xf_6800;

    pub(crate) const OC969_NULL: u32 = 1;

    /// A callee fake: logs the call (`fakes::fake`, as the machine's miss hook
    /// does), then returns the mailbox word `$mbx` when the test set one. Gate
    /// off, it runs the generated body it replaced.
    macro_rules! callee_fake {
        ($fake:ident, $gen:path, $addr:expr, $mbx:expr) => {
            fn $fake(c: &mut Cpu) {
                if c.bus.read32(OC969_GATE) != OC969_MAGIC {
                    return fakes::fall_back(c, fakes::prev_cell($fake), $gen);
                }
                let ra = c.g[RA][0] as u32;
                fakes::fake(c, $addr, ra);
                let m = c.bus.read32(OC969_MBX + 4 * $mbx);
                if m != 0 {
                    c.g[V0][0] = if m == OC969_NULL { 0 } else { m as u64 };
                }
            }
        };
    }

    callee_fake!(
        oc969_fake_0039e4c0,
        ee::s13::f_0039e4c0__generated,
        0x0039_e4c0,
        0
    );

    callee_fake!(
        oc969_fake_0014dc80,
        ee::s01::f_0014dc80__generated,
        0x0014_dc80,
        0
    );

    callee_fake!(
        oc969_fake_0014dd58,
        ee::s01::f_0014dd58__generated,
        0x0014_dd58,
        1
    );

    callee_fake!(
        oc969_fake_00146e98,
        ee::s01::f_00146e98__generated,
        0x0014_6e98,
        2
    );

    callee_fake!(
        oc969_fake_00417828,
        ee::s15::f_00417828__generated,
        0x0041_7828,
        0
    );

    callee_fake!(
        oc969_fake_0020a6f0,
        ee::s05::f_0020a6f0__generated,
        0x0020_a6f0,
        0
    );

    callee_fake!(
        oc969_fake_0028b180,
        ee::s07::f_0028b180__generated,
        0x0028_b180,
        0
    );

    callee_fake!(
        oc969_fake_00294f78,
        ee::s08::f_00294f78__generated,
        0x0029_4f78,
        0
    );

    callee_fake!(
        oc969_fake_0020e900,
        ee::s05::f_0020e900__generated,
        0x0020_e900,
        0
    );

    callee_fake!(
        oc969_fake_00317670,
        ee::s10::f_00317670__generated,
        0x0031_7670,
        3
    );

    callee_fake!(
        oc969_fake_0039d860,
        ee::s13::f_0039d860__generated,
        0x0039_d860,
        4
    );

    callee_fake!(
        oc969_fake_003a1000,
        ee::s13::f_003a1000__generated,
        0x003a_1000,
        0
    );

    callee_fake!(
        oc969_fake_001474a8,
        ee::s01::f_001474a8__generated,
        0x0014_74a8,
        0
    );

    callee_fake!(
        oc969_fake_00416810,
        ee::s15::f_00416810__generated,
        0x0041_6810,
        5
    );

    callee_fake!(
        oc969_fake_00147138,
        ee::s01::f_00147138__generated,
        0x0014_7138,
        0
    );

    callee_fake!(
        oc969_fake_0014eec8,
        ee::s01::f_0014eec8__generated,
        0x0014_eec8,
        0
    );

    callee_fake!(
        oc969_fake_00147398,
        ee::s01::f_00147398__generated,
        0x0014_7398,
        0
    );

    callee_fake!(
        oc969_fake_003a0c50,
        ee::s13::f_003a0c50__generated,
        0x003a_0c50,
        0
    );

    callee_fake!(
        oc969_fake_003e6448,
        ee::s14::f_003e6448__generated,
        0x003e_6448,
        0
    );

    callee_fake!(
        oc969_fake_001a1cd0,
        ee::s03::f_001a1cd0__generated,
        0x001a_1cd0,
        0
    );

    callee_fake!(
        oc969_fake_00148158,
        ee::s01::f_00148158__generated,
        0x0014_8158,
        0
    );

    callee_fake!(
        oc969_fake_0039e2a0,
        ee::s13::f_0039e2a0__generated,
        0x0039_e2a0,
        0
    );

    macro_rules! install {
        ($slot:path, $fake:ident) => {
            fakes::hook(addr_of_mut!($slot), $fake, fakes::prev_cell($fake));
        };
    }

    /// Hooks this module's callee fakes (once per process) and gates them on
    /// in the test machine `c`.
    pub(crate) fn oc969_setup(c: &mut Cpu) {
        install!(ee::s13::OVERRIDE_0039E4C0, oc969_fake_0039e4c0);
        install!(ee::s01::OVERRIDE_0014DC80, oc969_fake_0014dc80);
        install!(ee::s01::OVERRIDE_0014DD58, oc969_fake_0014dd58);
        install!(ee::s01::OVERRIDE_00146E98, oc969_fake_00146e98);
        install!(ee::s15::OVERRIDE_00417828, oc969_fake_00417828);
        install!(ee::s05::OVERRIDE_0020A6F0, oc969_fake_0020a6f0);
        install!(ee::s07::OVERRIDE_0028B180, oc969_fake_0028b180);
        install!(ee::s08::OVERRIDE_00294F78, oc969_fake_00294f78);
        install!(ee::s05::OVERRIDE_0020E900, oc969_fake_0020e900);
        install!(ee::s10::OVERRIDE_00317670, oc969_fake_00317670);
        install!(ee::s13::OVERRIDE_0039D860, oc969_fake_0039d860);
        install!(ee::s13::OVERRIDE_003A1000, oc969_fake_003a1000);
        install!(ee::s01::OVERRIDE_001474A8, oc969_fake_001474a8);
        install!(ee::s15::OVERRIDE_00416810, oc969_fake_00416810);
        install!(ee::s01::OVERRIDE_00147138, oc969_fake_00147138);
        install!(ee::s01::OVERRIDE_0014EEC8, oc969_fake_0014eec8);
        install!(ee::s01::OVERRIDE_00147398, oc969_fake_00147398);
        install!(ee::s13::OVERRIDE_003A0C50, oc969_fake_003a0c50);
        install!(ee::s14::OVERRIDE_003E6448, oc969_fake_003e6448);
        install!(ee::s03::OVERRIDE_001A1CD0, oc969_fake_001a1cd0);
        install!(ee::s01::OVERRIDE_00148158, oc969_fake_00148158);
        install!(ee::s13::OVERRIDE_0039E2A0, oc969_fake_0039e2a0);
        c.bus.write32(OC969_GATE, OC969_MAGIC);
    }

    #[test]
    fn ovscreen_freestyle_standings_on_activate_matches() {
        check(
            ee::s04::f_001e64c8__generated,
            ovscreen_freestyle_standings_on_activate,
            200,
            &|c, seed| {
                oc969_setup(c);
                let mut r = fakes::machine(c, seed, 0x969_0001, 12);
                let this = DATA + 0x2000;
                let world = DATA + 0x2300;
                let heat = DATA + 0x2400;
                c.g[A0][0] = sx(this);
                c.bus.write32(GAME_GP - 0x848, world);
                c.bus.write32(world + 0xc0, heat);
                c.bus.write32(heat, r.next_u32() % 20);
                c.bus.write32(OC969_MBX + 4, DATA + 0x2500);
                c.bus.write32(OC969_MBX + 8, 1 + seed % 8);
                for i in 0..10 {
                    c.bus.write32(0x0053_6730 + 4 * i, r.next_u32() % 12);
                }
            },
        );
    }


    use crate::difftest::events::driven;



    pub(crate) use crate::game::fe::debugfe::tests::base_machine_cleared;
    pub(crate) use crate::game::fe::debugfe::tests::clear_words;
    pub(crate) use crate::game::fe::debugfe::tests::COMMS_A;
    pub(crate) use crate::game::fe::debugfe::tests::COMMS_B;
    pub(crate) use crate::game::fe::debugfe::tests::FAKE_CHAR;
    pub(crate) use crate::game::fe::debugfe::tests::FAKE_CTRL;
    pub(crate) use crate::game::fe::debugfe::tests::FAKE_FLAG_ID;
    pub(crate) use crate::game::fe::debugfe::tests::FAKE_INBOX;
    pub(crate) use crate::game::fe::debugfe::tests::FIX;
    pub(crate) use crate::game::fe::debugfe::tests::LOBBY;



    pub(crate) const SEEDS_13: u32 = 256;

    pub(crate) const FAKE_MAGIC8: u32 = 0x0c11_8801;

    pub(crate) const FAKE_ISTYPE_ID: u32 = FIX + 0xC10;

    pub(crate) const FAKE_RIDER: u32 = FIX + 0xC14;

    pub(crate) const FAKE_EARNED: u32 = FIX + 0xC18;

    pub(crate) const FAKE_GOAL: u32 = FIX + 0xC20;

    pub(crate) const STR: u32 = FIX + 0x1000;

    pub(crate) fn comms_2(c: &mut Cpu) {
        c.bus.write32(GAME_GP.wrapping_sub(0x848), COMMS_A);
        c.bus.write32(GAME_GP.wrapping_sub(0x238), COMMS_B);
        c.bus.write32(GAME_GP.wrapping_sub(0xc8), LOBBY);
        // DirtySock already started: the real `NetConnStartup` (no
        // override slot) would otherwise issue an RPC `Call` that never
        // completes in the test machine.
        c.bus.write32(GAME_GP.wrapping_add(0x1ab0), 1);
    }

    pub(crate) fn str(c: &mut Cpu, addr: u32, s: &[u8]) {
        for (i, &b) in s.iter().enumerate() {
            c.bus.write8(addr + i as u32, b);
        }
        c.bus.write8(addr + s.len() as u32, 0);
    }

    pub(crate) fn alloc(c: &mut Cpu, size: u32) -> u32 {
        str(c, STR, b"oc");
        c.g[A0][0] = size as u64;
        c.g[A1][0] = STR as u64;
        c.g[A2][0] = 0;
        c.g[A3][0] = 0;
        ee::s10::f_00317d70(c);
        c.g[V0][0] as u32
    }

    pub(crate) fn gate_3(
        c: &mut Cpu,
        slot: u32,
        prev: &'static std::sync::atomic::AtomicUsize,
        generated: fn(&mut Cpu),
    ) -> bool {
        if c.bus.read32(FAKE_CTRL) != FAKE_MAGIC8 {
            fakes::fall_back(c, prev, generated);
            return false;
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, slot, ra);
        true
    }

    /// `BENewPlayerInt_GetRiderStateFlag` with a steered flag.
    pub(crate) fn get_rider_state_fake(c: &mut Cpu) {
        if !gate_3(
            c,
            0x0014_6008,
            fakes::prev_cell(get_rider_state_fake),
            ee::s01::f_00146008__generated,
        ) {
            return;
        }
        if c.pc == c.g[RA][0] as u32 {
            c.g[V0][0] = c.bus.read32(FAKE_RIDER) as u64;
        }
    }

    /// `BEEconInt_GetRiderTotalEarned` with a steered total.
    pub(crate) fn get_earned_fake(c: &mut Cpu) {
        if !gate_3(
            c,
            0x0015_09f8,
            fakes::prev_cell(get_earned_fake),
            ee::s01::f_001509f8__generated,
        ) {
            return;
        }
        if c.pc == c.g[RA][0] as u32 {
            c.g[V0][0] = c.bus.read32(FAKE_EARNED) as u64;
        }
    }

    /// `BERewardInt_IsPeakGoalComplete` with a steered result.
    pub(crate) fn goal_complete_fake(c: &mut Cpu) {
        if !gate_3(
            c,
            0x0015_7bf0,
            fakes::prev_cell(goal_complete_fake),
            ee::s01::f_00157bf0__generated,
        ) {
            return;
        }
        if c.pc == c.g[RA][0] as u32 {
            c.g[V0][0] = c.bus.read32(FAKE_GOAL) as u64;
        }
    }

    /// `BERewardInt_GetPointsThreshold` runs real (no override slot):
    /// the threshold compare takes whichever arm the dummy BE state
    /// gives; the other arm is listed unreached.

    /// `MessageCenter_IsMessageOfType` with exactly the target type
    /// set (same shape as the flag fake; the type is the second arg).
    pub(crate) fn is_message_of_type_fake(c: &mut Cpu) {
        let ty = c.g[A1][0] as u32;
        if !gate_3(
            c,
            0x001e_2d58,
            fakes::prev_cell(is_message_of_type_fake),
            ee::s04::f_001e2d58__generated,
        ) {
            return;
        }
        if c.pc == c.g[RA][0] as u32 {
            c.g[V0][0] = (ty == c.bus.read32(FAKE_ISTYPE_ID)) as u64;
        }
    }

    pub(crate) fn is_flag_fake_8(c: &mut Cpu) {
        let id = c.g[A0][0] as u32;
        if !gate_3(
            c,
            0x001e_3a30,
            fakes::prev_cell(is_flag_fake_8),
            ee::s04::f_001e3a30__generated,
        ) {
            return;
        }
        if c.pc == c.g[RA][0] as u32 {
            c.g[V0][0] = (id == c.bus.read32(FAKE_FLAG_ID)) as u64;
        }
    }

    pub(crate) fn set_flag_fake_8(c: &mut Cpu) {
        gate_3(
            c,
            0x001e_3a78,
            fakes::prev_cell(set_flag_fake_8),
            ee::s04::f_001e3a78__generated,
        );
    }

    pub(crate) fn get_inbox_fake_8(c: &mut Cpu) {
        if !gate_3(
            c,
            0x001e_39f8,
            fakes::prev_cell(get_inbox_fake_8),
            ee::s04::f_001e39f8__generated,
        ) {
            return;
        }
        if c.pc == c.g[RA][0] as u32 {
            c.g[V0][0] = FAKE_INBOX as u64;
        }
    }

    pub(crate) fn remove_message_fake_8(c: &mut Cpu) {
        gate_3(
            c,
            0x001e_31b8,
            fakes::prev_cell(remove_message_fake_8),
            ee::s04::f_001e31b8__generated,
        );
    }

    pub(crate) fn get_character_fake_8(c: &mut Cpu) {
        if !gate_3(
            c,
            0x0014_7398,
            fakes::prev_cell(get_character_fake_8),
            ee::s01::f_00147398__generated,
        ) {
            return;
        }
        if c.pc == c.g[RA][0] as u32 {
            c.g[V0][0] = c.bus.read32(FAKE_CHAR) as u64;
        }
    }

    pub(crate) fn bolts_read_fake_8(c: &mut Cpu) {
        gate_3(
            c,
            0x0014_be70,
            fakes::prev_cell(bolts_read_fake_8),
            ee::s01::f_0014be70__generated,
        );
    }

    pub(crate) fn queue_open_fake_8(c: &mut Cpu) {
        gate_3(
            c,
            0x003d_d4e8,
            fakes::prev_cell(queue_open_fake_8),
            ee::s14::f_003dd4e8__generated,
        );
    }

    pub(crate) fn install_fakes_3() {
        fakes::hook(
            std::ptr::addr_of_mut!(ee::s04::OVERRIDE_001E3A30),
            is_flag_fake_8,
            fakes::prev_cell(is_flag_fake_8),
        );
        fakes::hook(
            std::ptr::addr_of_mut!(ee::s04::OVERRIDE_001E3A78),
            set_flag_fake_8,
            fakes::prev_cell(set_flag_fake_8),
        );
        fakes::hook(
            std::ptr::addr_of_mut!(ee::s04::OVERRIDE_001E39F8),
            get_inbox_fake_8,
            fakes::prev_cell(get_inbox_fake_8),
        );
        fakes::hook(
            std::ptr::addr_of_mut!(ee::s04::OVERRIDE_001E31B8),
            remove_message_fake_8,
            fakes::prev_cell(remove_message_fake_8),
        );
        fakes::hook(
            std::ptr::addr_of_mut!(ee::s01::OVERRIDE_00147398),
            get_character_fake_8,
            fakes::prev_cell(get_character_fake_8),
        );
        fakes::hook(
            std::ptr::addr_of_mut!(ee::s01::OVERRIDE_00146008),
            get_rider_state_fake,
            fakes::prev_cell(get_rider_state_fake),
        );
        fakes::hook(
            std::ptr::addr_of_mut!(ee::s01::OVERRIDE_001509F8),
            get_earned_fake,
            fakes::prev_cell(get_earned_fake),
        );
        fakes::hook(
            std::ptr::addr_of_mut!(ee::s01::OVERRIDE_00157BF0),
            goal_complete_fake,
            fakes::prev_cell(goal_complete_fake),
        );
        fakes::hook(
            std::ptr::addr_of_mut!(ee::s04::OVERRIDE_001E2D58),
            is_message_of_type_fake,
            fakes::prev_cell(is_message_of_type_fake),
        );
        fakes::hook(
            std::ptr::addr_of_mut!(ee::s01::OVERRIDE_0014BE70),
            bolts_read_fake_8,
            fakes::prev_cell(bolts_read_fake_8),
        );
        fakes::hook(
            std::ptr::addr_of_mut!(ee::s14::OVERRIDE_003DD4E8),
            queue_open_fake_8,
            fakes::prev_cell(queue_open_fake_8),
        );
    }

    driven!(
        message_center_get_group_message_id_generated,
        ee::s04::f_001e2c80__generated
    );

    

    driven!(
        message_center_get_first_unread_generated,
        ee::s04::f_001e3460__generated
    );













    // Fake indexes (counter and mailbox of each faked callee).








    /// Gate word of the oc1000 fakes (a fixture address of this machine only).
    pub(crate) const GATE: u32 = DATA + 0x0020_1000;

    pub(crate) const MAGIC_2: u32 = 0x0c10_0d00;

    pub(crate) const SEEDS_12: u32 = 200;

    pub(crate) static OC1000_PREV_39E2A0: AtomicUsize = AtomicUsize::new(0);

    pub(crate) static OC1000_PREV_39E390: AtomicUsize = AtomicUsize::new(0);

    pub(crate) static OC1000_PREV_20EB08: AtomicUsize = AtomicUsize::new(0);

    /// The gated fake for a shared callee: logs the call like `fake_call`
    /// while the gate word is set, else runs the previous body.
    pub(crate) fn oc1000_gated(
        c: &mut Cpu,
        target: u32,
        prev: &AtomicUsize,
        generated: fn(&mut Cpu),
    ) {
        if c.bus.read32(GATE) != MAGIC_2 {
            return fakes::fall_back(c, prev, generated);
        }
        fakes::fake_call(c, target);
    }

    pub(crate) fn oc1000_fake_39e2a0(c: &mut Cpu) {
        oc1000_gated(
            c,
            0x0039_e2a0,
            &OC1000_PREV_39E2A0,
            ee::s13::f_0039e2a0__generated,
        )
    }

    pub(crate) fn oc1000_fake_39e390(c: &mut Cpu) {
        oc1000_gated(
            c,
            0x0039_e390,
            &OC1000_PREV_39E390,
            ee::s13::f_0039e390__generated,
        )
    }

    pub(crate) fn oc1000_fake_20eb08(c: &mut Cpu) {
        oc1000_gated(
            c,
            0x0020_eb08,
            &OC1000_PREV_20EB08,
            ee::s05::f_0020eb08__generated,
        )
    }

    pub(crate) fn oc1000_install_fakes() {
        use std::ptr::addr_of_mut;
        fakes::hook(
            addr_of_mut!(ee::s13::OVERRIDE_0039E2A0),
            oc1000_fake_39e2a0,
            &OC1000_PREV_39E2A0,
        );
        fakes::hook(
            addr_of_mut!(ee::s13::OVERRIDE_0039E390),
            oc1000_fake_39e390,
            &OC1000_PREV_39E390,
        );
        fakes::hook(
            addr_of_mut!(ee::s05::OVERRIDE_0020EB08),
            oc1000_fake_20eb08,
            &OC1000_PREV_20EB08,
        );
    }

    /// Turn the shared-callee fakes on for this machine.
    pub(crate) fn oc1000_arm(c: &mut Cpu) {
        c.bus.write32(GATE, MAGIC_2);
    }

    /// Scramble the machine (the `calls` fake unwinds at a random call) and
    /// arm the shared-callee fakes; the caller sets `self` in `a0`.
    pub(crate) fn oc1000_object(c: &mut Cpu, seed: u32, salt: u64, calls: u32) {
        machine(c, seed, salt, calls);
        oc1000_arm(c);
    }













    use crate::difftest::fakes::check_reaching;



    pub(crate) use crate::game::sound::soundsys::tests::oc1600_machine;
    pub(crate) use crate::game::sound::soundsys::tests::OC1600_BASE;
    pub(crate) use crate::game::sound::soundsys::tests::OC1600_CTRL;

    /// An edge-case 64-bit register value (0, 1, -1, small, random).
    #[allow(dead_code)]
    pub(crate) fn leaf_val(r: &mut Rng) -> u64 {
        match r.next_u32() % 8 {
            0 => 0,
            1 => 1,
            2 => u64::MAX,
            3 => (r.next_u32() % 64) as u64,
            4 => sx(r.next_u32()),
            5 => r.next_u32() as u64,
            6 => 0x8000_0000,
            _ => (r.next_u32() as u64) << 32 | r.next_u32() as u64,
        }
    }

    /// Fill `size` bytes at `start` with zero / small / random words, or, when
    /// `chase` is set, with pointers (16-byte aligned) into `ptr_lo..ptr_lo + 0x200`.
    #[allow(dead_code)]
    pub(crate) fn leaf_fill(
        c: &mut Cpu,
        r: &mut Rng,
        start: u32,
        size: u32,
        chase: bool,
        ptr_lo: u32,
    ) {
        for i in 0..size / 4 {
            let w = if chase {
                ptr_lo + 16 * (r.next_u32() % 32)
            } else {
                match r.next_u32() % 4 {
                    0 => 0,
                    1 => r.next_u32() % 16,
                    _ => r.next_u32(),
                }
            };
            c.bus.write32(start + 4 * i, w);
        }
    }






    /// Next message of the popup's group (or none, then the owner's widget method), or
    /// the first unread message of the inbox (marked read) and then `ShowMessage`.
    #[test]
    fn oc1600_view_popup_show_next_matches() {
        check_reaching(
            ee::s04::f_001e58e0__generated,
            oc1600_view_popup_show_next,
            300,
            &[
                0x001e_593c,
                0x001e_596c,
                0x001e_598c,
                0x001e_599c,
                0x001e_59a8,
                0x001e_59c8,
                0x001e_59dc,
                0x001e_5a00,
            ],
            &|c, seed| {
                let h = oc1600_machine(c, seed, 0x1600_2, 8);
                let t0 = ((h & 3) % 3) as u32;
                let (obj, owner, vt) = (OC1600_BASE, OC1600_BASE + 0x400, OC1600_BASE + 0x800);
                c.g[A0][0] = obj as u64;
                c.bus.write32(obj + 0x68, t0);
                c.bus.write32(obj + 0x20, owner);
                c.bus.write32(owner + 8, vt);
                c.bus.write16(vt + 0x88, ((h >> 12) as u16) & 0x3fc);
                c.bus.write32(vt + 0x8c, fakes::FAKE + 0x10);
                // The message-state table: group t0 -> row t0 -> state (4 = a message group).
                c.bus.write32(0x004c_6c08 + 0x18 * t0 + 4, t0);
                let in_group = (h >> 3) % 3 != 0;
                c.bus
                    .write32(0x0044_1630 + 0x14 * t0, if in_group { 4 } else { 5 });
                c.bus.write32(
                    OC1600_CTRL + 0x10,
                    [0xffff_ffffu32, 3][((h >> 5) & 1) as usize],
                );
                c.bus.write32(
                    OC1600_CTRL + 0x14,
                    [0u32, 0xffff_fffd, 2][((h >> 6) % 3) as usize],
                );
            },
        );
    }
}
