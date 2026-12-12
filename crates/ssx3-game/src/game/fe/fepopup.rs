//! `src/fe/fepopup.cpp`: hand-written replacements (moved from the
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




























pub(crate) use crate::game::movie::movieplayer::at;


pub(crate) use crate::game::sound::bankmonitor::p;


use crate::guest::Addr;
use crate::ps2f::FpuF32;
use ssx3_ee as ee;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[
    (
        0x001c_7258,
        c_fe_popup_confirm_layout_body_text,
        "cFEPopupConfirm_LayoutBodyText",
    ),
    
    
    
    (
        0x001c_5c30,
        cfe_popup_confirm_transition_in,
        "cFEPopupConfirm_v07",
    ),
    
    (
        0x001c_70f0,
        cfe_popup_confirm_resize_text_widgets,
        "cFEPopupConfirm_ResizeTextWidgets",
    ),
    
    
    
    
    
    
    
    
    (
        0x001c_8628,
        c_fe_popup_confirm_get_widget_size,
        "cFEPopupConfirm_GetWidgetSize",
    ),
    
    
    (
        0x001c_9038,
        c_fe_popup_confirm_get_text_box_size_w,
        "cFEPopupConfirm_GetTextBoxSizeW",
    ),
    (
        0x001c_9210,
        c_fe_popup_confirm_get_text_box_size,
        "cFEPopupConfirm_GetTextBoxSize",
    ),
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    (
        0x001c_c7c8,
        c_keyboard_popup_type_current_key,
        "cKeyboardPopup_TypeCurrentKey",
    ),
    (
        0x001c_c848,
        c_keyboard_popup_refresh_entry_text,
        "cKeyboardPopup_RefreshEntryText",
    ),
    
    
    
    
    (
        0x001c_d2f0,
        c_keyboard_popup_on_activate,
        "cKeyboardPopup_OnActivate",
    ),
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    (
        0x001c_6d30,
        c_fe_popup_confirm_layout_text_entry,
        "cFEPopupConfirm_LayoutTextEntry",
    ),
    (
        0x001c_7388,
        c_fe_popup_confirm_layout_options,
        "cFEPopupConfirm_LayoutOptions",
    ),
    
    
    (
        0x001c_7eb0,
        c_fe_popup_confirm_layout_text_entry_box,
        "cFEPopupConfirm_LayoutTextEntryBox",
    ),
    (
        0x001c_80e8,
        c_fe_popup_confirm_desc_to_string,
        "cFEPopupConfirm_DescToString",
    ),
    (
        0x001c_8320,
        c_fe_popup_confirm_measure_desc,
        "cFEPopupConfirm_MeasureDesc",
    ),
    (
        0x001c_8678,
        c_fe_popup_confirm_layout_title,
        "cFEPopupConfirm_LayoutTitle",
    ),
    (
        0x001c_8930,
        c_fe_popup_confirm_set_widget_align,
        "cFEPopupConfirm_SetWidgetAlign",
    ),
    
    
    
    
    
    
    
    
    
    
    
    
    
    (
        0x001c_c1e0,
        c_keyboard_popup_press_key,
        "cKeyboardPopup_PressKey",
    ),
    (
        0x001c_c8d8,
        c_keyboard_popup_update_scroll_window,
        "cKeyboardPopup_UpdateScrollWindow",
    ),
    (
        0x001c_cc30,
        c_keyboard_popup_update_cursor,
        "cKeyboardPopup_UpdateCursor",
    ),
    (
        0x001c_d0d8,
        c_keyboard_popup_get_key_widget_name,
        "cKeyboardPopup_GetKeyWidgetName",
    ),
    (
        0x001c_d348,
        c_keyboard_popup_transition_in,
        "cKeyboardPopup_TransitionIn",
    ),
    (
        0x001c_d708,
        c_keyboard_popup_refresh_keys,
        "cKeyboardPopup_RefreshKeys",
    ),
    (
        0x001c_d9a0,
        c_keyboard_popup_set_special_key_label,
        "cKeyboardPopup_SetSpecialKeyLabel",
    ),
    (
        0x001c_db98,
        c_keyboard_popup_handle_input,
        "cKeyboardPopup_HandleInput",
    ),
    
    (
        0x001c_e5e0,
        keyboard_popup_append_quick_message,
        "cKeyboardPopup_AppendQuickMessage",
    ),
    (
        0x001c_8ef0,
        measure_desc_box,
        "cFEPopupConfirm_MeasureDescBox",
    ),
    (
        0x001c_93b0,
        get_desc_line_wrap_size,
        "cFEPopupConfirm_GetDescLineWrapSize",
    ),
    (
        0x001c_94b0,
        get_message_line_wrap_size_w,
        "cFEPopupConfirm_GetMessageLineWrapSizeW",
    ),
    (
        0x001c_9648,
        get_message_line_wrap_size,
        "cFEPopupConfirm_GetMessageLineWrapSize",
    ),
    (
        0x001c_97e0,
        set_wrapped_text,
        "cFEPopupConfirm_SetWrappedText",
    ),
    (0x001c_9938, word_wrap_w, "cFEPopupConfirm_WordWrapW"),
    (
        0x001c_a6a0,
        oc971_check_and_fix_text_entry,
        "cFEPopupConfirm_CheckAndFixTextEntry",
    ),
    
    
    
    
    
];

// ---------------------------------------------------------------------------
// Callees and fixed addresses.

pub(crate) mod callee {
    use super::ee;
    use super::Callee;






    pub(crate) use crate::game::dirtysock::tagsunk::callee::KEYBOARD_POPUP_UPDATE_CURSOR;


    pub(crate) use crate::game::dirtysock::tagsunk::callee::UI_STATE_ON_ACTIVATE as UI_STATE_ON_ACTIVATE_2;
















    pub(crate) use crate::game::scripter::ssxscriptengine::callee::KEYBOARD_POPUP_MASK_TEXT;
    pub(crate) use crate::game::scripter::ssxscriptengine::callee::KEYBOARD_POPUP_UPDATE_CURSOR_2;
    pub(crate) use crate::game::scripter::ssxscriptengine::callee::KEYBOARD_POPUP_UPDATE_SCROLL_WINDOW;

    pub const C0014A080: Callee = Callee {
        addr: 0x0014a080,
        f: ee::s01::BE_GetRiderCharacter,
    };

    pub const C0014A0E0: Callee = Callee {
        addr: 0x0014a0e0,
        f: ee::s01::BE_GetRiderProfile,
    };

    pub const C0014BDB8: Callee = Callee {
        addr: 0x0014bdb8,
        f: ee::s01::Bolts_GetDB,
    };

    pub const C0014D448: Callee = Callee {
        addr: 0x0014d448,
        f: ee::s01::Bolts_FindBoltIndex,
    };

    pub const C0014D988: Callee = Callee {
        addr: 0x0014d988,
        f: ee::s01::Bolts_GetCharBoltCount,
    };

    pub const C0014D998: Callee = Callee {
        addr: 0x0014d998,
        f: ee::s01::Bolts_GetCharBolts,
    };

    pub const C0014DC80: Callee = Callee {
        addr: 0x0014dc80,
        f: ee::s01::BELibrary_GetInstance,
    };

    pub const C0014DD58: Callee = Callee {
        addr: 0x0014dd58,
        f: ee::s01::BELibrary_GetInterface,
    };

    pub const C00150928: Callee = Callee {
        addr: 0x00150928,
        f: ee::s01::BEEconInt_GetMoney,
    };

    pub const C00150B48: Callee = Callee {
        addr: 0x00150b48,
        f: ee::s01::BEEconInt_SpendMoney,
    };

    pub const C00151C48: Callee = Callee {
        addr: 0x00151c48,
        f: ee::s01::BE_SetCharProfileBoltOwned,
    };

    pub const C001535C0: Callee = Callee {
        addr: 0x001535c0,
        f: ee::s01::BEMissionInt_CountCollectedOnPeak,
    };

    pub const C001543E0: Callee = Callee {
        addr: 0x001543e0,
        f: ee::s01::BEMissionInt_CountCompletedOnPeak,
    };

    pub const C00156988: Callee = Callee {
        addr: 0x00156988,
        f: ee::s01::BE_RestoreCharacter,
    };

    pub const C00156A60: Callee = Callee {
        addr: 0x00156a60,
        f: ee::s01::BERewardInt_IsBetterPlace,
    };

    pub const C001577E0: Callee = Callee {
        addr: 0x001577e0,
        f: ee::s01::BERewardInt_IsPeakFullyCompleted,
    };

    pub const C00157BF0: Callee = Callee {
        addr: 0x00157bf0,
        f: ee::s01::BERewardInt_IsPeakGoalComplete,
    };

    pub const C00158910: Callee = Callee {
        addr: 0x00158910,
        f: ee::s01::BERewardInt_GetEventBestPlace,
    };

    pub const C001589B0: Callee = Callee {
        addr: 0x001589b0,
        f: ee::s01::BERewardInt_GetCollectibleTier,
    };

    pub const C00158A50: Callee = Callee {
        addr: 0x00158a50,
        f: ee::s01::BERewardInt_GetMissionTier,
    };

    pub const C00158AF0: Callee = Callee {
        addr: 0x00158af0,
        f: ee::s01::BERewardInt_HasPointsTier,
    };

    pub const C00158C80: Callee = Callee {
        addr: 0x00158c80,
        f: ee::s01::BERewardInt_GetNextCollectibleThreshold,
    };

    pub const C00158D58: Callee = Callee {
        addr: 0x00158d58,
        f: ee::s01::BERewardInt_GetNextMissionThreshold,
    };

    pub const C00159170: Callee = Callee {
        addr: 0x00159170,
        f: ee::s01::BERewardInt_GrantMedalReward,
    };

    pub const C00159CD0: Callee = Callee {
        addr: 0x00159cd0,
        f: ee::s01::BERewardInt_GrantReward,
    };

    pub const C0015A2E0: Callee = Callee {
        addr: 0x0015a2e0,
        f: ee::s01::BERewardInt_IsRewardGranted,
    };

    pub const C0016C6B0: Callee = Callee {
        addr: 0x0016c6b0,
        f: ee::s02::ActiveCameraTriggerList_Find,
    };

    pub const C0016C718: Callee = Callee {
        addr: 0x0016c718,
        f: ee::s02::ActiveCameraTriggerList_Add,
    };

    pub const C00176890: Callee = Callee {
        addr: 0x00176890,
        f: ee::s02::CameraTriggerMan_CollectOctreeNodeTriggers,
    };

    pub const C0017F500: Callee = Callee {
        addr: 0x0017f500,
        f: ee::s02::DebugMenuModule_DrawCursorTrail,
    };

    pub const C0019E2B0: Callee = Callee {
        addr: 0x0019e2b0,
        f: ee::s03::BoltFile_GetData,
    };

    pub const C0019F878: Callee = Callee {
        addr: 0x0019f878,
        f: ee::s03::FEModule_RiderPreviewFindTexture,
    };


    pub const C001C84A8: Callee = Callee {
        addr: 0x001c84a8,
        f: ee::s03::cFEPopupConfirm_MeasureLine,
    };

    pub const C001C8568: Callee = Callee {
        addr: 0x001c8568,
        f: ee::s03::cFEPopupConfirm_MeasureLineW,
    };

    pub const C001C9B68: Callee = Callee {
        addr: 0x001c9b68,
        f: ee::s03::cFEPopupConfirm_AccumulateSize,
    };






    pub const C001D32E0: Callee = Callee {
        addr: 0x001d32e0,
        f: ee::s04::cFEStateMountainRoom_ShowImage,
    };



    pub const C001E91A8: Callee = Callee {
        addr: 0x001e91a8,
        f: ee::s04::HUD_GetElemColor,
    };

    pub const C001E91F8: Callee = Callee {
        addr: 0x001e91f8,
        f: ee::s04::HUD_GetElemPos,
    };

    pub const C001E9290: Callee = Callee {
        addr: 0x001e9290,
        f: ee::s04::HUD_GetElemScale,
    };

    pub const C001F10F8: Callee = Callee {
        addr: 0x001f10f8,
        f: ee::s04::HUD_AlignElemPos,
    };

    pub const C0020E900: Callee = Callee {
        addr: 0x0020e900,
        f: ee::s05::cOVStateOverlay_Update,
    };

    pub const C00227F80: Callee = Callee {
        addr: 0x00227f80,
        f: ee::s05::MCManager_Get,
    };

    pub const C00231F80: Callee = Callee {
        addr: 0x00231f80,
        f: ee::s06::LoadIndicator_Advance,
    };

    pub const C00238BF8: Callee = Callee {
        addr: 0x00238bf8,
        f: ee::s06::GameModeMan_SortByTime,
    };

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

    pub const C0028BB10: Callee = Callee {
        addr: 0x0028bb10,
        f: ee::s07::SndBankMan_dtor,
    };

    pub const C002913D8: Callee = Callee {
        addr: 0x002913d8,
        f: ee::s07::SSXAudioSystem_StopAmbienceLoop,
    };

    pub const C003457C8: Callee = Callee {
        addr: 0x003457c8,
        f: ee::s11::ParticleModifier_BaseCtor_2,
    };

    pub const C00358020: Callee = Callee {
        addr: 0x00358020,
        f: ee::s11::MultiParticle_CreateEmitter,
    };

    pub const C00362478: Callee = Callee {
        addr: 0x00362478,
        f: ee::s12::GsPkt_AddAlpha,
    };

    pub const C003625C0: Callee = Callee {
        addr: 0x003625c0,
        f: ee::s12::GsPkt_AddClamp,
    };

    pub const C00362660: Callee = Callee {
        addr: 0x00362660,
        f: ee::s12::GsPkt_AddZbuf,
    };

    pub const C003626D8: Callee = Callee {
        addr: 0x003626d8,
        f: ee::s12::GsPkt_AddTest,
    };

    pub const C003627A8: Callee = Callee {
        addr: 0x003627a8,
        f: ee::s12::GsPkt_Finish,
    };

    pub const C00364CD0: Callee = Callee {
        addr: 0x00364cd0,
        f: ee::s12::DeferMan_EmitMaterialSetup,
    };

    pub const C00366CE0: Callee = Callee {
        addr: 0x00366ce0,
        f: ee::s12::VramHeap_Alloc,
    };

    pub const C00368170: Callee = Callee {
        addr: 0x00368170,
        f: ee::s12::TexMan_EmitImageUpload,
    };

    pub const C003684F0: Callee = Callee {
        addr: 0x003684f0,
        f: ee::s12::TexMan_EmitClutUpload,
    };

    pub const C00368970: Callee = Callee {
        addr: 0x00368970,
        f: ee::s12::TexMan_EmitTex0,
    };

    pub const C0038F460: Callee = Callee {
        addr: 0x0038f460,
        f: ee::s12::SprStream_BeginBlock,
    };

    pub const C0038F668: Callee = Callee {
        addr: 0x0038f668,
        f: ee::s12::SprStream_EndBlockAligned,
    };

    pub const C0039C870: Callee = Callee {
        addr: 0x0039c870,
        f: ee::s13::UIScreen_StartThread,
    };

    pub const C0039FF78: Callee = Callee {
        addr: 0x0039ff78,
        f: ee::s13::UIObject_GetEventThread,
    };

    pub const C003B1300: Callee = Callee {
        addr: 0x003b1300,
        f: ee::s13::MPEG2_Get_Bits,
    };

    pub const C003B2360: Callee = Callee {
        addr: 0x003b2360,
        f: ee::s13::MPEG2_marker_bit,
    };
}

/// Cross-shard call targets (the generator emits `call_indirect` for them).
pub(crate) mod table {

}

/// `GetHashValue32` (0x317670) and the UI object lookups, which the generator
/// emitted as cross-shard `call_indirect`s.
pub(crate) mod table_callee {




}

/// Addresses the generator emitted as `call_indirect` (outside the shard's
/// own direct-call set, so no readable alias is needed here).
pub(crate) mod addr {

}

// ---------------------------------------------------------------------------
// Front-end popup confirm.





// ---------------------------------------------------------------------------
// The `v24` widget-forwarding popups.


/// See [`c_keyboard_popup_v24`]: `flag_off` is the "popup is open" field.
pub(crate) fn widget_v24(c: &mut Cpu, flag_off: u32, ret: u32) -> Flow {
    c.cycles += 5;
    let frame = Frame::open(c, 0x10);
    frame.save_ra(c, 0);
    let self_ = abi::r32(c, A0);
    c.g[V0][0] = Addr(self_.wrapping_add(flag_off)).lw(c);
    let closed = c.g[V0][0] == 0;
    c.g[V0][0] = 0;
    if closed {
        c.cycles += 1;
        frame.restore_ra(c, 0);
        c.cycles += 2;
        frame.close(c);
        return Ok(());
    }
    c.cycles += 3;
    c.g[A3][0] = Addr(self_.wrapping_add(0x20)).lw(c);
    let no_widget = c.g[A3][0] == 0;
    frame.restore_ra(c, 0);
    if no_widget {
        c.cycles += 2;
        frame.close(c);
        return Ok(());
    }
    c.cycles += 7;
    let widget = abi::r32(c, A3);
    c.g[V1][0] = Addr(widget.wrapping_add(8)).lw(c);
    let vtable = c.g[V1][0] as u32;
    c.g[A0][0] = Addr(vtable.wrapping_add(0xc0)).lh(c);
    c.g[V0][0] = Addr(vtable.wrapping_add(0xc4)).lw(c);
    let target = c.g[V0][0] as u32;
    c.g[A0][0] = sx(widget.wrapping_add(abi::r32(c, A0)));
    call_ptr(c, target, ret)?;
    frame.restore_ra(c, 0);
    c.cycles += 2;
    frame.close(c);
    Ok(())
}

/// `void cFEPopupConfirm_GetWidgetSize(self, widget, out)` (0x1c8628): ask the
/// widget for its size (vtable 0xa0/0xa4, written through the stack
/// argument), then store the two floats at `out+8`/`out+0xc`.
pub fn c_fe_popup_confirm_get_widget_size(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 19;
        let frame = Frame::open(c, 0x30);
        c.g[A0][0] = c.g[A1][0];
        frame.save(c, S0, 0x20);
        c.g[A1][0] = c.g[SP][0];
        frame.save_ra(c, 0x10);
        c.g[S0][0] = c.g[A2][0];
        let widget = c.g[A0][0] as u32;
        c.g[V0][0] = Addr(widget).off(8).lw(c);
        let vt = c.g[V0][0] as u32;
        c.g[V1][0] = Addr(vt).off(0xa0).lh(c);
        c.g[A2][0] = Addr(vt).off(0xa4).lw(c);
        let target = c.g[A2][0] as u32;
        c.g[RA][0] = sx(0x001c_8654);
        c.g[A0][0] = sx(widget.wrapping_add(c.g[V1][0] as u32));
        call_ptr(c, target, 0x001c_8654)?;
        c.lwc1(0, c.g[SP][0] as u32);
        c.lwc1(1, (c.g[SP][0] as u32).wrapping_add(4));
        c.swc1(0, (c.g[S0][0] as u32).wrapping_add(8));
        c.swc1(1, (c.g[S0][0] as u32).wrapping_add(0xc));
        frame.restore(c, S0, 0x20);
        c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x10));
        frame.close(c);
        Ok(())
    })
}


// ---------------------------------------------------------------------------
// Keyboard popup: enabled-key steppers.






/// `void cKeyboardPopup_OnActivate(self, arg)` (0x1cd2f0): step the cursor
/// counter down at its limit, update the cursor, then activate.
pub fn c_keyboard_popup_on_activate(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 9;
        let frame = Frame::open(c, 0x30);
        frame.save(c, S0, 0x20);
        frame.save(c, S1, 0x10);
        c.g[S0][0] = c.g[A0][0];
        frame.save_ra(c, 0);
        c.g[V1][0] = Addr(r32(c, S0)).off(0x134).lw(c);
        c.g[V0][0] = Addr(r32(c, S0)).off(0x60).lw(c);
        let at_limit = c.g[V1][0] == c.g[V0][0];
        c.g[S1][0] = c.g[A1][0];
        if at_limit {
            c.cycles += 2;
            c.g[V0][0] = sx(r32(c, V1).wrapping_sub(1));
            Addr(p(r32(c, S0), 0x134)).sw(c, c.g[V0][0]);
        }
        c.cycles += 10;
        c.g[RA][0] = sx(0x001c_d324);
        c.g[A0][0] = c.g[S0][0];
        callee::KEYBOARD_POPUP_UPDATE_CURSOR.call(c, 0x001c_d324)?;
        c.g[A0][0] = c.g[S0][0];
        c.g[RA][0] = sx(0x001c_d330);
        c.g[A1][0] = c.g[S1][0];
        call_ptr(c, callee::UI_STATE_ON_ACTIVATE_2, 0x001c_d330)?;
        frame.restore(c, S0, 0x20);
        frame.restore(c, S1, 0x10);
        frame.restore_ra(c, 0);
        frame.close(c);
        Ok(())
    })
}

















/// `lhu`/`lbu`-free byte load helpers used below.
#[inline(always)]
pub(crate) fn lb(c: &mut Cpu, a: u32) -> u64 {
    c.lb(a)
}

/// `void cKeyboardPopup_TypeCurrentKey(cKeyboardPopup* p)` (0x001cc7c8):
/// insert the current keyboard character (the shifted row when the key is
/// shifted) into the popup's text field.
pub fn c_keyboard_popup_type_current_key(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 6;
        c.g[SP][0] = sx(sp(c).wrapping_sub(0x10));
        c.sd(sp(c), c.g[RA][0]);
        let base = c.g[A0][0] as u32;
        c.g[V0][0] = c.lw(base.wrapping_add(0x68));
        c.g[V1][0] = c.lw(base.wrapping_add(0x6c));
        let no_shift = c.g[V1][0] == 0;
        c.g[V0][0] = (0 < c.g[V0][0]) as u64;
        if no_shift {
            c.cycles += 1;
            c.g[V1][0] = (0 < c.g[V0][0]) as u64;
        } else {
            c.cycles += 2;
            c.g[V1][0] = c.g[V0][0] ^ 1;
        }
        c.cycles += 5;
        c.g[A1][0] = c.lw(base.wrapping_add(0x140));
        c.g[V0][0] = sx((c.g[A1][0] as u32).wrapping_sub(0xf));
        c.g[V0][0] = (c.g[V0][0] < 0xc) as u64;
        if c.g[V0][0] != 0 {
            c.cycles += 2;
            c.g[V0][0] = c.lw(base.wrapping_add(0x6c));
            c.g[V1][0] = c.g[V0][0] ^ 1;
        }
        c.cycles += 2;
        let shifted = c.g[V1][0] == 0;
        c.g[V0][0] = sx(0x0044_0000);
        if !shifted {
            c.cycles += 6;
            c.g[V0][0] = sx(0x0044_1390);
            c.g[V0][0] = sx((c.g[A1][0] as u32).wrapping_add(c.g[V0][0] as u32));
            c.g[A1][0] = c.lb(c.g[V0][0] as u32);
            call_ptr(c, 0x001c_c620, 0x001c_c820)?; // cKeyboardPopup_InsertChar
        } else {
            c.cycles += 6;
            c.g[V0][0] = sx(0x0044_13e8);
            c.g[V0][0] = sx((c.g[A1][0] as u32).wrapping_add(c.g[V0][0] as u32));
            c.g[A1][0] = c.lb(c.g[V0][0] as u32);
            call_ptr(c, 0x001c_c620, 0x001c_c83c)?; // cKeyboardPopup_InsertChar
        }
        c.g[RA][0] = c.ld(sp(c));
        c.cycles += 2;
        c.g[SP][0] = sx(sp(c).wrapping_add(0x10));
        abi::ret(c);
        Ok(())
    })
}


// ---------------------------------------------------------------------------
// FE / UI constructors and helpers.


// ---------------------------------------------------------------------------
// Front-end keyboard.

/// `void cKeyboardPopup_RefreshEntryText(cKeyboardPopup* self)`
/// (0x1cc848): refresh the popup's scroll window, look its text object up by
/// the entry's hash name and push the (masked) entry text into it.
pub fn c_keyboard_popup_refresh_entry_text(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 15;
        let frame = Frame::open(c, 0x30);
        frame.save(c, S0, 0x20);
        frame.save(c, S1, 0x10);
        frame.save_ra(c, 0);
        c.g[S0][0] = c.g[A0][0];
        callee::KEYBOARD_POPUP_UPDATE_SCROLL_WINDOW.call(c, 0x001c_c860)?;
        c.g[A0][0] = 0x0046_0000;
        c.g[A0][0] = sx(r32(c, A0).wrapping_add(0x6530));
        call_ptr(c, 0x0031_7670, 0x001c_c86c)?;
        c.g[A0][0] = Addr(p(r32(c, S0), 0x40)).lw(c);
        c.g[A1][0] = c.g[V0][0];
        call_ptr(c, 0x0039_d860, 0x001c_c878)?;
        c.g[S1][0] = c.g[V0][0];
        if c.g[S1][0] != 0 {
            c.cycles += 3;
            c.g[V0][0] = Addr(p(r32(c, S0), 0x70)).lw(c);
            c.g[A0][0] = c.g[S1][0];
            if c.g[V0][0] != 0 {
                c.cycles += 8;
                c.g[A0][0] = c.g[S0][0];
                c.g[A1][0] = sx(p(r32(c, S0), 0xb4));
                callee::KEYBOARD_POPUP_MASK_TEXT.call(c, 0x001c_c89c)?;
                c.g[A0][0] = c.g[S1][0];
                c.g[A1][0] = sx(p(r32(c, S0), 0xf4));
                call_ptr(c, 0x003a_0c50, 0x001c_c8a8)?;
            } else {
                c.cycles += 2;
                c.g[A1][0] = sx(p(r32(c, S0), 0xb4));
                call_ptr(c, 0x003a_0c50, 0x001c_c8b8)?;
            }
        }
        c.cycles += 7;
        c.g[A0][0] = c.g[S0][0];
        callee::KEYBOARD_POPUP_UPDATE_CURSOR_2.call(c, 0x001c_c8c0)?;
        frame.restore(c, S0, 0x20);
        frame.restore(c, S1, 0x10);
        frame.restore_ra(c, 0);
        frame.close(c);
        Ok(())
    })
}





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

/// One child-widget resize pass of `cFEPopupConfirm_ResizeTextWidgets`: asks
/// the widget for its two sizes, stores the non-zero ones into the stack size
/// vector and calls the widget's resize method.
pub(crate) fn resize_child(
    c: &mut Cpu,
    widget_slot: u32,
    first_charge: u64,
    resize_arg: u64,
    ret1: u32,
    ret2: u32,
) -> crate::call::Flow {
    let obj = c.g[S1][0] as u32;
    c.g[A2][0] = c.lw(p(obj, widget_slot));
    c.g[A1][0] = c.g[SP][0];
    if c.g[A2][0] == 0 {
        return Ok(());
    }
    c.cycles += first_charge;
    c.g[V0][0] = c.lw(p(c.g[A2][0] as u32, 8));
    c.g[A0][0] = c.lh(p(c.g[V0][0] as u32, 0xa0));
    c.g[V1][0] = c.lw(p(c.g[V0][0] as u32, 0xa4));
    let t = c.g[V1][0] as u32;
    c.g[A0][0] = sx(c.g[A2][0] as u32 + c.g[A0][0] as u32);
    call_ptr(c, t, ret1)?;
    let size = c.g[S0][0] as u32;
    c.lwc1(0, size);
    c.mtc1(0, 1);
    c.c_eq_s(0, 1);
    if !c.fcc() {
        c.swc1(0, c.g[SP][0] as u32);
    }
    c.cycles += 5;
    c.lwc1(0, p(size, 4));
    c.c_eq_s(0, 1);
    if !c.fcc() {
        c.swc1(0, p(c.g[SP][0] as u32, 4));
    }
    c.cycles += 7;
    c.g[A2][0] = c.lw(p(obj, widget_slot));
    c.g[A1][0] = resize_arg;
    c.g[V0][0] = c.lw(p(c.g[A2][0] as u32, 8));
    c.g[A0][0] = c.lh(p(c.g[V0][0] as u32, 0xa8));
    c.g[V1][0] = c.lw(p(c.g[V0][0] as u32, 0xac));
    let t = c.g[V1][0] as u32;
    c.g[A0][0] = sx(c.g[A2][0] as u32 + c.g[A0][0] as u32);
    call_ptr(c, t, ret2)
}

/// `void cFEPopupConfirm_ResizeTextWidgets(cFEPopupConfirm* self,
/// const Vec2* size)` (0x1c70f0).
///
/// Re-lays out the popup's three text widgets to the given size, then asks the
/// popup to resize itself. The size vector is rebuilt on the stack, skipping
/// zero components.
pub fn cfe_popup_confirm_resize_text_widgets(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 8;
        let frame = Frame::open(c, 0x40);
        frame.save(c, 16, 0x30);
        frame.save(c, 17, 0x20);
        let obj = c.g[A0][0] as u32;
        frame.save_ra(c, 0x10);
        c.g[S1][0] = sx(obj);
        c.g[A2][0] = c.lw(p(obj, 0x74));
        let size = c.g[A1][0] as u32;
        c.g[S0][0] = sx(size);
        if c.g[A2][0] != 0 {
            c.cycles += 12;
            c.g[V0][0] = c.lw(p(c.g[A2][0] as u32, 8));
            c.g[A1][0] = c.g[SP][0];
            c.g[A0][0] = c.lh(p(c.g[V0][0] as u32, 0xa0));
            c.g[V1][0] = c.lw(p(c.g[V0][0] as u32, 0xa4));
            let t = c.g[V1][0] as u32;
            c.g[A0][0] = sx(c.g[A2][0] as u32 + c.g[A0][0] as u32);
            call_ptr(c, t, 0x001c_7128)?;
            c.lwc1(0, size);
            c.mtc1(0, 1);
            c.c_eq_s(0, 1);
            if !c.fcc() {
                c.swc1(0, c.g[SP][0] as u32);
            }
            c.cycles += 5;
            c.lwc1(0, p(size, 4));
            c.c_eq_s(0, 1);
            if !c.fcc() {
                c.swc1(0, p(c.g[SP][0] as u32, 4));
            }
            c.cycles += 7;
            c.g[A2][0] = c.lw(p(obj, 0x74));
            c.g[A1][0] = sx(size);
            c.g[V0][0] = c.lw(p(c.g[A2][0] as u32, 8));
            c.g[A0][0] = c.lh(p(c.g[V0][0] as u32, 0xa8));
            c.g[V1][0] = c.lw(p(c.g[V0][0] as u32, 0xac));
            let t = c.g[V1][0] as u32;
            c.g[A0][0] = sx(c.g[A2][0] as u32 + c.g[A0][0] as u32);
            call_ptr(c, t, 0x001c_7170)?;
        }

        c.cycles += 3;
        let size_vec = c.g[SP][0];
        resize_child(c, 0x78, 11, size_vec, 0x001c_7190, 0x001c_71d8)?;
        c.cycles += 3;
        resize_child(c, 0x7c, 11, c.g[S0][0], 0x001c_71f8, 0x001c_7240)?;

        c.cycles += 5;
        frame.restore(c, 16, 0x30);
        frame.restore(c, 17, 0x20);
        frame.restore_ra(c, 0x10);
        frame.close(c);
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// Front-end popup background placement.




/// `cFEPopupConfirm_LayoutBodyText` (0x001c7258): lay out the popup's body
/// text: copy the body rect at `a1` into position (+0x260..+0x26c), add the
/// line-spacing at `self+0x264` to its `y`, and store the result in the text
/// widget `self+0x74`; then, when the optional second widget at `self+0x2cc`
/// exists, re-wrap the text to the width from `cFEPopupConfirm_GetDescLineWrapSize`
/// (`cFEPopupConfirm_ResizeTextWidgets` when the height overflowed), write it
/// with `cFEPopupConfirm_SetWrappedText` and align it with
/// `cFEPopupConfirm_SetWidgetAlign`.
pub fn c_fe_popup_confirm_layout_body_text(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 9;
        let frame = Frame::open(c, 0x60);
        frame.save(c, S0, 0x50);
        frame.save(c, S1, 0x40);
        c.g[S0][0] = c.g[A0][0];
        frame.save(c, S2, 0x30);
        frame.save_ra(c, 0x20);
        c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x74));
        let no_widget = c.g[V0][0] == 0;
        if !no_widget {
            c.cycles += 19;
            c.ldl(3, (c.g[S0][0] as u32).wrapping_add(0x1bf));
            c.ldr(3, (c.g[S0][0] as u32).wrapping_add(0x1b8));
            c.g[A0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x1c0));
            c.sdl(3, (c.g[SP][0] as u32).wrapping_add(0x7));
            c.sdr(3, c.g[SP][0] as u32);
            c.sw((c.g[SP][0] as u32).wrapping_add(0x8), c.g[A0][0]);
            c.lwc1(0, (c.g[S0][0] as u32).wrapping_add(0x264));
            c.lwc1(1, (c.g[SP][0] as u32).wrapping_add(0x4));
            c.add_s(1, 1, 0);
            c.swc1(1, (c.g[SP][0] as u32).wrapping_add(0x4));
            c.ldl(8, (c.g[SP][0] as u32).wrapping_add(0x7));
            c.ldr(8, c.g[SP][0] as u32);
            c.g[T1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x8));
            c.sdl(8, (c.g[V0][0] as u32).wrapping_add(0x4b));
            c.sdr(8, (c.g[V0][0] as u32).wrapping_add(0x44));
            c.sw((c.g[V0][0] as u32).wrapping_add(0x4c), c.g[T1][0]);
            c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x2cc));
            let has_second = c.g[V0][0] != 0;
            c.g[S2][0] = sx((c.g[A1][0] as u32).wrapping_add(0x4));
            if has_second {
                c.cycles += 19;
                c.g[S1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x10));
                c.g[V0][0] = 0x50_0000;
                c.g[A0][0] = c.g[S0][0];
                c.g[A1][0] = c.g[S2][0];
                c.g[V1][0] = sx((c.g[V0][0] as u32).wrapping_sub(0xf28));
                c.ldl(7, (c.g[V1][0] as u32).wrapping_add(0x7));
                c.ldr(7, c.g[V1][0] as u32);
                c.g[T0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x8));
                c.sdl(7, (c.g[SP][0] as u32).wrapping_add(0x17));
                c.sdr(7, (c.g[SP][0] as u32).wrapping_add(0x10));
                c.sw((c.g[SP][0] as u32).wrapping_add(0x18), c.g[T0][0]);
                c.g[RA][0] = sx(0x001c_72fc);
                c.g[A2][0] = c.g[S1][0];
                call_ptr(c, 0x001c_93b0, 0x001c_72fc)?;
                c.lwc1(1, (c.g[SP][0] as u32).wrapping_add(0x10));
                c.lwc1(0, (c.g[S0][0] as u32).wrapping_add(0x260));
                c.c_lt_s(0, 1);
                let skip_resize = !c.fcc();
                c.g[A1][0] = c.g[S1][0];
                if !skip_resize {
                    c.cycles += 2;
                    c.g[RA][0] = sx(0x001c_731c);
                    c.g[A0][0] = c.g[S0][0];
                    call_ptr(c, 0x001c_70f0, 0x001c_731c)?;
                }
            }
            c.cycles += 10;
            c.g[AT][0] = 0x4120_0000;
            c.mtc1(1, 12); // f12 = 10.0
            c.g[A1][0] = c.g[S2][0];
            c.g[A0][0] = c.g[S0][0];
            c.g[A2][0] = sx((c.g[S0][0] as u32).wrapping_add(0x260));
            c.g[RA][0] = sx(0x001c_7338);
            c.g[A3][0] = 0x1;
            call_ptr(c, 0x001c_97e0, 0x001c_7338)?;
            c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x2cc));
            let done = c.g[V0][0] == 0;
            c.g[A0][0] = c.g[S0][0];
            if !done {
                c.cycles += 4;
                c.g[A1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x74));
                c.mtc1(0, 12);
                c.g[RA][0] = sx(0x001c_7354);
                c.g[A2][0] = 0x11;
                call_ptr(c, 0x001c_8930, 0x001c_7354)?;
            }
        }
        c.cycles += 12;
        c.ldl(4, (c.g[S0][0] as u32).wrapping_add(0x267));
        c.ldr(4, (c.g[S0][0] as u32).wrapping_add(0x260));
        c.g[A1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x268));
        c.sdl(4, (c.g[S0][0] as u32).wrapping_add(0x28b));
        c.sdr(4, (c.g[S0][0] as u32).wrapping_add(0x284));
        c.sw((c.g[S0][0] as u32).wrapping_add(0x28c), c.g[A1][0]);
        frame.restore(c, S0, 0x50);
        frame.restore(c, S1, 0x40);
        frame.restore(c, S2, 0x30);
        frame.restore_ra(c, 0x20);
        frame.close(c);
        Ok(())
    });
}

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

/// `lhu`.
#[inline(always)]
pub(crate) fn lhu(c: &mut Cpu, a: u32) -> u64 {
    c.lhu(a)
}

/// `sh`.
#[inline(always)]
pub(crate) fn sh(c: &mut Cpu, a: u32, v: u64) {
    c.sh(a, v);
}

/// `sb`.
#[inline(always)]
pub(crate) fn sb(c: &mut Cpu, a: u32, v: u64) {
    c.sb(a, v);
}

/// `ld`.
#[inline(always)]
pub(crate) fn ld(c: &mut Cpu, a: u32) -> u64 {
    c.ld(a)
}

/// `lq`.
#[inline(always)]
pub(crate) fn lq(c: &mut Cpu, rt: usize, a: u32) {
    c.lq(rt, a);
}

/// `sq`.
#[inline(always)]
pub(crate) fn sq(c: &mut Cpu, rt: usize, a: u32) {
    c.sq(rt, a);
}


/// `void func_001C9210(void* self, void* text, const char* str, float* size)`
/// (0x1c9210): measure a popup text box for a `\n`/`\\`-separated string: split
/// it into lines, measure each line with the text object, accumulate the size
/// (adding 3 pixels per line break) and free the temporary buffer.
pub fn c_fe_popup_confirm_get_text_box_size(c: &mut Cpu) {
    let frame = Frame::open(c, 0xc0);
    'b_1c933c: {
        c.cycles += 33;
        frame.save(c, S4, 0x60);
        frame.save(c, S7, 0x30);
        c.g[S4][0] = c.g[A0][0];
        frame.save(c, S2, 0x80);
        c.g[S7][0] = c.g[A2][0];
        frame.save(c, S5, 0x50);
        c.g[S2][0] = c.g[A3][0];
        frame.save(c, S0, 0xa0);
        c.g[S5][0] = c.g[A1][0];
        frame.save(c, S1, 0x90);
        c.g[A0][0] = c.g[S7][0];
        frame.save(c, S3, 0x70);
        c.g[S0][0] = 0u64;
        frame.save(c, S6, 0x40);
        c.g[S3][0] = 0u64;
        sq(c, 30, at(c, SP, 0x20));
        frame.save_ra(c, 0x10);
        c.g[RA][0] = sx(0x001c9260);
        c.swc1(20, at(c, SP, 0xb0));
        if call_ptr(c, 0x00416810, 0x001c9260).is_err() {
            return;
        }
        c.g[A1][0] = 0x460000;
        c.g[A0][0] = sx(at(c, V0, 0x1));
        c.g[A1][0] = sx(at(c, A1, 0x60d8));
        c.g[A2][0] = 0x100;
        c.g[RA][0] = sx(0x001c9278);
        c.g[A3][0] = 0u64;
        if call_ptr(c, 0x00317e30, 0x001c9278).is_err() {
            return;
        }
        c.g[S1][0] = c.g[V0][0];
        c.g[A0][0] = c.g[S7][0];
        c.g[RA][0] = sx(0x001c9288);
        sb(c, r32(c, S1), 0u64);
        if call_ptr(c, 0x00416810, 0x001c9288).is_err() {
            return;
        }
        c.g[S6][0] = c.g[V0][0];
        let t = (c.g[S6][0] as i64) <= 0;
        c.g[V0][0] = sx(r32(c, S7).wrapping_add(r32(c, S3)));
        if t {
            break 'b_1c933c;
        } else {
            c.cycles += 3;
            c.g[AT][0] = 0x40400000;
            c.mtc1(1, 20);
            c.g[FP][0] = 0xd;
            'l_1c92a0: loop {
                'b_1c9330: {
                    'b_1c9324: {
                        'b_1c9300: {
                            'b_1c92dc: {
                                c.cycles += 5;
                                c.g[A0][0] = lb(c, at(c, V0, 0x1));
                                c.g[V1][0] = lb(c, r32(c, V0));
                                c.g[V0][0] = 0x5c;
                                let t = c.g[V1][0] != c.g[V0][0];

                                if t {
                                    break 'b_1c92dc;
                                } else {
                                    c.cycles += 2;
                                    let t = c.g[A0][0] != c.g[V1][0];
                                    c.g[V0][0] = sx(r32(c, S1).wrapping_add(r32(c, S0)));
                                    if t {
                                        break 'b_1c92dc;
                                    } else {
                                        c.cycles += 8;
                                        c.g[A0][0] = c.g[S4][0];
                                        sb(c, r32(c, V0), 0u64);
                                        c.g[A1][0] = c.g[S5][0];
                                        c.g[A2][0] = c.g[S1][0];
                                        c.g[RA][0] = sx(0x001c92d4);
                                        c.g[A3][0] = c.g[SP][0];
                                        if callee::C001C84A8.call(c, 0x001c92d4).is_err() {
                                            return;
                                        }
                                        let t = true;
                                        c.g[S3][0] = sx(at(c, S3, 0x2));
                                        if t {
                                            break 'b_1c9300;
                                        } else {
                                            break 'b_1c92dc;
                                        }
                                    }
                                }
                            }
                            c.cycles += 2;
                            let t = c.g[V1][0] != c.g[FP][0];
                            c.g[V0][0] = sx(r32(c, S1).wrapping_add(r32(c, S0)));
                            if t {
                                break 'b_1c9324;
                            } else {
                                c.cycles += 7;
                                c.g[A0][0] = c.g[S4][0];
                                sb(c, r32(c, V0), 0u64);
                                c.g[A1][0] = c.g[S5][0];
                                c.g[A2][0] = c.g[S1][0];
                                c.g[RA][0] = sx(0x001c92fc);
                                c.g[A3][0] = c.g[SP][0];
                                if callee::C001C84A8.call(c, 0x001c92fc).is_err() {
                                    return;
                                }
                                c.g[S3][0] = sx(at(c, S3, 0x1));
                                break 'b_1c9300;
                            }
                        }
                        c.cycles += 9;
                        c.g[A0][0] = c.g[S4][0];
                        c.g[A1][0] = c.g[S2][0];
                        c.g[A2][0] = c.g[SP][0];
                        c.g[RA][0] = sx(0x001c9314);
                        c.g[S0][0] = 0u64;
                        if callee::C001C9B68.call(c, 0x001c9314).is_err() {
                            return;
                        }
                        c.lwc1(0, at(c, S2, 0x4));
                        c.add_s(0, 0, 20);
                        let t = true;
                        c.swc1(0, at(c, S2, 0x4));
                        if t {
                            break 'b_1c9330;
                        } else {
                            break 'b_1c9324;
                        }
                    }
                    c.cycles += 3;
                    c.g[S3][0] = sx(at(c, S3, 0x1));
                    sb(c, r32(c, V0), c.g[V1][0]);
                    c.g[S0][0] = sx(at(c, S0, 0x1));
                    break 'b_1c9330;
                }
                c.cycles += 3;
                c.g[V0][0] = ((c.g[S3][0] as i64) < (c.g[S6][0] as i64)) as u64;
                let t = c.g[V0][0] != 0u64;
                c.g[V0][0] = sx(r32(c, S7).wrapping_add(r32(c, S3)));
                if t {
                    if event_due(c) {
                        deliver_event_here(c, 0x001c92a0);
                    }
                    continue 'l_1c92a0;
                } else {
                    break 'b_1c933c;
                }
            }
        }
    }
    'b_1c936c: {
        c.cycles += 2;
        let t = c.g[S0][0] == 0u64;
        c.g[V0][0] = sx(r32(c, S1).wrapping_add(r32(c, S0)));
        if t {
            break 'b_1c936c;
        } else {
            c.cycles += 10;
            c.g[A1][0] = c.g[S5][0];
            c.g[A0][0] = c.g[S4][0];
            c.g[A2][0] = c.g[S1][0];
            sb(c, r32(c, V0), 0u64);
            c.g[RA][0] = sx(0x001c935c);
            c.g[A3][0] = c.g[SP][0];
            if callee::C001C84A8.call(c, 0x001c935c).is_err() {
                return;
            }
            c.g[A0][0] = c.g[S4][0];
            c.g[A1][0] = c.g[S2][0];
            c.g[RA][0] = sx(0x001c936c);
            c.g[A2][0] = c.g[SP][0];
            if callee::C001C9B68.call(c, 0x001c936c).is_err() {
                return;
            }
            break 'b_1c936c;
        }
    }
    'b_1c9380: {
        c.cycles += 2;
        let t = c.g[S1][0] == 0u64;
        frame.restore(c, S0, 0xa0);
        if t {
            break 'b_1c9380;
        } else {
            c.cycles += 3;
            c.g[RA][0] = sx(0x001c937c);
            c.g[A0][0] = c.g[S1][0];
            if call_ptr(c, 0x00317e98, 0x001c937c).is_err() {
                return;
            }
            frame.restore(c, S0, 0xa0);
            break 'b_1c9380;
        }
    }
    c.cycles += 12;
    frame.restore(c, S1, 0x90);
    frame.restore(c, S2, 0x80);
    frame.restore(c, S3, 0x70);
    frame.restore(c, S4, 0x60);
    frame.restore(c, S5, 0x50);
    frame.restore(c, S6, 0x40);
    frame.restore(c, S7, 0x30);
    lq(c, 30, at(c, SP, 0x20));
    c.g[RA][0] = ld(c, at(c, SP, 0x10));
    c.lwc1(20, at(c, SP, 0xb0));
    let t = c.g[RA][0] as u32;
    c.g[SP][0] = sx(at(c, SP, 0xc0));
    c.pc = t;
    return;
}

/// `void func_001C9038(void* self, void* text, const u16* str, float* size)`
/// (0x1c9038): the wide-character twin of `cFEPopupConfirm_GetTextBoxSize`:
/// split the UTF-16 string at `\r`/`\\`, measure each line, accumulate the size
/// and free the temporary buffer.
pub fn c_fe_popup_confirm_get_text_box_size_w(c: &mut Cpu) {
    let frame = Frame::open(c, 0xc0);
    'b_1c9180: {
        c.cycles += 34;
        frame.save(c, S0, 0xa0);
        frame.save(c, S5, 0x50);
        c.g[S0][0] = c.g[A2][0];
        frame.save(c, S3, 0x70);
        c.g[S5][0] = c.g[A0][0];
        frame.save(c, S7, 0x30);
        c.g[S3][0] = c.g[A3][0];
        frame.save(c, S2, 0x80);
        c.g[S7][0] = c.g[A1][0];
        frame.save(c, S4, 0x60);
        c.g[A0][0] = c.g[S0][0];
        frame.save(c, S6, 0x40);
        c.g[S2][0] = 0u64;
        sq(c, 30, at(c, SP, 0x20));
        c.g[S6][0] = 0u64;
        frame.save(c, S1, 0x90);
        frame.save_ra(c, 0x10);
        c.g[RA][0] = sx(0x001c9088);
        c.swc1(20, at(c, SP, 0xb0));
        if call_ptr(c, 0x003dbca0, 0x001c9088).is_err() {
            return;
        }
        c.g[V0][0] = sx(at(c, V0, 0x1));
        c.g[A1][0] = 0x460000;
        c.g[A0][0] = sx(r32(c, V0) << 1);
        c.g[A1][0] = sx(at(c, A1, 0x60d8));
        c.g[A2][0] = 0x100;
        c.g[RA][0] = sx(0x001c90a4);
        c.g[A3][0] = 0u64;
        if call_ptr(c, 0x00317e30, 0x001c90a4).is_err() {
            return;
        }
        c.g[S4][0] = c.g[V0][0];
        c.g[A0][0] = c.g[S0][0];
        c.g[RA][0] = sx(0x001c90b4);
        sh(c, r32(c, S4), 0u64);
        if call_ptr(c, 0x003dbca0, 0x001c90b4).is_err() {
            return;
        }
        c.g[FP][0] = c.g[V0][0];
        let t = (c.g[FP][0] as i64) <= 0;

        if t {
            break 'b_1c9180;
        } else {
            c.cycles += 6;
            c.g[S1][0] = c.g[S0][0];
            c.g[AT][0] = 0x40400000;
            c.mtc1(1, 20);
            c.g[S0][0] = c.g[S4][0];
            c.g[V1][0] = lhu(c, r32(c, S1));
            'l_1c90d8: loop {
                'b_1c9174: {
                    'b_1c9164: {
                        'b_1c913c: {
                            'b_1c9114: {
                                'b_1c9110: {
                                    c.cycles += 3;
                                    c.g[V0][0] = lb(c, r32(c, GP).wrapping_sub(0x14b8));
                                    let t = c.g[V1][0] != c.g[V0][0];
                                    c.g[A0][0] = lhu(c, at(c, S1, 0x2));
                                    if t {
                                        break 'b_1c9110;
                                    } else {
                                        c.cycles += 2;
                                        let t = c.g[A0][0] != c.g[V1][0];
                                        c.g[V0][0] = 0xd;
                                        if t {
                                            break 'b_1c9114;
                                        } else {
                                            c.cycles += 9;
                                            sh(c, r32(c, S0), 0u64);
                                            c.g[A0][0] = c.g[S5][0];
                                            c.g[A1][0] = c.g[S7][0];
                                            c.g[A2][0] = c.g[S4][0];
                                            c.g[A3][0] = c.g[SP][0];
                                            c.g[RA][0] = sx(0x001c9108);
                                            c.g[S1][0] = sx(at(c, S1, 0x4));
                                            if callee::C001C8568.call(c, 0x001c9108).is_err() {
                                                return;
                                            }
                                            let t = true;
                                            c.g[S6][0] = sx(at(c, S6, 0x2));
                                            if t {
                                                break 'b_1c913c;
                                            } else {
                                                break 'b_1c9110;
                                            }
                                        }
                                    }
                                }
                                c.cycles += 1;
                                c.g[V0][0] = 0xd;
                                break 'b_1c9114;
                            }
                            c.cycles += 2;
                            if c.g[V1][0] != c.g[V0][0] {
                                sh(c, r32(c, S0), c.g[V1][0]);
                                break 'b_1c9164;
                            } else {
                                c.cycles += 8;
                                sh(c, r32(c, S0), 0u64);
                                c.g[A0][0] = c.g[S5][0];
                                c.g[A1][0] = c.g[S7][0];
                                c.g[A2][0] = c.g[S4][0];
                                c.g[A3][0] = c.g[SP][0];
                                c.g[RA][0] = sx(0x001c9138);
                                c.g[S1][0] = sx(at(c, S1, 0x2));
                                if callee::C001C8568.call(c, 0x001c9138).is_err() {
                                    return;
                                }
                                c.g[S6][0] = sx(at(c, S6, 0x1));
                                break 'b_1c913c;
                            }
                        }
                        c.cycles += 10;
                        c.g[A0][0] = c.g[S5][0];
                        c.g[A1][0] = c.g[S3][0];
                        c.g[A2][0] = c.g[SP][0];
                        c.g[RA][0] = sx(0x001c9150);
                        c.g[S0][0] = c.g[S4][0];
                        if callee::C001C9B68.call(c, 0x001c9150).is_err() {
                            return;
                        }
                        c.g[S2][0] = 0u64;
                        c.lwc1(0, at(c, S3, 0x4));
                        c.add_s(0, 0, 20);
                        let t = true;
                        c.swc1(0, at(c, S3, 0x4));
                        if t {
                            break 'b_1c9174;
                        } else {
                            break 'b_1c9164;
                        }
                    }
                    c.cycles += 4;
                    c.g[S1][0] = sx(at(c, S1, 0x2));
                    c.g[S6][0] = sx(at(c, S6, 0x1));
                    c.g[S0][0] = sx(at(c, S0, 0x2));
                    c.g[S2][0] = sx(at(c, S2, 0x1));
                    break 'b_1c9174;
                }
                c.cycles += 3;
                c.g[V0][0] = ((c.g[S6][0] as i64) < (c.g[FP][0] as i64)) as u64;
                if c.g[V0][0] != 0u64 {
                    c.g[V1][0] = lhu(c, r32(c, S1));
                    if event_due(c) {
                        deliver_event_here(c, 0x001c90d8);
                    }
                    continue 'l_1c90d8;
                } else {
                    break 'b_1c9180;
                }
            }
        }
    }
    'b_1c91c8: {
        c.cycles += 2;
        let t = c.g[S2][0] == 0u64;
        c.g[V0][0] = sx(r32(c, S2) << 1);
        if t {
            break 'b_1c91c8;
        } else {
            c.cycles += 16;
            c.g[A1][0] = c.g[S7][0];
            c.g[V0][0] = sx(r32(c, V0).wrapping_add(r32(c, S4)));
            c.g[A0][0] = c.g[S5][0];
            sh(c, r32(c, V0), 0u64);
            c.g[A2][0] = c.g[S4][0];
            c.g[RA][0] = sx(0x001c91a4);
            c.g[A3][0] = c.g[SP][0];
            if callee::C001C8568.call(c, 0x001c91a4).is_err() {
                return;
            }
            c.g[A0][0] = c.g[S5][0];
            c.g[A1][0] = c.g[S3][0];
            c.g[RA][0] = sx(0x001c91b4);
            c.g[A2][0] = c.g[SP][0];
            if callee::C001C9B68.call(c, 0x001c91b4).is_err() {
                return;
            }
            c.lwc1(0, at(c, S3, 0x4));
            c.g[AT][0] = 0x40400000;
            c.mtc1(1, 1);
            c.add_s(0, 0, 1);
            c.swc1(0, at(c, S3, 0x4));
            break 'b_1c91c8;
        }
    }
    'b_1c91dc: {
        c.cycles += 2;
        let t = c.g[S4][0] == 0u64;
        frame.restore(c, S0, 0xa0);
        if t {
            break 'b_1c91dc;
        } else {
            c.cycles += 3;
            c.g[RA][0] = sx(0x001c91d8);
            c.g[A0][0] = c.g[S4][0];
            if call_ptr(c, 0x00317e98, 0x001c91d8).is_err() {
                return;
            }
            frame.restore(c, S0, 0xa0);
            break 'b_1c91dc;
        }
    }
    c.cycles += 12;
    frame.restore(c, S1, 0x90);
    frame.restore(c, S2, 0x80);
    frame.restore(c, S3, 0x70);
    frame.restore(c, S4, 0x60);
    frame.restore(c, S5, 0x50);
    frame.restore(c, S6, 0x40);
    frame.restore(c, S7, 0x30);
    lq(c, 30, at(c, SP, 0x20));
    c.g[RA][0] = ld(c, at(c, SP, 0x10));
    c.lwc1(20, at(c, SP, 0xb0));
    let t = c.g[RA][0] as u32;
    c.g[SP][0] = sx(at(c, SP, 0xc0));
    c.pc = t;
    return;
}

const PCF_APPLY_CONFIG: Callee = Callee {
    addr: 0x001c_6b08,
    f: ee::s03::f_001c6b08,
};
const PCF_APPLY_BACKGROUND_SCALE: Callee = Callee {
    addr: 0x001c_7738,
    f: ee::s03::f_001c7738,
};
const PCF_SET_FADE: Callee = Callee {
    addr: 0x001c_5f20,
    f: ee::s03::f_001c5f20,
};

/// `base(reg) + off`.
#[inline(always)]
fn pcf_at(c: &Cpu, reg: usize, off: u32) -> u32 {
    (c.g[reg][0] as u32).wrapping_add(off)
}

/// `int cFEPopupConfirm_v07(cFEPopupConfirm* self, int first)` (0x1c5c30),
/// the popup's `TransitionIn` (state vtable slot `+0x38`): on the first call
/// apply its config (`+0xbc`) at the start scale, fade it in when it has a
/// background (`+0x31c == 1`) and set up the grow-in: `+0xa8` steps (the
/// screen's value, 25 without one, at least 2), per-step scale `+0xac/+0xb0`
/// toward the final scale `+0x278..`. Each call (`UIStateMgr_ProcessStates`,
/// once per tick until it returns nonzero) applies `step * per-step + base`
/// and takes the next step (`+0xa4`), then returns 1 at the last one (or at
/// once with the final scale without a background).
///
/// Tick rate: the grow-in is a 60 Hz timeline: the step counter goes up
/// once per 60 Hz frame of the popup ([`crate::tick::frame60_due`]); exact
/// at 60.
pub fn cfe_popup_confirm_transition_in(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 6;
        let frame = Frame::open(c, 0x50);
        frame.save(c, S1, 0x30);
        frame.save(c, S0, 0x40);
        c.g[S1][0] = c.g[A0][0];
        let first = c.g[A1][0] != 0;
        frame.save_ra(c, 0x20);
        if first {
            c.cycles += 16;
            let s = sp(c);
            c.lwc1(1, (c.g[GP][0] as u32).wrapping_sub(0x5908));
            c.g[S0][0] = 1;
            c.g[AT][0] = 0x3f80_0000;
            c.mtc1(1, 0);
            c.sw(pcf_at(c, S1, 0x2bc), c.g[S0][0]);
            c.g[A1][0] = sx(pcf_at(c, S1, 0xbc));
            c.swc1(1, s.wrapping_add(4));
            c.swc1(0, s.wrapping_add(8));
            c.swc1(1, s);
            PCF_APPLY_CONFIG.call(c, 0x001c_5c70)?;
            c.g[A0][0] = c.g[S1][0];
            c.g[A1][0] = c.g[SP][0];
            PCF_APPLY_BACKGROUND_SCALE.call(c, 0x001c_5c7c)?;
            c.g[V0][0] = c.lw(pcf_at(c, S1, 0x31c));
            if c.g[V0][0] == c.g[S0][0] {
                c.cycles += 4;
                c.mtc1(0, 12);
                c.g[A0][0] = c.g[S1][0];
                PCF_SET_FADE.call(c, 0x001c_5c94)?;
            }
            // The step count: the screen's value for the popup's name hash.
            c.g[A0][0] = 0x4a_0000;
            c.cycles += 9;
            c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x1c48));
            call_ptr(c, 0x0031_7670, 0x001c_5ca0)?; // StrHash
            c.g[A0][0] = c.lw(pcf_at(c, S1, 0x40));
            c.g[A1][0] = c.g[V0][0];
            call_ptr(c, 0x0039_c778, 0x001c_5cac)?; // UIScreen_LookupValue
            c.g[V1][0] = c.g[V0][0];
            c.g[V0][0] = 0xffff;
            let missing = c.g[V1][0] == c.g[V0][0];
            c.g[V0][0] = 0x19;
            if missing {
                c.cycles += 1;
                c.sw(pcf_at(c, S1, 0xa8), c.g[V0][0]);
            } else {
                c.cycles += 2;
                c.sw(pcf_at(c, S1, 0xa8), c.g[V1][0]);
            }
            c.cycles += 4;
            c.g[V0][0] = c.lw(pcf_at(c, S1, 0xa8));
            c.g[V1][0] = 1;
            if c.g[V0][0] == c.g[V1][0] {
                c.cycles += 3;
                c.g[V0][0] = 2;
                c.sw(pcf_at(c, S1, 0xa8), c.g[V0][0]);
                c.g[V0][0] = c.lw(pcf_at(c, S1, 0xa8));
            }
            // Per-step scale = (final - start) / (steps - 1); step 1.
            c.cycles += 13;
            c.lwc1(3, (c.g[GP][0] as u32).wrapping_sub(0x5904));
            c.lwc1(1, pcf_at(c, S1, 0x278));
            c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(1));
            c.lwc1(0, pcf_at(c, S1, 0x27c));
            c.mtc1(2, 2);
            c.cvt_s_w(2, 2);
            c.sub_s(1, 1, 3);
            c.sw(pcf_at(c, S1, 0xa4), c.g[V1][0]);
            c.sub_s(0, 0, 3);
            c.div_s(1, 1, 2);
            c.div_s(0, 0, 2);
            c.swc1(1, pcf_at(c, S1, 0xac));
            c.swc1(0, pcf_at(c, S1, 0xb0));
        }

        c.cycles += 4;
        c.g[V1][0] = c.lw(pcf_at(c, S1, 0x31c));
        c.g[V0][0] = 1;
        let growing = c.g[V1][0] == c.g[V0][0];
        c.g[A0][0] = c.g[S1][0];
        'out: {
            if growing {
                c.cycles += 25;
                let s = sp(c);
                c.lwc1(1, pcf_at(c, S1, 0xa4));
                c.cvt_s_w(1, 1);
                c.lwc1(0, pcf_at(c, S1, 0xb0));
                c.lwc1(3, pcf_at(c, S1, 0xac));
                c.lwc1(2, (c.g[GP][0] as u32).wrapping_sub(0x5900));
                c.g[A1][0] = sx(s.wrapping_add(0x10));
                c.mul_s(0, 1, 0);
                c.g[V0][0] = c.lw(pcf_at(c, S1, 0x58));
                c.mul_s(1, 1, 3);
                c.ldl(3, pcf_at(c, V0, 0x4b));
                c.ldr(3, pcf_at(c, V0, 0x44));
                c.g[A2][0] = c.lw(pcf_at(c, V0, 0x4c));
                c.sdl(3, s.wrapping_add(7));
                c.sdr(3, s);
                c.sw(s.wrapping_add(8), c.g[A2][0]);
                c.add_s(0, 0, 2);
                c.add_s(1, 1, 2);
                c.swc1(0, s.wrapping_add(0x14));
                c.swc1(1, s.wrapping_add(0x10));
                PCF_APPLY_BACKGROUND_SCALE.call(c, 0x001c_5d78)?;
                c.g[V1][0] = c.lw(pcf_at(c, S1, 0xa4));
                c.g[V0][0] = c.lw(pcf_at(c, S1, 0xa8));
                let more = (c.g[V1][0] as i64) < (c.g[V0][0] as i64);
                c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(1));
                if !more {
                    c.cycles += 1;
                    c.g[V0][0] = 1;
                    break 'out;
                }
                c.cycles += 3;
                c.g[V0][0] = 0;
                // The next step once per 60 Hz frame of this popup.
                let key = pcf_at(c, S1, 0xa4);
                let step = c.g[V1][0] as u32;
                if crate::tick::frame60_due(c, key, step.wrapping_sub(1)) {
                    c.sw(key, c.g[V1][0]);
                    crate::tick::frame60_ran(c, key, step);
                }
                break 'out;
            }
            // No background: the final scale at once.
            c.cycles += 8;
            let s = sp(c);
            c.ldl(2, pcf_at(c, S1, 0x27f));
            c.ldr(2, pcf_at(c, S1, 0x278));
            c.g[V1][0] = c.lw(pcf_at(c, S1, 0x280));
            c.sdl(2, s.wrapping_add(7));
            c.sdr(2, s);
            c.sw(s.wrapping_add(8), c.g[V1][0]);
            c.g[A1][0] = c.g[SP][0];
            PCF_APPLY_BACKGROUND_SCALE.call(c, 0x001c_5db8)?;
            c.cycles += 1;
            c.g[V0][0] = 1;
        }
        c.cycles += 5;
        frame.restore(c, S0, 0x40);
        frame.restore(c, S1, 0x30);
        frame.restore_ra(c, 0x20);
        frame.close(c);
        Ok(())
    })
}

/// The guest address `c.g[reg] + off` (the generated
/// `(c.g[reg][0] as u32).wrapping_add(off)`).
pub(crate) fn oc508_at(c: &Cpu, reg: usize, off: u32) -> u32 {
    (c.g[reg][0] as u32).wrapping_add(off)
}

/// The destructor shape of the FE states and popups: `this->vtable` (the
/// word at +8) is set to `vt`, then the base destructor `base(this)` is
/// called, returning to `ret`.
pub(crate) fn oc508_vtable_dtor(c: &mut Cpu, vt: u64, base: u32, ret: u32) -> Flow {
    c.cycles += 10;
    let frame = Frame::open(c, 0x10);
    frame.save_ra(c, 0);
    c.g[V1][0] = c.g[A0][0];
    c.g[V0][0] = vt;
    c.sw(oc508_at(c, V1, 0x8), c.g[V0][0]);
    call_ptr(c, base, ret)?;
    frame.restore_ra(c, 0);
    frame.close(c);
    Ok(())
}
















/// `void cKeyboardPopup_PressKey(cKeyboardPopup* self, int flag)` (0x1cc1e0): the
/// on-screen keyboard presses the key under the cursor (`self->key`, +0x140).
/// A pending accept (+0x54) is first completed by pressing key 0x46 (recursion).
/// With `flag == 0` and the key enabled it runs the key's action: backspace
/// (0x1b), caps (0x2a), shift (0x38), clear (0x46), left (0x4c), right (0x53),
/// accept (0x37), quick messages (4..13) and the default typed character. It
/// then refreshes the entry text, the accept/clear key states (min length) and
/// re-highlights the clear key (colour through the key widget's vtable).
pub fn c_keyboard_popup_press_key(c: &mut Cpu) {
    if c.pc != 0x001cc1e0 {
        return c_keyboard_popup_press_key_resume(c);
    }
    guest(c, |c| {
        'b_1cc244: {
            'b_1cc240: {
                c.cycles += 12;
                c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x90));
                c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x70));
                c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x60));
                c.g[S1][0] = c.g[A0][0];
                c.sq(20, (c.g[SP][0] as u32).wrapping_add(0x40));
                c.g[S2][0] = c.g[A1][0];
                c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x80));
                c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x50));
                c.sd((c.g[SP][0] as u32).wrapping_add(0x30), c.g[RA][0]);
                c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x54));
                let t = c.g[V0][0] == 0u64;
                c.g[S4][0] = 0u64;
                if t {
                    break 'b_1cc240;
                } else {
                    c.cycles += 4;
                    c.g[S0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x140));
                    c.g[V0][0] = 0x37;
                    let t = c.g[S0][0] == c.g[V0][0];
                    c.g[V0][0] = 0x46;
                    if t {
                        break 'b_1cc240;
                    } else {
                        c.cycles += 2;
                        let t = c.g[S0][0] == c.g[V0][0];
                        c.g[S3][0] = 0u64;
                        if t {
                            break 'b_1cc244;
                        } else {
                            c.cycles += 6;
                            c.sw((c.g[S1][0] as u32).wrapping_add(0x54), 0u64);
                            c.sw((c.g[S1][0] as u32).wrapping_add(0x140), c.g[V0][0]);
                            c.g[RA][0] = sx(0x001cc238);
                            c.g[A1][0] = 0u64;
                            Callee {
                                addr: 0x001cc1e0,
                                f: ee::s04::cKeyboardPopup_PressKey,
                            }
                            .call(c, 0x001cc238)?;
                            c.g[S4][0] = 0x1;
                            c.sw((c.g[S1][0] as u32).wrapping_add(0x140), c.g[S0][0]);
                            break 'b_1cc240;
                        }
                    }
                }
            }
            c.cycles += 1;
            c.g[S3][0] = 0u64;
            break 'b_1cc244;
        }
        'b_1cc500: {
            'b_1cc4fc: {
                c.cycles += 2;
                let t = c.g[S2][0] != 0u64;
                c.g[S0][0] = sx((c.g[S1][0] as u32).wrapping_add(0x74));
                if t {
                    break 'b_1cc4fc;
                } else {
                    c.cycles += 6;
                    c.g[A1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x140));
                    c.g[A0][0] = c.g[S1][0];
                    c.g[RA][0] = sx(0x001cc25c);
                    c.g[A2][0] = 0u64;
                    Callee {
                        addr: 0x001ce560,
                        f: ee::s04::cKeyboardPopup_IsKeyEnabled,
                    }
                    .call(c, 0x001cc25c)?;
                    let t = c.g[V0][0] == 0u64;
                    c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x140));
                    if t {
                        break 'b_1cc500;
                    } else {
                        'b_1cc4f0: {
                            c.cycles += 3;
                            c.g[V0][0] = (c.g[V1][0] < 0x54u64) as u64;
                            let t = c.g[V0][0] == 0u64;
                            c.g[V0][0] = 0x460000;
                            if t {
                                break 'b_1cc4f0;
                            } else {
                                'b_1cc4d4: {
                                    'b_1cc4b8: {
                                        'b_1cc498: {
                                            'b_1cc46c: {
                                                'b_1cc438: {
                                                    'b_1cc3e8: {
                                                        'b_1cc3b0: {
                                                            'b_1cc388: {
                                                                'b_1cc368: {
                                                                    'b_1cc348: {
                                                                        c.cycles += 6;
                                                                        c.g[V1][0] =
                                                                            sx((c.g[V1][0] as u32)
                                                                                << 2);
                                                                        c.g[V0][0] =
                                                                            sx((c.g[V0][0] as u32)
                                                                                .wrapping_add(
                                                                                    0x63e0,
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
                                                                            0x001cc288 => {
                                                                                'b_1cc314: {
                                                                                    c.cycles += 7;
                                                                                    c.g[V0][0] = sx((c.g[S1][0] as u32).wrapping_add(0x74));
                                                                                    c.g[A0][0] =
                                                                                        c.g[V0][0];
                                                                                    c.g[RA][0] = sx(
                                                                                        0x001cc298,
                                                                                    );
                                                                                    c.g[S0][0] =
                                                                                        c.g[V0][0];
                                                                                    call_ptr(
                                                                                        c,
                                                                                        0x00416810,
                                                                                        0x001cc298,
                                                                                    )?;
                                                                                    c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x134));
                                                                                    if c.g[V1][0]
                                                                                        == c.g[V0]
                                                                                            [0]
                                                                                    {
                                                                                        c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x138));
                                                                                        break 'b_1cc314;
                                                                                    } else {
                                                                                        c.cycles +=
                                                                                            2;
                                                                                        if c.g[V1]
                                                                                            [0]
                                                                                            == 0u64
                                                                                        {
                                                                                            c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x140));
                                                                                            break 'b_1cc500;
                                                                                        } else {
                                                                                            'b_1cc2b8: {
                                                                                                c.cycles += 2;
                                                                                                let t = (c.g[V1][0] as i64) <= 0;
                                                                                                c.g[V0][0] = sx((c.g[V1][0] as u32).wrapping_sub(0x1));
                                                                                                if t
                                                                                                {
                                                                                                    break 'b_1cc2b8;
                                                                                                } else {
                                                                                                    c.cycles += 1;
                                                                                                    c.sw((c.g[S1][0] as u32).wrapping_add(0x134), c.g[V0][0]);
                                                                                                    break 'b_1cc2b8;
                                                                                                }
                                                                                            }
                                                                                            'b_1cc2ec: {
                                                                                                c.cycles += 11;
                                                                                                c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x134));
                                                                                                c.g[A1][0] = sx((c.g[A0][0] as u32).wrapping_add(0x75));
                                                                                                c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x74));
                                                                                                c.g[A1][0] = sx((c.g[S1][0] as u32).wrapping_add(c.g[A1][0] as u32));
                                                                                                c.g[RA][0] = sx(0x001cc2d0);
                                                                                                c.g[A0][0] = sx((c.g[S1][0] as u32).wrapping_add(c.g[A0][0] as u32));
                                                                                                call_ptr(c, 0x004166f4, 0x001cc2d0)?;
                                                                                                c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x134));
                                                                                                c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x138));
                                                                                                c.g[V0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x1));
                                                                                                let t = c.g[V1][0] != c.g[V0][0];

                                                                                                if t
                                                                                                {
                                                                                                    break 'b_1cc2ec;
                                                                                                } else {
                                                                                                    c.cycles += 2;
                                                                                                    c.sw((c.g[S1][0] as u32).wrapping_add(0x138), c.g[A0][0]);
                                                                                                    c.g[S3][0] = 0x1;
                                                                                                    break 'b_1cc2ec;
                                                                                                }
                                                                                            }
                                                                                            c.cycles += 6;
                                                                                            c.g[RA][0] = sx(0x001cc2f4);
                                                                                            c.g[A0][0] = c.g[S0][0];
                                                                                            call_ptr(c, 0x00416810, 0x001cc2f4)?;
                                                                                            c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x13c));
                                                                                            c.g[V0][0] = (c.g[V0][0] < c.g[V1][0]) as u64;
                                                                                            if c.g[V0][0] == 0u64 {
c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x140));
break 'b_1cc500;
} else {
c.cycles += 4;
c.g[RA][0] = sx(0x001cc30c);
c.g[A0][0] = c.g[S0][0];
call_ptr(c, 0x00416810, 0x001cc30c)?;
let t = true;
c.sw((c.g[S1][0] as u32).wrapping_add(0x13c), c.g[V0][0]);
if t {
break 'b_1cc4fc;
} else {
break 'b_1cc314;
}
}
                                                                                        }
                                                                                    }
                                                                                }
                                                                                'b_1cc324: {
                                                                                    c.cycles += 2;
                                                                                    let t = c.g[V0]
                                                                                        [0]
                                                                                        != c.g[V1]
                                                                                            [0];

                                                                                    if t {
                                                                                        break 'b_1cc324;
                                                                                    } else {
                                                                                        c.cycles +=
                                                                                            2;
                                                                                        let t =
                                                                                            true;
                                                                                        c.sw((c.g[S1][0] as u32).wrapping_add(0x138), 0u64);
                                                                                        if t {
                                                                                            break 'b_1cc4fc;
                                                                                        } else {
                                                                                            break 'b_1cc324;
                                                                                        }
                                                                                    }
                                                                                }
                                                                                'b_1cc330: {
                                                                                    c.cycles += 2;
                                                                                    let t = (c.g[V1]
                                                                                        [0]
                                                                                        as i64)
                                                                                        <= 0;
                                                                                    c.g[V0][0] = sx((c.g[V1][0] as u32).wrapping_sub(0x1));
                                                                                    if t {
                                                                                        break 'b_1cc330;
                                                                                    } else {
                                                                                        c.cycles +=
                                                                                            1;
                                                                                        c.sw((c.g[S1][0] as u32).wrapping_add(0x134), c.g[V0][0]);
                                                                                        break 'b_1cc330;
                                                                                    }
                                                                                }
                                                                                c.cycles += 6;
                                                                                c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x134));
                                                                                c.g[V0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[V0][0] as u32));
                                                                                c.sb(
                                                                                    c.g[V0][0]
                                                                                        as u32,
                                                                                    0u64,
                                                                                );
                                                                                c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x134));
                                                                                let t = true;
                                                                                c.sw((c.g[S1][0] as u32).wrapping_add(0x13c), c.g[V1][0]);
                                                                                if t {
                                                                                    break 'b_1cc4fc;
                                                                                } else {
                                                                                    break 'b_1cc348;
                                                                                }
                                                                            }
                                                                            0x001cc348 => {
                                                                                break 'b_1cc348;
                                                                            }
                                                                            0x001cc368 => {
                                                                                break 'b_1cc368;
                                                                            }
                                                                            0x001cc388 => {
                                                                                break 'b_1cc388;
                                                                            }
                                                                            0x001cc3b0 => {
                                                                                break 'b_1cc3b0;
                                                                            }
                                                                            0x001cc3e8 => {
                                                                                break 'b_1cc3e8;
                                                                            }
                                                                            0x001cc438 => {
                                                                                break 'b_1cc438;
                                                                            }
                                                                            0x001cc46c => {
                                                                                break 'b_1cc46c;
                                                                            }
                                                                            0x001cc498 => {
                                                                                break 'b_1cc498;
                                                                            }
                                                                            0x001cc4d4 => {
                                                                                break 'b_1cc4d4;
                                                                            }
                                                                            0x001cc4f0 => {
                                                                                break 'b_1cc4f0;
                                                                            }
                                                                            0x001cc4fc => {
                                                                                break 'b_1cc4fc;
                                                                            }
                                                                            _ => {
                                                                                c.jump_out(
                                                                                    t, 0x001cc1e0,
                                                                                    0x001cc620,
                                                                                );
                                                                                return Ok(());
                                                                            }
                                                                        }
                                                                    }
                                                                    c.cycles += 8;
                                                                    c.g[V0][0] = c
                                                                        .lw((c.g[S1][0] as u32)
                                                                            .wrapping_add(0x68));
                                                                    c.g[A0][0] = c.g[S1][0];
                                                                    c.g[S0][0] = sx((c.g[S1][0]
                                                                        as u32)
                                                                        .wrapping_add(0x74));
                                                                    c.g[V0][0] = c.g[V0][0] ^ 0x1;
                                                                    c.g[RA][0] = sx(0x001cc360);
                                                                    c.sw(
                                                                        (c.g[S1][0] as u32)
                                                                            .wrapping_add(0x68),
                                                                        c.g[V0][0],
                                                                    );
                                                                    Callee { addr: 0x001cd708, f: ee::s04::cKeyboardPopup_RefreshKeys }.call(c, 0x001cc360)?;
                                                                    let t = true;
                                                                    c.g[V1][0] = c
                                                                        .lw((c.g[S1][0] as u32)
                                                                            .wrapping_add(0x140));
                                                                    if t {
                                                                        break 'b_1cc500;
                                                                    } else {
                                                                        break 'b_1cc368;
                                                                    }
                                                                }
                                                                c.cycles += 8;
                                                                c.g[V0][0] = c
                                                                    .lw((c.g[S1][0] as u32)
                                                                        .wrapping_add(0x6c));
                                                                c.g[A0][0] = c.g[S1][0];
                                                                c.g[S0][0] = sx((c.g[S1][0]
                                                                    as u32)
                                                                    .wrapping_add(0x74));
                                                                c.g[V0][0] = c.g[V0][0] ^ 0x1;
                                                                c.g[RA][0] = sx(0x001cc380);
                                                                c.sw(
                                                                    (c.g[S1][0] as u32)
                                                                        .wrapping_add(0x6c),
                                                                    c.g[V0][0],
                                                                );
                                                                Callee { addr: 0x001cd708, f: ee::s04::cKeyboardPopup_RefreshKeys }.call(c, 0x001cc380)?;
                                                                let t = true;
                                                                c.g[V1][0] = c
                                                                    .lw((c.g[S1][0] as u32)
                                                                        .wrapping_add(0x140));
                                                                if t {
                                                                    break 'b_1cc500;
                                                                } else {
                                                                    break 'b_1cc388;
                                                                }
                                                            }
                                                            c.cycles += 10;
                                                            c.g[S0][0] = sx((c.g[S1][0] as u32)
                                                                .wrapping_add(0x74));
                                                            c.g[A1][0] = 0u64;
                                                            c.g[A0][0] = c.g[S0][0];
                                                            c.g[RA][0] = sx(0x001cc39c);
                                                            c.g[A2][0] = 0x40;
                                                            call_ptr(c, 0x00416210, 0x001cc39c)?;
                                                            c.sb(
                                                                (c.g[S1][0] as u32)
                                                                    .wrapping_add(0x74),
                                                                0u64,
                                                            );
                                                            c.sw(
                                                                (c.g[S1][0] as u32)
                                                                    .wrapping_add(0x134),
                                                                0u64,
                                                            );
                                                            c.sw(
                                                                (c.g[S1][0] as u32)
                                                                    .wrapping_add(0x13c),
                                                                0u64,
                                                            );
                                                            let t = true;
                                                            c.sw(
                                                                (c.g[S1][0] as u32)
                                                                    .wrapping_add(0x138),
                                                                0u64,
                                                            );
                                                            if t {
                                                                break 'b_1cc4fc;
                                                            } else {
                                                                break 'b_1cc3b0;
                                                            }
                                                        }
                                                        'b_1cc3d4: {
                                                            c.cycles += 4;
                                                            c.g[V0][0] = c.lw((c.g[S1][0] as u32)
                                                                .wrapping_add(0x138));
                                                            c.g[V1][0] = c.lw((c.g[S1][0] as u32)
                                                                .wrapping_add(0x134));
                                                            let t = c.g[V1][0] != c.g[V0][0];

                                                            if t {
                                                                break 'b_1cc3d4;
                                                            } else {
                                                                'b_1cc3d0: {
                                                                    c.cycles += 2;
                                                                    let t = c.g[V1][0] == 0u64;
                                                                    c.g[V0][0] = sx((c.g[V1][0]
                                                                        as u32)
                                                                        .wrapping_sub(0x1));
                                                                    if t {
                                                                        break 'b_1cc3d0;
                                                                    } else {
                                                                        c.cycles += 2;
                                                                        c.sw(
                                                                            (c.g[S1][0] as u32)
                                                                                .wrapping_add(
                                                                                    0x138,
                                                                                ),
                                                                            c.g[V0][0],
                                                                        );
                                                                        c.g[V1][0] = c.lw((c.g[S1]
                                                                            [0]
                                                                            as u32)
                                                                            .wrapping_add(0x134));
                                                                        break 'b_1cc3d0;
                                                                    }
                                                                }
                                                                c.cycles += 1;
                                                                c.g[S3][0] = 0x1;
                                                                break 'b_1cc3d4;
                                                            }
                                                        }
                                                        c.cycles += 2;
                                                        let t = (c.g[V1][0] as i64) <= 0;
                                                        c.g[S0][0] =
                                                            sx((c.g[S1][0] as u32)
                                                                .wrapping_add(0x74));
                                                        if t {
                                                            break 'b_1cc4fc;
                                                        } else {
                                                            c.cycles += 3;
                                                            c.g[V0][0] = sx((c.g[V1][0] as u32)
                                                                .wrapping_sub(0x1));
                                                            let t = true;
                                                            c.sw(
                                                                (c.g[S1][0] as u32)
                                                                    .wrapping_add(0x134),
                                                                c.g[V0][0],
                                                            );
                                                            if t {
                                                                break 'b_1cc4fc;
                                                            } else {
                                                                break 'b_1cc3e8;
                                                            }
                                                        }
                                                    }
                                                    c.cycles += 7;
                                                    c.g[V0][0] =
                                                        sx((c.g[S1][0] as u32).wrapping_add(0x74));
                                                    c.g[A0][0] = c.g[V0][0];
                                                    c.g[RA][0] = sx(0x001cc3f8);
                                                    c.g[S0][0] = c.g[V0][0];
                                                    call_ptr(c, 0x00416810, 0x001cc3f8)?;
                                                    c.g[V1][0] =
                                                        c.lw(
                                                            (c.g[S1][0] as u32).wrapping_add(0x134)
                                                        );
                                                    if c.g[V1][0] == c.g[V0][0] {
                                                        c.g[V1][0] = c
                                                            .lw((c.g[S1][0] as u32)
                                                                .wrapping_add(0x140));
                                                        break 'b_1cc500;
                                                    } else {
                                                        'b_1cc41c: {
                                                            c.cycles += 5;
                                                            c.g[V0][0] = c.lw((c.g[S1][0] as u32)
                                                                .wrapping_add(0x60));
                                                            c.g[V0][0] = sx((c.g[V0][0] as u32)
                                                                .wrapping_sub(0x1));
                                                            c.g[V0][0] = ((c.g[V1][0] as i64)
                                                                < (c.g[V0][0] as i64))
                                                                as u64;
                                                            let t = c.g[V0][0] == 0u64;
                                                            c.g[V0][0] = sx((c.g[V1][0] as u32)
                                                                .wrapping_add(0x1));
                                                            if t {
                                                                break 'b_1cc41c;
                                                            } else {
                                                                c.cycles += 1;
                                                                c.sw(
                                                                    (c.g[S1][0] as u32)
                                                                        .wrapping_add(0x134),
                                                                    c.g[V0][0],
                                                                );
                                                                break 'b_1cc41c;
                                                            }
                                                        }
                                                        c.cycles += 4;
                                                        c.g[V1][0] = c
                                                            .lw((c.g[S1][0] as u32)
                                                                .wrapping_add(0x13c));
                                                        c.g[V0][0] = c
                                                            .lw((c.g[S1][0] as u32)
                                                                .wrapping_add(0x134));
                                                        if c.g[V1][0] != c.g[V0][0] {
                                                            c.g[V1][0] = c.lw((c.g[S1][0] as u32)
                                                                .wrapping_add(0x140));
                                                            break 'b_1cc500;
                                                        } else {
                                                            c.cycles += 3;
                                                            c.g[V0][0] = sx((c.g[V1][0] as u32)
                                                                .wrapping_add(0x1));
                                                            let t = true;
                                                            c.sw(
                                                                (c.g[S1][0] as u32)
                                                                    .wrapping_add(0x13c),
                                                                c.g[V0][0],
                                                            );
                                                            if t {
                                                                break 'b_1cc4fc;
                                                            } else {
                                                                break 'b_1cc438;
                                                            }
                                                        }
                                                    }
                                                }
                                                'b_1cc450: {
                                                    c.cycles += 3;
                                                    c.g[V0][0] =
                                                        c.lw(
                                                            (c.g[S1][0] as u32).wrapping_add(0x420)
                                                        );
                                                    let t = c.g[V0][0] == 0u64;
                                                    c.g[A1][0] = 0x1;
                                                    if t {
                                                        break 'b_1cc450;
                                                    } else {
                                                        c.cycles += 3;
                                                        c.g[A0][0] = c
                                                            .lw((c.g[S1][0] as u32)
                                                                .wrapping_add(0x10));
                                                        c.g[RA][0] = sx(0x001cc450);
                                                        c.g[A0][0] =
                                                            sx((c.g[A0][0] as u32)
                                                                .wrapping_add(0x18));
                                                        call_ptr(c, 0x0039f190, 0x001cc450)?;
                                                        break 'b_1cc450;
                                                    }
                                                }
                                                c.cycles += 7;
                                                c.g[V0][0] = 0x1;
                                                c.g[A3][0] =
                                                    c.lw((c.g[S1][0] as u32).wrapping_add(0x20));
                                                c.sw(
                                                    (c.g[S1][0] as u32).wrapping_add(0x5c),
                                                    c.g[V0][0],
                                                );
                                                c.g[A1][0] = 0u64;
                                                c.g[A2][0] = 0xd;
                                                let t = true;
                                                c.g[S0][0] =
                                                    sx((c.g[S1][0] as u32).wrapping_add(0x74));
                                                if t {
                                                    break 'b_1cc4b8;
                                                } else {
                                                    break 'b_1cc46c;
                                                }
                                            }
                                            c.cycles += 7;
                                            c.g[A0][0] = c.g[S1][0];
                                            c.g[A1][0] = 0x4b;
                                            c.g[A2][0] = 0u64;
                                            c.g[RA][0] = sx(0x001cc480);
                                            c.g[S0][0] = sx((c.g[S1][0] as u32).wrapping_add(0x74));
                                            Callee {
                                                addr: 0x001ce560,
                                                f: ee::s04::cKeyboardPopup_IsKeyEnabled,
                                            }
                                            .call(c, 0x001cc480)?;
                                            if c.g[V0][0] == 0u64 {
                                                c.g[V1][0] =
                                                    c.lw((c.g[S1][0] as u32).wrapping_add(0x140));
                                                break 'b_1cc500;
                                            } else {
                                                c.cycles += 4;
                                                c.g[RA][0] = sx(0x001cc490);
                                                c.g[A0][0] = c.g[S1][0];
                                                Callee {
                                                    addr: 0x001cc7c8,
                                                    f: ee::s04::cKeyboardPopup_TypeCurrentKey,
                                                }
                                                .call(c, 0x001cc490)?;
                                                let t = true;
                                                c.g[V1][0] =
                                                    c.lw((c.g[S1][0] as u32).wrapping_add(0x140));
                                                if t {
                                                    break 'b_1cc500;
                                                } else {
                                                    break 'b_1cc498;
                                                }
                                            }
                                        }
                                        c.cycles += 8;
                                        c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x10));
                                        c.g[A1][0] = 0x1;
                                        c.g[S0][0] = sx((c.g[S1][0] as u32).wrapping_add(0x74));
                                        c.g[RA][0] = sx(0x001cc4ac);
                                        c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x18));
                                        call_ptr(c, 0x0039f190, 0x001cc4ac)?;
                                        c.g[A3][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x20));
                                        c.g[A1][0] = 0u64;
                                        c.g[A2][0] = 0xe;
                                        break 'b_1cc4b8;
                                    }
                                    c.cycles += 7;
                                    c.g[V0][0] = c.lw((c.g[A3][0] as u32).wrapping_add(0x8));
                                    c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x98));
                                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x9c));
                                    let t = c.g[V1][0] as u32;
                                    c.g[RA][0] = sx(0x001cc4cc);
                                    c.g[A0][0] =
                                        sx((c.g[A3][0] as u32).wrapping_add(c.g[A0][0] as u32));
                                    call_ptr(c, t, 0x001cc4cc)?;
                                    let t = true;
                                    c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x140));
                                    if t {
                                        break 'b_1cc500;
                                    } else {
                                        break 'b_1cc4d4;
                                    }
                                }
                                c.cycles += 7;
                                c.g[A1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x140));
                                c.g[A0][0] = c.g[S1][0];
                                c.g[S0][0] = sx((c.g[S1][0] as u32).wrapping_add(0x74));
                                c.g[RA][0] = sx(0x001cc4e8);
                                c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x4));
                                Callee {
                                    addr: 0x001ce5e0,
                                    f: ee::s04::cKeyboardPopup_AppendQuickMessage,
                                }
                                .call(c, 0x001cc4e8)?;
                                let t = true;
                                c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x140));
                                if t {
                                    break 'b_1cc500;
                                } else {
                                    break 'b_1cc4f0;
                                }
                            }
                        }
                        c.cycles += 3;
                        c.g[RA][0] = sx(0x001cc4f8);
                        c.g[A0][0] = c.g[S1][0];
                        Callee {
                            addr: 0x001cc7c8,
                            f: ee::s04::cKeyboardPopup_TypeCurrentKey,
                        }
                        .call(c, 0x001cc4f8)?;
                        c.g[S0][0] = sx((c.g[S1][0] as u32).wrapping_add(0x74));
                        break 'b_1cc4fc;
                    }
                }
            }
            c.cycles += 1;
            c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x140));
            break 'b_1cc500;
        }
        'b_1cc528: {
            c.cycles += 3;
            c.g[V0][0] = 0x38;
            let t = c.g[V1][0] == c.g[V0][0];
            c.g[A1][0] = c.g[S3][0];
            if t {
                break 'b_1cc528;
            } else {
                c.cycles += 3;
                c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x6c));
                let t = c.g[V0][0] == 0u64;
                c.g[V0][0] = c.g[V0][0] ^ 0x1;
                if t {
                    break 'b_1cc528;
                } else {
                    c.cycles += 4;
                    c.g[A0][0] = c.g[S1][0];
                    c.g[RA][0] = sx(0x001cc524);
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x6c), c.g[V0][0]);
                    Callee {
                        addr: 0x001cd708,
                        f: ee::s04::cKeyboardPopup_RefreshKeys,
                    }
                    .call(c, 0x001cc524)?;
                    c.g[A1][0] = c.g[S3][0];
                    break 'b_1cc528;
                }
            }
        }
        'b_1cc558: {
            c.cycles += 5;
            c.g[RA][0] = sx(0x001cc530);
            c.g[A0][0] = c.g[S1][0];
            Callee {
                addr: 0x001cc848,
                f: ee::s04::cKeyboardPopup_RefreshEntryText,
            }
            .call(c, 0x001cc530)?;
            c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x58));
            let t = c.g[V0][0] == 0u64;

            if t {
                break 'b_1cc558;
            } else {
                c.cycles += 7;
                c.g[RA][0] = sx(0x001cc544);
                c.g[A0][0] = c.g[S0][0];
                call_ptr(c, 0x00416810, 0x001cc544)?;
                c.g[A2][0] = (0u64 < c.g[V0][0]) as u64;
                c.g[A0][0] = c.g[S1][0];
                c.g[A1][0] = 0x4b;
                c.g[RA][0] = sx(0x001cc558);
                c.g[A3][0] = 0x2;
                Callee {
                    addr: 0x001ce3c8,
                    f: ee::s04::cKeyboardPopup_SetKeyEnabled,
                }
                .call(c, 0x001cc558)?;
                break 'b_1cc558;
            }
        }
        'b_1cc598: {
            'b_1cc588: {
                c.cycles += 6;
                c.g[RA][0] = sx(0x001cc560);
                c.g[A0][0] = c.g[S0][0];
                call_ptr(c, 0x00416810, 0x001cc560)?;
                c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x64));
                c.g[V0][0] = ((c.g[V0][0] as i64) < (c.g[V1][0] as i64)) as u64;
                let t = c.g[V0][0] == 0u64;
                c.g[A1][0] = 0x37;
                if t {
                    break 'b_1cc588;
                } else {
                    c.cycles += 6;
                    c.g[A0][0] = c.g[S1][0];
                    c.g[A2][0] = 0u64;
                    c.g[RA][0] = sx(0x001cc580);
                    c.g[A3][0] = 0x2;
                    Callee {
                        addr: 0x001ce3c8,
                        f: ee::s04::cKeyboardPopup_SetKeyEnabled,
                    }
                    .call(c, 0x001cc580)?;
                    let t = true;

                    if t {
                        break 'b_1cc598;
                    } else {
                        break 'b_1cc588;
                    }
                }
            }
            c.cycles += 4;
            c.g[A0][0] = c.g[S1][0];
            c.g[A2][0] = 0x1;
            c.g[RA][0] = sx(0x001cc598);
            c.g[A3][0] = 0x2;
            Callee {
                addr: 0x001ce3c8,
                f: ee::s04::cKeyboardPopup_SetKeyEnabled,
            }
            .call(c, 0x001cc598)?;
            break 'b_1cc598;
        }
        'b_1cc604: {
            'b_1cc600: {
                c.cycles += 4;
                c.g[RA][0] = sx(0x001cc5a0);
                c.g[A0][0] = c.g[S1][0];
                Callee {
                    addr: 0x001cd708,
                    f: ee::s04::cKeyboardPopup_RefreshKeys,
                }
                .call(c, 0x001cc5a0)?;
                let t = c.g[S4][0] == 0u64;
                c.g[A2][0] = c.g[SP][0];
                if t {
                    break 'b_1cc600;
                } else {
                    c.cycles += 11;
                    c.g[A1][0] = 0x46;
                    c.g[A3][0] = 0x1;
                    c.g[RA][0] = sx(0x001cc5b8);
                    c.g[A0][0] = c.g[S1][0];
                    Callee {
                        addr: 0x001cd0d8,
                        f: ee::s04::cKeyboardPopup_GetKeyWidgetName,
                    }
                    .call(c, 0x001cc5b8)?;
                    c.g[RA][0] = sx(0x001cc5c0);
                    c.g[A0][0] = c.g[SP][0];
                    call_ptr(c, 0x00317670, 0x001cc5c0)?;
                    c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x40));
                    c.g[RA][0] = sx(0x001cc5cc);
                    c.g[A1][0] = c.g[V0][0];
                    call_ptr(c, 0x0039d860, 0x001cc5cc)?;
                    let t = c.g[V0][0] == 0u64;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x80));
                    if t {
                        break 'b_1cc604;
                    } else {
                        c.cycles += 11;
                        c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x8));
                        c.lwc1(0, (c.g[GP][0] as u32).wrapping_sub(0x58fc));
                        c.g[A0][0] = c.lh((c.g[V1][0] as u32).wrapping_add(0x58));
                        c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0x20));
                        c.sw((c.g[SP][0] as u32).wrapping_add(0x24), 0u64);
                        c.g[A0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                        c.sw((c.g[SP][0] as u32).wrapping_add(0x28), 0u64);
                        c.sw((c.g[SP][0] as u32).wrapping_add(0x2c), 0u64);
                        c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x5c));
                        let t = c.g[V0][0] as u32;
                        c.g[RA][0] = sx(0x001cc600);
                        c.g[A1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x20));
                        call_ptr(c, t, 0x001cc600)?;
                        break 'b_1cc600;
                    }
                }
            }
            c.cycles += 1;
            c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x80));
            break 'b_1cc604;
        }
        c.cycles += 7;
        c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x70));
        c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x60));
        c.lq(19, (c.g[SP][0] as u32).wrapping_add(0x50));
        c.lq(20, (c.g[SP][0] as u32).wrapping_add(0x40));
        c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x30));
        let t = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x90));
        c.pc = t;
        return Ok(());
    });
}

/// Native resume of `c_keyboard_popup_press_key` (converted from the `entries` body): any entry
/// other than 0x001cc1e0, after an unwound callee or event.
#[allow(
    unreachable_code,
    unused_assignments,
    unused_labels,
    unused_mut,
    unused_variables
)]
fn c_keyboard_popup_press_key_resume(c: &mut Cpu) {
    guest(c, |c| {
        let mut pc: u32 = c.pc;
        loop {
            match pc {
                0x001cc1e0 => {
                    c.cycles += 12;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x90));
                    c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x70));
                    c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x60));
                    c.g[S1][0] = c.g[A0][0];
                    c.sq(20, (c.g[SP][0] as u32).wrapping_add(0x40));
                    c.g[S2][0] = c.g[A1][0];
                    c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x80));
                    c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x50));
                    c.sd((c.g[SP][0] as u32).wrapping_add(0x30), c.g[RA][0]);
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x54));
                    let t = c.g[V0][0] == 0u64;
                    c.g[S4][0] = 0u64;
                    if t {
                        pc = 0x001cc240;
                        continue;
                    }
                    pc = 0x001cc210;
                    continue;
                }
                0x001cc210 => {
                    c.cycles += 4;
                    c.g[S0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x140));
                    c.g[V0][0] = 0x37;
                    let t = c.g[S0][0] == c.g[V0][0];
                    c.g[V0][0] = 0x46;
                    if t {
                        pc = 0x001cc240;
                        continue;
                    }
                    pc = 0x001cc220;
                    continue;
                }
                0x001cc220 => {
                    c.cycles += 2;
                    let t = c.g[S0][0] == c.g[V0][0];
                    c.g[S3][0] = 0u64;
                    if t {
                        pc = 0x001cc244;
                        continue;
                    }
                    pc = 0x001cc228;
                    continue;
                }
                0x001cc228 => {
                    c.cycles += 6;
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x54), 0u64);
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x140), c.g[V0][0]);
                    c.g[RA][0] = sx(0x001cc238);
                    c.g[A1][0] = 0u64;
                    Callee {
                        addr: 0x001cc1e0,
                        f: ee::s04::cKeyboardPopup_PressKey,
                    }
                    .call(c, 0x001cc238)?;
                    c.g[S4][0] = 0x1;
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x140), c.g[S0][0]);
                    pc = 0x001cc240;
                    continue;
                }
                0x001cc240 => {
                    c.cycles += 1;
                    c.g[S3][0] = 0u64;
                    pc = 0x001cc244;
                    continue;
                }
                0x001cc244 => {
                    c.cycles += 2;
                    let t = c.g[S2][0] != 0u64;
                    c.g[S0][0] = sx((c.g[S1][0] as u32).wrapping_add(0x74));
                    if t {
                        pc = 0x001cc4fc;
                        continue;
                    }
                    pc = 0x001cc24c;
                    continue;
                }
                0x001cc24c => {
                    c.cycles += 6;
                    c.g[A1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x140));
                    c.g[A0][0] = c.g[S1][0];
                    c.g[RA][0] = sx(0x001cc25c);
                    c.g[A2][0] = 0u64;
                    Callee {
                        addr: 0x001ce560,
                        f: ee::s04::cKeyboardPopup_IsKeyEnabled,
                    }
                    .call(c, 0x001cc25c)?;
                    let t = c.g[V0][0] == 0u64;
                    c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x140));
                    if t {
                        pc = 0x001cc500;
                        continue;
                    }
                    pc = 0x001cc264;
                    continue;
                }
                0x001cc264 => {
                    c.cycles += 3;
                    c.g[V0][0] = (c.g[V1][0] < 0x54u64) as u64;
                    let t = c.g[V0][0] == 0u64;
                    c.g[V0][0] = 0x460000;
                    if t {
                        pc = 0x001cc4f0;
                        continue;
                    }
                    pc = 0x001cc270;
                    continue;
                }
                0x001cc270 => {
                    c.cycles += 6;
                    c.g[V1][0] = sx((c.g[V1][0] as u32) << 2);
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x63e0));
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    c.g[A0][0] = c.lw(c.g[V1][0] as u32);
                    let t = c.g[A0][0] as u32;

                    pc = t;
                    continue;
                }
                0x001cc288 => {
                    c.cycles += 7;
                    c.g[V0][0] = sx((c.g[S1][0] as u32).wrapping_add(0x74));
                    c.g[A0][0] = c.g[V0][0];
                    c.g[RA][0] = sx(0x001cc298);
                    c.g[S0][0] = c.g[V0][0];
                    call_ptr(c, 0x00416810, 0x001cc298)?;
                    c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x134));

                    if c.g[V1][0] == c.g[V0][0] {
                        c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x138));
                        pc = 0x001cc314;
                        continue;
                    }
                    pc = 0x001cc2a4;
                    continue;
                }
                0x001cc2a4 => {
                    c.cycles += 2;

                    if c.g[V1][0] == 0u64 {
                        c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x140));
                        pc = 0x001cc500;
                        continue;
                    }
                    pc = 0x001cc2ac;
                    continue;
                }
                0x001cc2ac => {
                    c.cycles += 2;
                    let t = (c.g[V1][0] as i64) <= 0;
                    c.g[V0][0] = sx((c.g[V1][0] as u32).wrapping_sub(0x1));
                    if t {
                        pc = 0x001cc2b8;
                        continue;
                    }
                    pc = 0x001cc2b4;
                    continue;
                }
                0x001cc2b4 => {
                    c.cycles += 1;
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x134), c.g[V0][0]);
                    pc = 0x001cc2b8;
                    continue;
                }
                0x001cc2b8 => {
                    c.cycles += 11;
                    c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x134));
                    c.g[A1][0] = sx((c.g[A0][0] as u32).wrapping_add(0x75));
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x74));
                    c.g[A1][0] = sx((c.g[S1][0] as u32).wrapping_add(c.g[A1][0] as u32));
                    c.g[RA][0] = sx(0x001cc2d0);
                    c.g[A0][0] = sx((c.g[S1][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    call_ptr(c, 0x004166f4, 0x001cc2d0)?;
                    c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x134));
                    c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x138));
                    c.g[V0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x1));
                    let t = c.g[V1][0] != c.g[V0][0];

                    if t {
                        pc = 0x001cc2ec;
                        continue;
                    }
                    pc = 0x001cc2e4;
                    continue;
                }
                0x001cc2e4 => {
                    c.cycles += 2;
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x138), c.g[A0][0]);
                    c.g[S3][0] = 0x1;
                    pc = 0x001cc2ec;
                    continue;
                }
                0x001cc2ec => {
                    c.cycles += 6;
                    c.g[RA][0] = sx(0x001cc2f4);
                    c.g[A0][0] = c.g[S0][0];
                    call_ptr(c, 0x00416810, 0x001cc2f4)?;
                    c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x13c));
                    c.g[V0][0] = (c.g[V0][0] < c.g[V1][0]) as u64;

                    if c.g[V0][0] == 0u64 {
                        c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x140));
                        pc = 0x001cc500;
                        continue;
                    }
                    pc = 0x001cc304;
                    continue;
                }
                0x001cc304 => {
                    c.cycles += 4;
                    c.g[RA][0] = sx(0x001cc30c);
                    c.g[A0][0] = c.g[S0][0];
                    call_ptr(c, 0x00416810, 0x001cc30c)?;
                    let t = true;
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x13c), c.g[V0][0]);
                    if t {
                        pc = 0x001cc4fc;
                        continue;
                    }
                    pc = 0x001cc314;
                    continue;
                }
                0x001cc314 => {
                    c.cycles += 2;
                    let t = c.g[V0][0] != c.g[V1][0];

                    if t {
                        pc = 0x001cc324;
                        continue;
                    }
                    pc = 0x001cc31c;
                    continue;
                }
                0x001cc31c => {
                    c.cycles += 2;
                    let t = true;
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x138), 0u64);
                    if t {
                        pc = 0x001cc4fc;
                        continue;
                    }
                    pc = 0x001cc324;
                    continue;
                }
                0x001cc324 => {
                    c.cycles += 2;
                    let t = (c.g[V1][0] as i64) <= 0;
                    c.g[V0][0] = sx((c.g[V1][0] as u32).wrapping_sub(0x1));
                    if t {
                        pc = 0x001cc330;
                        continue;
                    }
                    pc = 0x001cc32c;
                    continue;
                }
                0x001cc32c => {
                    c.cycles += 1;
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x134), c.g[V0][0]);
                    pc = 0x001cc330;
                    continue;
                }
                0x001cc330 => {
                    c.cycles += 6;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x134));
                    c.g[V0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    c.sb(c.g[V0][0] as u32, 0u64);
                    c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x134));
                    let t = true;
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x13c), c.g[V1][0]);
                    if t {
                        pc = 0x001cc4fc;
                        continue;
                    }
                    pc = 0x001cc348;
                    continue;
                }
                0x001cc348 => {
                    c.cycles += 8;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x68));
                    c.g[A0][0] = c.g[S1][0];
                    c.g[S0][0] = sx((c.g[S1][0] as u32).wrapping_add(0x74));
                    c.g[V0][0] = c.g[V0][0] ^ 0x1;
                    c.g[RA][0] = sx(0x001cc360);
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x68), c.g[V0][0]);
                    Callee {
                        addr: 0x001cd708,
                        f: ee::s04::cKeyboardPopup_RefreshKeys,
                    }
                    .call(c, 0x001cc360)?;
                    let t = true;
                    c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x140));
                    if t {
                        pc = 0x001cc500;
                        continue;
                    }
                    pc = 0x001cc368;
                    continue;
                }
                0x001cc368 => {
                    c.cycles += 8;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x6c));
                    c.g[A0][0] = c.g[S1][0];
                    c.g[S0][0] = sx((c.g[S1][0] as u32).wrapping_add(0x74));
                    c.g[V0][0] = c.g[V0][0] ^ 0x1;
                    c.g[RA][0] = sx(0x001cc380);
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x6c), c.g[V0][0]);
                    Callee {
                        addr: 0x001cd708,
                        f: ee::s04::cKeyboardPopup_RefreshKeys,
                    }
                    .call(c, 0x001cc380)?;
                    let t = true;
                    c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x140));
                    if t {
                        pc = 0x001cc500;
                        continue;
                    }
                    pc = 0x001cc388;
                    continue;
                }
                0x001cc388 => {
                    c.cycles += 10;
                    c.g[S0][0] = sx((c.g[S1][0] as u32).wrapping_add(0x74));
                    c.g[A1][0] = 0u64;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x001cc39c);
                    c.g[A2][0] = 0x40;
                    call_ptr(c, 0x00416210, 0x001cc39c)?;
                    c.sb((c.g[S1][0] as u32).wrapping_add(0x74), 0u64);
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x134), 0u64);
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x13c), 0u64);
                    let t = true;
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x138), 0u64);
                    if t {
                        pc = 0x001cc4fc;
                        continue;
                    }
                    pc = 0x001cc3b0;
                    continue;
                }
                0x001cc3b0 => {
                    c.cycles += 4;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x138));
                    c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x134));
                    let t = c.g[V1][0] != c.g[V0][0];

                    if t {
                        pc = 0x001cc3d4;
                        continue;
                    }
                    pc = 0x001cc3c0;
                    continue;
                }
                0x001cc3c0 => {
                    c.cycles += 2;
                    let t = c.g[V1][0] == 0u64;
                    c.g[V0][0] = sx((c.g[V1][0] as u32).wrapping_sub(0x1));
                    if t {
                        pc = 0x001cc3d0;
                        continue;
                    }
                    pc = 0x001cc3c8;
                    continue;
                }
                0x001cc3c8 => {
                    c.cycles += 2;
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x138), c.g[V0][0]);
                    c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x134));
                    pc = 0x001cc3d0;
                    continue;
                }
                0x001cc3d0 => {
                    c.cycles += 1;
                    c.g[S3][0] = 0x1;
                    pc = 0x001cc3d4;
                    continue;
                }
                0x001cc3d4 => {
                    c.cycles += 2;
                    let t = (c.g[V1][0] as i64) <= 0;
                    c.g[S0][0] = sx((c.g[S1][0] as u32).wrapping_add(0x74));
                    if t {
                        pc = 0x001cc4fc;
                        continue;
                    }
                    pc = 0x001cc3dc;
                    continue;
                }
                0x001cc3dc => {
                    c.cycles += 3;
                    c.g[V0][0] = sx((c.g[V1][0] as u32).wrapping_sub(0x1));
                    let t = true;
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x134), c.g[V0][0]);
                    if t {
                        pc = 0x001cc4fc;
                        continue;
                    }
                    pc = 0x001cc3e8;
                    continue;
                }
                0x001cc3e8 => {
                    c.cycles += 7;
                    c.g[V0][0] = sx((c.g[S1][0] as u32).wrapping_add(0x74));
                    c.g[A0][0] = c.g[V0][0];
                    c.g[RA][0] = sx(0x001cc3f8);
                    c.g[S0][0] = c.g[V0][0];
                    call_ptr(c, 0x00416810, 0x001cc3f8)?;
                    c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x134));

                    if c.g[V1][0] == c.g[V0][0] {
                        c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x140));
                        pc = 0x001cc500;
                        continue;
                    }
                    pc = 0x001cc404;
                    continue;
                }
                0x001cc404 => {
                    c.cycles += 5;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x60));
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x1));
                    c.g[V0][0] = ((c.g[V1][0] as i64) < (c.g[V0][0] as i64)) as u64;
                    let t = c.g[V0][0] == 0u64;
                    c.g[V0][0] = sx((c.g[V1][0] as u32).wrapping_add(0x1));
                    if t {
                        pc = 0x001cc41c;
                        continue;
                    }
                    pc = 0x001cc418;
                    continue;
                }
                0x001cc418 => {
                    c.cycles += 1;
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x134), c.g[V0][0]);
                    pc = 0x001cc41c;
                    continue;
                }
                0x001cc41c => {
                    c.cycles += 4;
                    c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x13c));
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x134));

                    if c.g[V1][0] != c.g[V0][0] {
                        c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x140));
                        pc = 0x001cc500;
                        continue;
                    }
                    pc = 0x001cc42c;
                    continue;
                }
                0x001cc42c => {
                    c.cycles += 3;
                    c.g[V0][0] = sx((c.g[V1][0] as u32).wrapping_add(0x1));
                    let t = true;
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x13c), c.g[V0][0]);
                    if t {
                        pc = 0x001cc4fc;
                        continue;
                    }
                    pc = 0x001cc438;
                    continue;
                }
                0x001cc438 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x420));
                    let t = c.g[V0][0] == 0u64;
                    c.g[A1][0] = 0x1;
                    if t {
                        pc = 0x001cc450;
                        continue;
                    }
                    pc = 0x001cc444;
                    continue;
                }
                0x001cc444 => {
                    c.cycles += 3;
                    c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x10));
                    c.g[RA][0] = sx(0x001cc450);
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x18));
                    call_ptr(c, 0x0039f190, 0x001cc450)?;
                    pc = 0x001cc450;
                    continue;
                }
                0x001cc450 => {
                    c.cycles += 7;
                    c.g[V0][0] = 0x1;
                    c.g[A3][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x20));
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x5c), c.g[V0][0]);
                    c.g[A1][0] = 0u64;
                    c.g[A2][0] = 0xd;
                    let t = true;
                    c.g[S0][0] = sx((c.g[S1][0] as u32).wrapping_add(0x74));
                    if t {
                        pc = 0x001cc4b8;
                        continue;
                    }
                    pc = 0x001cc46c;
                    continue;
                }
                0x001cc46c => {
                    c.cycles += 7;
                    c.g[A0][0] = c.g[S1][0];
                    c.g[A1][0] = 0x4b;
                    c.g[A2][0] = 0u64;
                    c.g[RA][0] = sx(0x001cc480);
                    c.g[S0][0] = sx((c.g[S1][0] as u32).wrapping_add(0x74));
                    Callee {
                        addr: 0x001ce560,
                        f: ee::s04::cKeyboardPopup_IsKeyEnabled,
                    }
                    .call(c, 0x001cc480)?;

                    if c.g[V0][0] == 0u64 {
                        c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x140));
                        pc = 0x001cc500;
                        continue;
                    }
                    pc = 0x001cc488;
                    continue;
                }
                0x001cc488 => {
                    c.cycles += 4;
                    c.g[RA][0] = sx(0x001cc490);
                    c.g[A0][0] = c.g[S1][0];
                    Callee {
                        addr: 0x001cc7c8,
                        f: ee::s04::cKeyboardPopup_TypeCurrentKey,
                    }
                    .call(c, 0x001cc490)?;
                    let t = true;
                    c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x140));
                    if t {
                        pc = 0x001cc500;
                        continue;
                    }
                    pc = 0x001cc498;
                    continue;
                }
                0x001cc498 => {
                    c.cycles += 8;
                    c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x10));
                    c.g[A1][0] = 0x1;
                    c.g[S0][0] = sx((c.g[S1][0] as u32).wrapping_add(0x74));
                    c.g[RA][0] = sx(0x001cc4ac);
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x18));
                    call_ptr(c, 0x0039f190, 0x001cc4ac)?;
                    c.g[A3][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x20));
                    c.g[A1][0] = 0u64;
                    c.g[A2][0] = 0xe;
                    pc = 0x001cc4b8;
                    continue;
                }
                0x001cc4b8 => {
                    c.cycles += 7;
                    c.g[V0][0] = c.lw((c.g[A3][0] as u32).wrapping_add(0x8));
                    c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x98));
                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x9c));
                    let t = c.g[V1][0] as u32;
                    c.g[RA][0] = sx(0x001cc4cc);
                    c.g[A0][0] = sx((c.g[A3][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    call_ptr(c, t, 0x001cc4cc)?;
                    let t = true;
                    c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x140));
                    if t {
                        pc = 0x001cc500;
                        continue;
                    }
                    pc = 0x001cc4d4;
                    continue;
                }
                0x001cc4d4 => {
                    c.cycles += 7;
                    c.g[A1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x140));
                    c.g[A0][0] = c.g[S1][0];
                    c.g[S0][0] = sx((c.g[S1][0] as u32).wrapping_add(0x74));
                    c.g[RA][0] = sx(0x001cc4e8);
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x4));
                    Callee {
                        addr: 0x001ce5e0,
                        f: ee::s04::cKeyboardPopup_AppendQuickMessage,
                    }
                    .call(c, 0x001cc4e8)?;
                    let t = true;
                    c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x140));
                    if t {
                        pc = 0x001cc500;
                        continue;
                    }
                    pc = 0x001cc4f0;
                    continue;
                }
                0x001cc4f0 => {
                    c.cycles += 3;
                    c.g[RA][0] = sx(0x001cc4f8);
                    c.g[A0][0] = c.g[S1][0];
                    Callee {
                        addr: 0x001cc7c8,
                        f: ee::s04::cKeyboardPopup_TypeCurrentKey,
                    }
                    .call(c, 0x001cc4f8)?;
                    c.g[S0][0] = sx((c.g[S1][0] as u32).wrapping_add(0x74));
                    pc = 0x001cc4fc;
                    continue;
                }
                0x001cc4fc => {
                    c.cycles += 1;
                    c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x140));
                    pc = 0x001cc500;
                    continue;
                }
                0x001cc500 => {
                    c.cycles += 3;
                    c.g[V0][0] = 0x38;
                    let t = c.g[V1][0] == c.g[V0][0];
                    c.g[A1][0] = c.g[S3][0];
                    if t {
                        pc = 0x001cc528;
                        continue;
                    }
                    pc = 0x001cc50c;
                    continue;
                }
                0x001cc50c => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x6c));
                    let t = c.g[V0][0] == 0u64;
                    c.g[V0][0] = c.g[V0][0] ^ 0x1;
                    if t {
                        pc = 0x001cc528;
                        continue;
                    }
                    pc = 0x001cc518;
                    continue;
                }
                0x001cc518 => {
                    c.cycles += 4;
                    c.g[A0][0] = c.g[S1][0];
                    c.g[RA][0] = sx(0x001cc524);
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x6c), c.g[V0][0]);
                    Callee {
                        addr: 0x001cd708,
                        f: ee::s04::cKeyboardPopup_RefreshKeys,
                    }
                    .call(c, 0x001cc524)?;
                    c.g[A1][0] = c.g[S3][0];
                    pc = 0x001cc528;
                    continue;
                }
                0x001cc528 => {
                    c.cycles += 5;
                    c.g[RA][0] = sx(0x001cc530);
                    c.g[A0][0] = c.g[S1][0];
                    Callee {
                        addr: 0x001cc848,
                        f: ee::s04::cKeyboardPopup_RefreshEntryText,
                    }
                    .call(c, 0x001cc530)?;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x58));
                    let t = c.g[V0][0] == 0u64;

                    if t {
                        pc = 0x001cc558;
                        continue;
                    }
                    pc = 0x001cc53c;
                    continue;
                }
                0x001cc53c => {
                    c.cycles += 7;
                    c.g[RA][0] = sx(0x001cc544);
                    c.g[A0][0] = c.g[S0][0];
                    call_ptr(c, 0x00416810, 0x001cc544)?;
                    c.g[A2][0] = (0u64 < c.g[V0][0]) as u64;
                    c.g[A0][0] = c.g[S1][0];
                    c.g[A1][0] = 0x4b;
                    c.g[RA][0] = sx(0x001cc558);
                    c.g[A3][0] = 0x2;
                    Callee {
                        addr: 0x001ce3c8,
                        f: ee::s04::cKeyboardPopup_SetKeyEnabled,
                    }
                    .call(c, 0x001cc558)?;
                    pc = 0x001cc558;
                    continue;
                }
                0x001cc558 => {
                    c.cycles += 6;
                    c.g[RA][0] = sx(0x001cc560);
                    c.g[A0][0] = c.g[S0][0];
                    call_ptr(c, 0x00416810, 0x001cc560)?;
                    c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x64));
                    c.g[V0][0] = ((c.g[V0][0] as i64) < (c.g[V1][0] as i64)) as u64;
                    let t = c.g[V0][0] == 0u64;
                    c.g[A1][0] = 0x37;
                    if t {
                        pc = 0x001cc588;
                        continue;
                    }
                    pc = 0x001cc570;
                    continue;
                }
                0x001cc570 => {
                    c.cycles += 6;
                    c.g[A0][0] = c.g[S1][0];
                    c.g[A2][0] = 0u64;
                    c.g[RA][0] = sx(0x001cc580);
                    c.g[A3][0] = 0x2;
                    Callee {
                        addr: 0x001ce3c8,
                        f: ee::s04::cKeyboardPopup_SetKeyEnabled,
                    }
                    .call(c, 0x001cc580)?;
                    let t = true;

                    if t {
                        pc = 0x001cc598;
                        continue;
                    }
                    pc = 0x001cc588;
                    continue;
                }
                0x001cc588 => {
                    c.cycles += 4;
                    c.g[A0][0] = c.g[S1][0];
                    c.g[A2][0] = 0x1;
                    c.g[RA][0] = sx(0x001cc598);
                    c.g[A3][0] = 0x2;
                    Callee {
                        addr: 0x001ce3c8,
                        f: ee::s04::cKeyboardPopup_SetKeyEnabled,
                    }
                    .call(c, 0x001cc598)?;
                    pc = 0x001cc598;
                    continue;
                }
                0x001cc598 => {
                    c.cycles += 4;
                    c.g[RA][0] = sx(0x001cc5a0);
                    c.g[A0][0] = c.g[S1][0];
                    Callee {
                        addr: 0x001cd708,
                        f: ee::s04::cKeyboardPopup_RefreshKeys,
                    }
                    .call(c, 0x001cc5a0)?;
                    let t = c.g[S4][0] == 0u64;
                    c.g[A2][0] = c.g[SP][0];
                    if t {
                        pc = 0x001cc600;
                        continue;
                    }
                    pc = 0x001cc5a8;
                    continue;
                }
                0x001cc5a8 => {
                    c.cycles += 11;
                    c.g[A1][0] = 0x46;
                    c.g[A3][0] = 0x1;
                    c.g[RA][0] = sx(0x001cc5b8);
                    c.g[A0][0] = c.g[S1][0];
                    Callee {
                        addr: 0x001cd0d8,
                        f: ee::s04::cKeyboardPopup_GetKeyWidgetName,
                    }
                    .call(c, 0x001cc5b8)?;
                    c.g[RA][0] = sx(0x001cc5c0);
                    c.g[A0][0] = c.g[SP][0];
                    call_ptr(c, 0x00317670, 0x001cc5c0)?;
                    c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x40));
                    c.g[RA][0] = sx(0x001cc5cc);
                    c.g[A1][0] = c.g[V0][0];
                    call_ptr(c, 0x0039d860, 0x001cc5cc)?;
                    let t = c.g[V0][0] == 0u64;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x80));
                    if t {
                        pc = 0x001cc604;
                        continue;
                    }
                    pc = 0x001cc5d4;
                    continue;
                }
                0x001cc5d4 => {
                    c.cycles += 11;
                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x8));
                    c.lwc1(0, (c.g[GP][0] as u32).wrapping_sub(0x58fc));
                    c.g[A0][0] = c.lh((c.g[V1][0] as u32).wrapping_add(0x58));
                    c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0x20));
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x24), 0u64);
                    c.g[A0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x28), 0u64);
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x2c), 0u64);
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x5c));
                    let t = c.g[V0][0] as u32;
                    c.g[RA][0] = sx(0x001cc600);
                    c.g[A1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x20));
                    call_ptr(c, t, 0x001cc600)?;
                    pc = 0x001cc600;
                    continue;
                }
                0x001cc600 => {
                    c.cycles += 1;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x80));
                    pc = 0x001cc604;
                    continue;
                }
                0x001cc604 => {
                    c.cycles += 7;
                    c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x70));
                    c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x60));
                    c.lq(19, (c.g[SP][0] as u32).wrapping_add(0x50));
                    c.lq(20, (c.g[SP][0] as u32).wrapping_add(0x40));
                    c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x30));
                    let t = c.g[RA][0] as u32;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x90));
                    c.pc = t;
                    return Ok(());
                }
                _ => {
                    c.jump_out(pc, 0x001cc1e0, 0x001cc620);
                    return Ok(());
                }
            }
        }
    });
}

/// `int cKeyboardPopup_GetKeyWidgetName(self, int key, char* out, int shifted)`
/// (0x1cd0d8): writes the UI object name of a key (a name prefix, then the key's
/// suffix: special keys by table, F-keys by `sprintf`, characters from the key
/// character table) into `out`; returns 0 for keys whose character is `*`.
pub fn c_keyboard_popup_get_key_widget_name(c: &mut Cpu) {
    if c.pc != 0x001cd0d8 {
        return c_keyboard_popup_get_key_widget_name_resume(c);
    }
    guest(c, |c| {
        'b_1cd13c: {
            'b_1cd110: {
                c.cycles += 6;
                c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x40));
                c.g[T0][0] = c.g[A1][0];
                c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x30));
                c.sd((c.g[SP][0] as u32).wrapping_add(0x20), c.g[RA][0]);
                let t = c.g[A3][0] == 0u64;
                c.g[S0][0] = c.g[A2][0];
                if t {
                    break 'b_1cd110;
                } else {
                    c.cycles += 8;
                    c.g[V0][0] = 0x4a0000;
                    c.g[A2][0] = sx((c.g[V0][0] as u32).wrapping_add(0x1368));
                    c.ldl(3, (c.g[A2][0] as u32).wrapping_add(0x7));
                    c.ldr(3, c.g[A2][0] as u32);
                    c.sdl(3, (c.g[S0][0] as u32).wrapping_add(0x7));
                    c.sdr(3, c.g[S0][0] as u32);
                    let t = true;
                    c.g[V0][0] = (c.g[T0][0] < 0x54u64) as u64;
                    if t {
                        break 'b_1cd13c;
                    } else {
                        break 'b_1cd110;
                    }
                }
            }
            c.cycles += 11;
            c.g[V0][0] = 0x460000;
            c.g[A2][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x2ab0));
            c.ldl(3, (c.g[A2][0] as u32).wrapping_add(0x7));
            c.ldr(3, c.g[A2][0] as u32);
            c.g[A0][0] = c.lb((c.g[A2][0] as u32).wrapping_add(0x8));
            c.g[A1][0] = c.lb((c.g[A2][0] as u32).wrapping_add(0x9));
            c.sdl(3, (c.g[S0][0] as u32).wrapping_add(0x7));
            c.sdr(3, c.g[S0][0] as u32);
            c.sb((c.g[S0][0] as u32).wrapping_add(0x8), c.g[A0][0]);
            c.sb((c.g[S0][0] as u32).wrapping_add(0x9), c.g[A1][0]);
            c.g[V0][0] = (c.g[T0][0] < 0x54u64) as u64;
            break 'b_1cd13c;
        }
        'b_1cd2e0: {
            'b_1cd2a4: {
                c.cycles += 2;
                let t = c.g[V0][0] == 0u64;
                c.g[V0][0] = 0x460000;
                if t {
                    break 'b_1cd2a4;
                } else {
                    'b_1cd27c: {
                        'b_1cd264: {
                            'b_1cd24c: {
                                'b_1cd234: {
                                    'b_1cd21c: {
                                        'b_1cd204: {
                                            'b_1cd1ec: {
                                                'b_1cd1d4: {
                                                    'b_1cd1bc: {
                                                        'b_1cd1a4: {
                                                            'b_1cd18c: {
                                                                'b_1cd174: {
                                                                    c.cycles += 6;
                                                                    c.g[V1][0] = sx((c.g[T0][0]
                                                                        as u32)
                                                                        << 2);
                                                                    c.g[V0][0] = sx((c.g[V0][0]
                                                                        as u32)
                                                                        .wrapping_add(0x65b0));
                                                                    c.g[V1][0] = sx((c.g[V1][0]
                                                                        as u32)
                                                                        .wrapping_add(
                                                                            c.g[V0][0] as u32,
                                                                        ));
                                                                    c.g[A0][0] =
                                                                        c.lw(c.g[V1][0] as u32);
                                                                    let t = c.g[A0][0] as u32;
                                                                    match t {
                                                                        0x001cd15c => {
                                                                            c.cycles += 6;
                                                                            c.g[A1][0] = 0x4a0000;
                                                                            c.g[A0][0] = c.g[S0][0];
                                                                            c.g[RA][0] =
                                                                                sx(0x001cd16c);
                                                                            c.g[A1][0] =
                                                                                sx((c.g[A1][0]
                                                                                    as u32)
                                                                                    .wrapping_add(
                                                                                        0x12a8,
                                                                                    ));
                                                                            call_ptr(
                                                                                c, 0x004162d0,
                                                                                0x001cd16c,
                                                                            )?;
                                                                            let t = true;
                                                                            c.g[V0][0] = 0x1;
                                                                            if t {
                                                                                break 'b_1cd2e0;
                                                                            } else {
                                                                                break 'b_1cd174;
                                                                            }
                                                                        }
                                                                        0x001cd174 => {
                                                                            break 'b_1cd174;
                                                                        }
                                                                        0x001cd18c => {
                                                                            break 'b_1cd18c;
                                                                        }
                                                                        0x001cd1a4 => {
                                                                            break 'b_1cd1a4;
                                                                        }
                                                                        0x001cd1bc => {
                                                                            break 'b_1cd1bc;
                                                                        }
                                                                        0x001cd1d4 => {
                                                                            break 'b_1cd1d4;
                                                                        }
                                                                        0x001cd1ec => {
                                                                            break 'b_1cd1ec;
                                                                        }
                                                                        0x001cd204 => {
                                                                            break 'b_1cd204;
                                                                        }
                                                                        0x001cd21c => {
                                                                            break 'b_1cd21c;
                                                                        }
                                                                        0x001cd234 => {
                                                                            break 'b_1cd234;
                                                                        }
                                                                        0x001cd24c => {
                                                                            break 'b_1cd24c;
                                                                        }
                                                                        0x001cd264 => {
                                                                            break 'b_1cd264;
                                                                        }
                                                                        0x001cd27c => {
                                                                            break 'b_1cd27c;
                                                                        }
                                                                        0x001cd2a4 => {
                                                                            break 'b_1cd2a4;
                                                                        }
                                                                        _ => {
                                                                            c.jump_out(
                                                                                t, 0x001cd0d8,
                                                                                0x001cd2f0,
                                                                            );
                                                                            return Ok(());
                                                                        }
                                                                    }
                                                                }
                                                                c.cycles += 6;
                                                                c.g[A1][0] = 0x4a0000;
                                                                c.g[A0][0] = c.g[S0][0];
                                                                c.g[RA][0] = sx(0x001cd184);
                                                                c.g[A1][0] = sx((c.g[A1][0]
                                                                    as u32)
                                                                    .wrapping_add(0x1c80));
                                                                call_ptr(
                                                                    c, 0x004162d0, 0x001cd184,
                                                                )?;
                                                                let t = true;
                                                                c.g[V0][0] = 0x1;
                                                                if t {
                                                                    break 'b_1cd2e0;
                                                                } else {
                                                                    break 'b_1cd18c;
                                                                }
                                                            }
                                                            c.cycles += 6;
                                                            c.g[A1][0] = 0x4a0000;
                                                            c.g[A0][0] = c.g[S0][0];
                                                            c.g[RA][0] = sx(0x001cd19c);
                                                            c.g[A1][0] = sx((c.g[A1][0] as u32)
                                                                .wrapping_add(0x1c88));
                                                            call_ptr(c, 0x004162d0, 0x001cd19c)?;
                                                            let t = true;
                                                            c.g[V0][0] = 0x1;
                                                            if t {
                                                                break 'b_1cd2e0;
                                                            } else {
                                                                break 'b_1cd1a4;
                                                            }
                                                        }
                                                        c.cycles += 6;
                                                        c.g[A1][0] = 0x4a0000;
                                                        c.g[A0][0] = c.g[S0][0];
                                                        c.g[RA][0] = sx(0x001cd1b4);
                                                        c.g[A1][0] = sx((c.g[A1][0] as u32)
                                                            .wrapping_add(0x1c90));
                                                        call_ptr(c, 0x004162d0, 0x001cd1b4)?;
                                                        let t = true;
                                                        c.g[V0][0] = 0x1;
                                                        if t {
                                                            break 'b_1cd2e0;
                                                        } else {
                                                            break 'b_1cd1bc;
                                                        }
                                                    }
                                                    c.cycles += 6;
                                                    c.g[A1][0] = 0x4a0000;
                                                    c.g[A0][0] = c.g[S0][0];
                                                    c.g[RA][0] = sx(0x001cd1cc);
                                                    c.g[A1][0] =
                                                        sx((c.g[A1][0] as u32)
                                                            .wrapping_add(0x1350));
                                                    call_ptr(c, 0x004162d0, 0x001cd1cc)?;
                                                    let t = true;
                                                    c.g[V0][0] = 0x1;
                                                    if t {
                                                        break 'b_1cd2e0;
                                                    } else {
                                                        break 'b_1cd1d4;
                                                    }
                                                }
                                                c.cycles += 6;
                                                c.g[A1][0] = 0x460000;
                                                c.g[A0][0] = c.g[S0][0];
                                                c.g[RA][0] = sx(0x001cd1e4);
                                                c.g[A1][0] =
                                                    sx((c.g[A1][0] as u32).wrapping_sub(0x2aa0));
                                                call_ptr(c, 0x004162d0, 0x001cd1e4)?;
                                                let t = true;
                                                c.g[V0][0] = 0x1;
                                                if t {
                                                    break 'b_1cd2e0;
                                                } else {
                                                    break 'b_1cd1ec;
                                                }
                                            }
                                            c.cycles += 6;
                                            c.g[A1][0] = 0x4a0000;
                                            c.g[A0][0] = c.g[S0][0];
                                            c.g[RA][0] = sx(0x001cd1fc);
                                            c.g[A1][0] =
                                                sx((c.g[A1][0] as u32).wrapping_add(0x1c98));
                                            call_ptr(c, 0x004162d0, 0x001cd1fc)?;
                                            let t = true;
                                            c.g[V0][0] = 0x1;
                                            if t {
                                                break 'b_1cd2e0;
                                            } else {
                                                break 'b_1cd204;
                                            }
                                        }
                                        c.cycles += 6;
                                        c.g[A1][0] = 0x4a0000;
                                        c.g[A0][0] = c.g[S0][0];
                                        c.g[RA][0] = sx(0x001cd214);
                                        c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1ca0));
                                        call_ptr(c, 0x004162d0, 0x001cd214)?;
                                        let t = true;
                                        c.g[V0][0] = 0x1;
                                        if t {
                                            break 'b_1cd2e0;
                                        } else {
                                            break 'b_1cd21c;
                                        }
                                    }
                                    c.cycles += 6;
                                    c.g[A1][0] = 0x4a0000;
                                    c.g[A0][0] = c.g[S0][0];
                                    c.g[RA][0] = sx(0x001cd22c);
                                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1ca8));
                                    call_ptr(c, 0x004162d0, 0x001cd22c)?;
                                    let t = true;
                                    c.g[V0][0] = 0x1;
                                    if t {
                                        break 'b_1cd2e0;
                                    } else {
                                        break 'b_1cd234;
                                    }
                                }
                                c.cycles += 6;
                                c.g[A1][0] = 0x4a0000;
                                c.g[A0][0] = c.g[S0][0];
                                c.g[RA][0] = sx(0x001cd244);
                                c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1cb0));
                                call_ptr(c, 0x004162d0, 0x001cd244)?;
                                let t = true;
                                c.g[V0][0] = 0x1;
                                if t {
                                    break 'b_1cd2e0;
                                } else {
                                    break 'b_1cd24c;
                                }
                            }
                            c.cycles += 6;
                            c.g[A1][0] = 0x4a0000;
                            c.g[A0][0] = c.g[S0][0];
                            c.g[RA][0] = sx(0x001cd25c);
                            c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1cb8));
                            call_ptr(c, 0x004162d0, 0x001cd25c)?;
                            let t = true;
                            c.g[V0][0] = 0x1;
                            if t {
                                break 'b_1cd2e0;
                            } else {
                                break 'b_1cd264;
                            }
                        }
                        c.cycles += 6;
                        c.g[A1][0] = 0x4a0000;
                        c.g[A0][0] = c.g[S0][0];
                        c.g[RA][0] = sx(0x001cd274);
                        c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1cc0));
                        call_ptr(c, 0x004162d0, 0x001cd274)?;
                        let t = true;
                        c.g[V0][0] = 0x1;
                        if t {
                            break 'b_1cd2e0;
                        } else {
                            break 'b_1cd27c;
                        }
                    }
                    c.cycles += 10;
                    c.g[A1][0] = 0x4a0000;
                    c.g[A0][0] = c.g[SP][0];
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1cc8));
                    c.g[RA][0] = sx(0x001cd290);
                    c.g[A2][0] = sx((c.g[T0][0] as u32).wrapping_sub(0x3));
                    call_ptr(c, 0x00417828, 0x001cd290)?;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x001cd29c);
                    c.g[A1][0] = c.g[SP][0];
                    call_ptr(c, 0x004162d0, 0x001cd29c)?;
                    let t = true;
                    c.g[V0][0] = 0x1;
                    if t {
                        break 'b_1cd2e0;
                    } else {
                        break 'b_1cd2a4;
                    }
                }
            }
            'b_1cd2c8: {
                c.cycles += 7;
                c.g[V0][0] = 0x440000;
                c.g[A0][0] = 0x2a;
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x1390));
                c.g[V0][0] = sx((c.g[T0][0] as u32).wrapping_add(c.g[V0][0] as u32));
                c.g[V1][0] = c.lb(c.g[V0][0] as u32);
                let t = c.g[V1][0] != c.g[A0][0];
                c.g[A1][0] = c.lbu(c.g[V0][0] as u32);
                if t {
                    break 'b_1cd2c8;
                } else {
                    c.cycles += 2;
                    let t = true;
                    c.g[V0][0] = 0u64;
                    if t {
                        break 'b_1cd2e0;
                    } else {
                        break 'b_1cd2c8;
                    }
                }
            }
            c.cycles += 6;
            c.sb((c.g[SP][0] as u32).wrapping_add(0x10), c.g[A1][0]);
            c.g[A0][0] = c.g[S0][0];
            c.sb((c.g[SP][0] as u32).wrapping_add(0x11), 0u64);
            c.g[RA][0] = sx(0x001cd2dc);
            c.g[A1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x10));
            call_ptr(c, 0x004162d0, 0x001cd2dc)?;
            c.g[V0][0] = 0x1;
            break 'b_1cd2e0;
        }
        c.cycles += 4;
        c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x30));
        c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x20));
        let t = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x40));
        c.pc = t;
        return Ok(());
    });
}

/// Native resume of `c_keyboard_popup_get_key_widget_name` (converted from the `entries` body): any entry
/// other than 0x001cd0d8, after an unwound callee or event.
#[allow(
    unreachable_code,
    unused_assignments,
    unused_labels,
    unused_mut,
    unused_variables
)]
fn c_keyboard_popup_get_key_widget_name_resume(c: &mut Cpu) {
    guest(c, |c| {
        let mut pc: u32 = c.pc;
        loop {
            match pc {
                0x001cd0d8 => {
                    c.cycles += 6;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x40));
                    c.g[T0][0] = c.g[A1][0];
                    c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x30));
                    c.sd((c.g[SP][0] as u32).wrapping_add(0x20), c.g[RA][0]);
                    let t = c.g[A3][0] == 0u64;
                    c.g[S0][0] = c.g[A2][0];
                    if t {
                        pc = 0x001cd110;
                        continue;
                    }
                    pc = 0x001cd0f0;
                    continue;
                }
                0x001cd0f0 => {
                    c.cycles += 8;
                    c.g[V0][0] = 0x4a0000;
                    c.g[A2][0] = sx((c.g[V0][0] as u32).wrapping_add(0x1368));
                    c.ldl(3, (c.g[A2][0] as u32).wrapping_add(0x7));
                    c.ldr(3, c.g[A2][0] as u32);
                    c.sdl(3, (c.g[S0][0] as u32).wrapping_add(0x7));
                    c.sdr(3, c.g[S0][0] as u32);
                    let t = true;
                    c.g[V0][0] = (c.g[T0][0] < 0x54u64) as u64;
                    if t {
                        pc = 0x001cd13c;
                        continue;
                    }
                    pc = 0x001cd110;
                    continue;
                }
                0x001cd110 => {
                    c.cycles += 11;
                    c.g[V0][0] = 0x460000;
                    c.g[A2][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x2ab0));
                    c.ldl(3, (c.g[A2][0] as u32).wrapping_add(0x7));
                    c.ldr(3, c.g[A2][0] as u32);
                    c.g[A0][0] = c.lb((c.g[A2][0] as u32).wrapping_add(0x8));
                    c.g[A1][0] = c.lb((c.g[A2][0] as u32).wrapping_add(0x9));
                    c.sdl(3, (c.g[S0][0] as u32).wrapping_add(0x7));
                    c.sdr(3, c.g[S0][0] as u32);
                    c.sb((c.g[S0][0] as u32).wrapping_add(0x8), c.g[A0][0]);
                    c.sb((c.g[S0][0] as u32).wrapping_add(0x9), c.g[A1][0]);
                    c.g[V0][0] = (c.g[T0][0] < 0x54u64) as u64;
                    pc = 0x001cd13c;
                    continue;
                }
                0x001cd13c => {
                    c.cycles += 2;
                    let t = c.g[V0][0] == 0u64;
                    c.g[V0][0] = 0x460000;
                    if t {
                        pc = 0x001cd2a4;
                        continue;
                    }
                    pc = 0x001cd144;
                    continue;
                }
                0x001cd144 => {
                    c.cycles += 6;
                    c.g[V1][0] = sx((c.g[T0][0] as u32) << 2);
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x65b0));
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    c.g[A0][0] = c.lw(c.g[V1][0] as u32);
                    let t = c.g[A0][0] as u32;

                    pc = t;
                    continue;
                }
                0x001cd15c => {
                    c.cycles += 6;
                    c.g[A1][0] = 0x4a0000;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x001cd16c);
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x12a8));
                    call_ptr(c, 0x004162d0, 0x001cd16c)?;
                    let t = true;
                    c.g[V0][0] = 0x1;
                    if t {
                        pc = 0x001cd2e0;
                        continue;
                    }
                    pc = 0x001cd174;
                    continue;
                }
                0x001cd174 => {
                    c.cycles += 6;
                    c.g[A1][0] = 0x4a0000;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x001cd184);
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1c80));
                    call_ptr(c, 0x004162d0, 0x001cd184)?;
                    let t = true;
                    c.g[V0][0] = 0x1;
                    if t {
                        pc = 0x001cd2e0;
                        continue;
                    }
                    pc = 0x001cd18c;
                    continue;
                }
                0x001cd18c => {
                    c.cycles += 6;
                    c.g[A1][0] = 0x4a0000;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x001cd19c);
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1c88));
                    call_ptr(c, 0x004162d0, 0x001cd19c)?;
                    let t = true;
                    c.g[V0][0] = 0x1;
                    if t {
                        pc = 0x001cd2e0;
                        continue;
                    }
                    pc = 0x001cd1a4;
                    continue;
                }
                0x001cd1a4 => {
                    c.cycles += 6;
                    c.g[A1][0] = 0x4a0000;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x001cd1b4);
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1c90));
                    call_ptr(c, 0x004162d0, 0x001cd1b4)?;
                    let t = true;
                    c.g[V0][0] = 0x1;
                    if t {
                        pc = 0x001cd2e0;
                        continue;
                    }
                    pc = 0x001cd1bc;
                    continue;
                }
                0x001cd1bc => {
                    c.cycles += 6;
                    c.g[A1][0] = 0x4a0000;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x001cd1cc);
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1350));
                    call_ptr(c, 0x004162d0, 0x001cd1cc)?;
                    let t = true;
                    c.g[V0][0] = 0x1;
                    if t {
                        pc = 0x001cd2e0;
                        continue;
                    }
                    pc = 0x001cd1d4;
                    continue;
                }
                0x001cd1d4 => {
                    c.cycles += 6;
                    c.g[A1][0] = 0x460000;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x001cd1e4);
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x2aa0));
                    call_ptr(c, 0x004162d0, 0x001cd1e4)?;
                    let t = true;
                    c.g[V0][0] = 0x1;
                    if t {
                        pc = 0x001cd2e0;
                        continue;
                    }
                    pc = 0x001cd1ec;
                    continue;
                }
                0x001cd1ec => {
                    c.cycles += 6;
                    c.g[A1][0] = 0x4a0000;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x001cd1fc);
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1c98));
                    call_ptr(c, 0x004162d0, 0x001cd1fc)?;
                    let t = true;
                    c.g[V0][0] = 0x1;
                    if t {
                        pc = 0x001cd2e0;
                        continue;
                    }
                    pc = 0x001cd204;
                    continue;
                }
                0x001cd204 => {
                    c.cycles += 6;
                    c.g[A1][0] = 0x4a0000;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x001cd214);
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1ca0));
                    call_ptr(c, 0x004162d0, 0x001cd214)?;
                    let t = true;
                    c.g[V0][0] = 0x1;
                    if t {
                        pc = 0x001cd2e0;
                        continue;
                    }
                    pc = 0x001cd21c;
                    continue;
                }
                0x001cd21c => {
                    c.cycles += 6;
                    c.g[A1][0] = 0x4a0000;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x001cd22c);
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1ca8));
                    call_ptr(c, 0x004162d0, 0x001cd22c)?;
                    let t = true;
                    c.g[V0][0] = 0x1;
                    if t {
                        pc = 0x001cd2e0;
                        continue;
                    }
                    pc = 0x001cd234;
                    continue;
                }
                0x001cd234 => {
                    c.cycles += 6;
                    c.g[A1][0] = 0x4a0000;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x001cd244);
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1cb0));
                    call_ptr(c, 0x004162d0, 0x001cd244)?;
                    let t = true;
                    c.g[V0][0] = 0x1;
                    if t {
                        pc = 0x001cd2e0;
                        continue;
                    }
                    pc = 0x001cd24c;
                    continue;
                }
                0x001cd24c => {
                    c.cycles += 6;
                    c.g[A1][0] = 0x4a0000;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x001cd25c);
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1cb8));
                    call_ptr(c, 0x004162d0, 0x001cd25c)?;
                    let t = true;
                    c.g[V0][0] = 0x1;
                    if t {
                        pc = 0x001cd2e0;
                        continue;
                    }
                    pc = 0x001cd264;
                    continue;
                }
                0x001cd264 => {
                    c.cycles += 6;
                    c.g[A1][0] = 0x4a0000;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x001cd274);
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1cc0));
                    call_ptr(c, 0x004162d0, 0x001cd274)?;
                    let t = true;
                    c.g[V0][0] = 0x1;
                    if t {
                        pc = 0x001cd2e0;
                        continue;
                    }
                    pc = 0x001cd27c;
                    continue;
                }
                0x001cd27c => {
                    c.cycles += 10;
                    c.g[A1][0] = 0x4a0000;
                    c.g[A0][0] = c.g[SP][0];
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1cc8));
                    c.g[RA][0] = sx(0x001cd290);
                    c.g[A2][0] = sx((c.g[T0][0] as u32).wrapping_sub(0x3));
                    call_ptr(c, 0x00417828, 0x001cd290)?;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x001cd29c);
                    c.g[A1][0] = c.g[SP][0];
                    call_ptr(c, 0x004162d0, 0x001cd29c)?;
                    let t = true;
                    c.g[V0][0] = 0x1;
                    if t {
                        pc = 0x001cd2e0;
                        continue;
                    }
                    pc = 0x001cd2a4;
                    continue;
                }
                0x001cd2a4 => {
                    c.cycles += 7;
                    c.g[V0][0] = 0x440000;
                    c.g[A0][0] = 0x2a;
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x1390));
                    c.g[V0][0] = sx((c.g[T0][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    c.g[V1][0] = c.lb(c.g[V0][0] as u32);
                    let t = c.g[V1][0] != c.g[A0][0];
                    c.g[A1][0] = c.lbu(c.g[V0][0] as u32);
                    if t {
                        pc = 0x001cd2c8;
                        continue;
                    }
                    pc = 0x001cd2c0;
                    continue;
                }
                0x001cd2c0 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[V0][0] = 0u64;
                    if t {
                        pc = 0x001cd2e0;
                        continue;
                    }
                    pc = 0x001cd2c8;
                    continue;
                }
                0x001cd2c8 => {
                    c.cycles += 6;
                    c.sb((c.g[SP][0] as u32).wrapping_add(0x10), c.g[A1][0]);
                    c.g[A0][0] = c.g[S0][0];
                    c.sb((c.g[SP][0] as u32).wrapping_add(0x11), 0u64);
                    c.g[RA][0] = sx(0x001cd2dc);
                    c.g[A1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x10));
                    call_ptr(c, 0x004162d0, 0x001cd2dc)?;
                    c.g[V0][0] = 0x1;
                    pc = 0x001cd2e0;
                    continue;
                }
                0x001cd2e0 => {
                    c.cycles += 4;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x30));
                    c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x20));
                    let t = c.g[RA][0] as u32;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x40));
                    c.pc = t;
                    return Ok(());
                }
                _ => {
                    c.jump_out(pc, 0x001cd0d8, 0x001cd2f0);
                    return Ok(());
                }
            }
        }
    });
}

/// `void cKeyboardPopup_SetSpecialKeyLabel(self, cUIText* text, int key)` (0x1cd9a0):
/// colours the key's text (enabled or disabled colour), then sets the label of
/// the special keys (backspace, caps, shift, clear, left, right, accept...) from
/// a text id; the digit keys 4..13 are shown/hidden by the caps state and get
/// their number as an ASCII string.
pub fn c_keyboard_popup_set_special_key_label(c: &mut Cpu) {
    if c.pc != 0x001cd9a0 {
        return c_keyboard_popup_set_special_key_label_resume(c);
    }
    guest(c, |c| {
        'b_1cdb84: {
            'b_1cdb80: {
                c.cycles += 9;
                c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x50));
                c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x40));
                c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x30));
                c.g[S0][0] = c.g[A1][0];
                c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x20));
                c.g[S1][0] = c.g[A0][0];
                c.sd((c.g[SP][0] as u32).wrapping_add(0x10), c.g[RA][0]);
                let t = c.g[S0][0] == 0u64;
                c.g[S2][0] = c.g[A2][0];
                if t {
                    break 'b_1cdb80;
                } else {
                    'b_1cda14: {
                        'b_1cd9f8: {
                            c.cycles += 5;
                            c.g[A1][0] = c.g[S2][0];
                            c.g[RA][0] = sx(0x001cd9d0);
                            c.g[A2][0] = 0u64;
                            Callee {
                                addr: 0x001ce560,
                                f: ee::s04::cKeyboardPopup_IsKeyEnabled,
                            }
                            .call(c, 0x001cd9d0)?;
                            let t = c.g[V0][0] != 0u64;
                            c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x8));
                            if t {
                                break 'b_1cd9f8;
                            } else {
                                c.cycles += 8;
                                c.g[A1][0] = 0x4c0000;
                                c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x67b8));
                                c.g[A0][0] = c.lh((c.g[V1][0] as u32).wrapping_add(0x58));
                                c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x5c));
                                let t = c.g[V0][0] as u32;
                                c.g[RA][0] = sx(0x001cd9f0);
                                c.g[A0][0] =
                                    sx((c.g[S0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                                call_ptr(c, t, 0x001cd9f0)?;
                                let t = true;
                                c.g[V0][0] = (c.g[S2][0] < 0x54u64) as u64;
                                if t {
                                    break 'b_1cda14;
                                } else {
                                    break 'b_1cd9f8;
                                }
                            }
                        }
                        c.cycles += 7;
                        c.g[A1][0] = 0x4c0000;
                        c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x67c8));
                        c.g[A0][0] = c.lh((c.g[V1][0] as u32).wrapping_add(0x58));
                        c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x5c));
                        let t = c.g[V0][0] as u32;
                        c.g[RA][0] = sx(0x001cda10);
                        c.g[A0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                        call_ptr(c, t, 0x001cda10)?;
                        c.g[V0][0] = (c.g[S2][0] < 0x54u64) as u64;
                        break 'b_1cda14;
                    }
                    c.cycles += 2;
                    let t = c.g[V0][0] == 0u64;
                    c.g[V0][0] = 0x460000;
                    if t {
                        break 'b_1cdb80;
                    } else {
                        'b_1cdb20: {
                            'b_1cdb04: {
                                'b_1cdabc: {
                                    'b_1cdab0: {
                                        'b_1cdaa4: {
                                            'b_1cda98: {
                                                'b_1cda8c: {
                                                    'b_1cda54: {
                                                        'b_1cda4c: {
                                                            'b_1cda40: {
                                                                c.cycles += 6;
                                                                c.g[V1][0] =
                                                                    sx((c.g[S2][0] as u32) << 2);
                                                                c.g[V0][0] = sx((c.g[V0][0]
                                                                    as u32)
                                                                    .wrapping_add(0x67f0));
                                                                c.g[V1][0] = sx((c.g[V1][0]
                                                                    as u32)
                                                                    .wrapping_add(
                                                                        c.g[V0][0] as u32,
                                                                    ));
                                                                c.g[A0][0] =
                                                                    c.lw(c.g[V1][0] as u32);
                                                                let t = c.g[A0][0] as u32;
                                                                match t {
                                                                    0x001cda34 => {
                                                                        c.cycles += 3;
                                                                        c.g[A0][0] = 0x460000;
                                                                        let t = true;
                                                                        c.g[A0][0] =
                                                                            sx((c.g[A0][0] as u32)
                                                                                .wrapping_add(
                                                                                    0x6720,
                                                                                ));
                                                                        if t {
                                                                            break 'b_1cdb04;
                                                                        } else {
                                                                            break 'b_1cda40;
                                                                        }
                                                                    }
                                                                    0x001cda40 => {
                                                                        break 'b_1cda40;
                                                                    }
                                                                    0x001cda4c => {
                                                                        break 'b_1cda4c;
                                                                    }
                                                                    0x001cda8c => {
                                                                        break 'b_1cda8c;
                                                                    }
                                                                    0x001cda98 => {
                                                                        break 'b_1cda98;
                                                                    }
                                                                    0x001cdaa4 => {
                                                                        break 'b_1cdaa4;
                                                                    }
                                                                    0x001cdab0 => {
                                                                        break 'b_1cdab0;
                                                                    }
                                                                    0x001cdabc => {
                                                                        break 'b_1cdabc;
                                                                    }
                                                                    0x001cdb20 => {
                                                                        break 'b_1cdb20;
                                                                    }
                                                                    0x001cdb80 => {
                                                                        break 'b_1cdb80;
                                                                    }
                                                                    _ => {
                                                                        c.jump_out(
                                                                            t, 0x001cd9a0,
                                                                            0x001cdb98,
                                                                        );
                                                                        return Ok(());
                                                                    }
                                                                }
                                                            }
                                                            c.cycles += 3;
                                                            c.g[A0][0] = 0x460000;
                                                            let t = true;
                                                            c.g[A0][0] = sx((c.g[A0][0] as u32)
                                                                .wrapping_add(0x6740));
                                                            if t {
                                                                break 'b_1cda54;
                                                            } else {
                                                                break 'b_1cda4c;
                                                            }
                                                        }
                                                        c.cycles += 2;
                                                        c.g[A0][0] = 0x460000;
                                                        c.g[A0][0] = sx((c.g[A0][0] as u32)
                                                            .wrapping_add(0x6760));
                                                        break 'b_1cda54;
                                                    }
                                                    c.cycles += 14;
                                                    c.g[RA][0] = sx(0x001cda5c);
                                                    call_ptr(c, 0x00317670, 0x001cda5c)?;
                                                    c.g[A1][0] = c.g[V0][0];
                                                    c.g[RA][0] = sx(0x001cda68);
                                                    c.g[A0][0] = c.g[S0][0];
                                                    call_ptr(c, 0x003a1000, 0x001cda68)?;
                                                    c.g[V1][0] =
                                                        c.lw((c.g[S0][0] as u32).wrapping_add(0x8));
                                                    c.g[A1][0] = 0x4c0000;
                                                    c.g[A1][0] =
                                                        sx((c.g[A1][0] as u32)
                                                            .wrapping_add(0x67c8));
                                                    c.g[A0][0] = c
                                                        .lh((c.g[V1][0] as u32).wrapping_add(0x58));
                                                    c.g[V0][0] = c
                                                        .lw((c.g[V1][0] as u32).wrapping_add(0x5c));
                                                    let t = c.g[V0][0] as u32;
                                                    c.g[RA][0] = sx(0x001cda84);
                                                    c.g[A0][0] = sx((c.g[S0][0] as u32)
                                                        .wrapping_add(c.g[A0][0] as u32));
                                                    call_ptr(c, t, 0x001cda84)?;
                                                    let t = true;
                                                    c.lq(
                                                        16,
                                                        (c.g[SP][0] as u32).wrapping_add(0x40),
                                                    );
                                                    if t {
                                                        break 'b_1cdb84;
                                                    } else {
                                                        break 'b_1cda8c;
                                                    }
                                                }
                                                c.cycles += 3;
                                                c.g[A0][0] = 0x460000;
                                                let t = true;
                                                c.g[A0][0] =
                                                    sx((c.g[A0][0] as u32).wrapping_add(0x6778));
                                                if t {
                                                    break 'b_1cdb04;
                                                } else {
                                                    break 'b_1cda98;
                                                }
                                            }
                                            c.cycles += 3;
                                            c.g[A0][0] = 0x460000;
                                            let t = true;
                                            c.g[A0][0] =
                                                sx((c.g[A0][0] as u32).wrapping_add(0x6790));
                                            if t {
                                                break 'b_1cdb04;
                                            } else {
                                                break 'b_1cdaa4;
                                            }
                                        }
                                        c.cycles += 3;
                                        c.g[A0][0] = 0x460000;
                                        let t = true;
                                        c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x67a8));
                                        if t {
                                            break 'b_1cdb04;
                                        } else {
                                            break 'b_1cdab0;
                                        }
                                    }
                                    c.cycles += 3;
                                    c.g[A0][0] = 0x460000;
                                    let t = true;
                                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x67c0));
                                    if t {
                                        break 'b_1cdb04;
                                    } else {
                                        break 'b_1cdabc;
                                    }
                                }
                                'b_1cdb00: {
                                    'b_1cdae8: {
                                        c.cycles += 4;
                                        c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x43c));
                                        c.g[V0][0] = 0x1;
                                        let t = c.g[V1][0] != c.g[V0][0];
                                        c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x8));
                                        if t {
                                            break 'b_1cdae8;
                                        } else {
                                            c.cycles += 7;
                                            c.g[A1][0] = 0u64;
                                            c.g[A0][0] =
                                                c.lh((c.g[V0][0] as u32).wrapping_add(0x48));
                                            c.g[V1][0] =
                                                c.lw((c.g[V0][0] as u32).wrapping_add(0x4c));
                                            let t = c.g[V1][0] as u32;
                                            c.g[RA][0] = sx(0x001cdae0);
                                            c.g[A0][0] =
                                                sx((c.g[S0][0] as u32)
                                                    .wrapping_add(c.g[A0][0] as u32));
                                            call_ptr(c, t, 0x001cdae0)?;
                                            let t = true;
                                            c.g[A0][0] = 0x460000;
                                            if t {
                                                break 'b_1cdb00;
                                            } else {
                                                break 'b_1cdae8;
                                            }
                                        }
                                    }
                                    c.cycles += 6;
                                    c.g[A1][0] = 0x1;
                                    c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x48));
                                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x4c));
                                    let t = c.g[V1][0] as u32;
                                    c.g[RA][0] = sx(0x001cdafc);
                                    c.g[A0][0] =
                                        sx((c.g[S0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                                    call_ptr(c, t, 0x001cdafc)?;
                                    c.g[A0][0] = 0x460000;
                                    break 'b_1cdb00;
                                }
                                c.cycles += 1;
                                c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x67d8));
                                break 'b_1cdb04;
                            }
                            c.cycles += 7;
                            c.g[RA][0] = sx(0x001cdb0c);
                            call_ptr(c, 0x00317670, 0x001cdb0c)?;
                            c.g[A0][0] = c.g[S0][0];
                            c.g[RA][0] = sx(0x001cdb18);
                            c.g[A1][0] = c.g[V0][0];
                            call_ptr(c, 0x003a1000, 0x001cdb18)?;
                            let t = true;
                            c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x40));
                            if t {
                                break 'b_1cdb84;
                            } else {
                                break 'b_1cdb20;
                            }
                        }
                        'b_1cdb64: {
                            'b_1cdb4c: {
                                c.cycles += 4;
                                c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x43c));
                                c.g[V0][0] = 0x1;
                                let t = c.g[V1][0] != c.g[V0][0];
                                c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x8));
                                if t {
                                    break 'b_1cdb4c;
                                } else {
                                    c.cycles += 7;
                                    c.g[A1][0] = 0u64;
                                    c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x48));
                                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x4c));
                                    let t = c.g[V1][0] as u32;
                                    c.g[RA][0] = sx(0x001cdb44);
                                    c.g[A0][0] =
                                        sx((c.g[S0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                                    call_ptr(c, t, 0x001cdb44)?;
                                    let t = true;
                                    c.g[A1][0] = 0x4a0000;
                                    if t {
                                        break 'b_1cdb64;
                                    } else {
                                        break 'b_1cdb4c;
                                    }
                                }
                            }
                            c.cycles += 6;
                            c.g[A1][0] = 0x1;
                            c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x48));
                            c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x4c));
                            let t = c.g[V1][0] as u32;
                            c.g[RA][0] = sx(0x001cdb60);
                            c.g[A0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                            call_ptr(c, t, 0x001cdb60)?;
                            c.g[A1][0] = 0x4a0000;
                            break 'b_1cdb64;
                        }
                        c.cycles += 7;
                        c.g[A0][0] = c.g[SP][0];
                        c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1cc8));
                        c.g[RA][0] = sx(0x001cdb74);
                        c.g[A2][0] = sx((c.g[S2][0] as u32).wrapping_sub(0x3));
                        call_ptr(c, 0x00417828, 0x001cdb74)?;
                        c.g[A0][0] = c.g[S0][0];
                        c.g[RA][0] = sx(0x001cdb80);
                        c.g[A1][0] = c.g[SP][0];
                        call_ptr(c, 0x003a0c50, 0x001cdb80)?;
                        break 'b_1cdb80;
                    }
                }
            }
            c.cycles += 1;
            c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x40));
            break 'b_1cdb84;
        }
        c.cycles += 5;
        c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x30));
        c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x20));
        c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x10));
        let t = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x50));
        c.pc = t;
        return Ok(());
    });
}

/// Native resume of `c_keyboard_popup_set_special_key_label` (converted from the `entries` body): any entry
/// other than 0x001cd9a0, after an unwound callee or event.
#[allow(
    unreachable_code,
    unused_assignments,
    unused_labels,
    unused_mut,
    unused_variables
)]
fn c_keyboard_popup_set_special_key_label_resume(c: &mut Cpu) {
    guest(c, |c| {
        let mut pc: u32 = c.pc;
        loop {
            match pc {
                0x001cd9a0 => {
                    c.cycles += 9;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x50));
                    c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x40));
                    c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x30));
                    c.g[S0][0] = c.g[A1][0];
                    c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x20));
                    c.g[S1][0] = c.g[A0][0];
                    c.sd((c.g[SP][0] as u32).wrapping_add(0x10), c.g[RA][0]);
                    let t = c.g[S0][0] == 0u64;
                    c.g[S2][0] = c.g[A2][0];
                    if t {
                        pc = 0x001cdb80;
                        continue;
                    }
                    pc = 0x001cd9c4;
                    continue;
                }
                0x001cd9c4 => {
                    c.cycles += 5;
                    c.g[A1][0] = c.g[S2][0];
                    c.g[RA][0] = sx(0x001cd9d0);
                    c.g[A2][0] = 0u64;
                    Callee {
                        addr: 0x001ce560,
                        f: ee::s04::cKeyboardPopup_IsKeyEnabled,
                    }
                    .call(c, 0x001cd9d0)?;
                    let t = c.g[V0][0] != 0u64;
                    c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x8));
                    if t {
                        pc = 0x001cd9f8;
                        continue;
                    }
                    pc = 0x001cd9d8;
                    continue;
                }
                0x001cd9d8 => {
                    c.cycles += 8;
                    c.g[A1][0] = 0x4c0000;
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x67b8));
                    c.g[A0][0] = c.lh((c.g[V1][0] as u32).wrapping_add(0x58));
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x5c));
                    let t = c.g[V0][0] as u32;
                    c.g[RA][0] = sx(0x001cd9f0);
                    c.g[A0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    call_ptr(c, t, 0x001cd9f0)?;
                    let t = true;
                    c.g[V0][0] = (c.g[S2][0] < 0x54u64) as u64;
                    if t {
                        pc = 0x001cda14;
                        continue;
                    }
                    pc = 0x001cd9f8;
                    continue;
                }
                0x001cd9f8 => {
                    c.cycles += 7;
                    c.g[A1][0] = 0x4c0000;
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x67c8));
                    c.g[A0][0] = c.lh((c.g[V1][0] as u32).wrapping_add(0x58));
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x5c));
                    let t = c.g[V0][0] as u32;
                    c.g[RA][0] = sx(0x001cda10);
                    c.g[A0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    call_ptr(c, t, 0x001cda10)?;
                    c.g[V0][0] = (c.g[S2][0] < 0x54u64) as u64;
                    pc = 0x001cda14;
                    continue;
                }
                0x001cda14 => {
                    c.cycles += 2;
                    let t = c.g[V0][0] == 0u64;
                    c.g[V0][0] = 0x460000;
                    if t {
                        pc = 0x001cdb80;
                        continue;
                    }
                    pc = 0x001cda1c;
                    continue;
                }
                0x001cda1c => {
                    c.cycles += 6;
                    c.g[V1][0] = sx((c.g[S2][0] as u32) << 2);
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x67f0));
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    c.g[A0][0] = c.lw(c.g[V1][0] as u32);
                    let t = c.g[A0][0] as u32;

                    pc = t;
                    continue;
                }
                0x001cda34 => {
                    c.cycles += 3;
                    c.g[A0][0] = 0x460000;
                    let t = true;
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x6720));
                    if t {
                        pc = 0x001cdb04;
                        continue;
                    }
                    pc = 0x001cda40;
                    continue;
                }
                0x001cda40 => {
                    c.cycles += 3;
                    c.g[A0][0] = 0x460000;
                    let t = true;
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x6740));
                    if t {
                        pc = 0x001cda54;
                        continue;
                    }
                    pc = 0x001cda4c;
                    continue;
                }
                0x001cda4c => {
                    c.cycles += 2;
                    c.g[A0][0] = 0x460000;
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x6760));
                    pc = 0x001cda54;
                    continue;
                }
                0x001cda54 => {
                    c.cycles += 14;
                    c.g[RA][0] = sx(0x001cda5c);
                    call_ptr(c, 0x00317670, 0x001cda5c)?;
                    c.g[A1][0] = c.g[V0][0];
                    c.g[RA][0] = sx(0x001cda68);
                    c.g[A0][0] = c.g[S0][0];
                    call_ptr(c, 0x003a1000, 0x001cda68)?;
                    c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x8));
                    c.g[A1][0] = 0x4c0000;
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x67c8));
                    c.g[A0][0] = c.lh((c.g[V1][0] as u32).wrapping_add(0x58));
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x5c));
                    let t = c.g[V0][0] as u32;
                    c.g[RA][0] = sx(0x001cda84);
                    c.g[A0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    call_ptr(c, t, 0x001cda84)?;
                    let t = true;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x40));
                    if t {
                        pc = 0x001cdb84;
                        continue;
                    }
                    pc = 0x001cda8c;
                    continue;
                }
                0x001cda8c => {
                    c.cycles += 3;
                    c.g[A0][0] = 0x460000;
                    let t = true;
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x6778));
                    if t {
                        pc = 0x001cdb04;
                        continue;
                    }
                    pc = 0x001cda98;
                    continue;
                }
                0x001cda98 => {
                    c.cycles += 3;
                    c.g[A0][0] = 0x460000;
                    let t = true;
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x6790));
                    if t {
                        pc = 0x001cdb04;
                        continue;
                    }
                    pc = 0x001cdaa4;
                    continue;
                }
                0x001cdaa4 => {
                    c.cycles += 3;
                    c.g[A0][0] = 0x460000;
                    let t = true;
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x67a8));
                    if t {
                        pc = 0x001cdb04;
                        continue;
                    }
                    pc = 0x001cdab0;
                    continue;
                }
                0x001cdab0 => {
                    c.cycles += 3;
                    c.g[A0][0] = 0x460000;
                    let t = true;
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x67c0));
                    if t {
                        pc = 0x001cdb04;
                        continue;
                    }
                    pc = 0x001cdabc;
                    continue;
                }
                0x001cdabc => {
                    c.cycles += 4;
                    c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x43c));
                    c.g[V0][0] = 0x1;
                    let t = c.g[V1][0] != c.g[V0][0];
                    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x8));
                    if t {
                        pc = 0x001cdae8;
                        continue;
                    }
                    pc = 0x001cdacc;
                    continue;
                }
                0x001cdacc => {
                    c.cycles += 7;
                    c.g[A1][0] = 0u64;
                    c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x48));
                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x4c));
                    let t = c.g[V1][0] as u32;
                    c.g[RA][0] = sx(0x001cdae0);
                    c.g[A0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    call_ptr(c, t, 0x001cdae0)?;
                    let t = true;
                    c.g[A0][0] = 0x460000;
                    if t {
                        pc = 0x001cdb00;
                        continue;
                    }
                    pc = 0x001cdae8;
                    continue;
                }
                0x001cdae8 => {
                    c.cycles += 6;
                    c.g[A1][0] = 0x1;
                    c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x48));
                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x4c));
                    let t = c.g[V1][0] as u32;
                    c.g[RA][0] = sx(0x001cdafc);
                    c.g[A0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    call_ptr(c, t, 0x001cdafc)?;
                    c.g[A0][0] = 0x460000;
                    pc = 0x001cdb00;
                    continue;
                }
                0x001cdb00 => {
                    c.cycles += 1;
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x67d8));
                    pc = 0x001cdb04;
                    continue;
                }
                0x001cdb04 => {
                    c.cycles += 7;
                    c.g[RA][0] = sx(0x001cdb0c);
                    call_ptr(c, 0x00317670, 0x001cdb0c)?;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x001cdb18);
                    c.g[A1][0] = c.g[V0][0];
                    call_ptr(c, 0x003a1000, 0x001cdb18)?;
                    let t = true;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x40));
                    if t {
                        pc = 0x001cdb84;
                        continue;
                    }
                    pc = 0x001cdb20;
                    continue;
                }
                0x001cdb20 => {
                    c.cycles += 4;
                    c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x43c));
                    c.g[V0][0] = 0x1;
                    let t = c.g[V1][0] != c.g[V0][0];
                    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x8));
                    if t {
                        pc = 0x001cdb4c;
                        continue;
                    }
                    pc = 0x001cdb30;
                    continue;
                }
                0x001cdb30 => {
                    c.cycles += 7;
                    c.g[A1][0] = 0u64;
                    c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x48));
                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x4c));
                    let t = c.g[V1][0] as u32;
                    c.g[RA][0] = sx(0x001cdb44);
                    c.g[A0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    call_ptr(c, t, 0x001cdb44)?;
                    let t = true;
                    c.g[A1][0] = 0x4a0000;
                    if t {
                        pc = 0x001cdb64;
                        continue;
                    }
                    pc = 0x001cdb4c;
                    continue;
                }
                0x001cdb4c => {
                    c.cycles += 6;
                    c.g[A1][0] = 0x1;
                    c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x48));
                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x4c));
                    let t = c.g[V1][0] as u32;
                    c.g[RA][0] = sx(0x001cdb60);
                    c.g[A0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    call_ptr(c, t, 0x001cdb60)?;
                    c.g[A1][0] = 0x4a0000;
                    pc = 0x001cdb64;
                    continue;
                }
                0x001cdb64 => {
                    c.cycles += 7;
                    c.g[A0][0] = c.g[SP][0];
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1cc8));
                    c.g[RA][0] = sx(0x001cdb74);
                    c.g[A2][0] = sx((c.g[S2][0] as u32).wrapping_sub(0x3));
                    call_ptr(c, 0x00417828, 0x001cdb74)?;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x001cdb80);
                    c.g[A1][0] = c.g[SP][0];
                    call_ptr(c, 0x003a0c50, 0x001cdb80)?;
                    pc = 0x001cdb80;
                    continue;
                }
                0x001cdb80 => {
                    c.cycles += 1;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x40));
                    pc = 0x001cdb84;
                    continue;
                }
                0x001cdb84 => {
                    c.cycles += 5;
                    c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x30));
                    c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x20));
                    c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x10));
                    let t = c.g[RA][0] as u32;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x50));
                    c.pc = t;
                    return Ok(());
                }
                _ => {
                    c.jump_out(pc, 0x001cd9a0, 0x001cdb98);
                    return Ok(());
                }
            }
        }
    });
}

/// `int cKeyboardPopup_HandleInput(self, InputEvent* ev)` (0x1cdb98): the
/// keyboard popup's input handler. Moves the cursor key (left/right/up/down),
/// presses a key, opens the help popup, closes, toggles the two modifier flags,
/// or maps a typed (PC) key to a keyboard key; highlights the old and new key
/// widgets and plays the feedback sound. Always returns 1.
pub fn c_keyboard_popup_handle_input(c: &mut Cpu) {
    if c.pc != 0x001cdb98 {
        return c_keyboard_popup_handle_input_resume(c);
    }
    guest(c, |c| 'l_1cdb98: loop {
        'b_1ce284: {
            c.cycles += 17;
            c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0xa0));
            c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x90));
            c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x70));
            c.g[S0][0] = c.g[A1][0];
            c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x80));
            c.g[S2][0] = c.g[A0][0];
            c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x60));
            c.sq(20, (c.g[SP][0] as u32).wrapping_add(0x50));
            c.sq(21, (c.g[SP][0] as u32).wrapping_add(0x40));
            c.sd((c.g[SP][0] as u32).wrapping_add(0x30), c.g[RA][0]);
            c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x8));
            c.g[A0][0] = c.lh((c.g[V1][0] as u32).wrapping_add(0x40));
            c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x44));
            let t = c.g[V0][0] as u32;
            c.g[RA][0] = sx(0x001cdbd4);
            c.g[A0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[A0][0] as u32));
            call_ptr(c, t, 0x001cdbd4)?;
            let t = c.g[V0][0] != 0u64;
            c.g[V0][0] = 0x1;
            if t {
                break 'b_1ce284;
            } else {
                'b_1cdc44: {
                    c.cycles += 14;
                    c.g[A1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x140));
                    c.g[A2][0] = c.g[SP][0];
                    c.g[A3][0] = 0x1;
                    c.g[RA][0] = sx(0x001cdbf0);
                    c.g[A0][0] = c.g[S2][0];
                    Callee {
                        addr: 0x001cd0d8,
                        f: ee::s04::cKeyboardPopup_GetKeyWidgetName,
                    }
                    .call(c, 0x001cdbf0)?;
                    c.g[S3][0] = 0u64;
                    c.g[A0][0] = c.g[SP][0];
                    c.g[RA][0] = sx(0x001cdc00);
                    c.g[S4][0] = 0x1;
                    call_ptr(c, 0x00317670, 0x001cdc00)?;
                    c.g[A0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x40));
                    c.g[RA][0] = sx(0x001cdc0c);
                    c.g[A1][0] = c.g[V0][0];
                    call_ptr(c, 0x0039d860, 0x001cdc0c)?;
                    if c.g[V0][0] == 0u64 {
                        c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x8));
                        break 'b_1cdc44;
                    } else {
                        c.cycles += 12;
                        c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x8));
                        c.lwc1(0, (c.g[GP][0] as u32).wrapping_sub(0x58f8));
                        c.g[A0][0] = c.lh((c.g[V1][0] as u32).wrapping_add(0x58));
                        c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0x20));
                        c.sw((c.g[SP][0] as u32).wrapping_add(0x24), 0u64);
                        c.g[A0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                        c.sw((c.g[SP][0] as u32).wrapping_add(0x28), 0u64);
                        c.sw((c.g[SP][0] as u32).wrapping_add(0x2c), 0u64);
                        c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x5c));
                        let t = c.g[V0][0] as u32;
                        c.g[RA][0] = sx(0x001cdc40);
                        c.g[A1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x20));
                        call_ptr(c, t, 0x001cdc40)?;
                        c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x8));
                        break 'b_1cdc44;
                    }
                }
                'b_1ce1f4: {
                    'b_1cdc74: {
                        c.cycles += 6;
                        c.g[A0][0] = c.lh((c.g[V1][0] as u32).wrapping_add(0x98));
                        c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x9c));
                        let t = c.g[V0][0] as u32;
                        c.g[RA][0] = sx(0x001cdc54);
                        c.g[A0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                        call_ptr(c, t, 0x001cdc54)?;
                        if c.g[V0][0] == 0u64 {
                            c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x8));
                            break 'b_1cdc74;
                        } else {
                            c.cycles += 6;
                            c.g[S3][0] = 0x1;
                            c.g[A0][0] = c.g[S2][0];
                            c.g[RA][0] = sx(0x001cdc6c);
                            c.g[A1][0] = 0x1;
                            Callee {
                                addr: 0x001cb500,
                                f: ee::s04::cKeyboardPopup_MoveLeft,
                            }
                            .call(c, 0x001cdc6c)?;
                            let t = true;
                            c.g[A1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x140));
                            if t {
                                break 'b_1ce1f4;
                            } else {
                                break 'b_1cdc74;
                            }
                        }
                    }
                    'b_1cdca4: {
                        c.cycles += 6;
                        c.g[A0][0] = c.lh((c.g[V1][0] as u32).wrapping_add(0xa0));
                        c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0xa4));
                        let t = c.g[V0][0] as u32;
                        c.g[RA][0] = sx(0x001cdc84);
                        c.g[A0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                        call_ptr(c, t, 0x001cdc84)?;
                        if c.g[V0][0] == 0u64 {
                            c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x8));
                            break 'b_1cdca4;
                        } else {
                            c.cycles += 6;
                            c.g[S3][0] = 0x1;
                            c.g[A0][0] = c.g[S2][0];
                            c.g[RA][0] = sx(0x001cdc9c);
                            c.g[A1][0] = 0x1;
                            Callee {
                                addr: 0x001cb650,
                                f: ee::s04::cKeyboardPopup_MoveRight,
                            }
                            .call(c, 0x001cdc9c)?;
                            let t = true;
                            c.g[A1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x140));
                            if t {
                                break 'b_1ce1f4;
                            } else {
                                break 'b_1cdca4;
                            }
                        }
                    }
                    'b_1cdcd4: {
                        c.cycles += 6;
                        c.g[A0][0] = c.lh((c.g[V1][0] as u32).wrapping_add(0x88));
                        c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x8c));
                        let t = c.g[V0][0] as u32;
                        c.g[RA][0] = sx(0x001cdcb4);
                        c.g[A0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                        call_ptr(c, t, 0x001cdcb4)?;
                        if c.g[V0][0] == 0u64 {
                            c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x8));
                            break 'b_1cdcd4;
                        } else {
                            c.cycles += 6;
                            c.g[S3][0] = 0x1;
                            c.g[A0][0] = c.g[S2][0];
                            c.g[RA][0] = sx(0x001cdccc);
                            c.g[A1][0] = 0x1;
                            Callee {
                                addr: 0x001cb7f0,
                                f: ee::s04::cKeyboardPopup_MoveUp,
                            }
                            .call(c, 0x001cdccc)?;
                            let t = true;
                            c.g[A1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x140));
                            if t {
                                break 'b_1ce1f4;
                            } else {
                                break 'b_1cdcd4;
                            }
                        }
                    }
                    'b_1cdd04: {
                        c.cycles += 6;
                        c.g[A0][0] = c.lh((c.g[V1][0] as u32).wrapping_add(0x90));
                        c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x94));
                        let t = c.g[V0][0] as u32;
                        c.g[RA][0] = sx(0x001cdce4);
                        c.g[A0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                        call_ptr(c, t, 0x001cdce4)?;
                        if c.g[V0][0] == 0u64 {
                            c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x8));
                            break 'b_1cdd04;
                        } else {
                            c.cycles += 6;
                            c.g[S3][0] = 0x1;
                            c.g[A0][0] = c.g[S2][0];
                            c.g[RA][0] = sx(0x001cdcfc);
                            c.g[A1][0] = 0x1;
                            Callee {
                                addr: 0x001cb9b0,
                                f: ee::s04::cKeyboardPopup_MoveDown,
                            }
                            .call(c, 0x001cdcfc)?;
                            let t = true;
                            c.g[A1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x140));
                            if t {
                                break 'b_1ce1f4;
                            } else {
                                break 'b_1cdd04;
                            }
                        }
                    }
                    'b_1cdd34: {
                        c.cycles += 6;
                        c.g[A0][0] = c.lh((c.g[V1][0] as u32).wrapping_add(0x28));
                        c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x2c));
                        let t = c.g[V0][0] as u32;
                        c.g[RA][0] = sx(0x001cdd14);
                        c.g[A0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                        call_ptr(c, t, 0x001cdd14)?;
                        if c.g[V0][0] == 0u64 {
                            c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x8));
                            break 'b_1cdd34;
                        } else {
                            c.cycles += 6;
                            c.g[S3][0] = 0x1;
                            c.g[A0][0] = c.g[S2][0];
                            c.g[RA][0] = sx(0x001cdd2c);
                            c.g[A1][0] = 0u64;
                            Callee {
                                addr: 0x001cc1e0,
                                f: ee::s04::cKeyboardPopup_PressKey,
                            }
                            .call(c, 0x001cdd2c)?;
                            let t = true;
                            c.g[A1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x140));
                            if t {
                                break 'b_1ce1f4;
                            } else {
                                break 'b_1cdd34;
                            }
                        }
                    }
                    'b_1ce1f0: {
                        'b_1cdea8: {
                            c.cycles += 6;
                            c.g[A0][0] = c.lh((c.g[V1][0] as u32).wrapping_add(0x38));
                            c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x3c));
                            let t = c.g[V0][0] as u32;
                            c.g[RA][0] = sx(0x001cdd44);
                            c.g[A0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                            call_ptr(c, t, 0x001cdd44)?;
                            let t = c.g[V0][0] == 0u64;
                            c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x1680));
                            if t {
                                break 'b_1cdea8;
                            } else {
                                c.cycles += 3;
                                c.g[V0][0] = c.g[V0][0] ^ 0x1;
                                if c.g[V0][0] != 0u64 {
                                    c.g[A1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x140));
                                    break 'b_1ce1f4;
                                } else {
                                    c.cycles += 4;
                                    c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x84));
                                    let t = c.g[V1][0] != 0u64;
                                    c.g[S4][0] = 0x5;
                                    if t {
                                        break 'b_1ce1f0;
                                    } else {
                                        c.cycles += 80;
                                        c.g[A1][0] = 0x460000;
                                        c.g[A3][0] = 0u64;
                                        c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1a70));
                                        c.g[A0][0] = 0x140;
                                        c.g[A2][0] = 0x100;
                                        c.g[RA][0] = sx(0x001cdd84);
                                        c.g[S3][0] = 0x1;
                                        call_ptr(c, 0x00317d70, 0x001cdd84)?;
                                        c.g[A1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x10));
                                        c.g[A2][0] = c.g[S2][0];
                                        c.g[RA][0] = sx(0x001cdd94);
                                        c.g[A0][0] = c.g[V0][0];
                                        Callee {
                                            addr: 0x001d9d48,
                                            f: ee::s04::cFEStateNetHelpPopup_ctor,
                                        }
                                        .call(c, 0x001cdd94)?;
                                        c.g[S1][0] = c.g[V0][0];
                                        c.g[A1][0] = 0x6;
                                        c.g[RA][0] = sx(0x001cdda4);
                                        c.g[A0][0] = c.g[S1][0];
                                        Callee {
                                            addr: 0x001da528,
                                            f: ee::s04::cFEStateNetHelpPopup_SetNumButtons,
                                        }
                                        .call(c, 0x001cdda4)?;
                                        c.g[A0][0] = 0x460000;
                                        c.g[RA][0] = sx(0x001cddb0);
                                        c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x6940));
                                        call_ptr(c, 0x00317670, 0x001cddb0)?;
                                        c.g[A0][0] = 0x460000;
                                        c.sw((c.g[S1][0] as u32).wrapping_add(0x54), c.g[V0][0]);
                                        c.g[RA][0] = sx(0x001cddc0);
                                        c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x6950));
                                        call_ptr(c, 0x00317670, 0x001cddc0)?;
                                        c.g[A2][0] = c.g[V0][0];
                                        c.g[A1][0] = 0u64;
                                        c.g[RA][0] = sx(0x001cddd0);
                                        c.g[A0][0] = c.g[S1][0];
                                        Callee {
                                            addr: 0x001da530,
                                            f: ee::s04::cFEStateNetHelpPopup_SetBodyText,
                                        }
                                        .call(c, 0x001cddd0)?;
                                        c.g[S0][0] = 0x460000;
                                        c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x6968));
                                        c.g[RA][0] = sx(0x001cdde0);
                                        c.g[A0][0] = c.g[S0][0];
                                        call_ptr(c, 0x00317670, 0x001cdde0)?;
                                        c.g[A2][0] = c.g[V0][0];
                                        c.g[A1][0] = 0u64;
                                        c.g[A3][0] = 0x4;
                                        c.g[RA][0] = sx(0x001cddf4);
                                        c.g[A0][0] = c.g[S1][0];
                                        Callee {
                                            addr: 0x001da510,
                                            f: ee::s04::cFEStateNetHelpPopup_SetButtonHelp,
                                        }
                                        .call(c, 0x001cddf4)?;
                                        c.g[RA][0] = sx(0x001cddfc);
                                        c.g[A0][0] = c.g[S0][0];
                                        call_ptr(c, 0x00317670, 0x001cddfc)?;
                                        c.g[A2][0] = c.g[V0][0];
                                        c.g[A1][0] = 0x1;
                                        c.g[A3][0] = 0x3;
                                        c.g[RA][0] = sx(0x001cde10);
                                        c.g[A0][0] = c.g[S1][0];
                                        Callee {
                                            addr: 0x001da510,
                                            f: ee::s04::cFEStateNetHelpPopup_SetButtonHelp,
                                        }
                                        .call(c, 0x001cde10)?;
                                        c.g[A0][0] = 0x460000;
                                        c.g[RA][0] = sx(0x001cde1c);
                                        c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x6988));
                                        call_ptr(c, 0x00317670, 0x001cde1c)?;
                                        c.g[A2][0] = c.g[V0][0];
                                        c.g[A1][0] = 0x2;
                                        c.g[A3][0] = 0x5;
                                        c.g[RA][0] = sx(0x001cde30);
                                        c.g[A0][0] = c.g[S1][0];
                                        Callee {
                                            addr: 0x001da510,
                                            f: ee::s04::cFEStateNetHelpPopup_SetButtonHelp,
                                        }
                                        .call(c, 0x001cde30)?;
                                        c.g[A0][0] = 0x460000;
                                        c.g[RA][0] = sx(0x001cde3c);
                                        c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x69a0));
                                        call_ptr(c, 0x00317670, 0x001cde3c)?;
                                        c.g[A2][0] = c.g[V0][0];
                                        c.g[A1][0] = 0x3;
                                        c.g[A3][0] = 0x6;
                                        c.g[RA][0] = sx(0x001cde50);
                                        c.g[A0][0] = c.g[S1][0];
                                        Callee {
                                            addr: 0x001da510,
                                            f: ee::s04::cFEStateNetHelpPopup_SetButtonHelp,
                                        }
                                        .call(c, 0x001cde50)?;
                                        c.g[A0][0] = 0x460000;
                                        c.g[RA][0] = sx(0x001cde5c);
                                        c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x69b8));
                                        call_ptr(c, 0x00317670, 0x001cde5c)?;
                                        c.g[A2][0] = c.g[V0][0];
                                        c.g[A1][0] = 0x4;
                                        c.g[A3][0] = 0u64;
                                        c.g[RA][0] = sx(0x001cde70);
                                        c.g[A0][0] = c.g[S1][0];
                                        Callee {
                                            addr: 0x001da510,
                                            f: ee::s04::cFEStateNetHelpPopup_SetButtonHelp,
                                        }
                                        .call(c, 0x001cde70)?;
                                        c.g[A0][0] = 0x460000;
                                        c.g[RA][0] = sx(0x001cde7c);
                                        c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x69d8));
                                        call_ptr(c, 0x00317670, 0x001cde7c)?;
                                        c.g[A0][0] = c.g[S1][0];
                                        c.g[A1][0] = 0x5;
                                        c.g[A2][0] = c.g[V0][0];
                                        c.g[RA][0] = sx(0x001cde90);
                                        c.g[A3][0] = 0x1;
                                        Callee {
                                            addr: 0x001da510,
                                            f: ee::s04::cFEStateNetHelpPopup_SetButtonHelp,
                                        }
                                        .call(c, 0x001cde90)?;
                                        c.g[A0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x10));
                                        c.g[A1][0] = c.g[S1][0];
                                        c.g[RA][0] = sx(0x001cdea0);
                                        c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x18));
                                        call_ptr(c, 0x0039f290, 0x001cdea0)?;
                                        let t = true;
                                        c.g[S4][0] = 0x5;
                                        if t {
                                            break 'b_1ce1f0;
                                        } else {
                                            break 'b_1cdea8;
                                        }
                                    }
                                }
                            }
                        }
                        'b_1cdf00: {
                            c.cycles += 7;
                            c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x8));
                            c.g[A0][0] = c.lh((c.g[V1][0] as u32).wrapping_add(0x30));
                            c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x34));
                            let t = c.g[V0][0] as u32;
                            c.g[RA][0] = sx(0x001cdebc);
                            c.g[A0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                            call_ptr(c, t, 0x001cdebc)?;
                            let t = c.g[V0][0] == 0u64;
                            c.g[A1][0] = 0x1;
                            if t {
                                break 'b_1cdf00;
                            } else {
                                c.cycles += 15;
                                c.g[A0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x10));
                                c.g[S3][0] = 0x1;
                                c.g[S4][0] = 0x6;
                                c.g[RA][0] = sx(0x001cded8);
                                c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x18));
                                call_ptr(c, 0x0039f190, 0x001cded8)?;
                                c.g[A3][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x20));
                                c.g[A1][0] = 0u64;
                                c.g[A2][0] = 0xe;
                                c.g[V0][0] = c.lw((c.g[A3][0] as u32).wrapping_add(0x8));
                                c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x98));
                                c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x9c));
                                let t = c.g[V1][0] as u32;
                                c.g[RA][0] = sx(0x001cdef8);
                                c.g[A0][0] =
                                    sx((c.g[A3][0] as u32).wrapping_add(c.g[A0][0] as u32));
                                call_ptr(c, t, 0x001cdef8)?;
                                let t = true;
                                c.g[A1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x140));
                                if t {
                                    break 'b_1ce1f4;
                                } else {
                                    break 'b_1cdf00;
                                }
                            }
                        }
                        'b_1cdf3c: {
                            c.cycles += 7;
                            c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x8));
                            c.g[A0][0] = c.lh((c.g[V1][0] as u32).wrapping_add(0xc8));
                            c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0xcc));
                            let t = c.g[V0][0] as u32;
                            c.g[RA][0] = sx(0x001cdf14);
                            c.g[A0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                            call_ptr(c, t, 0x001cdf14)?;
                            if c.g[V0][0] == 0u64 {
                                c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x8));
                                break 'b_1cdf3c;
                            } else {
                                c.cycles += 8;
                                c.g[V0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x68));
                                c.g[S3][0] = 0x1;
                                c.g[A0][0] = c.g[S2][0];
                                c.g[V0][0] = c.g[V0][0] ^ 0x1;
                                c.g[RA][0] = sx(0x001cdf34);
                                c.sw((c.g[S2][0] as u32).wrapping_add(0x68), c.g[V0][0]);
                                Callee {
                                    addr: 0x001cd708,
                                    f: ee::s04::cKeyboardPopup_RefreshKeys,
                                }
                                .call(c, 0x001cdf34)?;
                                let t = true;
                                c.g[A1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x140));
                                if t {
                                    break 'b_1ce1f4;
                                } else {
                                    break 'b_1cdf3c;
                                }
                            }
                        }
                        'b_1cdf74: {
                            c.cycles += 6;
                            c.g[A0][0] = c.lh((c.g[V1][0] as u32).wrapping_add(0xd8));
                            c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0xdc));
                            let t = c.g[V0][0] as u32;
                            c.g[RA][0] = sx(0x001cdf4c);
                            c.g[A0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                            call_ptr(c, t, 0x001cdf4c)?;
                            if c.g[V0][0] == 0u64 {
                                c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x8));
                                break 'b_1cdf74;
                            } else {
                                c.cycles += 8;
                                c.g[V0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x6c));
                                c.g[S3][0] = 0x1;
                                c.g[A0][0] = c.g[S2][0];
                                c.g[V0][0] = c.g[V0][0] ^ 0x1;
                                c.g[RA][0] = sx(0x001cdf6c);
                                c.sw((c.g[S2][0] as u32).wrapping_add(0x6c), c.g[V0][0]);
                                Callee {
                                    addr: 0x001cd708,
                                    f: ee::s04::cKeyboardPopup_RefreshKeys,
                                }
                                .call(c, 0x001cdf6c)?;
                                let t = true;
                                c.g[A1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x140));
                                if t {
                                    break 'b_1ce1f4;
                                } else {
                                    break 'b_1cdf74;
                                }
                            }
                        }
                        c.cycles += 7;
                        c.g[S1][0] = 0u64;
                        c.g[A0][0] = c.lh((c.g[V1][0] as u32).wrapping_add(0x148));
                        c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x14c));
                        let t = c.g[V0][0] as u32;
                        c.g[RA][0] = sx(0x001cdf88);
                        c.g[A0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                        call_ptr(c, t, 0x001cdf88)?;
                        let t = c.g[V0][0] == 0u64;
                        c.g[S5][0] = 0u64;
                        if t {
                            break 'b_1ce1f0;
                        } else {
                            'b_1ce1d8: {
                                'b_1ce138: {
                                    c.cycles += 9;
                                    c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x8));
                                    c.g[A0][0] = c.lh((c.g[V1][0] as u32).wrapping_add(0x150));
                                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x154));
                                    let t = c.g[V0][0] as u32;
                                    c.g[RA][0] = sx(0x001cdfa4);
                                    c.g[A0][0] =
                                        sx((c.g[S0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                                    call_ptr(c, t, 0x001cdfa4)?;
                                    c.g[V1][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x8));
                                    c.g[V0][0] = (c.g[V1][0] < 0x72u64) as u64;
                                    let t = c.g[V0][0] == 0u64;
                                    c.g[V0][0] = 0x460000;
                                    if t {
                                        break 'b_1ce138;
                                    } else {
                                        'b_1ce130: {
                                            'b_1ce0f8: {
                                                'b_1ce0d8: {
                                                    'b_1ce0b8: {
                                                        'b_1ce098: {
                                                            'b_1ce078: {
                                                                'b_1ce058: {
                                                                    'b_1ce038: {
                                                                        'b_1ce018: {
                                                                            'b_1cdff8: {
                                                                                'b_1cdfec: {
                                                                                    c.cycles += 6;
                                                                                    c.g[V1][0] = sx(
                                                                                        (c.g[V1][0]
                                                                                            as u32)
                                                                                            << 2,
                                                                                    );
                                                                                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x69f0));
                                                                                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                                                                                    c.g[A0][0] = c
                                                                                        .lw(
                                                                                        c.g[V1][0]
                                                                                            as u32,
                                                                                    );
                                                                                    let t = c.g[A0]
                                                                                        [0]
                                                                                        as u32;
                                                                                    match t {
0x001cdb98 => {
if event_due(c) { deliver_event_here(c, 0x001cdb98); } continue 'l_1cdb98;
}
0x001cdfcc => {
c.cycles += 6;
c.g[A0][0] = c.g[S2][0];
c.g[A1][0] = 0x1b;
c.g[RA][0] = sx(0x001cdfdc);
c.g[A2][0] = 0u64;
Callee { addr: 0x001ce560, f: ee::s04::cKeyboardPopup_IsKeyEnabled }.call(c, 0x001cdfdc)?;
let t = c.g[V0][0] == 0u64;
c.g[V0][0] = 0x1b;
if t {
break 'b_1ce130;
} else {
c.cycles += 2;
let t = true;
c.sw((c.g[S2][0] as u32).wrapping_add(0x140), c.g[V0][0]);
if t {
break 'b_1ce1d8;
} else {
break 'b_1cdfec;
}
}
}
0x001cdfec => {
break 'b_1cdfec;
}
0x001cdff8 => {
break 'b_1cdff8;
}
0x001ce018 => {
break 'b_1ce018;
}
0x001ce038 => {
break 'b_1ce038;
}
0x001ce058 => {
break 'b_1ce058;
}
0x001ce078 => {
break 'b_1ce078;
}
0x001ce098 => {
break 'b_1ce098;
}
0x001ce0b8 => {
break 'b_1ce0b8;
}
0x001ce0d8 => {
break 'b_1ce0d8;
}
0x001ce0f8 => {
break 'b_1ce0f8;
}
0x001ce138 => {
break 'b_1ce138;
}
_ => { c.jump_out(t, 0x001cdb98, 0x001ce2a8); return Ok(()); }
}
                                                                                }
                                                                                c.cycles += 3;
                                                                                c.g[V0][0] = 0x37;
                                                                                let t = true;
                                                                                c.sw((c.g[S2][0] as u32).wrapping_add(0x140), c.g[V0][0]);
                                                                                if t {
                                                                                    break 'b_1ce1d8;
                                                                                } else {
                                                                                    break 'b_1cdff8;
                                                                                }
                                                                            }
                                                                            c.cycles += 6;
                                                                            c.g[A0][0] = c.g[S2][0];
                                                                            c.g[A1][0] = 0x38;
                                                                            c.g[RA][0] =
                                                                                sx(0x001ce008);
                                                                            c.g[A2][0] = 0u64;
                                                                            Callee { addr: 0x001ce560, f: ee::s04::cKeyboardPopup_IsKeyEnabled }.call(c, 0x001ce008)?;
                                                                            let t =
                                                                                c.g[V0][0] == 0u64;
                                                                            c.g[V0][0] = 0x38;
                                                                            if t {
                                                                                break 'b_1ce130;
                                                                            } else {
                                                                                c.cycles += 2;
                                                                                let t = true;
                                                                                c.sw((c.g[S2][0] as u32).wrapping_add(0x140), c.g[V0][0]);
                                                                                if t {
                                                                                    break 'b_1ce1d8;
                                                                                } else {
                                                                                    break 'b_1ce018;
                                                                                }
                                                                            }
                                                                        }
                                                                        c.cycles += 6;
                                                                        c.g[A0][0] = c.g[S2][0];
                                                                        c.g[A1][0] = 0x2a;
                                                                        c.g[RA][0] = sx(0x001ce028);
                                                                        c.g[A2][0] = 0u64;
                                                                        Callee { addr: 0x001ce560, f: ee::s04::cKeyboardPopup_IsKeyEnabled }.call(c, 0x001ce028)?;
                                                                        let t = c.g[V0][0] == 0u64;
                                                                        c.g[V0][0] = 0x2a;
                                                                        if t {
                                                                            break 'b_1ce130;
                                                                        } else {
                                                                            c.cycles += 2;
                                                                            let t = true;
                                                                            c.sw(
                                                                                (c.g[S2][0] as u32)
                                                                                    .wrapping_add(
                                                                                        0x140,
                                                                                    ),
                                                                                c.g[V0][0],
                                                                            );
                                                                            if t {
                                                                                break 'b_1ce1d8;
                                                                            } else {
                                                                                break 'b_1ce038;
                                                                            }
                                                                        }
                                                                    }
                                                                    c.cycles += 6;
                                                                    c.g[A0][0] = c.g[S2][0];
                                                                    c.g[A1][0] = 0u64;
                                                                    c.g[RA][0] = sx(0x001ce048);
                                                                    c.g[A2][0] = 0u64;
                                                                    Callee { addr: 0x001ce560, f: ee::s04::cKeyboardPopup_IsKeyEnabled }.call(c, 0x001ce048)?;
                                                                    if c.g[V0][0] == 0u64 {
                                                                        c.g[S1][0] = 0x1;
                                                                        break 'b_1ce1d8;
                                                                    } else {
                                                                        c.cycles += 2;
                                                                        let t = true;
                                                                        c.sw(
                                                                            (c.g[S2][0] as u32)
                                                                                .wrapping_add(
                                                                                    0x140,
                                                                                ),
                                                                            0u64,
                                                                        );
                                                                        if t {
                                                                            break 'b_1ce1d8;
                                                                        } else {
                                                                            break 'b_1ce058;
                                                                        }
                                                                    }
                                                                }
                                                                c.cycles += 6;
                                                                c.g[A0][0] = c.g[S2][0];
                                                                c.g[A1][0] = 0x4c;
                                                                c.g[RA][0] = sx(0x001ce068);
                                                                c.g[A2][0] = 0u64;
                                                                Callee { addr: 0x001ce560, f: ee::s04::cKeyboardPopup_IsKeyEnabled }.call(c, 0x001ce068)?;
                                                                let t = c.g[V0][0] == 0u64;
                                                                c.g[V0][0] = 0x4c;
                                                                if t {
                                                                    break 'b_1ce130;
                                                                } else {
                                                                    c.cycles += 2;
                                                                    let t = true;
                                                                    c.sw(
                                                                        (c.g[S2][0] as u32)
                                                                            .wrapping_add(0x140),
                                                                        c.g[V0][0],
                                                                    );
                                                                    if t {
                                                                        break 'b_1ce1d8;
                                                                    } else {
                                                                        break 'b_1ce078;
                                                                    }
                                                                }
                                                            }
                                                            c.cycles += 6;
                                                            c.g[A0][0] = c.g[S2][0];
                                                            c.g[A1][0] = 0x53;
                                                            c.g[RA][0] = sx(0x001ce088);
                                                            c.g[A2][0] = 0u64;
                                                            Callee { addr: 0x001ce560, f: ee::s04::cKeyboardPopup_IsKeyEnabled }.call(c, 0x001ce088)?;
                                                            let t = c.g[V0][0] == 0u64;
                                                            c.g[V0][0] = 0x53;
                                                            if t {
                                                                break 'b_1ce130;
                                                            } else {
                                                                c.cycles += 2;
                                                                let t = true;
                                                                c.sw(
                                                                    (c.g[S2][0] as u32)
                                                                        .wrapping_add(0x140),
                                                                    c.g[V0][0],
                                                                );
                                                                if t {
                                                                    break 'b_1ce1d8;
                                                                } else {
                                                                    break 'b_1ce098;
                                                                }
                                                            }
                                                        }
                                                        c.cycles += 6;
                                                        c.g[A0][0] = c.g[S2][0];
                                                        c.g[A1][0] = 0x45;
                                                        c.g[RA][0] = sx(0x001ce0a8);
                                                        c.g[A2][0] = 0u64;
                                                        Callee {
                                                            addr: 0x001ce560,
                                                            f: ee::s04::cKeyboardPopup_IsKeyEnabled,
                                                        }
                                                        .call(c, 0x001ce0a8)?;
                                                        let t = c.g[V0][0] == 0u64;
                                                        c.g[V0][0] = 0x45;
                                                        if t {
                                                            break 'b_1ce130;
                                                        } else {
                                                            c.cycles += 2;
                                                            let t = true;
                                                            c.sw(
                                                                (c.g[S2][0] as u32)
                                                                    .wrapping_add(0x140),
                                                                c.g[V0][0],
                                                            );
                                                            if t {
                                                                break 'b_1ce1d8;
                                                            } else {
                                                                break 'b_1ce0b8;
                                                            }
                                                        }
                                                    }
                                                    c.cycles += 6;
                                                    c.g[A0][0] = c.g[S2][0];
                                                    c.g[A1][0] = 0x4f;
                                                    c.g[RA][0] = sx(0x001ce0c8);
                                                    c.g[A2][0] = 0u64;
                                                    Callee {
                                                        addr: 0x001ce560,
                                                        f: ee::s04::cKeyboardPopup_IsKeyEnabled,
                                                    }
                                                    .call(c, 0x001ce0c8)?;
                                                    let t = c.g[V0][0] == 0u64;
                                                    c.g[V0][0] = 0x4f;
                                                    if t {
                                                        break 'b_1ce130;
                                                    } else {
                                                        c.cycles += 2;
                                                        let t = true;
                                                        c.sw(
                                                            (c.g[S2][0] as u32).wrapping_add(0x140),
                                                            c.g[V0][0],
                                                        );
                                                        if t {
                                                            break 'b_1ce1d8;
                                                        } else {
                                                            break 'b_1ce0d8;
                                                        }
                                                    }
                                                }
                                                c.cycles += 6;
                                                c.g[A0][0] = c.g[S2][0];
                                                c.g[A1][0] = 0x1c;
                                                c.g[RA][0] = sx(0x001ce0e8);
                                                c.g[A2][0] = 0u64;
                                                Callee {
                                                    addr: 0x001ce560,
                                                    f: ee::s04::cKeyboardPopup_IsKeyEnabled,
                                                }
                                                .call(c, 0x001ce0e8)?;
                                                let t = c.g[V0][0] == 0u64;
                                                c.g[V0][0] = 0x1c;
                                                if t {
                                                    break 'b_1ce130;
                                                } else {
                                                    c.cycles += 2;
                                                    let t = true;
                                                    c.sw(
                                                        (c.g[S2][0] as u32).wrapping_add(0x140),
                                                        c.g[V0][0],
                                                    );
                                                    if t {
                                                        break 'b_1ce1d8;
                                                    } else {
                                                        break 'b_1ce0f8;
                                                    }
                                                }
                                            }
                                            c.cycles += 12;
                                            c.g[V1][0] =
                                                c.lw((c.g[S0][0] as u32).wrapping_add(0x8));
                                            c.g[A0][0] =
                                                c.lh((c.g[V1][0] as u32).wrapping_add(0x150));
                                            c.g[V0][0] =
                                                c.lw((c.g[V1][0] as u32).wrapping_add(0x154));
                                            let t = c.g[V0][0] as u32;
                                            c.g[RA][0] = sx(0x001ce10c);
                                            c.g[A0][0] =
                                                sx((c.g[S0][0] as u32)
                                                    .wrapping_add(c.g[A0][0] as u32));
                                            call_ptr(c, t, 0x001ce10c)?;
                                            c.g[S0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x6c));
                                            c.g[A0][0] = c.g[S2][0];
                                            c.g[A1][0] = c.g[S0][0];
                                            c.g[RA][0] = sx(0x001ce120);
                                            c.g[A2][0] = 0u64;
                                            Callee {
                                                addr: 0x001ce560,
                                                f: ee::s04::cKeyboardPopup_IsKeyEnabled,
                                            }
                                            .call(c, 0x001ce120)?;
                                            if c.g[V0][0] == 0u64 {
                                                c.g[S1][0] = 0x1;
                                                break 'b_1ce1d8;
                                            } else {
                                                c.cycles += 2;
                                                let t = true;
                                                c.sw(
                                                    (c.g[S2][0] as u32).wrapping_add(0x140),
                                                    c.g[S0][0],
                                                );
                                                if t {
                                                    break 'b_1ce1d8;
                                                } else {
                                                    break 'b_1ce130;
                                                }
                                            }
                                        }
                                        c.cycles += 2;
                                        let t = true;
                                        c.g[S1][0] = 0x1;
                                        if t {
                                            break 'b_1ce1d8;
                                        } else {
                                            break 'b_1ce138;
                                        }
                                    }
                                }
                                c.cycles += 8;
                                c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x8));
                                c.g[A0][0] = c.lh((c.g[V1][0] as u32).wrapping_add(0x158));
                                c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x15c));
                                let t = c.g[V0][0] as u32;
                                c.g[RA][0] = sx(0x001ce14c);
                                c.g[A0][0] =
                                    sx((c.g[S0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                                call_ptr(c, t, 0x001ce14c)?;
                                c.g[V0][0] = ((c.g[V0][0] as i64) < 32i64) as u64;
                                let t = c.g[V0][0] != 0u64;
                                c.g[S5][0] = 0x1;
                                if t {
                                    break 'b_1ce1d8;
                                } else {
                                    c.cycles += 13;
                                    c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x8));
                                    c.g[A0][0] = c.lh((c.g[V1][0] as u32).wrapping_add(0x158));
                                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x15c));
                                    let t = c.g[V0][0] as u32;
                                    c.g[RA][0] = sx(0x001ce16c);
                                    c.g[A0][0] =
                                        sx((c.g[S0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                                    call_ptr(c, t, 0x001ce16c)?;
                                    c.g[V0][0] = sx((c.g[V0][0] as u32) << 24);
                                    c.g[A0][0] = c.g[S2][0];
                                    c.g[S0][0] = sx(((c.g[V0][0] as u32) as i32 >> 24) as u32);
                                    c.g[RA][0] = sx(0x001ce180);
                                    c.g[A1][0] = c.g[S0][0];
                                    Callee {
                                        addr: 0x001cc6e8,
                                        f: ee::s04::cKeyboardPopup_HandleKeyChar,
                                    }
                                    .call(c, 0x001ce180)?;
                                    c.g[S1][0] = c.g[V0][0] ^ 0x1;
                                    let t = c.g[S1][0] != 0u64;
                                    c.g[S5][0] = 0x1;
                                    if t {
                                        break 'b_1ce1d8;
                                    } else {
                                        'b_1ce1d0: {
                                            c.cycles += 6;
                                            c.g[A1][0] =
                                                c.lw((c.g[S2][0] as u32).wrapping_add(0x140));
                                            c.g[A0][0] = c.g[S2][0];
                                            c.g[RA][0] = sx(0x001ce19c);
                                            c.g[A2][0] = 0u64;
                                            Callee {
                                                addr: 0x001ce560,
                                                f: ee::s04::cKeyboardPopup_IsKeyEnabled,
                                            }
                                            .call(c, 0x001ce19c)?;
                                            let t = c.g[V0][0] == 0u64;
                                            c.g[V0][0] = 0x60;
                                            if t {
                                                break 'b_1ce1d0;
                                            } else {
                                                'b_1ce1c0: {
                                                    c.cycles += 2;
                                                    let t = c.g[S0][0] != c.g[V0][0];
                                                    c.g[A1][0] = c.g[S0][0];
                                                    if t {
                                                        break 'b_1ce1c0;
                                                    } else {
                                                        c.cycles += 5;
                                                        c.g[A0][0] = c.g[S2][0];
                                                        c.g[RA][0] = sx(0x001ce1b8);
                                                        c.g[A1][0] = 0x7e;
                                                        Callee {
                                                            addr: 0x001cc620,
                                                            f: ee::s04::cKeyboardPopup_InsertChar,
                                                        }
                                                        .call(c, 0x001ce1b8)?;
                                                        let t = true;
                                                        c.g[S5][0] = 0x1;
                                                        if t {
                                                            break 'b_1ce1d8;
                                                        } else {
                                                            break 'b_1ce1c0;
                                                        }
                                                    }
                                                }
                                                c.cycles += 4;
                                                c.g[RA][0] = sx(0x001ce1c8);
                                                c.g[A0][0] = c.g[S2][0];
                                                Callee {
                                                    addr: 0x001cc620,
                                                    f: ee::s04::cKeyboardPopup_InsertChar,
                                                }
                                                .call(c, 0x001ce1c8)?;
                                                let t = true;
                                                c.g[S5][0] = 0x1;
                                                if t {
                                                    break 'b_1ce1d8;
                                                } else {
                                                    break 'b_1ce1d0;
                                                }
                                            }
                                        }
                                        c.cycles += 2;
                                        c.g[S1][0] = 0x1;
                                        c.g[S5][0] = 0x1;
                                        break 'b_1ce1d8;
                                    }
                                }
                            }
                            c.cycles += 2;
                            if c.g[S1][0] != 0u64 {
                                c.g[A1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x140));
                                break 'b_1ce1f4;
                            } else {
                                c.cycles += 4;
                                c.g[A1][0] = c.g[S5][0];
                                c.g[S3][0] = 0x1;
                                c.g[RA][0] = sx(0x001ce1f0);
                                c.g[A0][0] = c.g[S2][0];
                                Callee {
                                    addr: 0x001cc1e0,
                                    f: ee::s04::cKeyboardPopup_PressKey,
                                }
                                .call(c, 0x001ce1f0)?;
                                break 'b_1ce1f0;
                            }
                        }
                    }
                    c.cycles += 1;
                    c.g[A1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x140));
                    break 'b_1ce1f4;
                }
                'b_1ce254: {
                    c.cycles += 11;
                    c.g[A2][0] = c.g[SP][0];
                    c.g[A3][0] = 0x1;
                    c.g[RA][0] = sx(0x001ce204);
                    c.g[A0][0] = c.g[S2][0];
                    Callee {
                        addr: 0x001cd0d8,
                        f: ee::s04::cKeyboardPopup_GetKeyWidgetName,
                    }
                    .call(c, 0x001ce204)?;
                    c.g[RA][0] = sx(0x001ce20c);
                    c.g[A0][0] = c.g[SP][0];
                    call_ptr(c, 0x00317670, 0x001ce20c)?;
                    c.g[A0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x40));
                    c.g[RA][0] = sx(0x001ce218);
                    c.g[A1][0] = c.g[V0][0];
                    call_ptr(c, 0x0039d860, 0x001ce218)?;
                    if c.g[V0][0] == 0u64 {
                        c.g[V0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x10));
                        break 'b_1ce254;
                    } else {
                        c.cycles += 13;
                        c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x8));
                        c.g[AT][0] = 0x3f800000;
                        c.mtc1(1, 0);
                        c.g[A0][0] = c.lh((c.g[V1][0] as u32).wrapping_add(0x58));
                        c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0x20));
                        c.sw((c.g[SP][0] as u32).wrapping_add(0x24), 0u64);
                        c.g[A0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                        c.sw((c.g[SP][0] as u32).wrapping_add(0x28), 0u64);
                        c.sw((c.g[SP][0] as u32).wrapping_add(0x2c), 0u64);
                        c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x5c));
                        let t = c.g[V0][0] as u32;
                        c.g[RA][0] = sx(0x001ce250);
                        c.g[A1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x20));
                        call_ptr(c, t, 0x001ce250)?;
                        c.g[V0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x10));
                        break 'b_1ce254;
                    }
                }
                'b_1ce280: {
                    c.cycles += 4;
                    c.g[V1][0] = sx((c.g[GP][0] as u32).wrapping_add(0x2968));
                    c.g[A2][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x14));
                    let t = c.g[S3][0] == 0u64;
                    if c.g[A2][0] == 0 {
                        c.g[A2][0] = c.g[V1][0];
                    }
                    if t {
                        break 'b_1ce280;
                    } else {
                        c.cycles += 2;
                        let t = c.g[A2][0] == 0u64;
                        c.g[A1][0] = c.g[S4][0];
                        if t {
                            break 'b_1ce280;
                        } else {
                            c.cycles += 5;
                            c.g[V0][0] = c.lw(c.g[A2][0] as u32);
                            c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x10));
                            c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x14));
                            let t = c.g[V1][0] as u32;
                            c.g[RA][0] = sx(0x001ce280);
                            c.g[A0][0] = sx((c.g[A2][0] as u32).wrapping_add(c.g[A0][0] as u32));
                            call_ptr(c, t, 0x001ce280)?;
                            break 'b_1ce280;
                        }
                    }
                }
                c.cycles += 1;
                c.g[V0][0] = 0x1;
                break 'b_1ce284;
            }
        }
        c.cycles += 9;
        c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x90));
        c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x80));
        c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x70));
        c.lq(19, (c.g[SP][0] as u32).wrapping_add(0x60));
        c.lq(20, (c.g[SP][0] as u32).wrapping_add(0x50));
        c.lq(21, (c.g[SP][0] as u32).wrapping_add(0x40));
        c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x30));
        let t = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0xa0));
        c.pc = t;
        return Ok(());
    });
}

/// Native resume of `c_keyboard_popup_handle_input` (converted from the `entries` body): any entry
/// other than 0x001cdb98, after an unwound callee or event.
#[allow(
    unreachable_code,
    unused_assignments,
    unused_labels,
    unused_mut,
    unused_variables
)]
fn c_keyboard_popup_handle_input_resume(c: &mut Cpu) {
    guest(c, |c| {
        let mut pc: u32 = c.pc;
        loop {
            match pc {
                0x001cdb98 => {
                    c.cycles += 17;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0xa0));
                    c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x90));
                    c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x70));
                    c.g[S0][0] = c.g[A1][0];
                    c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x80));
                    c.g[S2][0] = c.g[A0][0];
                    c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x60));
                    c.sq(20, (c.g[SP][0] as u32).wrapping_add(0x50));
                    c.sq(21, (c.g[SP][0] as u32).wrapping_add(0x40));
                    c.sd((c.g[SP][0] as u32).wrapping_add(0x30), c.g[RA][0]);
                    c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x8));
                    c.g[A0][0] = c.lh((c.g[V1][0] as u32).wrapping_add(0x40));
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x44));
                    let t = c.g[V0][0] as u32;
                    c.g[RA][0] = sx(0x001cdbd4);
                    c.g[A0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    call_ptr(c, t, 0x001cdbd4)?;
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = 0x1;
                    if t {
                        pc = 0x001ce284;
                        continue;
                    }
                    pc = 0x001cdbdc;
                    continue;
                }
                0x001cdbdc => {
                    c.cycles += 14;
                    c.g[A1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x140));
                    c.g[A2][0] = c.g[SP][0];
                    c.g[A3][0] = 0x1;
                    c.g[RA][0] = sx(0x001cdbf0);
                    c.g[A0][0] = c.g[S2][0];
                    Callee {
                        addr: 0x001cd0d8,
                        f: ee::s04::cKeyboardPopup_GetKeyWidgetName,
                    }
                    .call(c, 0x001cdbf0)?;
                    c.g[S3][0] = 0u64;
                    c.g[A0][0] = c.g[SP][0];
                    c.g[RA][0] = sx(0x001cdc00);
                    c.g[S4][0] = 0x1;
                    call_ptr(c, 0x00317670, 0x001cdc00)?;
                    c.g[A0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x40));
                    c.g[RA][0] = sx(0x001cdc0c);
                    c.g[A1][0] = c.g[V0][0];
                    call_ptr(c, 0x0039d860, 0x001cdc0c)?;

                    if c.g[V0][0] == 0u64 {
                        c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x8));
                        pc = 0x001cdc44;
                        continue;
                    }
                    pc = 0x001cdc14;
                    continue;
                }
                0x001cdc14 => {
                    c.cycles += 12;
                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x8));
                    c.lwc1(0, (c.g[GP][0] as u32).wrapping_sub(0x58f8));
                    c.g[A0][0] = c.lh((c.g[V1][0] as u32).wrapping_add(0x58));
                    c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0x20));
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x24), 0u64);
                    c.g[A0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x28), 0u64);
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x2c), 0u64);
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x5c));
                    let t = c.g[V0][0] as u32;
                    c.g[RA][0] = sx(0x001cdc40);
                    c.g[A1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x20));
                    call_ptr(c, t, 0x001cdc40)?;
                    c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x8));
                    pc = 0x001cdc44;
                    continue;
                }
                0x001cdc44 => {
                    c.cycles += 6;
                    c.g[A0][0] = c.lh((c.g[V1][0] as u32).wrapping_add(0x98));
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x9c));
                    let t = c.g[V0][0] as u32;
                    c.g[RA][0] = sx(0x001cdc54);
                    c.g[A0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    call_ptr(c, t, 0x001cdc54)?;

                    if c.g[V0][0] == 0u64 {
                        c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x8));
                        pc = 0x001cdc74;
                        continue;
                    }
                    pc = 0x001cdc5c;
                    continue;
                }
                0x001cdc5c => {
                    c.cycles += 6;
                    c.g[S3][0] = 0x1;
                    c.g[A0][0] = c.g[S2][0];
                    c.g[RA][0] = sx(0x001cdc6c);
                    c.g[A1][0] = 0x1;
                    Callee {
                        addr: 0x001cb500,
                        f: ee::s04::cKeyboardPopup_MoveLeft,
                    }
                    .call(c, 0x001cdc6c)?;
                    let t = true;
                    c.g[A1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x140));
                    if t {
                        pc = 0x001ce1f4;
                        continue;
                    }
                    pc = 0x001cdc74;
                    continue;
                }
                0x001cdc74 => {
                    c.cycles += 6;
                    c.g[A0][0] = c.lh((c.g[V1][0] as u32).wrapping_add(0xa0));
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0xa4));
                    let t = c.g[V0][0] as u32;
                    c.g[RA][0] = sx(0x001cdc84);
                    c.g[A0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    call_ptr(c, t, 0x001cdc84)?;

                    if c.g[V0][0] == 0u64 {
                        c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x8));
                        pc = 0x001cdca4;
                        continue;
                    }
                    pc = 0x001cdc8c;
                    continue;
                }
                0x001cdc8c => {
                    c.cycles += 6;
                    c.g[S3][0] = 0x1;
                    c.g[A0][0] = c.g[S2][0];
                    c.g[RA][0] = sx(0x001cdc9c);
                    c.g[A1][0] = 0x1;
                    Callee {
                        addr: 0x001cb650,
                        f: ee::s04::cKeyboardPopup_MoveRight,
                    }
                    .call(c, 0x001cdc9c)?;
                    let t = true;
                    c.g[A1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x140));
                    if t {
                        pc = 0x001ce1f4;
                        continue;
                    }
                    pc = 0x001cdca4;
                    continue;
                }
                0x001cdca4 => {
                    c.cycles += 6;
                    c.g[A0][0] = c.lh((c.g[V1][0] as u32).wrapping_add(0x88));
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x8c));
                    let t = c.g[V0][0] as u32;
                    c.g[RA][0] = sx(0x001cdcb4);
                    c.g[A0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    call_ptr(c, t, 0x001cdcb4)?;

                    if c.g[V0][0] == 0u64 {
                        c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x8));
                        pc = 0x001cdcd4;
                        continue;
                    }
                    pc = 0x001cdcbc;
                    continue;
                }
                0x001cdcbc => {
                    c.cycles += 6;
                    c.g[S3][0] = 0x1;
                    c.g[A0][0] = c.g[S2][0];
                    c.g[RA][0] = sx(0x001cdccc);
                    c.g[A1][0] = 0x1;
                    Callee {
                        addr: 0x001cb7f0,
                        f: ee::s04::cKeyboardPopup_MoveUp,
                    }
                    .call(c, 0x001cdccc)?;
                    let t = true;
                    c.g[A1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x140));
                    if t {
                        pc = 0x001ce1f4;
                        continue;
                    }
                    pc = 0x001cdcd4;
                    continue;
                }
                0x001cdcd4 => {
                    c.cycles += 6;
                    c.g[A0][0] = c.lh((c.g[V1][0] as u32).wrapping_add(0x90));
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x94));
                    let t = c.g[V0][0] as u32;
                    c.g[RA][0] = sx(0x001cdce4);
                    c.g[A0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    call_ptr(c, t, 0x001cdce4)?;

                    if c.g[V0][0] == 0u64 {
                        c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x8));
                        pc = 0x001cdd04;
                        continue;
                    }
                    pc = 0x001cdcec;
                    continue;
                }
                0x001cdcec => {
                    c.cycles += 6;
                    c.g[S3][0] = 0x1;
                    c.g[A0][0] = c.g[S2][0];
                    c.g[RA][0] = sx(0x001cdcfc);
                    c.g[A1][0] = 0x1;
                    Callee {
                        addr: 0x001cb9b0,
                        f: ee::s04::cKeyboardPopup_MoveDown,
                    }
                    .call(c, 0x001cdcfc)?;
                    let t = true;
                    c.g[A1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x140));
                    if t {
                        pc = 0x001ce1f4;
                        continue;
                    }
                    pc = 0x001cdd04;
                    continue;
                }
                0x001cdd04 => {
                    c.cycles += 6;
                    c.g[A0][0] = c.lh((c.g[V1][0] as u32).wrapping_add(0x28));
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x2c));
                    let t = c.g[V0][0] as u32;
                    c.g[RA][0] = sx(0x001cdd14);
                    c.g[A0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    call_ptr(c, t, 0x001cdd14)?;

                    if c.g[V0][0] == 0u64 {
                        c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x8));
                        pc = 0x001cdd34;
                        continue;
                    }
                    pc = 0x001cdd1c;
                    continue;
                }
                0x001cdd1c => {
                    c.cycles += 6;
                    c.g[S3][0] = 0x1;
                    c.g[A0][0] = c.g[S2][0];
                    c.g[RA][0] = sx(0x001cdd2c);
                    c.g[A1][0] = 0u64;
                    Callee {
                        addr: 0x001cc1e0,
                        f: ee::s04::cKeyboardPopup_PressKey,
                    }
                    .call(c, 0x001cdd2c)?;
                    let t = true;
                    c.g[A1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x140));
                    if t {
                        pc = 0x001ce1f4;
                        continue;
                    }
                    pc = 0x001cdd34;
                    continue;
                }
                0x001cdd34 => {
                    c.cycles += 6;
                    c.g[A0][0] = c.lh((c.g[V1][0] as u32).wrapping_add(0x38));
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x3c));
                    let t = c.g[V0][0] as u32;
                    c.g[RA][0] = sx(0x001cdd44);
                    c.g[A0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    call_ptr(c, t, 0x001cdd44)?;
                    let t = c.g[V0][0] == 0u64;
                    c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x1680));
                    if t {
                        pc = 0x001cdea8;
                        continue;
                    }
                    pc = 0x001cdd4c;
                    continue;
                }
                0x001cdd4c => {
                    c.cycles += 3;
                    c.g[V0][0] = c.g[V0][0] ^ 0x1;

                    if c.g[V0][0] != 0u64 {
                        c.g[A1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x140));
                        pc = 0x001ce1f4;
                        continue;
                    }
                    pc = 0x001cdd58;
                    continue;
                }
                0x001cdd58 => {
                    c.cycles += 4;
                    c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x84));
                    let t = c.g[V1][0] != 0u64;
                    c.g[S4][0] = 0x5;
                    if t {
                        pc = 0x001ce1f0;
                        continue;
                    }
                    pc = 0x001cdd68;
                    continue;
                }
                0x001cdd68 => {
                    c.cycles += 80;
                    c.g[A1][0] = 0x460000;
                    c.g[A3][0] = 0u64;
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1a70));
                    c.g[A0][0] = 0x140;
                    c.g[A2][0] = 0x100;
                    c.g[RA][0] = sx(0x001cdd84);
                    c.g[S3][0] = 0x1;
                    call_ptr(c, 0x00317d70, 0x001cdd84)?;
                    c.g[A1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x10));
                    c.g[A2][0] = c.g[S2][0];
                    c.g[RA][0] = sx(0x001cdd94);
                    c.g[A0][0] = c.g[V0][0];
                    Callee {
                        addr: 0x001d9d48,
                        f: ee::s04::cFEStateNetHelpPopup_ctor,
                    }
                    .call(c, 0x001cdd94)?;
                    c.g[S1][0] = c.g[V0][0];
                    c.g[A1][0] = 0x6;
                    c.g[RA][0] = sx(0x001cdda4);
                    c.g[A0][0] = c.g[S1][0];
                    Callee {
                        addr: 0x001da528,
                        f: ee::s04::cFEStateNetHelpPopup_SetNumButtons,
                    }
                    .call(c, 0x001cdda4)?;
                    c.g[A0][0] = 0x460000;
                    c.g[RA][0] = sx(0x001cddb0);
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x6940));
                    call_ptr(c, 0x00317670, 0x001cddb0)?;
                    c.g[A0][0] = 0x460000;
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x54), c.g[V0][0]);
                    c.g[RA][0] = sx(0x001cddc0);
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x6950));
                    call_ptr(c, 0x00317670, 0x001cddc0)?;
                    c.g[A2][0] = c.g[V0][0];
                    c.g[A1][0] = 0u64;
                    c.g[RA][0] = sx(0x001cddd0);
                    c.g[A0][0] = c.g[S1][0];
                    Callee {
                        addr: 0x001da530,
                        f: ee::s04::cFEStateNetHelpPopup_SetBodyText,
                    }
                    .call(c, 0x001cddd0)?;
                    c.g[S0][0] = 0x460000;
                    c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x6968));
                    c.g[RA][0] = sx(0x001cdde0);
                    c.g[A0][0] = c.g[S0][0];
                    call_ptr(c, 0x00317670, 0x001cdde0)?;
                    c.g[A2][0] = c.g[V0][0];
                    c.g[A1][0] = 0u64;
                    c.g[A3][0] = 0x4;
                    c.g[RA][0] = sx(0x001cddf4);
                    c.g[A0][0] = c.g[S1][0];
                    Callee {
                        addr: 0x001da510,
                        f: ee::s04::cFEStateNetHelpPopup_SetButtonHelp,
                    }
                    .call(c, 0x001cddf4)?;
                    c.g[RA][0] = sx(0x001cddfc);
                    c.g[A0][0] = c.g[S0][0];
                    call_ptr(c, 0x00317670, 0x001cddfc)?;
                    c.g[A2][0] = c.g[V0][0];
                    c.g[A1][0] = 0x1;
                    c.g[A3][0] = 0x3;
                    c.g[RA][0] = sx(0x001cde10);
                    c.g[A0][0] = c.g[S1][0];
                    Callee {
                        addr: 0x001da510,
                        f: ee::s04::cFEStateNetHelpPopup_SetButtonHelp,
                    }
                    .call(c, 0x001cde10)?;
                    c.g[A0][0] = 0x460000;
                    c.g[RA][0] = sx(0x001cde1c);
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x6988));
                    call_ptr(c, 0x00317670, 0x001cde1c)?;
                    c.g[A2][0] = c.g[V0][0];
                    c.g[A1][0] = 0x2;
                    c.g[A3][0] = 0x5;
                    c.g[RA][0] = sx(0x001cde30);
                    c.g[A0][0] = c.g[S1][0];
                    Callee {
                        addr: 0x001da510,
                        f: ee::s04::cFEStateNetHelpPopup_SetButtonHelp,
                    }
                    .call(c, 0x001cde30)?;
                    c.g[A0][0] = 0x460000;
                    c.g[RA][0] = sx(0x001cde3c);
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x69a0));
                    call_ptr(c, 0x00317670, 0x001cde3c)?;
                    c.g[A2][0] = c.g[V0][0];
                    c.g[A1][0] = 0x3;
                    c.g[A3][0] = 0x6;
                    c.g[RA][0] = sx(0x001cde50);
                    c.g[A0][0] = c.g[S1][0];
                    Callee {
                        addr: 0x001da510,
                        f: ee::s04::cFEStateNetHelpPopup_SetButtonHelp,
                    }
                    .call(c, 0x001cde50)?;
                    c.g[A0][0] = 0x460000;
                    c.g[RA][0] = sx(0x001cde5c);
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x69b8));
                    call_ptr(c, 0x00317670, 0x001cde5c)?;
                    c.g[A2][0] = c.g[V0][0];
                    c.g[A1][0] = 0x4;
                    c.g[A3][0] = 0u64;
                    c.g[RA][0] = sx(0x001cde70);
                    c.g[A0][0] = c.g[S1][0];
                    Callee {
                        addr: 0x001da510,
                        f: ee::s04::cFEStateNetHelpPopup_SetButtonHelp,
                    }
                    .call(c, 0x001cde70)?;
                    c.g[A0][0] = 0x460000;
                    c.g[RA][0] = sx(0x001cde7c);
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x69d8));
                    call_ptr(c, 0x00317670, 0x001cde7c)?;
                    c.g[A0][0] = c.g[S1][0];
                    c.g[A1][0] = 0x5;
                    c.g[A2][0] = c.g[V0][0];
                    c.g[RA][0] = sx(0x001cde90);
                    c.g[A3][0] = 0x1;
                    Callee {
                        addr: 0x001da510,
                        f: ee::s04::cFEStateNetHelpPopup_SetButtonHelp,
                    }
                    .call(c, 0x001cde90)?;
                    c.g[A0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x10));
                    c.g[A1][0] = c.g[S1][0];
                    c.g[RA][0] = sx(0x001cdea0);
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x18));
                    call_ptr(c, 0x0039f290, 0x001cdea0)?;
                    let t = true;
                    c.g[S4][0] = 0x5;
                    if t {
                        pc = 0x001ce1f0;
                        continue;
                    }
                    pc = 0x001cdea8;
                    continue;
                }
                0x001cdea8 => {
                    c.cycles += 7;
                    c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x8));
                    c.g[A0][0] = c.lh((c.g[V1][0] as u32).wrapping_add(0x30));
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x34));
                    let t = c.g[V0][0] as u32;
                    c.g[RA][0] = sx(0x001cdebc);
                    c.g[A0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    call_ptr(c, t, 0x001cdebc)?;
                    let t = c.g[V0][0] == 0u64;
                    c.g[A1][0] = 0x1;
                    if t {
                        pc = 0x001cdf00;
                        continue;
                    }
                    pc = 0x001cdec4;
                    continue;
                }
                0x001cdec4 => {
                    c.cycles += 15;
                    c.g[A0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x10));
                    c.g[S3][0] = 0x1;
                    c.g[S4][0] = 0x6;
                    c.g[RA][0] = sx(0x001cded8);
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x18));
                    call_ptr(c, 0x0039f190, 0x001cded8)?;
                    c.g[A3][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x20));
                    c.g[A1][0] = 0u64;
                    c.g[A2][0] = 0xe;
                    c.g[V0][0] = c.lw((c.g[A3][0] as u32).wrapping_add(0x8));
                    c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x98));
                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x9c));
                    let t = c.g[V1][0] as u32;
                    c.g[RA][0] = sx(0x001cdef8);
                    c.g[A0][0] = sx((c.g[A3][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    call_ptr(c, t, 0x001cdef8)?;
                    let t = true;
                    c.g[A1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x140));
                    if t {
                        pc = 0x001ce1f4;
                        continue;
                    }
                    pc = 0x001cdf00;
                    continue;
                }
                0x001cdf00 => {
                    c.cycles += 7;
                    c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x8));
                    c.g[A0][0] = c.lh((c.g[V1][0] as u32).wrapping_add(0xc8));
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0xcc));
                    let t = c.g[V0][0] as u32;
                    c.g[RA][0] = sx(0x001cdf14);
                    c.g[A0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    call_ptr(c, t, 0x001cdf14)?;

                    if c.g[V0][0] == 0u64 {
                        c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x8));
                        pc = 0x001cdf3c;
                        continue;
                    }
                    pc = 0x001cdf1c;
                    continue;
                }
                0x001cdf1c => {
                    c.cycles += 8;
                    c.g[V0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x68));
                    c.g[S3][0] = 0x1;
                    c.g[A0][0] = c.g[S2][0];
                    c.g[V0][0] = c.g[V0][0] ^ 0x1;
                    c.g[RA][0] = sx(0x001cdf34);
                    c.sw((c.g[S2][0] as u32).wrapping_add(0x68), c.g[V0][0]);
                    Callee {
                        addr: 0x001cd708,
                        f: ee::s04::cKeyboardPopup_RefreshKeys,
                    }
                    .call(c, 0x001cdf34)?;
                    let t = true;
                    c.g[A1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x140));
                    if t {
                        pc = 0x001ce1f4;
                        continue;
                    }
                    pc = 0x001cdf3c;
                    continue;
                }
                0x001cdf3c => {
                    c.cycles += 6;
                    c.g[A0][0] = c.lh((c.g[V1][0] as u32).wrapping_add(0xd8));
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0xdc));
                    let t = c.g[V0][0] as u32;
                    c.g[RA][0] = sx(0x001cdf4c);
                    c.g[A0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    call_ptr(c, t, 0x001cdf4c)?;

                    if c.g[V0][0] == 0u64 {
                        c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x8));
                        pc = 0x001cdf74;
                        continue;
                    }
                    pc = 0x001cdf54;
                    continue;
                }
                0x001cdf54 => {
                    c.cycles += 8;
                    c.g[V0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x6c));
                    c.g[S3][0] = 0x1;
                    c.g[A0][0] = c.g[S2][0];
                    c.g[V0][0] = c.g[V0][0] ^ 0x1;
                    c.g[RA][0] = sx(0x001cdf6c);
                    c.sw((c.g[S2][0] as u32).wrapping_add(0x6c), c.g[V0][0]);
                    Callee {
                        addr: 0x001cd708,
                        f: ee::s04::cKeyboardPopup_RefreshKeys,
                    }
                    .call(c, 0x001cdf6c)?;
                    let t = true;
                    c.g[A1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x140));
                    if t {
                        pc = 0x001ce1f4;
                        continue;
                    }
                    pc = 0x001cdf74;
                    continue;
                }
                0x001cdf74 => {
                    c.cycles += 7;
                    c.g[S1][0] = 0u64;
                    c.g[A0][0] = c.lh((c.g[V1][0] as u32).wrapping_add(0x148));
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x14c));
                    let t = c.g[V0][0] as u32;
                    c.g[RA][0] = sx(0x001cdf88);
                    c.g[A0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    call_ptr(c, t, 0x001cdf88)?;
                    let t = c.g[V0][0] == 0u64;
                    c.g[S5][0] = 0u64;
                    if t {
                        pc = 0x001ce1f0;
                        continue;
                    }
                    pc = 0x001cdf90;
                    continue;
                }
                0x001cdf90 => {
                    c.cycles += 9;
                    c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x8));
                    c.g[A0][0] = c.lh((c.g[V1][0] as u32).wrapping_add(0x150));
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x154));
                    let t = c.g[V0][0] as u32;
                    c.g[RA][0] = sx(0x001cdfa4);
                    c.g[A0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    call_ptr(c, t, 0x001cdfa4)?;
                    c.g[V1][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x8));
                    c.g[V0][0] = (c.g[V1][0] < 0x72u64) as u64;
                    let t = c.g[V0][0] == 0u64;
                    c.g[V0][0] = 0x460000;
                    if t {
                        pc = 0x001ce138;
                        continue;
                    }
                    pc = 0x001cdfb4;
                    continue;
                }
                0x001cdfb4 => {
                    c.cycles += 6;
                    c.g[V1][0] = sx((c.g[V1][0] as u32) << 2);
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x69f0));
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    c.g[A0][0] = c.lw(c.g[V1][0] as u32);
                    let t = c.g[A0][0] as u32;

                    pc = t;
                    continue;
                }
                0x001cdfcc => {
                    c.cycles += 6;
                    c.g[A0][0] = c.g[S2][0];
                    c.g[A1][0] = 0x1b;
                    c.g[RA][0] = sx(0x001cdfdc);
                    c.g[A2][0] = 0u64;
                    Callee {
                        addr: 0x001ce560,
                        f: ee::s04::cKeyboardPopup_IsKeyEnabled,
                    }
                    .call(c, 0x001cdfdc)?;
                    let t = c.g[V0][0] == 0u64;
                    c.g[V0][0] = 0x1b;
                    if t {
                        pc = 0x001ce130;
                        continue;
                    }
                    pc = 0x001cdfe4;
                    continue;
                }
                0x001cdfe4 => {
                    c.cycles += 2;
                    let t = true;
                    c.sw((c.g[S2][0] as u32).wrapping_add(0x140), c.g[V0][0]);
                    if t {
                        pc = 0x001ce1d8;
                        continue;
                    }
                    pc = 0x001cdfec;
                    continue;
                }
                0x001cdfec => {
                    c.cycles += 3;
                    c.g[V0][0] = 0x37;
                    let t = true;
                    c.sw((c.g[S2][0] as u32).wrapping_add(0x140), c.g[V0][0]);
                    if t {
                        pc = 0x001ce1d8;
                        continue;
                    }
                    pc = 0x001cdff8;
                    continue;
                }
                0x001cdff8 => {
                    c.cycles += 6;
                    c.g[A0][0] = c.g[S2][0];
                    c.g[A1][0] = 0x38;
                    c.g[RA][0] = sx(0x001ce008);
                    c.g[A2][0] = 0u64;
                    Callee {
                        addr: 0x001ce560,
                        f: ee::s04::cKeyboardPopup_IsKeyEnabled,
                    }
                    .call(c, 0x001ce008)?;
                    let t = c.g[V0][0] == 0u64;
                    c.g[V0][0] = 0x38;
                    if t {
                        pc = 0x001ce130;
                        continue;
                    }
                    pc = 0x001ce010;
                    continue;
                }
                0x001ce010 => {
                    c.cycles += 2;
                    let t = true;
                    c.sw((c.g[S2][0] as u32).wrapping_add(0x140), c.g[V0][0]);
                    if t {
                        pc = 0x001ce1d8;
                        continue;
                    }
                    pc = 0x001ce018;
                    continue;
                }
                0x001ce018 => {
                    c.cycles += 6;
                    c.g[A0][0] = c.g[S2][0];
                    c.g[A1][0] = 0x2a;
                    c.g[RA][0] = sx(0x001ce028);
                    c.g[A2][0] = 0u64;
                    Callee {
                        addr: 0x001ce560,
                        f: ee::s04::cKeyboardPopup_IsKeyEnabled,
                    }
                    .call(c, 0x001ce028)?;
                    let t = c.g[V0][0] == 0u64;
                    c.g[V0][0] = 0x2a;
                    if t {
                        pc = 0x001ce130;
                        continue;
                    }
                    pc = 0x001ce030;
                    continue;
                }
                0x001ce030 => {
                    c.cycles += 2;
                    let t = true;
                    c.sw((c.g[S2][0] as u32).wrapping_add(0x140), c.g[V0][0]);
                    if t {
                        pc = 0x001ce1d8;
                        continue;
                    }
                    pc = 0x001ce038;
                    continue;
                }
                0x001ce038 => {
                    c.cycles += 6;
                    c.g[A0][0] = c.g[S2][0];
                    c.g[A1][0] = 0u64;
                    c.g[RA][0] = sx(0x001ce048);
                    c.g[A2][0] = 0u64;
                    Callee {
                        addr: 0x001ce560,
                        f: ee::s04::cKeyboardPopup_IsKeyEnabled,
                    }
                    .call(c, 0x001ce048)?;

                    if c.g[V0][0] == 0u64 {
                        c.g[S1][0] = 0x1;
                        pc = 0x001ce1d8;
                        continue;
                    }
                    pc = 0x001ce050;
                    continue;
                }
                0x001ce050 => {
                    c.cycles += 2;
                    let t = true;
                    c.sw((c.g[S2][0] as u32).wrapping_add(0x140), 0u64);
                    if t {
                        pc = 0x001ce1d8;
                        continue;
                    }
                    pc = 0x001ce058;
                    continue;
                }
                0x001ce058 => {
                    c.cycles += 6;
                    c.g[A0][0] = c.g[S2][0];
                    c.g[A1][0] = 0x4c;
                    c.g[RA][0] = sx(0x001ce068);
                    c.g[A2][0] = 0u64;
                    Callee {
                        addr: 0x001ce560,
                        f: ee::s04::cKeyboardPopup_IsKeyEnabled,
                    }
                    .call(c, 0x001ce068)?;
                    let t = c.g[V0][0] == 0u64;
                    c.g[V0][0] = 0x4c;
                    if t {
                        pc = 0x001ce130;
                        continue;
                    }
                    pc = 0x001ce070;
                    continue;
                }
                0x001ce070 => {
                    c.cycles += 2;
                    let t = true;
                    c.sw((c.g[S2][0] as u32).wrapping_add(0x140), c.g[V0][0]);
                    if t {
                        pc = 0x001ce1d8;
                        continue;
                    }
                    pc = 0x001ce078;
                    continue;
                }
                0x001ce078 => {
                    c.cycles += 6;
                    c.g[A0][0] = c.g[S2][0];
                    c.g[A1][0] = 0x53;
                    c.g[RA][0] = sx(0x001ce088);
                    c.g[A2][0] = 0u64;
                    Callee {
                        addr: 0x001ce560,
                        f: ee::s04::cKeyboardPopup_IsKeyEnabled,
                    }
                    .call(c, 0x001ce088)?;
                    let t = c.g[V0][0] == 0u64;
                    c.g[V0][0] = 0x53;
                    if t {
                        pc = 0x001ce130;
                        continue;
                    }
                    pc = 0x001ce090;
                    continue;
                }
                0x001ce090 => {
                    c.cycles += 2;
                    let t = true;
                    c.sw((c.g[S2][0] as u32).wrapping_add(0x140), c.g[V0][0]);
                    if t {
                        pc = 0x001ce1d8;
                        continue;
                    }
                    pc = 0x001ce098;
                    continue;
                }
                0x001ce098 => {
                    c.cycles += 6;
                    c.g[A0][0] = c.g[S2][0];
                    c.g[A1][0] = 0x45;
                    c.g[RA][0] = sx(0x001ce0a8);
                    c.g[A2][0] = 0u64;
                    Callee {
                        addr: 0x001ce560,
                        f: ee::s04::cKeyboardPopup_IsKeyEnabled,
                    }
                    .call(c, 0x001ce0a8)?;
                    let t = c.g[V0][0] == 0u64;
                    c.g[V0][0] = 0x45;
                    if t {
                        pc = 0x001ce130;
                        continue;
                    }
                    pc = 0x001ce0b0;
                    continue;
                }
                0x001ce0b0 => {
                    c.cycles += 2;
                    let t = true;
                    c.sw((c.g[S2][0] as u32).wrapping_add(0x140), c.g[V0][0]);
                    if t {
                        pc = 0x001ce1d8;
                        continue;
                    }
                    pc = 0x001ce0b8;
                    continue;
                }
                0x001ce0b8 => {
                    c.cycles += 6;
                    c.g[A0][0] = c.g[S2][0];
                    c.g[A1][0] = 0x4f;
                    c.g[RA][0] = sx(0x001ce0c8);
                    c.g[A2][0] = 0u64;
                    Callee {
                        addr: 0x001ce560,
                        f: ee::s04::cKeyboardPopup_IsKeyEnabled,
                    }
                    .call(c, 0x001ce0c8)?;
                    let t = c.g[V0][0] == 0u64;
                    c.g[V0][0] = 0x4f;
                    if t {
                        pc = 0x001ce130;
                        continue;
                    }
                    pc = 0x001ce0d0;
                    continue;
                }
                0x001ce0d0 => {
                    c.cycles += 2;
                    let t = true;
                    c.sw((c.g[S2][0] as u32).wrapping_add(0x140), c.g[V0][0]);
                    if t {
                        pc = 0x001ce1d8;
                        continue;
                    }
                    pc = 0x001ce0d8;
                    continue;
                }
                0x001ce0d8 => {
                    c.cycles += 6;
                    c.g[A0][0] = c.g[S2][0];
                    c.g[A1][0] = 0x1c;
                    c.g[RA][0] = sx(0x001ce0e8);
                    c.g[A2][0] = 0u64;
                    Callee {
                        addr: 0x001ce560,
                        f: ee::s04::cKeyboardPopup_IsKeyEnabled,
                    }
                    .call(c, 0x001ce0e8)?;
                    let t = c.g[V0][0] == 0u64;
                    c.g[V0][0] = 0x1c;
                    if t {
                        pc = 0x001ce130;
                        continue;
                    }
                    pc = 0x001ce0f0;
                    continue;
                }
                0x001ce0f0 => {
                    c.cycles += 2;
                    let t = true;
                    c.sw((c.g[S2][0] as u32).wrapping_add(0x140), c.g[V0][0]);
                    if t {
                        pc = 0x001ce1d8;
                        continue;
                    }
                    pc = 0x001ce0f8;
                    continue;
                }
                0x001ce0f8 => {
                    c.cycles += 12;
                    c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x8));
                    c.g[A0][0] = c.lh((c.g[V1][0] as u32).wrapping_add(0x150));
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x154));
                    let t = c.g[V0][0] as u32;
                    c.g[RA][0] = sx(0x001ce10c);
                    c.g[A0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    call_ptr(c, t, 0x001ce10c)?;
                    c.g[S0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x6c));
                    c.g[A0][0] = c.g[S2][0];
                    c.g[A1][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x001ce120);
                    c.g[A2][0] = 0u64;
                    Callee {
                        addr: 0x001ce560,
                        f: ee::s04::cKeyboardPopup_IsKeyEnabled,
                    }
                    .call(c, 0x001ce120)?;

                    if c.g[V0][0] == 0u64 {
                        c.g[S1][0] = 0x1;
                        pc = 0x001ce1d8;
                        continue;
                    }
                    pc = 0x001ce128;
                    continue;
                }
                0x001ce128 => {
                    c.cycles += 2;
                    let t = true;
                    c.sw((c.g[S2][0] as u32).wrapping_add(0x140), c.g[S0][0]);
                    if t {
                        pc = 0x001ce1d8;
                        continue;
                    }
                    pc = 0x001ce130;
                    continue;
                }
                0x001ce130 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[S1][0] = 0x1;
                    if t {
                        pc = 0x001ce1d8;
                        continue;
                    }
                    pc = 0x001ce138;
                    continue;
                }
                0x001ce138 => {
                    c.cycles += 8;
                    c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x8));
                    c.g[A0][0] = c.lh((c.g[V1][0] as u32).wrapping_add(0x158));
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x15c));
                    let t = c.g[V0][0] as u32;
                    c.g[RA][0] = sx(0x001ce14c);
                    c.g[A0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    call_ptr(c, t, 0x001ce14c)?;
                    c.g[V0][0] = ((c.g[V0][0] as i64) < 32i64) as u64;
                    let t = c.g[V0][0] != 0u64;
                    c.g[S5][0] = 0x1;
                    if t {
                        pc = 0x001ce1d8;
                        continue;
                    }
                    pc = 0x001ce158;
                    continue;
                }
                0x001ce158 => {
                    c.cycles += 13;
                    c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x8));
                    c.g[A0][0] = c.lh((c.g[V1][0] as u32).wrapping_add(0x158));
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x15c));
                    let t = c.g[V0][0] as u32;
                    c.g[RA][0] = sx(0x001ce16c);
                    c.g[A0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    call_ptr(c, t, 0x001ce16c)?;
                    c.g[V0][0] = sx((c.g[V0][0] as u32) << 24);
                    c.g[A0][0] = c.g[S2][0];
                    c.g[S0][0] = sx(((c.g[V0][0] as u32) as i32 >> 24) as u32);
                    c.g[RA][0] = sx(0x001ce180);
                    c.g[A1][0] = c.g[S0][0];
                    Callee {
                        addr: 0x001cc6e8,
                        f: ee::s04::cKeyboardPopup_HandleKeyChar,
                    }
                    .call(c, 0x001ce180)?;
                    c.g[S1][0] = c.g[V0][0] ^ 0x1;
                    let t = c.g[S1][0] != 0u64;
                    c.g[S5][0] = 0x1;
                    if t {
                        pc = 0x001ce1d8;
                        continue;
                    }
                    pc = 0x001ce18c;
                    continue;
                }
                0x001ce18c => {
                    c.cycles += 6;
                    c.g[A1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x140));
                    c.g[A0][0] = c.g[S2][0];
                    c.g[RA][0] = sx(0x001ce19c);
                    c.g[A2][0] = 0u64;
                    Callee {
                        addr: 0x001ce560,
                        f: ee::s04::cKeyboardPopup_IsKeyEnabled,
                    }
                    .call(c, 0x001ce19c)?;
                    let t = c.g[V0][0] == 0u64;
                    c.g[V0][0] = 0x60;
                    if t {
                        pc = 0x001ce1d0;
                        continue;
                    }
                    pc = 0x001ce1a4;
                    continue;
                }
                0x001ce1a4 => {
                    c.cycles += 2;
                    let t = c.g[S0][0] != c.g[V0][0];
                    c.g[A1][0] = c.g[S0][0];
                    if t {
                        pc = 0x001ce1c0;
                        continue;
                    }
                    pc = 0x001ce1ac;
                    continue;
                }
                0x001ce1ac => {
                    c.cycles += 5;
                    c.g[A0][0] = c.g[S2][0];
                    c.g[RA][0] = sx(0x001ce1b8);
                    c.g[A1][0] = 0x7e;
                    Callee {
                        addr: 0x001cc620,
                        f: ee::s04::cKeyboardPopup_InsertChar,
                    }
                    .call(c, 0x001ce1b8)?;
                    let t = true;
                    c.g[S5][0] = 0x1;
                    if t {
                        pc = 0x001ce1d8;
                        continue;
                    }
                    pc = 0x001ce1c0;
                    continue;
                }
                0x001ce1c0 => {
                    c.cycles += 4;
                    c.g[RA][0] = sx(0x001ce1c8);
                    c.g[A0][0] = c.g[S2][0];
                    Callee {
                        addr: 0x001cc620,
                        f: ee::s04::cKeyboardPopup_InsertChar,
                    }
                    .call(c, 0x001ce1c8)?;
                    let t = true;
                    c.g[S5][0] = 0x1;
                    if t {
                        pc = 0x001ce1d8;
                        continue;
                    }
                    pc = 0x001ce1d0;
                    continue;
                }
                0x001ce1d0 => {
                    c.cycles += 2;
                    c.g[S1][0] = 0x1;
                    c.g[S5][0] = 0x1;
                    pc = 0x001ce1d8;
                    continue;
                }
                0x001ce1d8 => {
                    c.cycles += 2;

                    if c.g[S1][0] != 0u64 {
                        c.g[A1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x140));
                        pc = 0x001ce1f4;
                        continue;
                    }
                    pc = 0x001ce1e0;
                    continue;
                }
                0x001ce1e0 => {
                    c.cycles += 4;
                    c.g[A1][0] = c.g[S5][0];
                    c.g[S3][0] = 0x1;
                    c.g[RA][0] = sx(0x001ce1f0);
                    c.g[A0][0] = c.g[S2][0];
                    Callee {
                        addr: 0x001cc1e0,
                        f: ee::s04::cKeyboardPopup_PressKey,
                    }
                    .call(c, 0x001ce1f0)?;
                    pc = 0x001ce1f0;
                    continue;
                }
                0x001ce1f0 => {
                    c.cycles += 1;
                    c.g[A1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x140));
                    pc = 0x001ce1f4;
                    continue;
                }
                0x001ce1f4 => {
                    c.cycles += 11;
                    c.g[A2][0] = c.g[SP][0];
                    c.g[A3][0] = 0x1;
                    c.g[RA][0] = sx(0x001ce204);
                    c.g[A0][0] = c.g[S2][0];
                    Callee {
                        addr: 0x001cd0d8,
                        f: ee::s04::cKeyboardPopup_GetKeyWidgetName,
                    }
                    .call(c, 0x001ce204)?;
                    c.g[RA][0] = sx(0x001ce20c);
                    c.g[A0][0] = c.g[SP][0];
                    call_ptr(c, 0x00317670, 0x001ce20c)?;
                    c.g[A0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x40));
                    c.g[RA][0] = sx(0x001ce218);
                    c.g[A1][0] = c.g[V0][0];
                    call_ptr(c, 0x0039d860, 0x001ce218)?;

                    if c.g[V0][0] == 0u64 {
                        c.g[V0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x10));
                        pc = 0x001ce254;
                        continue;
                    }
                    pc = 0x001ce220;
                    continue;
                }
                0x001ce220 => {
                    c.cycles += 13;
                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x8));
                    c.g[AT][0] = 0x3f800000;
                    c.mtc1(1, 0);
                    c.g[A0][0] = c.lh((c.g[V1][0] as u32).wrapping_add(0x58));
                    c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0x20));
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x24), 0u64);
                    c.g[A0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x28), 0u64);
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x2c), 0u64);
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x5c));
                    let t = c.g[V0][0] as u32;
                    c.g[RA][0] = sx(0x001ce250);
                    c.g[A1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x20));
                    call_ptr(c, t, 0x001ce250)?;
                    c.g[V0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x10));
                    pc = 0x001ce254;
                    continue;
                }
                0x001ce254 => {
                    c.cycles += 4;
                    c.g[V1][0] = sx((c.g[GP][0] as u32).wrapping_add(0x2968));
                    c.g[A2][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x14));
                    let t = c.g[S3][0] == 0u64;
                    if c.g[A2][0] == 0 {
                        c.g[A2][0] = c.g[V1][0];
                    }
                    if t {
                        pc = 0x001ce280;
                        continue;
                    }
                    pc = 0x001ce264;
                    continue;
                }
                0x001ce264 => {
                    c.cycles += 2;
                    let t = c.g[A2][0] == 0u64;
                    c.g[A1][0] = c.g[S4][0];
                    if t {
                        pc = 0x001ce280;
                        continue;
                    }
                    pc = 0x001ce26c;
                    continue;
                }
                0x001ce26c => {
                    c.cycles += 5;
                    c.g[V0][0] = c.lw(c.g[A2][0] as u32);
                    c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x10));
                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x14));
                    let t = c.g[V1][0] as u32;
                    c.g[RA][0] = sx(0x001ce280);
                    c.g[A0][0] = sx((c.g[A2][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    call_ptr(c, t, 0x001ce280)?;
                    pc = 0x001ce280;
                    continue;
                }
                0x001ce280 => {
                    c.cycles += 1;
                    c.g[V0][0] = 0x1;
                    pc = 0x001ce284;
                    continue;
                }
                0x001ce284 => {
                    c.cycles += 9;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x90));
                    c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x80));
                    c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x70));
                    c.lq(19, (c.g[SP][0] as u32).wrapping_add(0x60));
                    c.lq(20, (c.g[SP][0] as u32).wrapping_add(0x50));
                    c.lq(21, (c.g[SP][0] as u32).wrapping_add(0x40));
                    c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x30));
                    let t = c.g[RA][0] as u32;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0xa0));
                    c.pc = t;
                    return Ok(());
                }
                _ => {
                    c.jump_out(pc, 0x001cdb98, 0x001ce2a8);
                    return Ok(());
                }
            }
        }
    });
}





/// `int cFEPopupConfirm_LayoutTextEntry(self, info)` (0x1c6d30): lay out the text-entry widgets (`+0x80/+0x84/+0x88/+0x8c`) on the first call (`info[0] == -1`, then set to 1, returns 1), else hide them again (returns 0).
/// Converted from the generated body: every register, cycle and call kept.
pub fn c_fe_popup_confirm_layout_text_entry(c: &mut Cpu) {
    guest(c, |c| {
        'b_1c7024: {
            'b_1c6f28: {
                c.cycles += 11;
                c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x80));
                c.g[V0][0] = 0xffffffffffffffff;
                c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x50));
                c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x40));
                c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x60));
                c.g[S2][0] = c.g[A1][0];
                c.sd((c.g[SP][0] as u32).wrapping_add(0x30), c.g[RA][0]);
                c.swc1(20, (c.g[SP][0] as u32).wrapping_add(0x70));
                c.g[V1][0] = c.lw(c.g[S2][0] as u32);
                let t = c.g[V1][0] != c.g[V0][0];
                c.g[S1][0] = c.g[A0][0];
                if t {
                    break 'b_1c6f28;
                } else {
                    'b_1c6e10: {
                        c.cycles += 12;
                        c.g[V0][0] = 0x500000;
                        c.g[A1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x84));
                        c.mtc1(0, 20);
                        c.g[A3][0] = sx((c.g[V0][0] as u32).wrapping_sub(0xf28));
                        c.ldl(3, (c.g[A3][0] as u32).wrapping_add(0x7));
                        c.ldr(3, c.g[A3][0] as u32);
                        c.g[A0][0] = c.lw((c.g[A3][0] as u32).wrapping_add(0x8));
                        c.sdl(3, (c.g[SP][0] as u32).wrapping_add(0x17));
                        c.sdr(3, (c.g[SP][0] as u32).wrapping_add(0x10));
                        c.sw((c.g[SP][0] as u32).wrapping_add(0x18), c.g[A0][0]);
                        let t = c.g[A1][0] == 0u64;
                        c.g[S0][0] = sx((c.g[S2][0] as u32).wrapping_add(0x14));
                        if t {
                            break 'b_1c6e10;
                        } else {
                            c.cycles += 33;
                            c.g[A0][0] = c.g[S1][0];
                            c.g[RA][0] = sx(0x001c6d98);
                            c.g[A2][0] = c.g[S0][0];
                            Callee {
                                addr: 0x001c8050,
                                f: ee::s03::cFEPopupConfirm_SetTextFromDesc,
                            }
                            .call(c, 0x001c6d98)?;
                            c.g[A1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x84));
                            c.g[A2][0] = c.g[SP][0];
                            c.g[RA][0] = sx(0x001c6da8);
                            c.g[A0][0] = c.g[S1][0];
                            Callee {
                                addr: 0x001c8628,
                                f: ee::s03::cFEPopupConfirm_GetWidgetSize,
                            }
                            .call(c, 0x001c6da8)?;
                            c.g[A1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x84));
                            c.g[A3][0] = sx((c.g[SP][0] as u32).wrapping_add(0x20));
                            c.g[A2][0] = c.g[S0][0];
                            c.g[RA][0] = sx(0x001c6dbc);
                            c.g[A0][0] = c.g[S1][0];
                            Callee {
                                addr: 0x001c8320,
                                f: ee::s03::cFEPopupConfirm_MeasureDesc,
                            }
                            .call(c, 0x001c6dbc)?;
                            c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x84));
                            c.g[A1][0] = 0u64;
                            c.lwc1(20, (c.g[SP][0] as u32).wrapping_add(0x28));
                            c.ldl(8, (c.g[A0][0] as u32).wrapping_add(0x4b));
                            c.ldr(8, (c.g[A0][0] as u32).wrapping_add(0x44));
                            c.g[T1][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x4c));
                            c.sdl(8, (c.g[SP][0] as u32).wrapping_add(0x17));
                            c.sdr(8, (c.g[SP][0] as u32).wrapping_add(0x10));
                            c.sw((c.g[SP][0] as u32).wrapping_add(0x18), c.g[T1][0]);
                            c.g[V0][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x8));
                            c.g[V1][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x40));
                            c.g[A2][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x44));
                            let t = c.g[A2][0] as u32;
                            c.g[RA][0] = sx(0x001c6df4);
                            c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(c.g[V1][0] as u32));
                            call_ptr(c, t, 0x001c6df4)?;
                            c.g[A3][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x84));
                            c.g[A1][0] = 0x1;
                            c.g[V0][0] = c.lw((c.g[A3][0] as u32).wrapping_add(0x8));
                            c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x48));
                            c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x4c));
                            let t = c.g[V1][0] as u32;
                            c.g[RA][0] = sx(0x001c6e10);
                            c.g[A0][0] = sx((c.g[A3][0] as u32).wrapping_add(c.g[A0][0] as u32));
                            call_ptr(c, t, 0x001c6e10)?;
                            break 'b_1c6e10;
                        }
                    }
                    'b_1c6ebc: {
                        c.cycles += 3;
                        c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x80));
                        let t = c.g[V0][0] == 0u64;
                        c.g[A1][0] = sx((c.g[S1][0] as u32).wrapping_add(0x2b0));
                        if t {
                            break 'b_1c6ebc;
                        } else {
                            c.cycles += 40;
                            c.g[A0][0] = c.g[S1][0];
                            c.g[RA][0] = sx(0x001c6e28);
                            c.g[A2][0] = sx((c.g[S2][0] as u32).wrapping_add(0x1c));
                            Callee {
                                addr: 0x001c80e8,
                                f: ee::s03::cFEPopupConfirm_DescToString,
                            }
                            .call(c, 0x001c6e28)?;
                            c.ldl(4, (c.g[SP][0] as u32).wrapping_add(0x17));
                            c.ldr(4, (c.g[SP][0] as u32).wrapping_add(0x10));
                            c.g[A1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x18));
                            c.sdl(4, (c.g[SP][0] as u32).wrapping_add(0x27));
                            c.sdr(4, (c.g[SP][0] as u32).wrapping_add(0x20));
                            c.sw((c.g[SP][0] as u32).wrapping_add(0x28), c.g[A1][0]);
                            c.g[AT][0] = 0x41200000;
                            c.mtc1(1, 1);
                            c.g[A0][0] = c.g[S1][0];
                            c.lwc1(0, (c.g[SP][0] as u32).wrapping_add(0x20));
                            c.g[A2][0] = c.g[SP][0];
                            c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x80));
                            c.add_s(0, 0, 20);
                            c.add_s(0, 0, 1);
                            c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0x20));
                            c.ldl(8, (c.g[SP][0] as u32).wrapping_add(0x27));
                            c.ldr(8, (c.g[SP][0] as u32).wrapping_add(0x20));
                            c.g[T1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x28));
                            c.sdl(8, (c.g[V0][0] as u32).wrapping_add(0x4b));
                            c.sdr(8, (c.g[V0][0] as u32).wrapping_add(0x44));
                            c.sw((c.g[V0][0] as u32).wrapping_add(0x4c), c.g[T1][0]);
                            c.g[RA][0] = sx(0x001c6e84);
                            c.g[A1][0] = sx((c.g[S1][0] as u32).wrapping_add(0x260));
                            Callee {
                                addr: 0x001c9b68,
                                f: ee::s03::cFEPopupConfirm_AccumulateSize,
                            }
                            .call(c, 0x001c6e84)?;
                            c.g[A2][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x80));
                            c.g[A1][0] = 0u64;
                            c.g[V0][0] = c.lw((c.g[A2][0] as u32).wrapping_add(0x8));
                            c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x40));
                            c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x44));
                            let t = c.g[V1][0] as u32;
                            c.g[RA][0] = sx(0x001c6ea0);
                            c.g[A0][0] = sx((c.g[A2][0] as u32).wrapping_add(c.g[A0][0] as u32));
                            call_ptr(c, t, 0x001c6ea0)?;
                            c.g[A2][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x80));
                            c.g[A1][0] = 0x1;
                            c.g[V0][0] = c.lw((c.g[A2][0] as u32).wrapping_add(0x8));
                            c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x48));
                            c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x4c));
                            let t = c.g[V1][0] as u32;
                            c.g[RA][0] = sx(0x001c6ebc);
                            c.g[A0][0] = sx((c.g[A2][0] as u32).wrapping_add(c.g[A0][0] as u32));
                            call_ptr(c, t, 0x001c6ebc)?;
                            break 'b_1c6ebc;
                        }
                    }
                    'b_1c6ef8: {
                        c.cycles += 3;
                        c.g[A2][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x88));
                        let t = c.g[A2][0] == 0u64;
                        c.g[A1][0] = 0u64;
                        if t {
                            break 'b_1c6ef8;
                        } else {
                            c.cycles += 12;
                            c.g[V0][0] = c.lw((c.g[A2][0] as u32).wrapping_add(0x8));
                            c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x40));
                            c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x44));
                            let t = c.g[V1][0] as u32;
                            c.g[RA][0] = sx(0x001c6edc);
                            c.g[A0][0] = sx((c.g[A2][0] as u32).wrapping_add(c.g[A0][0] as u32));
                            call_ptr(c, t, 0x001c6edc)?;
                            c.g[A2][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x88));
                            c.g[A1][0] = 0x1;
                            c.g[V0][0] = c.lw((c.g[A2][0] as u32).wrapping_add(0x8));
                            c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x48));
                            c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x4c));
                            let t = c.g[V1][0] as u32;
                            c.g[RA][0] = sx(0x001c6ef8);
                            c.g[A0][0] = sx((c.g[A2][0] as u32).wrapping_add(c.g[A0][0] as u32));
                            call_ptr(c, t, 0x001c6ef8)?;
                            break 'b_1c6ef8;
                        }
                    }
                    'b_1c6f18: {
                        c.cycles += 3;
                        c.g[A2][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8c));
                        let t = c.g[A2][0] == 0u64;
                        c.g[A1][0] = 0x1;
                        if t {
                            break 'b_1c6f18;
                        } else {
                            c.cycles += 5;
                            c.g[V0][0] = c.lw((c.g[A2][0] as u32).wrapping_add(0x8));
                            c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x48));
                            c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x4c));
                            let t = c.g[V1][0] as u32;
                            c.g[RA][0] = sx(0x001c6f18);
                            c.g[A0][0] = sx((c.g[A2][0] as u32).wrapping_add(c.g[A0][0] as u32));
                            call_ptr(c, t, 0x001c6f18)?;
                            break 'b_1c6f18;
                        }
                    }
                    c.cycles += 4;
                    c.g[V1][0] = 0x1;
                    c.g[V0][0] = 0x1;
                    let t = true;
                    c.sw(c.g[S2][0] as u32, c.g[V1][0]);
                    if t {
                        break 'b_1c7024;
                    } else {
                        break 'b_1c6f28;
                    }
                }
            }
            'b_1c6f64: {
                c.cycles += 3;
                c.g[A2][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x88));
                let t = c.g[A2][0] == 0u64;
                c.g[A1][0] = 0x1;
                if t {
                    break 'b_1c6f64;
                } else {
                    c.cycles += 12;
                    c.g[V0][0] = c.lw((c.g[A2][0] as u32).wrapping_add(0x8));
                    c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x40));
                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x44));
                    let t = c.g[V1][0] as u32;
                    c.g[RA][0] = sx(0x001c6f48);
                    c.g[A0][0] = sx((c.g[A2][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    call_ptr(c, t, 0x001c6f48)?;
                    c.g[A2][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x88));
                    c.g[A1][0] = 0u64;
                    c.g[V0][0] = c.lw((c.g[A2][0] as u32).wrapping_add(0x8));
                    c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x48));
                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x4c));
                    let t = c.g[V1][0] as u32;
                    c.g[RA][0] = sx(0x001c6f64);
                    c.g[A0][0] = sx((c.g[A2][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    call_ptr(c, t, 0x001c6f64)?;
                    break 'b_1c6f64;
                }
            }
            'b_1c6fa0: {
                c.cycles += 3;
                c.g[A2][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x84));
                let t = c.g[A2][0] == 0u64;
                c.g[A1][0] = 0x1;
                if t {
                    break 'b_1c6fa0;
                } else {
                    c.cycles += 12;
                    c.g[V0][0] = c.lw((c.g[A2][0] as u32).wrapping_add(0x8));
                    c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x40));
                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x44));
                    let t = c.g[V1][0] as u32;
                    c.g[RA][0] = sx(0x001c6f84);
                    c.g[A0][0] = sx((c.g[A2][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    call_ptr(c, t, 0x001c6f84)?;
                    c.g[A2][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x84));
                    c.g[A1][0] = 0u64;
                    c.g[V0][0] = c.lw((c.g[A2][0] as u32).wrapping_add(0x8));
                    c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x48));
                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x4c));
                    let t = c.g[V1][0] as u32;
                    c.g[RA][0] = sx(0x001c6fa0);
                    c.g[A0][0] = sx((c.g[A2][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    call_ptr(c, t, 0x001c6fa0)?;
                    break 'b_1c6fa0;
                }
            }
            'b_1c6fdc: {
                c.cycles += 3;
                c.g[A2][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x80));
                let t = c.g[A2][0] == 0u64;
                c.g[A1][0] = 0x1;
                if t {
                    break 'b_1c6fdc;
                } else {
                    c.cycles += 12;
                    c.g[V0][0] = c.lw((c.g[A2][0] as u32).wrapping_add(0x8));
                    c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x40));
                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x44));
                    let t = c.g[V1][0] as u32;
                    c.g[RA][0] = sx(0x001c6fc0);
                    c.g[A0][0] = sx((c.g[A2][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    call_ptr(c, t, 0x001c6fc0)?;
                    c.g[A2][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x80));
                    c.g[A1][0] = 0u64;
                    c.g[V0][0] = c.lw((c.g[A2][0] as u32).wrapping_add(0x8));
                    c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x48));
                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x4c));
                    let t = c.g[V1][0] as u32;
                    c.g[RA][0] = sx(0x001c6fdc);
                    c.g[A0][0] = sx((c.g[A2][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    call_ptr(c, t, 0x001c6fdc)?;
                    break 'b_1c6fdc;
                }
            }
            'b_1c7004: {
                c.cycles += 3;
                c.g[A2][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8c));
                if c.g[A2][0] == 0u64 {
                    c.g[A1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x80));
                    break 'b_1c7004;
                } else {
                    c.cycles += 7;
                    c.g[V0][0] = c.lw((c.g[A2][0] as u32).wrapping_add(0x8));
                    c.g[A1][0] = 0u64;
                    c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x48));
                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x4c));
                    let t = c.g[V1][0] as u32;
                    c.g[RA][0] = sx(0x001c7000);
                    c.g[A0][0] = sx((c.g[A2][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    call_ptr(c, t, 0x001c7000)?;
                    c.g[A1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x80));
                    break 'b_1c7004;
                }
            }
            c.cycles += 8;
            c.g[A2][0] = c.g[SP][0];
            c.g[RA][0] = sx(0x001c7010);
            c.g[A0][0] = c.g[S1][0];
            Callee {
                addr: 0x001c8628,
                f: ee::s03::cFEPopupConfirm_GetWidgetSize,
            }
            .call(c, 0x001c7010)?;
            c.g[A0][0] = c.g[S1][0];
            c.g[A2][0] = c.g[SP][0];
            c.g[RA][0] = sx(0x001c7020);
            c.g[A1][0] = sx((c.g[A0][0] as u32).wrapping_add(0x260));
            Callee {
                addr: 0x001c9b68,
                f: ee::s03::cFEPopupConfirm_AccumulateSize,
            }
            .call(c, 0x001c7020)?;
            c.g[V0][0] = 0u64;
            break 'b_1c7024;
        }
        c.cycles += 7;
        c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x60));
        c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x50));
        c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x40));
        c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x30));
        c.lwc1(20, (c.g[SP][0] as u32).wrapping_add(0x70));
        let t = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x80));
        c.pc = t;
        return Ok(());
    });
}

/// `void cFEPopupConfirm_LayoutOptions(self, info)` (0x1c7388): lay out the
/// option buttons of a confirm popup. `info[0]` is the option count: the
/// background object's flag 8 (`self+0x6c -> +0x90`) is set for 0 or 1 options
/// and cleared otherwise; the text entry is laid out
/// (`cFEPopupConfirm_LayoutTextEntry`), the `+0x70` widget is shown only when
/// there are options, unused option widgets (`self+0x90 + 4*i`, i >= count) are
/// made static and hidden, and every used one gets its text, size and measured
/// width (the widest goes to `+0x29c`, the sizes are accumulated into
/// `+0x260`) before it becomes non-static and visible. Finally `+0x264` gets
/// 10.0 added and, when the text entry layout asked for it, `info[0] = -1`.
pub fn c_fe_popup_confirm_layout_options(c: &mut Cpu) {
    // no resume points: the generated body ignores `c.pc` and always starts at the
    // entry, so every pc runs the body below (the guard is not needed).
    guest(c, |c| {
        'b_1c73ec: {
            'b_1c73dc: {
                'b_1c73c8: {
                    c.cycles += 13;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0xa0));
                    c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x70));
                    c.sq(21, (c.g[SP][0] as u32).wrapping_add(0x40));
                    c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x90));
                    c.g[S5][0] = c.g[A1][0];
                    c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x80));
                    c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x60));
                    c.sq(20, (c.g[SP][0] as u32).wrapping_add(0x50));
                    c.sq(22, (c.g[SP][0] as u32).wrapping_add(0x30));
                    c.sd((c.g[SP][0] as u32).wrapping_add(0x20), c.g[RA][0]);
                    c.g[V1][0] = c.lw(c.g[S5][0] as u32);
                    let t = c.g[V1][0] == 0u64;
                    c.g[S2][0] = c.g[A0][0];
                    if t {
                        break 'b_1c73c8;
                    } else {
                        c.cycles += 3;
                        c.g[V0][0] = 0x1;
                        if c.g[V1][0] != c.g[V0][0] {
                            c.g[A0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x6c));
                            break 'b_1c73dc;
                        } else {
                            break 'b_1c73c8;
                        }
                    }
                }
                c.cycles += 5;
                c.g[V1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x6c));
                c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x90));
                c.g[V0][0] = c.g[V0][0] | 0x8;
                let t = true;
                c.sw((c.g[V1][0] as u32).wrapping_add(0x90), c.g[V0][0]);
                if t {
                    break 'b_1c73ec;
                } else {
                    break 'b_1c73dc;
                }
            }
            c.cycles += 4;
            c.g[V1][0] = 0xfffffffffffffff7;
            c.g[V0][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x90));
            c.g[V0][0] = c.g[V0][0] & c.g[V1][0];
            c.sw((c.g[A0][0] as u32).wrapping_add(0x90), c.g[V0][0]);
            break 'b_1c73ec;
        }
        'b_1c744c: {
            'b_1c7430: {
                c.cycles += 9;
                c.sw((c.g[S2][0] as u32).wrapping_add(0x290), 0u64);
                c.g[A0][0] = c.g[S2][0];
                c.sw((c.g[S2][0] as u32).wrapping_add(0x29c), 0u64);
                c.g[RA][0] = sx(0x001c7400);
                c.g[A1][0] = c.g[S5][0];
                Callee {
                    addr: 0x001c6d30,
                    f: ee::s03::cFEPopupConfirm_LayoutTextEntry,
                }
                .call(c, 0x001c7400)?;
                c.g[S6][0] = c.g[V0][0];
                c.g[V0][0] = c.lw(c.g[S5][0] as u32);
                let t = c.g[V0][0] != 0u64;
                c.g[A2][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x70));
                if t {
                    break 'b_1c7430;
                } else {
                    c.cycles += 8;
                    c.g[A1][0] = 0u64;
                    c.g[V0][0] = c.lw((c.g[A2][0] as u32).wrapping_add(0x8));
                    c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x48));
                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x4c));
                    let t = c.g[V1][0] as u32;
                    c.g[RA][0] = sx(0x001c7428);
                    c.g[A0][0] = sx((c.g[A2][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    call_ptr(c, t, 0x001c7428)?;
                    let t = true;
                    c.g[S1][0] = c.lw(c.g[S5][0] as u32);
                    if t {
                        break 'b_1c744c;
                    } else {
                        break 'b_1c7430;
                    }
                }
            }
            c.cycles += 7;
            c.g[A1][0] = 0x1;
            c.g[V0][0] = c.lw((c.g[A2][0] as u32).wrapping_add(0x8));
            c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x48));
            c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x4c));
            let t = c.g[V1][0] as u32;
            c.g[RA][0] = sx(0x001c7448);
            c.g[A0][0] = sx((c.g[A2][0] as u32).wrapping_add(c.g[A0][0] as u32));
            call_ptr(c, t, 0x001c7448)?;
            c.g[S1][0] = c.lw(c.g[S5][0] as u32);
            break 'b_1c744c;
        }
        'b_1c74ac: {
            c.cycles += 3;
            c.g[V0][0] = ((c.g[S1][0] as i64) < 5i64) as u64;
            let t = c.g[V0][0] == 0u64;
            c.g[V0][0] = sx((c.g[S1][0] as u32) << 2);
            if t {
                break 'b_1c74ac;
            } else {
                c.cycles += 2;
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x90));
                c.g[S0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[S2][0] as u32));
                'l_1c7460: loop {
                    'b_1c749c: {
                        c.cycles += 3;
                        c.g[A2][0] = c.lw(c.g[S0][0] as u32);
                        let t = c.g[A2][0] == 0u64;
                        c.g[A1][0] = 0x1;
                        if t {
                            break 'b_1c749c;
                        } else {
                            c.cycles += 12;
                            c.g[V0][0] = c.lw((c.g[A2][0] as u32).wrapping_add(0x8));
                            c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x40));
                            c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x44));
                            let t = c.g[V1][0] as u32;
                            c.g[RA][0] = sx(0x001c7480);
                            c.g[A0][0] = sx((c.g[A2][0] as u32).wrapping_add(c.g[A0][0] as u32));
                            call_ptr(c, t, 0x001c7480)?;
                            c.g[A2][0] = c.lw(c.g[S0][0] as u32);
                            c.g[A1][0] = 0u64;
                            c.g[V0][0] = c.lw((c.g[A2][0] as u32).wrapping_add(0x8));
                            c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x48));
                            c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x4c));
                            let t = c.g[V1][0] as u32;
                            c.g[RA][0] = sx(0x001c749c);
                            c.g[A0][0] = sx((c.g[A2][0] as u32).wrapping_add(c.g[A0][0] as u32));
                            call_ptr(c, t, 0x001c749c)?;
                            break 'b_1c749c;
                        }
                    }
                    c.cycles += 4;
                    c.g[S1][0] = sx((c.g[S1][0] as u32).wrapping_add(0x1));
                    c.g[V0][0] = ((c.g[S1][0] as i64) < 5i64) as u64;
                    let t = c.g[V0][0] != 0u64;
                    c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x4));
                    if t {
                        if event_due(c) {
                            deliver_event_here(c, 0x001c7460);
                        }
                        continue 'l_1c7460;
                    } else {
                        break 'b_1c74ac;
                    }
                }
            }
        }
        'b_1c757c: {
            c.cycles += 3;
            c.g[V0][0] = c.lw(c.g[S5][0] as u32);
            let t = (c.g[V0][0] as i64) <= 0;
            c.g[S3][0] = 0u64;
            if t {
                break 'b_1c757c;
            } else {
                c.cycles += 2;
                c.g[S4][0] = sx((c.g[S2][0] as u32).wrapping_add(0x90));
                'l_1c74c0: loop {
                    'b_1c756c: {
                        c.cycles += 3;
                        c.g[S1][0] = c.lw(c.g[S4][0] as u32);
                        if c.g[S1][0] == 0u64 {
                            c.g[V0][0] = c.lw(c.g[S5][0] as u32);
                            break 'b_1c756c;
                        } else {
                            'b_1c7528: {
                                c.cycles += 23;
                                c.g[A0][0] = c.g[S5][0];
                                c.g[RA][0] = sx(0x001c74d8);
                                c.g[A1][0] = c.g[S3][0];
                                Callee {
                                    addr: 0x001c5800,
                                    f: ee::s03::cFEPopupConfirm_CfgGetOption,
                                }
                                .call(c, 0x001c74d8)?;
                                c.g[S0][0] = c.g[V0][0];
                                c.g[A0][0] = c.g[S2][0];
                                c.g[A1][0] = c.g[S1][0];
                                c.g[RA][0] = sx(0x001c74ec);
                                c.g[A2][0] = c.g[S0][0];
                                Callee {
                                    addr: 0x001c8050,
                                    f: ee::s03::cFEPopupConfirm_SetTextFromDesc,
                                }
                                .call(c, 0x001c74ec)?;
                                c.g[A2][0] = c.g[SP][0];
                                c.g[A0][0] = c.g[S2][0];
                                c.g[RA][0] = sx(0x001c74fc);
                                c.g[A1][0] = c.g[S1][0];
                                Callee {
                                    addr: 0x001c8628,
                                    f: ee::s03::cFEPopupConfirm_GetWidgetSize,
                                }
                                .call(c, 0x001c74fc)?;
                                c.g[A2][0] = c.g[S0][0];
                                c.g[A0][0] = c.g[S2][0];
                                c.g[A1][0] = c.g[S1][0];
                                c.g[RA][0] = sx(0x001c7510);
                                c.g[A3][0] = sx((c.g[SP][0] as u32).wrapping_add(0x10));
                                Callee {
                                    addr: 0x001c8320,
                                    f: ee::s03::cFEPopupConfirm_MeasureDesc,
                                }
                                .call(c, 0x001c7510)?;
                                c.lwc1(1, (c.g[SP][0] as u32).wrapping_add(0x18));
                                c.lwc1(0, (c.g[S2][0] as u32).wrapping_add(0x29c));
                                c.c_lt_s(0, 1);
                                if c.fcc() {
                                    c.swc1(1, (c.g[S2][0] as u32).wrapping_add(0x29c));
                                    break 'b_1c7528;
                                } else {
                                    break 'b_1c7528;
                                }
                            }
                            c.cycles += 17;
                            c.g[A0][0] = c.g[S2][0];
                            c.g[A1][0] = sx((c.g[S2][0] as u32).wrapping_add(0x260));
                            c.g[RA][0] = sx(0x001c7538);
                            c.g[A2][0] = c.g[SP][0];
                            Callee {
                                addr: 0x001c9b68,
                                f: ee::s03::cFEPopupConfirm_AccumulateSize,
                            }
                            .call(c, 0x001c7538)?;
                            c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                            c.g[A1][0] = 0u64;
                            c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x40));
                            c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x44));
                            let t = c.g[V1][0] as u32;
                            c.g[RA][0] = sx(0x001c7550);
                            c.g[A0][0] = sx((c.g[S1][0] as u32).wrapping_add(c.g[A0][0] as u32));
                            call_ptr(c, t, 0x001c7550)?;
                            c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                            c.g[A1][0] = 0x1;
                            c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x48));
                            c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x4c));
                            let t = c.g[V1][0] as u32;
                            c.g[RA][0] = sx(0x001c7568);
                            c.g[A0][0] = sx((c.g[S1][0] as u32).wrapping_add(c.g[A0][0] as u32));
                            call_ptr(c, t, 0x001c7568)?;
                            c.g[V0][0] = c.lw(c.g[S5][0] as u32);
                            break 'b_1c756c;
                        }
                    }
                    c.cycles += 4;
                    c.g[S3][0] = sx((c.g[S3][0] as u32).wrapping_add(0x1));
                    c.g[V0][0] = ((c.g[S3][0] as i64) < (c.g[V0][0] as i64)) as u64;
                    let t = c.g[V0][0] != 0u64;
                    c.g[S4][0] = sx((c.g[S4][0] as u32).wrapping_add(0x4));
                    if t {
                        if event_due(c) {
                            deliver_event_here(c, 0x001c74c0);
                        }
                        continue 'l_1c74c0;
                    } else {
                        break 'b_1c757c;
                    }
                }
            }
        }
        'b_1c759c: {
            c.cycles += 6;
            c.lwc1(0, (c.g[S2][0] as u32).wrapping_add(0x264));
            c.g[AT][0] = 0x41200000;
            c.mtc1(1, 1);
            c.add_s(0, 0, 1);
            let t = c.g[S6][0] == 0u64;
            c.swc1(0, (c.g[S2][0] as u32).wrapping_add(0x264));
            if t {
                break 'b_1c759c;
            } else {
                c.cycles += 2;
                c.g[V0][0] = 0xffffffffffffffff;
                c.sw(c.g[S5][0] as u32, c.g[V0][0]);
                break 'b_1c759c;
            }
        }
        c.cycles += 10;
        c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x90));
        c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x80));
        c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x70));
        c.lq(19, (c.g[SP][0] as u32).wrapping_add(0x60));
        c.lq(20, (c.g[SP][0] as u32).wrapping_add(0x50));
        c.lq(21, (c.g[SP][0] as u32).wrapping_add(0x40));
        c.lq(22, (c.g[SP][0] as u32).wrapping_add(0x30));
        c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x20));
        let t = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0xa0));
        c.pc = t;
        return Ok(());
    });
}




// ---------------------------------------------------------------------------
// Small helpers shared by the functions below (register-level, as the
// generated code does them).

/// The low 32 bits of a register (an address).
pub(crate) fn kbd_r(c: &Cpu, reg: usize) -> u32 {
    c.g[reg][0] as u32
}

/// `off(reg)` as an address.
pub(crate) fn kbd_ea(c: &Cpu, reg: usize, off: u32) -> u32 {
    kbd_r(c, reg).wrapping_add(off)
}

/// `addiu dst, src, off`.
pub(crate) fn kbd_addi(c: &mut Cpu, dst: usize, src: usize, off: u32) {
    c.g[dst][0] = sx(kbd_ea(c, src, off));
}

/// `lw dst, off(base)`.
pub(crate) fn kbd_lw(c: &mut Cpu, dst: usize, base: usize, off: u32) {
    let a = kbd_ea(c, base, off);
    c.g[dst][0] = c.lw(a);
}

/// `lwc1 f, off(base)`.
pub(crate) fn kbd_lwc1(c: &mut Cpu, f: usize, base: usize, off: u32) {
    let a = kbd_ea(c, base, off);
    c.lwc1(f, a);
}

/// The widget virtual call the compiler emits for `obj->vtbl[slot]`: the
/// vtable is `*(obj + 8)`, each entry is `{i16 delta, fn at +4}` at `slot`.
/// Leaves `v0` (vtable), `a0` (this + delta) and `v1` (function) as the
/// generated code does, then calls it returning to `ret`.
pub(crate) fn kbd_vcall(c: &mut Cpu, obj: u32, slot: u32, ret: u32) -> Flow {
    let ea = obj.wrapping_add(8);
    c.g[V0][0] = c.lw(ea);
    let ea = kbd_ea(c, V0, slot);
    c.g[A0][0] = c.lh(ea);
    let ea = kbd_ea(c, V0, slot + 4);
    c.g[V1][0] = c.lw(ea);
    let target = c.g[V1][0] as u32;
    c.g[A0][0] = sx(obj.wrapping_add(c.g[A0][0] as u32));
    call_ptr(c, target, ret)
}

/// `GetHashValue32` (StrHash).
pub(crate) const KBD_STR_HASH: u32 = 0x0031_7670;

/// `cUIScreen_getObjectByHashName(screen, hash)`.
pub(crate) const KBD_FIND_OBJECT: u32 = 0x0039_d860;

/// `strlen`.
pub(crate) const KBD_STRLEN: u32 = 0x0041_6810;

/// `strncpy`.
pub(crate) const KBD_STRNCPY: u32 = 0x0041_6ce0;

/// `cUIText_getFont`.
pub(crate) const KBD_GET_FONT: u32 = 0x003a_04f0;

/// `Font::Measure(font, str, rect *, flag)`.
pub(crate) const KBD_MEASURE: u32 = 0x0039_1fb0;

/// `cUIText_setAsciiString`.
pub(crate) const KBD_SET_ASCII: u32 = 0x003a_0c50;

pub(crate) fn kbd_apply_font_scale() -> Callee {
    Callee {
        addr: 0x001c_e4c8,
        f: ee::s04::f_001ce4c8,
    }
}

// ---------------------------------------------------------------------------
// cUIStateBuyPopup_OnWidgetCreated








// ---------------------------------------------------------------------------
// cKeyboardPopup

/// Offsets in `cKeyboardPopup`.
pub(crate) const KBD_POPUP_SCREEN: u32 = 0x40;

pub(crate) const KBD_POPUP_MAX_LEN: u32 = 0x60;

pub(crate) const KBD_POPUP_MASKED: u32 = 0x70;

pub(crate) const KBD_POPUP_TEXT: u32 = 0x74;

pub(crate) const KBD_POPUP_BUF: u32 = 0xb4;

pub(crate) const KBD_POPUP_MASK_BUF: u32 = 0xf4;

pub(crate) const KBD_POPUP_CURSOR: u32 = 0x134;

pub(crate) const KBD_POPUP_START: u32 = 0x138;

pub(crate) const KBD_POPUP_END: u32 = 0x13c;

pub(crate) const KBD_POPUP_WIDTH: u32 = 0x3f4;

pub(crate) const KBD_POPUP_MARGIN: u32 = 0x400;

/// The tail every re-measure of the scroll window shares: terminate the copied
/// window text at `buf + n` (`s0 + s1`), apply the font scale, fetch the font
/// of the text object (`s3`) and measure the window into the rect on the
/// stack (`sp`).
pub(crate) fn kbd_scroll_measure(
    c: &mut Cpu,
    ret_scale: u32,
    ret_font: u32,
    ret_measure: u32,
) -> Flow {
    c.g[V1][0] = sx(kbd_r(c, S0).wrapping_add(kbd_r(c, S1)));
    c.g[A1][0] = c.g[S3][0];
    let ea = kbd_r(c, V1);
    c.sb(ea, 0);
    c.g[A0][0] = c.g[S2][0];
    kbd_apply_font_scale().call(c, ret_scale)?;
    c.g[A0][0] = c.g[S3][0];
    call_ptr(c, KBD_GET_FONT, ret_font)?;
    c.g[A0][0] = c.g[V0][0];
    c.g[A1][0] = c.g[S0][0];
    kbd_lwc1(c, 12, A0, 0x38);
    c.g[A2][0] = c.g[SP][0];
    kbd_lwc1(c, 13, A0, 0x3c);
    c.g[A3][0] = 0;
    call_ptr(c, KBD_MEASURE, ret_measure)
}

/// `void cKeyboardPopup_UpdateScrollWindow(cKeyboardPopup *this, int dir)`
/// (0x1cc8d8): re-fits the visible window `[start, end)` of the edit text so
/// that the measured text fits the field width (shrinking from the end when
/// `dir` is set, from the start otherwise; then growing while it still
/// fits), copies it to the display buffer, and shows or hides the left and
/// right scroll arrows.
pub fn c_keyboard_popup_update_scroll_window(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 19;
        let frame = Frame::open(c, 0xc0);
        frame.save(c, S2, 0x80);
        c.g[S2][0] = c.g[A0][0];
        frame.save(c, S4, 0x60);
        frame.save(c, S5, 0x50);
        kbd_addi(c, S4, S2, KBD_POPUP_TEXT);
        frame.save(c, S0, 0xa0);
        c.g[S5][0] = c.g[A1][0];
        frame.save(c, S1, 0x90);
        c.g[A0][0] = c.g[S4][0];
        frame.save(c, S3, 0x70);
        frame.save(c, S6, 0x40);
        frame.save(c, S7, 0x30);
        frame.save(c, FP, 0x20);
        frame.save_ra(c, 0x10);
        frame.save_fpr(c, 20, 0xb0);
        call_ptr(c, KBD_STRLEN, 0x001c_c91c)?;
        let empty = c.g[V0][0] == 0;
        kbd_addi(c, S0, S2, KBD_POPUP_BUF);
        'fitted: {
            if empty {
                c.cycles += 3;
                let ea = kbd_ea(c, S2, KBD_POPUP_BUF);
                c.sb(ea, 0);
                c.g[S7][0] = 0x46_0000;
                c.g[FP][0] = 0x46_0000;
                break 'fitted;
            }
            c.cycles += 36;
            c.g[A0][0] = 0x46_0000;
            kbd_addi(c, A0, A0, 0x6530);
            c.g[S6][0] = c.g[S0][0];
            call_ptr(c, KBD_STR_HASH, 0x001c_c934)?;
            kbd_lw(c, A0, S2, KBD_POPUP_SCREEN);
            c.g[A1][0] = c.g[V0][0];
            call_ptr(c, KBD_FIND_OBJECT, 0x001c_c940)?;
            c.g[S3][0] = c.g[V0][0];
            // Copy the current window and measure it.
            kbd_lw(c, V1, S2, KBD_POPUP_END);
            kbd_lw(c, V0, S2, KBD_POPUP_START);
            c.g[A0][0] = c.g[S0][0];
            c.g[S1][0] = sx(kbd_r(c, V1).wrapping_sub(kbd_r(c, V0)));
            c.g[A1][0] = sx(kbd_r(c, V0).wrapping_add(KBD_POPUP_TEXT));
            c.g[A2][0] = c.g[S1][0];
            c.g[A1][0] = sx(kbd_r(c, S2).wrapping_add(kbd_r(c, A1)));
            call_ptr(c, KBD_STRNCPY, 0x001c_c964)?;
            kbd_scroll_measure(c, 0x001c_c978, 0x001c_c980, 0x001c_c99c)?;
            c.g[A0][0] = c.g[S4][0];
            kbd_lwc1(c, 20, S2, KBD_POPUP_WIDTH);
            call_ptr(c, KBD_STRLEN, 0x001c_c9a8)?;
            kbd_lw(c, V1, S2, KBD_POPUP_CURSOR);
            let cursor_not_at_end = c.g[V1][0] != c.g[V0][0];
            kbd_lwc1(c, 0, SP, 8);
            if cursor_not_at_end {
                c.cycles += 1;
                kbd_addi(c, S4, S2, KBD_POPUP_TEXT);
            } else {
                // The cursor is at the end: leave room for the margin.
                c.cycles += 6;
                kbd_lwc1(c, 1, S2, KBD_POPUP_MARGIN);
                c.sub_s(20, 20, 1);
                c.c_lt_s(20, 0);
                let fits = !c.fcc();
                kbd_addi(c, S4, S2, KBD_POPUP_TEXT);
                if !fits {
                    c.cycles += 2;
                    if c.g[S5][0] != 0 {
                        c.add_s(20, 20, 1);
                    } else {
                        c.cycles += 1;
                        kbd_lwc1(c, 0, SP, 8);
                        c.cycles += 1;
                        kbd_addi(c, S4, S2, KBD_POPUP_TEXT);
                    }
                }
            }
            // Shrink while too wide.
            c.cycles += 5;
            c.g[S7][0] = 0x46_0000;
            c.c_lt_s(20, 0);
            let too_wide = c.fcc();
            c.g[FP][0] = 0x46_0000;
            if too_wide {
                c.cycles += 2;
                c.g[S0][0] = c.g[S6][0];
                loop {
                    c.cycles += 2;
                    if c.g[S5][0] == 0 {
                        kbd_lw(c, V0, S2, KBD_POPUP_START);
                        c.cycles += 2;
                        c.g[V0][0] = sx(kbd_r(c, V0).wrapping_add(1));
                        let ea = kbd_ea(c, S2, KBD_POPUP_START);
                        c.sw(ea, c.g[V0][0]);
                    } else {
                        c.cycles += 4;
                        kbd_lw(c, V0, S2, KBD_POPUP_END);
                        c.g[V0][0] = sx(kbd_r(c, V0).wrapping_sub(1));
                        let ea = kbd_ea(c, S2, KBD_POPUP_END);
                        c.sw(ea, c.g[V0][0]);
                    }
                    c.cycles += 26;
                    kbd_lw(c, V1, S2, KBD_POPUP_START);
                    c.g[A0][0] = c.g[S0][0];
                    kbd_lw(c, V0, S2, KBD_POPUP_END);
                    c.g[A1][0] = sx(kbd_r(c, V1).wrapping_add(KBD_POPUP_TEXT));
                    c.g[S1][0] = sx(kbd_r(c, V0).wrapping_sub(kbd_r(c, V1)));
                    c.g[A1][0] = sx(kbd_r(c, S2).wrapping_add(kbd_r(c, A1)));
                    c.g[A2][0] = c.g[S1][0];
                    call_ptr(c, KBD_STRNCPY, 0x001c_ca38)?;
                    kbd_scroll_measure(c, 0x001c_ca4c, 0x001c_ca54, 0x001c_ca70)?;
                    kbd_lwc1(c, 1, SP, 8);
                    c.c_lt_s(20, 1);
                    if c.fcc() {
                        if event_due(c) {
                            deliver_event_here(c, 0x001c_c9f8);
                        }
                        continue;
                    }
                    break;
                }
            }
            // Grow while the window still fits.
            c.cycles += 7;
            kbd_lwc1(c, 0, S2, KBD_POPUP_WIDTH);
            kbd_lwc1(c, 1, S2, KBD_POPUP_MARGIN);
            kbd_lwc1(c, 2, SP, 8);
            c.sub_s(0, 0, 1);
            c.c_lt_s(2, 0);
            if !c.fcc() {
                break 'fitted;
            }
            c.cycles += 6;
            kbd_lw(c, V0, S2, KBD_POPUP_END);
            kbd_lw(c, V1, S2, KBD_POPUP_MAX_LEN);
            c.g[A0][0] = c.g[V0][0];
            c.g[V0][0] = ((c.g[V0][0] as i64) < (c.g[V1][0] as i64)) as u64;
            let full = c.g[V0][0] == 0;
            c.g[S0][0] = c.g[S6][0];
            if full {
                break 'fitted;
            }
            c.cycles += 1;
            kbd_lw(c, A1, S2, KBD_POPUP_START);
            loop {
                c.cycles += 29;
                c.g[V0][0] = sx(kbd_r(c, A0).wrapping_add(1));
                c.g[A0][0] = c.g[S0][0];
                let ea = kbd_ea(c, S2, KBD_POPUP_END);
                c.sw(ea, c.g[V0][0]);
                c.g[S1][0] = sx(kbd_r(c, V0).wrapping_sub(kbd_r(c, A1)));
                c.g[A1][0] = sx(kbd_r(c, A1).wrapping_add(KBD_POPUP_TEXT));
                c.g[A2][0] = c.g[S1][0];
                c.g[A1][0] = sx(kbd_r(c, S2).wrapping_add(kbd_r(c, A1)));
                call_ptr(c, KBD_STRNCPY, 0x001c_cad8)?;
                kbd_scroll_measure(c, 0x001c_caec, 0x001c_caf4, 0x001c_cb10)?;
                kbd_lwc1(c, 1, S2, KBD_POPUP_WIDTH);
                kbd_lwc1(c, 0, S2, KBD_POPUP_MARGIN);
                kbd_lwc1(c, 2, SP, 8);
                c.sub_s(1, 1, 0);
                c.c_lt_s(2, 1);
                if !c.fcc() {
                    break 'fitted;
                }
                c.cycles += 6;
                kbd_lw(c, V0, S2, KBD_POPUP_END);
                kbd_lw(c, V1, S2, KBD_POPUP_MAX_LEN);
                c.g[A0][0] = c.g[V0][0];
                c.g[V0][0] = ((c.g[V0][0] as i64) < (c.g[V1][0] as i64)) as u64;
                if c.g[V0][0] != 0 {
                    kbd_lw(c, A1, S2, KBD_POPUP_START);
                    if event_due(c) {
                        deliver_event_here(c, 0x001c_cab8);
                    }
                    continue;
                }
                c.cycles += 2;
                break 'fitted;
            }
        }
        // Left arrow: shown when the window does not start at 0.
        c.cycles += 23;
        c.g[A0][0] = sx(kbd_r(c, S7).wrapping_add(0x6540));
        call_ptr(c, KBD_STR_HASH, 0x001c_cb60)?;
        kbd_lw(c, A0, S2, KBD_POPUP_SCREEN);
        c.g[A1][0] = c.g[V0][0];
        call_ptr(c, KBD_FIND_OBJECT, 0x001c_cb6c)?;
        c.g[S3][0] = c.g[V0][0];
        kbd_lw(c, A1, S2, KBD_POPUP_START);
        c.g[A1][0] = (c.g[A1][0] != 0) as u64;
        let left = kbd_r(c, S3);
        kbd_vcall(c, left, 0x48, 0x001c_cb8c)?;
        // Right arrow: shown when the window ends before the text does.
        c.g[A0][0] = sx(kbd_r(c, FP).wrapping_add(0x6558));
        call_ptr(c, KBD_STR_HASH, 0x001c_cb94)?;
        kbd_lw(c, A0, S2, KBD_POPUP_SCREEN);
        c.g[A1][0] = c.g[V0][0];
        call_ptr(c, KBD_FIND_OBJECT, 0x001c_cba0)?;
        c.g[S3][0] = c.g[V0][0];
        c.g[A0][0] = c.g[S4][0];
        call_ptr(c, KBD_STRLEN, 0x001c_cbac)?;
        if c.g[V0][0] == 0 {
            kbd_lw(c, V0, S3, 8);
            c.cycles += 6;
            c.g[A1][0] = 0;
            let right = kbd_r(c, S3);
            kbd_vcall(c, right, 0x48, 0x001c_cbf8)?;
            frame.restore(c, S0, 0xa0);
        } else {
            c.cycles += 12;
            kbd_lw(c, S1, S3, 8);
            c.g[A0][0] = c.g[S4][0];
            let ea = kbd_ea(c, S1, 0x48);
            c.g[S0][0] = c.lh(ea);
            c.g[S0][0] = sx(kbd_r(c, S3).wrapping_add(kbd_r(c, S0)));
            call_ptr(c, KBD_STRLEN, 0x001c_cbc8)?;
            kbd_lw(c, A1, S2, KBD_POPUP_END);
            c.g[A0][0] = c.g[S0][0];
            kbd_lw(c, V1, S1, 0x4c);
            let target = kbd_r(c, V1);
            c.g[A1][0] = (c.g[A1][0] < c.g[V0][0]) as u64;
            call_ptr(c, target, 0x001c_cbdc)?;
            frame.restore(c, S0, 0xa0);
        }
        c.cycles += 12;
        frame.restore(c, S1, 0x90);
        frame.restore(c, S2, 0x80);
        frame.restore(c, S3, 0x70);
        frame.restore(c, S4, 0x60);
        frame.restore(c, S5, 0x50);
        frame.restore(c, S6, 0x40);
        frame.restore(c, S7, 0x30);
        frame.restore(c, FP, 0x20);
        frame.restore_ra(c, 0x10);
        frame.restore_fpr(c, 20, 0xb0);
        frame.close(c);
        Ok(())
    });
}

/// `void cKeyboardPopup_UpdateCursor(cKeyboardPopup *this)` (0x1ccc30): puts the
/// cursor widget after the visible text (`+0x3e8` is the origin of the
/// text object, the cursor x is the measured width of the characters up to
/// the cursor, `+0x40c` the origin of the cursor widget) and the blink
/// marker after the character under the cursor (`*` when the field is masked).
pub fn c_keyboard_popup_update_cursor(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 23;
        let frame = Frame::open(c, 0xd0);
        frame.save(c, S0, 0xc0);
        frame.save(c, S1, 0xb0);
        c.g[S0][0] = 0x46_0000;
        kbd_addi(c, S0, S0, 0x6530);
        c.g[S1][0] = c.g[A0][0];
        frame.save(c, S3, 0x90);
        frame.save(c, S2, 0xa0);
        frame.save_ra(c, 0x80);
        c.g[A0][0] = c.g[S0][0];
        call_ptr(c, KBD_STR_HASH, 0x001c_cc5c)?;
        kbd_lw(c, A0, S1, KBD_POPUP_SCREEN);
        c.g[A1][0] = c.g[V0][0];
        call_ptr(c, KBD_FIND_OBJECT, 0x001c_cc68)?;
        c.g[A0][0] = c.g[S0][0];
        c.g[S3][0] = c.g[V0][0];
        call_ptr(c, KBD_STR_HASH, 0x001c_cc74)?;
        kbd_lw(c, A0, S1, KBD_POPUP_SCREEN);
        c.g[A1][0] = c.g[V0][0];
        call_ptr(c, KBD_FIND_OBJECT, 0x001c_cc80)?;
        c.g[S0][0] = c.g[V0][0];
        let no_text = c.g[S0][0] == 0;
        kbd_addi(c, A1, S1, KBD_POPUP_WIDTH);
        if !no_text {
            // text->getPos(&this->origin) (vtable slot 20), origin = text->pos.
            c.cycles += 11;
            kbd_lw(c, V0, S0, 8);
            let ea = kbd_ea(c, V0, 0xa0);
            c.g[A0][0] = c.lh(ea);
            kbd_lw(c, V1, V0, 0xa4);
            let target = kbd_r(c, V1);
            c.g[A0][0] = sx(kbd_r(c, S0).wrapping_add(kbd_r(c, A0)));
            call_ptr(c, target, 0x001c_cca0)?;
            let ea = kbd_ea(c, S0, 0x4b);
            c.ldl(V0, ea);
            let ea = kbd_ea(c, S0, 0x44);
            c.ldr(V0, ea);
            kbd_lw(c, V1, S0, 0x4c);
            let ea = kbd_ea(c, S1, 0x3ef);
            c.sdl(V0, ea);
            let ea = kbd_ea(c, S1, 0x3e8);
            c.sdr(V0, ea);
            let ea = kbd_ea(c, S1, 0x3f0);
            c.sw(ea, c.g[V1][0]);
        }
        // cursor y and the character under the cursor.
        c.cycles += 21;
        kbd_lwc1(c, 0, S1, 0x3f8);
        kbd_lwc1(c, 1, S1, 0x3ec);
        kbd_lwc1(c, 2, S1, 0x404);
        c.add_s(0, 0, 1);
        c.g[AT][0] = 0x4000_0000;
        c.mtc1(1, 3);
        kbd_lw(c, V0, S1, KBD_POPUP_CURSOR);
        c.sub_s(0, 0, 2);
        c.g[V0][0] = sx(kbd_r(c, S1).wrapping_add(kbd_r(c, V0)));
        c.sub_s(0, 0, 3);
        let ea = kbd_ea(c, S1, 0x410);
        c.swc1(0, ea);
        let ea = kbd_ea(c, V0, KBD_POPUP_TEXT);
        c.g[A0][0] = c.lbu(ea);
        let ea = kbd_ea(c, V0, KBD_POPUP_TEXT);
        c.g[V1][0] = c.lb(ea);
        let ea = kbd_ea(c, S1, 0x407);
        c.ldl(A2, ea);
        let ea = kbd_ea(c, S1, 0x400);
        c.ldr(A2, ea);
        kbd_lw(c, A3, S1, 0x408);
        let ea = kbd_ea(c, SP, 0x7);
        c.sdl(A2, ea);
        let ea = kbd_ea(c, SP, 0);
        c.sdr(A2, ea);
        let ea = kbd_ea(c, SP, 8);
        c.sw(ea, c.g[A3][0]);
        if c.g[V1][0] != 0 {
            // Measure the character under the cursor (`*` when masked).
            c.cycles += 3;
            kbd_lw(c, V0, S1, KBD_POPUP_MASKED);
            let masked = c.g[V0][0] != 0;
            let ea = kbd_ea(c, SP, 0x21);
            c.sb(ea, 0);
            if masked {
                c.cycles += 3;
                c.g[V0][0] = 0x2a;
                let ea = kbd_ea(c, SP, 0x20);
                c.sb(ea, c.g[V0][0]);
            } else {
                c.cycles += 1;
                let ea = kbd_ea(c, SP, 0x20);
                c.sb(ea, c.g[A0][0]);
            }
            c.cycles += 17;
            c.g[A1][0] = c.g[S3][0];
            c.g[A0][0] = c.g[S1][0];
            kbd_apply_font_scale().call(c, 0x001c_cd34)?;
            c.g[A0][0] = c.g[S3][0];
            call_ptr(c, KBD_GET_FONT, 0x001c_cd3c)?;
            let ea = kbd_ea(c, SP, 0x20);
            c.g[A3][0] = c.lb(ea);
            c.g[A0][0] = c.g[V0][0];
            kbd_lwc1(c, 12, A0, 0x38);
            kbd_addi(c, A1, SP, 0x20);
            c.g[A3][0] ^= 0x20;
            kbd_lwc1(c, 13, A0, 0x3c);
            c.g[A3][0] = (c.g[A3][0] < 1) as u64;
            kbd_addi(c, A2, SP, 0x10);
            call_ptr(c, KBD_MEASURE, 0x001c_cd60)?;
            let ea = kbd_ea(c, SP, 0x18);
            c.lwc1(1, ea);
            let ea = kbd_ea(c, SP, 0);
            c.swc1(1, ea);
        }
        c.g[A0][0] = 0x46_0000;
        // cursor widget position (vtable slot 21) from the window text.
        c.cycles += 15;
        kbd_addi(c, A0, A0, 0x6570);
        call_ptr(c, KBD_STR_HASH, 0x001c_cd74)?;
        kbd_lw(c, A0, S1, KBD_POPUP_SCREEN);
        c.g[A1][0] = c.g[V0][0];
        call_ptr(c, KBD_FIND_OBJECT, 0x001c_cd80)?;
        c.g[S0][0] = c.g[V0][0];
        c.g[A1][0] = c.g[SP][0];
        let obj = kbd_r(c, S0);
        c.g[V0][0] = c.lw(obj.wrapping_add(8));
        let ea = kbd_ea(c, V0, 0xa8);
        c.g[A0][0] = c.lh(ea);
        let ea = kbd_ea(c, V0, 0xac);
        c.g[V1][0] = c.lw(ea);
        let target = kbd_r(c, V1);
        c.g[A0][0] = sx(obj.wrapping_add(kbd_r(c, A0)));
        call_ptr(c, target, 0x001c_cd9c)?;
        kbd_lw(c, V0, S1, KBD_POPUP_MASKED);
        if c.g[V0][0] == 0 {
            kbd_lw(c, A2, S1, KBD_POPUP_CURSOR);
            c.cycles += 8;
            c.g[V0][0] = sx(kbd_r(c, SP).wrapping_add(0x30));
            kbd_lw(c, V1, S1, KBD_POPUP_START);
            c.g[A0][0] = c.g[V0][0];
            kbd_addi(c, A1, S1, KBD_POPUP_BUF);
            c.g[A2][0] = sx(kbd_r(c, A2).wrapping_sub(kbd_r(c, V1)));
            c.g[S2][0] = c.g[V0][0];
            call_ptr(c, KBD_STRNCPY, 0x001c_cdf8)?;
            kbd_lw(c, V1, S1, KBD_POPUP_START);
        } else {
            c.cycles += 13;
            c.g[A0][0] = c.g[S1][0];
            kbd_addi(c, A1, S1, KBD_POPUP_BUF);
            Callee {
                addr: 0x001c_ce98,
                f: ee::s04::f_001cce98,
            }
            .call(c, 0x001c_cdb4)?;
            kbd_lw(c, A2, S1, KBD_POPUP_CURSOR);
            c.g[V0][0] = sx(kbd_r(c, SP).wrapping_add(0x30));
            kbd_lw(c, V1, S1, KBD_POPUP_START);
            c.g[A0][0] = c.g[V0][0];
            kbd_addi(c, A1, S1, KBD_POPUP_MASK_BUF);
            c.g[S2][0] = c.g[V0][0];
            c.g[A2][0] = sx(kbd_r(c, A2).wrapping_sub(kbd_r(c, V1)));
            call_ptr(c, KBD_STRNCPY, 0x001c_cdd4)?;
            kbd_lw(c, V1, S1, KBD_POPUP_START);
        }
        // Measure the text up to the cursor; the cursor x is its width.
        c.cycles += 39;
        c.g[A1][0] = c.g[S3][0];
        kbd_lw(c, V0, S1, KBD_POPUP_CURSOR);
        c.g[A0][0] = c.g[S1][0];
        c.g[V0][0] = sx(kbd_r(c, V0).wrapping_sub(kbd_r(c, V1)));
        c.g[V0][0] = sx(kbd_r(c, S2).wrapping_add(kbd_r(c, V0)));
        let ea = kbd_r(c, V0);
        c.sb(ea, 0);
        kbd_apply_font_scale().call(c, 0x001c_ce18)?;
        c.g[A0][0] = c.g[S3][0];
        call_ptr(c, KBD_GET_FONT, 0x001c_ce20)?;
        c.g[A0][0] = c.g[V0][0];
        c.g[A1][0] = c.g[S2][0];
        kbd_lwc1(c, 12, A0, 0x38);
        kbd_addi(c, A2, SP, 0x10);
        kbd_lwc1(c, 13, A0, 0x3c);
        c.g[A3][0] = 1;
        call_ptr(c, KBD_MEASURE, 0x001c_ce3c)?;
        let ea = kbd_ea(c, S1, 0x413);
        c.ldl(A2, ea);
        let ea = kbd_ea(c, S1, 0x40c);
        c.ldr(A2, ea);
        kbd_lw(c, A3, S1, 0x414);
        let ea = kbd_ea(c, SP, 0x77);
        c.sdl(A2, ea);
        let ea = kbd_ea(c, SP, 0x70);
        c.sdr(A2, ea);
        let ea = kbd_ea(c, SP, 0x78);
        c.sw(ea, c.g[A3][0]);
        frame.restore(c, S2, 0xa0);
        kbd_lwc1(c, 1, S1, 0x3e8);
        kbd_lwc1(c, 0, SP, 0x18);
        frame.restore(c, S1, 0xb0);
        c.add_s(0, 0, 1);
        frame.restore(c, S3, 0x90);
        frame.restore_ra(c, 0x80);
        let ea = kbd_ea(c, SP, 0x70);
        c.swc1(0, ea);
        let ea = kbd_ea(c, SP, 0x77);
        c.ldl(A0, ea);
        let ea = kbd_ea(c, SP, 0x70);
        c.ldr(A0, ea);
        kbd_lw(c, A1, SP, 0x78);
        let ea = kbd_ea(c, S0, 0x4b);
        c.sdl(A0, ea);
        let ea = kbd_ea(c, S0, 0x44);
        c.sdr(A0, ea);
        let ea = kbd_ea(c, S0, 0x4c);
        c.sw(ea, c.g[A1][0]);
        frame.restore(c, S0, 0xc0);
        frame.close(c);
        Ok(())
    });
}

/// A call of `obj->vtbl[9]` (`setVisible(flag)`) the keyboard popup does when
/// `obj` (in `a2`) is not null: `a1` already holds the flag.
pub(crate) fn kbd_set_visible(c: &mut Cpu, ret: u32) -> Flow {
    c.cycles += 5;
    let obj = kbd_r(c, A2);
    kbd_vcall(c, obj, 0x48, ret)
}

/// `int cKeyboardPopup_TransitionIn(cKeyboardPopup *this, int first)` (0x1cd348):
/// when shown for the first time resets the edit state (shift flag from the
/// caps state, empty window), lays out the keys, shows the key set of the
/// keyboard type (`+0x43c`: ascii, accents or symbols) and starts the
/// matching screen frame, caches the text and cursor origins of the screen
/// objects, loads the initial text (the text, text id or wide string given
/// before) and places the cursor. Returns 1.
pub fn c_keyboard_popup_transition_in(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 9;
        let frame = Frame::open(c, 0x80);
        frame.save(c, S0, 0x70);
        frame.save(c, S1, 0x60);
        c.g[S0][0] = c.g[A0][0];
        frame.save(c, S2, 0x50);
        frame.save(c, S3, 0x40);
        frame.save(c, S4, 0x30);
        let not_first = c.g[A1][0] == 0; // `first` is 0: nothing to do
        frame.save_ra(c, 0x20);
        'epilogue: {
            if not_first {
                break 'epilogue;
            }
            c.cycles += 5;
            c.g[S1][0] = 1;
            kbd_lw(c, V0, GP, 0x300);
            let ea = kbd_ea(c, S0, 0x41c);
            c.sw(ea, c.g[S1][0]);
            let no_ctl = c.g[V0][0] == 0;
            let ea = kbd_ea(c, S0, 0x68);
            c.sw(ea, c.g[S1][0]);
            if !no_ctl {
                c.cycles += 4;
                kbd_lw(c, V0, V0, 0x88);
                c.g[V0][0] = sx(kbd_r(c, V0) >> 1);
                c.g[V0][0] &= 1;
                let ea = kbd_ea(c, S0, 0x68);
                c.sw(ea, c.g[V0][0]);
            }
            c.cycles += 3;
            kbd_lw(c, V0, S0, 0x418);
            let has_text = c.g[V0][0] != 0;
            let ea = kbd_ea(c, S0, 0x6c);
            c.sw(ea, 0);
            if !has_text {
                c.cycles += 1;
                let ea = kbd_ea(c, S0, 0x74);
                c.sb(ea, 0);
            }
            c.cycles += 11;
            for off in [0x138, 0x13c] {
                let ea = kbd_ea(c, S0, off);
                c.sw(ea, 0);
            }
            c.g[A0][0] = c.g[S0][0];
            let ea = kbd_ea(c, S0, 0x134);
            c.sw(ea, 0);
            c.g[S2][0] = 0;
            c.g[S4][0] = 0;
            c.g[S3][0] = 0;
            Callee {
                addr: 0x001c_d708,
                f: ee::s04::f_001cd708,
            }
            .call(c, 0x001c_d3c0)?;
            // Key set by keyboard type: 0 symbols (s4), 2 accents (s3), else
            // ascii (s2); the matching name picks the screen frame.
            kbd_lw(c, V1, S0, 0x43c);
            let ty = c.g[V1][0];
            c.g[V0][0] = ((ty as i64) < 2) as u64;
            let ascii_default;
            if ty == c.g[S1][0] {
                c.cycles += 1;
                c.g[A1][0] = 0x4a_0000;
                ascii_default = true;
                c.cycles += 1;
                c.g[S2][0] = 1;
            } else {
                c.cycles += 2;
                let ge2 = c.g[V0][0] == 0;
                c.g[V0][0] = 2;
                if ge2 {
                    c.cycles += 2;
                    let accents = ty == 2;
                    c.g[A1][0] = 0x4a_0000;
                    if accents {
                        c.cycles += 3;
                        c.g[A1][0] = 0x46_0000;
                        c.g[S3][0] = 1;
                        kbd_addi(c, A1, A1, 0x6700);
                        ascii_default = false;
                    } else {
                        c.cycles += 2;
                        c.g[S2][0] = 1;
                        ascii_default = true;
                    }
                } else {
                    c.cycles += 2;
                    let symbols = ty == 0;
                    c.g[A1][0] = 0x4a_0000;
                    if symbols {
                        c.cycles += 3;
                        c.g[S4][0] = 1;
                        kbd_addi(c, A1, A1, 0x1cd0);
                        ascii_default = false;
                    } else {
                        c.cycles += 2;
                        c.g[A1][0] = 0x4a_0000;
                        c.cycles += 1;
                        c.g[S2][0] = 1;
                        ascii_default = true;
                    }
                }
            }
            if ascii_default {
                c.cycles += 4;
                kbd_addi(c, A1, A1, 0x1cd8);
                c.g[A0][0] = c.g[SP][0];
                call_ptr(c, 0x0041_7828, 0x001c_d430)?;
            } else {
                c.cycles += 4;
                c.g[A0][0] = c.g[SP][0];
                call_ptr(c, 0x0041_7828, 0x001c_d414)?;
            }
            // Show the key sets: objects at +0x48 (ascii), +0x50 (accents),
            // +0x4c (symbols).
            kbd_lw(c, A2, S0, 0x48);
            c.cycles += 2;
            c.g[A1][0] = c.g[S2][0];
            if c.g[A2][0] != 0 {
                kbd_set_visible(c, 0x001c_d450)?;
            }
            c.cycles += 3;
            kbd_lw(c, A2, S0, 0x50);
            c.g[A1][0] = c.g[S3][0];
            if c.g[A2][0] != 0 {
                kbd_set_visible(c, 0x001c_d470)?;
            }
            c.cycles += 3;
            kbd_lw(c, A2, S0, 0x4c);
            c.g[A1][0] = c.g[S4][0];
            if c.g[A2][0] != 0 {
                kbd_set_visible(c, 0x001c_d490)?;
            }
            // Play the screen frame for the keyboard type.
            c.cycles += 9;
            c.g[A0][0] = c.g[SP][0];
            call_ptr(c, KBD_STR_HASH, 0x001c_d498)?;
            kbd_lw(c, A0, S0, KBD_POPUP_SCREEN);
            c.g[A1][0] = c.g[V0][0];
            call_ptr(c, 0x0039_c778, 0x001c_d4a4)?;
            c.g[A1][0] = c.g[V0][0];
            c.g[V0][0] = 0xffff;
            let no_frame = c.g[A1][0] == c.g[V0][0];
            c.g[A1][0] &= 0xffff;
            if !no_frame {
                c.cycles += 3;
                kbd_lw(c, A0, S0, KBD_POPUP_SCREEN);
                c.g[A2][0] = 1;
                call_ptr(c, 0x0039_c870, 0x001c_d4c0)?;
            }
            // Cursor widget origin -> this+0x40c.
            c.cycles += 9;
            c.g[A0][0] = 0x46_0000;
            kbd_addi(c, A0, A0, 0x6570);
            call_ptr(c, KBD_STR_HASH, 0x001c_d4cc)?;
            kbd_lw(c, A0, S0, KBD_POPUP_SCREEN);
            c.g[A1][0] = c.g[V0][0];
            call_ptr(c, KBD_FIND_OBJECT, 0x001c_d4d8)?;
            c.g[S1][0] = c.g[V0][0];
            let none = c.g[S1][0] == 0;
            kbd_addi(c, A1, S0, KBD_POPUP_MARGIN);
            if !none {
                c.cycles += 11;
                let obj = kbd_r(c, S1);
                c.g[V0][0] = c.lw(obj.wrapping_add(8));
                let ea = kbd_ea(c, V0, 0xa0);
                c.g[A0][0] = c.lh(ea);
                kbd_lw(c, V1, V0, 0xa4);
                let target = kbd_r(c, V1);
                c.g[A0][0] = sx(obj.wrapping_add(kbd_r(c, A0)));
                call_ptr(c, target, 0x001c_d4f8)?;
                let ea = kbd_ea(c, S1, 0x4b);
                c.ldl(V0, ea);
                let ea = kbd_ea(c, S1, 0x44);
                c.ldr(V0, ea);
                kbd_lw(c, V1, S1, 0x4c);
                let ea = kbd_ea(c, S0, 0x413);
                c.sdl(V0, ea);
                let ea = kbd_ea(c, S0, 0x40c);
                c.sdr(V0, ea);
                let ea = kbd_ea(c, S0, 0x414);
                c.sw(ea, c.g[V1][0]);
            }
            // Text object origin -> this+0x3e8, and its extent.
            c.cycles += 9;
            c.g[A0][0] = 0x46_0000;
            kbd_addi(c, A0, A0, 0x6530);
            call_ptr(c, KBD_STR_HASH, 0x001c_d51c)?;
            kbd_lw(c, A0, S0, KBD_POPUP_SCREEN);
            c.g[A1][0] = c.g[V0][0];
            call_ptr(c, KBD_FIND_OBJECT, 0x001c_d528)?;
            c.g[S1][0] = c.g[V0][0];
            let none = c.g[S1][0] == 0;
            kbd_addi(c, A1, S0, KBD_POPUP_WIDTH);
            if !none {
                c.cycles += 15;
                let obj = kbd_r(c, S1);
                c.g[V0][0] = c.lw(obj.wrapping_add(8));
                let ea = kbd_ea(c, V0, 0xa0);
                c.g[A0][0] = c.lh(ea);
                kbd_lw(c, V1, V0, 0xa4);
                let target = kbd_r(c, V1);
                c.g[A0][0] = sx(obj.wrapping_add(kbd_r(c, A0)));
                call_ptr(c, target, 0x001c_d548)?;
                let ea = kbd_ea(c, S1, 0x4b);
                c.ldl(A2, ea);
                let ea = kbd_ea(c, S1, 0x44);
                c.ldr(A2, ea);
                kbd_lw(c, V0, S1, 0x4c);
                let ea = kbd_ea(c, S0, 0x3ef);
                c.sdl(A2, ea);
                let ea = kbd_ea(c, S0, 0x3e8);
                c.sdr(A2, ea);
                let ea = kbd_ea(c, S0, 0x3f0);
                c.sw(ea, c.g[V0][0]);
                kbd_lwc1(c, 0, S0, 0x3f8);
                kbd_lwc1(c, 1, S0, 0x3ec);
                c.add_s(0, 0, 1);
                let ea = kbd_ea(c, S0, 0x410);
                c.swc1(0, ea);
            }
            // Offset object: add its position to the text origin.
            c.cycles += 8;
            c.g[A0][0] = 0x46_0000;
            kbd_addi(c, A0, A0, 0x6710);
            call_ptr(c, KBD_STR_HASH, 0x001c_d57c)?;
            kbd_lw(c, A0, S0, KBD_POPUP_SCREEN);
            c.g[A1][0] = c.g[V0][0];
            call_ptr(c, KBD_FIND_OBJECT, 0x001c_d588)?;
            if c.g[V0][0] != 0 {
                c.cycles += 19;
                let ea = kbd_ea(c, V0, 0x4b);
                c.ldl(A1, ea);
                let ea = kbd_ea(c, V0, 0x44);
                c.ldr(A1, ea);
                kbd_lw(c, A2, V0, 0x4c);
                let ea = kbd_ea(c, SP, 0x17);
                c.sdl(A1, ea);
                let ea = kbd_ea(c, SP, 0x10);
                c.sdr(A1, ea);
                let ea = kbd_ea(c, SP, 0x18);
                c.sw(ea, c.g[A2][0]);
                kbd_lwc1(c, 3, SP, 0x10);
                kbd_lwc1(c, 4, SP, 0x14);
                kbd_lwc1(c, 5, SP, 0x18);
                kbd_lwc1(c, 0, S0, 0x3e8);
                kbd_lwc1(c, 1, S0, 0x3ec);
                kbd_lwc1(c, 2, S0, 0x3f0);
                c.add_s(0, 0, 3);
                c.add_s(1, 1, 4);
                c.add_s(2, 2, 5);
                for (f, off) in [(0, 0x3e8), (1, 0x3ec), (2, 0x3f0)] {
                    let ea = kbd_ea(c, S0, off);
                    c.swc1(f, ea);
                }
            }
            c.g[A0][0] = 0x46_0000;
            // Hide the two scroll arrows.
            for (hash_off, ret_hash, ret_find, ret_call) in [
                (0x6540, 0x001c_d5e4, 0x001c_d5f0, 0x001c_d610),
                (0x6558, 0x001c_d61c, 0x001c_d628, 0x001c_d648),
            ] {
                c.cycles += if hash_off == 0x6540 { 8 } else { 9 };
                if hash_off != 0x6540 {
                    c.g[A0][0] = 0x46_0000;
                }
                kbd_addi(c, A0, A0, hash_off);
                call_ptr(c, KBD_STR_HASH, ret_hash)?;
                kbd_lw(c, A0, S0, KBD_POPUP_SCREEN);
                c.g[A1][0] = c.g[V0][0];
                call_ptr(c, KBD_FIND_OBJECT, ret_find)?;
                c.g[A2][0] = c.g[V0][0];
                let none = c.g[A2][0] == 0;
                c.g[A1][0] = 0;
                if !none {
                    kbd_set_visible(c, ret_call)?;
                }
            }
            // Initial text.
            c.cycles += 3;
            kbd_lw(c, V0, S0, 0x418);
            let has_text = c.g[V0][0] != 0;
            c.g[A0][0] = c.g[S0][0];
            if has_text {
                c.cycles += 2;
                kbd_addi(c, A1, S0, KBD_POPUP_TEXT);
                Callee {
                    addr: 0x001c_b418,
                    f: ee::s04::f_001cb418,
                }
                .call(c, 0x001c_d65c)?;
            }
            c.cycles += 3;
            kbd_lw(c, A1, S0, 0x42c);
            if c.g[A1][0] != 0 {
                // A text id: set it and clear it.
                c.cycles += 4;
                c.g[A0][0] = c.g[S0][0];
                Callee {
                    addr: 0x001c_d020,
                    f: ee::s04::f_001cd020,
                }
                .call(c, 0x001c_d670)?;
                let ea = kbd_ea(c, S0, 0x42c);
                c.sw(ea, 0);
            } else {
                kbd_lw(c, A1, S0, 0x428);
                c.cycles += 2;
                if c.g[A1][0] != 0 {
                    // A wide string: set it, then free it.
                    c.cycles += 5;
                    c.g[A0][0] = c.g[S0][0];
                    Callee {
                        addr: 0x001c_cf70,
                        f: ee::s04::f_001ccf70,
                    }
                    .call(c, 0x001c_d688)?;
                    kbd_lw(c, A0, S0, 0x428);
                    if c.g[A0][0] != 0 {
                        c.cycles += 4;
                        call_ptr(c, 0x0031_7e98, 0x001c_d69c)?;
                    }
                    let ea = kbd_ea(c, S0, 0x428);
                    c.sw(ea, 0);
                } else {
                    kbd_lw(c, A1, S0, 0x424);
                    // A string object: set its text and release it.
                    c.cycles += 3;
                    let ea = kbd_r(c, A1).wrapping_sub(8);
                    c.g[V0][0] = c.lw(ea);
                    let empty = c.g[V0][0] == 0;
                    kbd_addi(c, S1, S0, 0x424);
                    if !empty {
                        c.cycles += 6;
                        c.g[A0][0] = c.g[S0][0];
                        Callee {
                            addr: 0x001c_cf00,
                            f: ee::s04::f_001ccf00,
                        }
                        .call(c, 0x001c_d6b8)?;
                        c.g[A0][0] = c.g[S1][0];
                        call_ptr(c, 0x0031_80b8, 0x001c_d6c0)?;
                    } else {
                        c.cycles += 4;
                        c.g[A1][0] = 0x4a_0000;
                        c.g[A0][0] = c.g[S0][0];
                        kbd_addi(c, A1, A1, 0x1408);
                        Callee {
                            addr: 0x001c_cf00,
                            f: ee::s04::f_001ccf00,
                        }
                        .call(c, 0x001c_d6d8)?;
                    }
                }
            }
            c.cycles += 2;
            c.g[A0][0] = c.g[S0][0];
            Callee {
                addr: 0x001c_cc30,
                f: ee::s04::f_001ccc30,
            }
            .call(c, 0x001c_d6e0)?;
        }
        c.cycles += 9;
        frame.restore(c, S0, 0x70);
        c.g[V0][0] = 1;
        frame.restore(c, S1, 0x60);
        frame.restore(c, S2, 0x50);
        frame.restore(c, S3, 0x40);
        frame.restore(c, S4, 0x30);
        frame.restore_ra(c, 0x20);
        frame.close(c);
        Ok(())
    });
}

/// `void cKeyboardPopup_RefreshKeys(cKeyboardPopup *this)` (0x1cd708): redraws the
/// labels of the 0x54 keys: each key text gets its character (the upper or the
/// lower table by shift and caps, symbols keys always upper; `@` and space
/// entries take their special label), is greyed when the key is disabled,
/// and the key's frame is shown or hidden for the keyboard type; finally the
/// frame of the current cursor key is highlighted.
pub fn c_keyboard_popup_refresh_keys(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 15;
        let frame = Frame::open(c, 0xd0);
        frame.save(c, S2, 0xa0);
        frame.save(c, S0, 0xc0);
        c.g[S2][0] = c.g[A0][0];
        frame.save(c, S1, 0xb0);
        frame.save(c, S3, 0x90);
        frame.save(c, S4, 0x80);
        frame.save(c, S5, 0x70);
        frame.save(c, S6, 0x60);
        frame.save(c, S7, 0x50);
        frame.save(c, FP, 0x40);
        frame.save_ra(c, 0x30);
        kbd_lw(c, V0, S2, KBD_POPUP_SCREEN);
        let no_screen = c.g[V0][0] == 0;
        c.g[V1][0] = 0x44_0000;
        'epilogue: {
            if no_screen {
                break 'epilogue;
            }
            c.cycles += 9;
            c.g[V0][0] = 0x44_0000;
            let ea = kbd_ea(c, SP, 0x21);
            c.sb(ea, 0);
            c.g[FP][0] = sx(kbd_r(c, V0).wrapping_add(0x13e8));
            c.g[S4][0] = sx(kbd_r(c, V1).wrapping_add(0x1390));
            c.g[S3][0] = 0;
            c.g[S7][0] = 0x4c_0000;
            c.g[S6][0] = 0x4c_0000;
            c.g[S5][0] = 0x4c_0000;
            loop {
                'key: {
                    c.cycles += 7;
                    c.g[A0][0] = c.g[S2][0];
                    c.g[A1][0] = c.g[S3][0];
                    c.g[A2][0] = c.g[SP][0];
                    c.g[A3][0] = 0;
                    key_widget_name().call(c, 0x001c_d77c)?;
                    if c.g[V0][0] == 0 {
                        // No key with this index.
                        c.g[S3][0] = sx(kbd_r(c, S3).wrapping_add(1));
                        break 'key;
                    }
                    // The key's text object.
                    c.cycles += 10;
                    c.g[A0][0] = c.g[SP][0];
                    call_ptr(c, KBD_STR_HASH, 0x001c_d78c)?;
                    kbd_lw(c, A0, S2, KBD_POPUP_SCREEN);
                    c.g[A1][0] = c.g[V0][0];
                    call_ptr(c, KBD_FIND_OBJECT, 0x001c_d798)?;
                    c.g[S1][0] = c.g[V0][0];
                    let ea = kbd_r(c, S4);
                    c.g[V1][0] = c.lb(ea);
                    c.g[V0][0] = 0x40;
                    let mut special = c.g[V1][0] == c.g[V0][0];
                    c.g[V0][0] = 0x20;
                    if !special {
                        c.cycles += 2;
                        if c.g[V1][0] != c.g[V0][0] {
                            kbd_lw(c, V0, S2, 0x68);
                        } else {
                            special = true;
                        }
                    }
                    if special {
                        // `@` and space: the special key label.
                        c.cycles += 6;
                        c.g[A1][0] = c.g[S1][0];
                        c.g[A0][0] = c.g[S2][0];
                        c.g[A2][0] = c.g[S3][0];
                        Callee {
                            addr: 0x001c_d9a0,
                            f: ee::s04::f_001cd9a0,
                        }
                        .call(c, 0x001c_d7c4)?;
                        c.g[A1][0] = c.g[S3][0];
                    } else {
                        // Upper or lower case by caps and shift.
                        c.cycles += 3;
                        kbd_lw(c, V1, S2, 0x6c);
                        let no_shift = c.g[V1][0] == 0;
                        c.g[V0][0] = (0 < c.g[V0][0]) as u64;
                        if no_shift {
                            c.cycles += 1;
                            c.g[S0][0] = (0 < c.g[V0][0]) as u64;
                        } else {
                            c.cycles += 2;
                            c.g[S0][0] = c.g[V0][0] ^ 1;
                        }
                        c.cycles += 4;
                        c.g[V0][0] = sx(kbd_r(c, S3).wrapping_sub(0xf));
                        c.g[V0][0] = (c.g[V0][0] < 0xc) as u64;
                        if c.g[V0][0] != 0 {
                            c.g[S0][0] = c.g[V1][0] ^ 1;
                        }
                        c.cycles += 4;
                        c.g[A0][0] = c.g[S2][0];
                        Callee {
                            addr: 0x001c_e520,
                            f: ee::s04::f_001ce520,
                        }
                        .call(c, 0x001c_d7fc)?;
                        let lower = c.g[S0][0] == 0;
                        c.g[V0][0] = sx(kbd_r(c, S3).wrapping_add(kbd_r(c, FP)));
                        let sea = kbd_ea(c, SP, 0x20);
                        if lower {
                            c.cycles += 2;
                            let ea = kbd_r(c, V0);
                            c.g[V1][0] = c.lbu(ea);
                            c.sb(sea, c.g[V1][0]);
                        } else {
                            c.cycles += 3;
                            let ea = kbd_r(c, S4);
                            c.g[V0][0] = c.lbu(ea);
                            c.sb(sea, c.g[V0][0]);
                        }
                        // Set the character, grey it when the key is disabled.
                        c.cycles += 2;
                        let text_none = c.g[S1][0] == 0;
                        c.g[A0][0] = c.g[S1][0];
                        if text_none {
                            c.cycles += 1;
                            c.g[A1][0] = c.g[S3][0];
                        } else {
                            c.cycles += 8;
                            kbd_addi(c, A1, SP, 0x20);
                            call_ptr(c, KBD_SET_ASCII, 0x001c_d828)?;
                            c.g[A0][0] = c.g[S2][0];
                            c.g[A1][0] = c.g[S3][0];
                            c.g[A2][0] = 0;
                            Callee {
                                addr: 0x001c_e560,
                                f: ee::s04::f_001ce560,
                            }
                            .call(c, 0x001c_d838)?;
                            let enabled = c.g[V0][0] != 0;
                            kbd_lw(c, V0, S1, 8);
                            if enabled {
                                c.cycles += 5;
                                kbd_addi(c, A1, S6, 0x67c8);
                                let obj = kbd_r(c, S1);
                                kbd_vcall(c, obj, 0x58, 0x001c_d870)?;
                                c.cycles += 1;
                                c.g[A1][0] = c.g[S3][0];
                            } else {
                                c.cycles += 7;
                                kbd_addi(c, A1, S7, 0x67b8);
                                let obj = kbd_r(c, S1);
                                kbd_vcall(c, obj, 0x58, 0x001c_d854)?;
                                c.g[A1][0] = c.g[S3][0];
                            }
                        }
                    }
                    // The key's frame object.
                    c.cycles += 12;
                    c.g[A2][0] = c.g[SP][0];
                    c.g[A3][0] = 1;
                    c.g[A0][0] = c.g[S2][0];
                    key_widget_name().call(c, 0x001c_d884)?;
                    c.g[A0][0] = c.g[SP][0];
                    call_ptr(c, KBD_STR_HASH, 0x001c_d88c)?;
                    kbd_lw(c, A0, S2, KBD_POPUP_SCREEN);
                    c.g[A1][0] = c.g[V0][0];
                    call_ptr(c, KBD_FIND_OBJECT, 0x001c_d898)?;
                    c.g[S0][0] = c.g[V0][0];
                    let none = c.g[S0][0] == 0;
                    c.g[V0][0] = 1;
                    if none {
                        c.cycles += 1;
                        c.g[S3][0] = sx(kbd_r(c, S3).wrapping_add(1));
                        break 'key;
                    }
                    c.cycles += 3;
                    kbd_lw(c, V1, S2, 0x43c);
                    if c.g[V1][0] != c.g[V0][0] {
                        // Not the ascii keyboard: colour the frame, then show it.
                        let obj = kbd_r(c, S0);
                        c.g[V0][0] = c.lw(obj.wrapping_add(8));
                        c.cycles += 11;
                        kbd_addi(c, A1, S5, 0x67f8);
                        kbd_vcall(c, obj, 0x58, 0x001c_d8f8)?;
                        let obj = kbd_r(c, S0);
                        c.g[V0][0] = c.lw(obj.wrapping_add(8));
                        c.g[A1][0] = 1;
                        kbd_vcall(c, obj, 0x48, 0x001c_d910)?;
                        c.cycles += 1;
                        c.g[S3][0] = sx(kbd_r(c, S3).wrapping_add(1));
                    } else {
                        // Ascii keyboard: only the first 14 keys' frames are hidden.
                        c.cycles += 3;
                        c.g[V0][0] = (c.g[S3][0] < 0xe) as u64;
                        let show = c.g[V0][0] == 0;
                        c.g[A1][0] = 0;
                        c.cycles += 2;
                        if show {
                            c.g[A1][0] = 1;
                        }
                        let obj = kbd_r(c, S0);
                        c.cycles += 6;
                        kbd_vcall(c, obj, 0x48, 0x001c_d8dc)?;
                        c.g[S3][0] = sx(kbd_r(c, S3).wrapping_add(1));
                    }
                }
                // Next key.
                c.cycles += 3;
                c.g[V0][0] = ((c.g[S3][0] as i64) < 84) as u64;
                let more = c.g[V0][0] != 0;
                c.g[S4][0] = sx(kbd_r(c, S4).wrapping_add(1));
                if more {
                    if event_due(c) {
                        deliver_event_here(c, 0x001c_d768);
                    }
                    continue;
                }
                break;
            }
            // Highlight the cursor key.
            c.cycles += 13;
            kbd_lw(c, A1, S2, 0x140);
            c.g[A2][0] = c.g[SP][0];
            c.g[A3][0] = 1;
            c.g[A0][0] = c.g[S2][0];
            key_widget_name().call(c, 0x001c_d934)?;
            c.g[A0][0] = c.g[SP][0];
            call_ptr(c, KBD_STR_HASH, 0x001c_d93c)?;
            kbd_lw(c, A0, S2, KBD_POPUP_SCREEN);
            c.g[A1][0] = c.g[V0][0];
            call_ptr(c, KBD_FIND_OBJECT, 0x001c_d948)?;
            c.g[A2][0] = c.g[V0][0];
            let none = c.g[A2][0] == 0;
            c.g[A1][0] = 0x4c_0000;
            if !none {
                c.cycles += 6;
                let obj = kbd_r(c, A2);
                c.g[V1][0] = c.lw(obj.wrapping_add(8));
                kbd_addi(c, A1, A1, 0x67e8);
                let ea = kbd_ea(c, V1, 0x58);
                c.g[A0][0] = c.lh(ea);
                let ea = kbd_ea(c, V1, 0x5c);
                c.g[V0][0] = c.lw(ea);
                let target = kbd_r(c, V0);
                c.g[A0][0] = sx(obj.wrapping_add(kbd_r(c, A0)));
                call_ptr(c, target, 0x001c_d96c)?;
            }
        }
        c.cycles += 12;
        frame.restore(c, S0, 0xc0);
        frame.restore(c, S1, 0xb0);
        frame.restore(c, S2, 0xa0);
        frame.restore(c, S3, 0x90);
        frame.restore(c, S4, 0x80);
        frame.restore(c, S5, 0x70);
        frame.restore(c, S6, 0x60);
        frame.restore(c, S7, 0x50);
        frame.restore(c, FP, 0x40);
        frame.restore_ra(c, 0x30);
        frame.close(c);
        Ok(())
    });
}

pub(crate) fn key_widget_name() -> Callee {
    Callee {
        addr: 0x001c_d0d8,
        f: ee::s04::f_001cd0d8,
    }
}

/// `base + off` as a guest address (32-bit wrap, as the generated code does).
#[inline]
pub(crate) fn at_937(base: u64, off: u32) -> u32 {
    (base as u32).wrapping_add(off)
}










/// The float at FPU register `r`.
#[inline]
pub(crate) fn fpr_937(c: &Cpu, r: usize) -> FpuF32 {
    FpuF32(c.f[r])
}

/// `cFEPopupConfirm_LayoutTextEntryBox(this)` (0x1c7eb0): places the text entry
/// box and its background from the body text and the two child widgets.
pub fn c_fe_popup_confirm_layout_text_entry_box(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 62;
        let frame = Frame::open(c, 0x90);
        frame.save(c, S0, 0x80);
        frame.save(c, S1, 0x70);
        c.g[S0][0] = sx(at_937(sp(c) as u64, 0x30));
        frame.save_ra(c, 0x60);
        c.g[S1][0] = c.g[A0][0];
        c.g[A1][0] = c.g[S0][0];
        let this = at_937(c.g[S1][0], 0);
        c.g[A2][0] = Addr(this.wrapping_add(0x80)).lw(c);
        c.g[V0][0] = Addr(this.wrapping_add(0x6c)).lw(c);
        c.g[V1][0] = Addr(this.wrapping_add(0x84)).lw(c);
        let a2 = at_937(c.g[A2][0], 0);
        c.ldl(A0, a2.wrapping_add(0x4b));
        c.ldr(A0, a2.wrapping_add(0x44));
        c.g[A3][0] = Addr(a2.wrapping_add(0x4c)).lw(c);
        let spv = sp(c);
        c.sdl(A0, spv.wrapping_add(7));
        c.sdr(A0, spv);
        let a3 = c.g[A3][0];
        Addr(spv.wrapping_add(8)).sw(c, a3);
        let v0 = at_937(c.g[V0][0], 0);
        c.ldl(A0, v0.wrapping_add(0x4b));
        c.ldr(A0, v0.wrapping_add(0x44));
        c.g[A3][0] = Addr(v0.wrapping_add(0x4c)).lw(c);
        c.sdl(A0, spv.wrapping_add(0x27));
        c.sdr(A0, spv.wrapping_add(0x20));
        let a3 = c.g[A3][0];
        Addr(spv.wrapping_add(0x28)).sw(c, a3);
        let v1 = at_937(c.g[V1][0], 0);
        c.ldl(V0, v1.wrapping_add(0x4b));
        c.ldr(V0, v1.wrapping_add(0x44));
        c.g[A0][0] = Addr(v1.wrapping_add(0x4c)).lw(c);
        c.sdl(V0, spv.wrapping_add(0x17));
        c.sdr(V0, spv.wrapping_add(0x10));
        let a0 = c.g[A0][0];
        Addr(spv.wrapping_add(0x18)).sw(c, a0);
        c.g[V0][0] = Addr(a2.wrapping_add(8)).lw(c);
        c.g[A0][0] = Addr((c.g[V0][0] as u32).wrapping_add(0xa0)).lh(c);
        c.g[V1][0] = Addr((c.g[V0][0] as u32).wrapping_add(0xa4)).lw(c);
        let target = c.g[V1][0] as u32;
        c.g[A0][0] = sx(a2.wrapping_add(c.g[A0][0] as u32));
        call_ptr(c, target, 0x001c_7f34)?;
        c.lwc1(2, spv.wrapping_add(0x10));
        c.g[A1][0] = c.g[S0][0];
        c.lwc1(1, spv);
        c.lwc1(0, at_937(c.g[S1][0], 0x260));
        let v = fpr_937(c, 1) - fpr_937(c, 2);
        abi::set_fpr(c, 1, v);
        c.g[AT][0] = 0x4120_0000;
        c.mtc1(1, 3);
        c.g[A2][0] = Addr(at_937(c.g[S1][0], 0x80)).lw(c);
        let v = fpr_937(c, 0) - fpr_937(c, 1);
        abi::set_fpr(c, 0, v);
        let v = fpr_937(c, 0) - fpr_937(c, 3);
        abi::set_fpr(c, 0, v);
        c.swc1(0, spv.wrapping_add(0x30));
        let a2 = at_937(c.g[A2][0], 0);
        c.g[V0][0] = Addr(a2.wrapping_add(8)).lw(c);
        c.g[A0][0] = Addr((c.g[V0][0] as u32).wrapping_add(0xa8)).lh(c);
        c.g[V1][0] = Addr((c.g[V0][0] as u32).wrapping_add(0xac)).lw(c);
        let target = c.g[V1][0] as u32;
        c.g[A0][0] = sx(a2.wrapping_add(c.g[A0][0] as u32));
        call_ptr(c, target, 0x001c_7f74)?;
        c.g[AT][0] = 0x40c0_0000;
        c.mtc1(1, 6);
        c.lwc1(0, spv.wrapping_add(0x30));
        c.lwc1(2, at_937(c.g[S1][0], 0x20c));
        let v = fpr_937(c, 0) + fpr_937(c, 6);
        abi::set_fpr(c, 0, v);
        c.g[AT][0] = 0x3f80_0000;
        c.mtc1(1, 1);
        c.g[V0][0] = Addr(at_937(c.g[S1][0], 0x8c)).lw(c);
        c.swc1(1, spv.wrapping_add(0x48));
        let v = fpr_937(c, 0).div(fpr_937(c, 2));
        abi::set_fpr(c, 0, v);
        c.swc1(1, spv.wrapping_add(0x44));
        let is_zero = c.g[V0][0] == 0;
        c.swc1(0, spv.wrapping_add(0x40));
        if is_zero {
            return layout_text_entry_epilogue_937(c, &frame);
        }
        c.cycles += 37;
        c.lwc1(2, at_937(c.g[S1][0], 0x210));
        c.g[AT][0] = 0x3f00_0000;
        c.mtc1(1, 4);
        c.ldl(T1, spv.wrapping_add(7));
        c.ldr(T1, spv);
        c.g[V1][0] = Addr(spv.wrapping_add(8)).lw(c);
        c.sdl(T1, spv.wrapping_add(0x57));
        c.sdr(T1, spv.wrapping_add(0x50));
        Addr(spv.wrapping_add(0x58)).sw(c, c.g[V1][0]);
        let v = fpr_937(c, 2) * fpr_937(c, 4);
        abi::set_fpr(c, 2, v);
        c.g[AT][0] = 0x4040_0000;
        c.mtc1(1, 5);
        c.lwc1(0, spv.wrapping_add(0x54));
        c.lwc1(1, spv.wrapping_add(0x30));
        let v = fpr_937(c, 0) + fpr_937(c, 2);
        abi::set_fpr(c, 0, v);
        c.lwc1(3, spv.wrapping_add(0x24));
        let v = fpr_937(c, 1) + fpr_937(c, 6);
        abi::set_fpr(c, 1, v);
        c.lwc1(2, spv.wrapping_add(0x50));
        let v = fpr_937(c, 0) + fpr_937(c, 3);
        abi::set_fpr(c, 0, v);
        let v = fpr_937(c, 1) * fpr_937(c, 4);
        abi::set_fpr(c, 1, v);
        let v = fpr_937(c, 0) - fpr_937(c, 5);
        abi::set_fpr(c, 0, v);
        let v = fpr_937(c, 2) + fpr_937(c, 1);
        abi::set_fpr(c, 2, v);
        c.swc1(0, spv.wrapping_add(0x54));
        c.swc1(2, spv.wrapping_add(0x50));
        c.ldl(A2, spv.wrapping_add(0x57));
        c.ldr(A2, spv.wrapping_add(0x50));
        c.g[A3][0] = Addr(spv.wrapping_add(0x58)).lw(c);
        let dst = at_937(c.g[V0][0], 0);
        c.sdl(A2, dst.wrapping_add(0x4b));
        c.sdr(A2, dst.wrapping_add(0x44));
        Addr(dst.wrapping_add(0x4c)).sw(c, c.g[A3][0]);
        c.g[V0][0] = Addr(at_937(c.g[S1][0], 0x8c)).lw(c);
        c.ldl(V1, spv.wrapping_add(0x47));
        c.ldr(V1, spv.wrapping_add(0x40));
        c.g[A0][0] = Addr(spv.wrapping_add(0x48)).lw(c);
        let dst = at_937(c.g[V0][0], 0);
        c.sdl(V1, dst.wrapping_add(0x57));
        c.sdr(V1, dst.wrapping_add(0x50));
        Addr(dst.wrapping_add(0x58)).sw(c, c.g[A0][0]);
        layout_text_entry_epilogue_937(c, &frame)
    })
}

/// Epilogue of `LayoutTextEntryBox`: `cycles += 5`, restore s0/s1/ra, return.
pub(crate) fn layout_text_entry_epilogue_937(c: &mut Cpu, frame: &Frame) -> Flow {
    c.cycles += 5;
    frame.restore(c, S0, 0x80);
    frame.restore(c, S1, 0x70);
    frame.restore_ra(c, 0x60);
    frame.close(c);
    Ok(())
}

/// `cFEPopupConfirm_DescToString(this, dst, desc)` (0x1c80e8): the popup's
/// description element (kind 0 empty, 1 unicode string, 2 char string, 3 a
/// localised string or a printf of its id) copied into the string `dst`.
pub fn c_fe_popup_confirm_desc_to_string(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 11;
        let frame = Frame::open(c, 0x90);
        c.g[V0][0] = 1;
        frame.save(c, S2, 0x60);
        frame.save(c, S3, 0x50);
        c.g[S2][0] = c.g[A2][0];
        frame.save(c, S0, 0x80);
        frame.save(c, S1, 0x70);
        frame.save_ra(c, 0x40);
        c.g[V1][0] = Addr(c.g[S2][0] as u32).lw(c);
        let t = c.g[V1][0] == c.g[V0][0];
        c.g[S3][0] = c.g[A1][0];
        if t {
            return desc_case1_937(c, frame);
        }
        c.cycles += 3;
        c.g[V0][0] = ((c.g[V1][0] as i64) < 2) as u64;
        if c.g[V0][0] != 0 {
            c.cycles += 2;
            let is_zero = c.g[V1][0] == 0;
            frame.restore(c, S0, 0x80);
            if is_zero {
                return desc_case0_937(c, frame);
            }
            c.cycles += 2;
            frame.restore(c, S1, 0x70);
            return desc_epilogue_937(c, frame);
        }
        c.g[V0][0] = 2;
        c.cycles += 2;
        let is_two = c.g[V1][0] == c.g[V0][0];
        c.g[V0][0] = 3;
        if is_two {
            return desc_case2_937(c, frame);
        }
        c.cycles += 2;
        let is_three = c.g[V1][0] == c.g[V0][0];
        frame.restore(c, S0, 0x80);
        if is_three {
            return desc_case3_937(c, frame);
        }
        c.cycles += 2;
        frame.restore(c, S1, 0x70);
        desc_epilogue_937(c, frame)
    })
}

/// The `L1` tail of DescToString: `cycles += 1; lq17`, then the epilogue.
pub(crate) fn desc_l1_tail_937(c: &mut Cpu, frame: Frame) -> Flow {
    c.cycles += 1;
    frame.restore(c, S1, 0x70);
    desc_epilogue_937(c, frame)
}

/// The epilogue of DescToString: `cycles += 5`, restore s2/s3/ra, return.
pub(crate) fn desc_epilogue_937(c: &mut Cpu, frame: Frame) -> Flow {
    c.cycles += 5;
    frame.restore(c, S2, 0x60);
    frame.restore(c, S3, 0x50);
    frame.restore_ra(c, 0x40);
    frame.close(c);
    Ok(())
}

/// Kind 0: the empty string.
pub(crate) fn desc_case0_937(c: &mut Cpu, frame: Frame) -> Flow {
    c.cycles += 5;
    c.g[A1][0] = sx(0x004a_1408);
    c.g[A0][0] = c.g[S3][0];
    call_ptr(c, 0x0031_84e8, 0x001c_823c)?;
    desc_l1_tail_937(c, frame)
}

/// Kind 2: a char string, copied straight into `dst`.
pub(crate) fn desc_case2_937(c: &mut Cpu, frame: Frame) -> Flow {
    c.cycles += 5;
    c.g[A1][0] = Addr(at_937(c.g[S2][0], 4)).lw(c);
    c.g[A0][0] = c.g[S3][0];
    call_ptr(c, 0x0031_84e8, 0x001c_8180)?;
    frame.restore(c, S0, 0x80);
    desc_l1_tail_937(c, frame)
}

/// Kind 1: a unicode string converted into a new buffer.
pub(crate) fn desc_case1_937(c: &mut Cpu, frame: Frame) -> Flow {
    c.cycles += 11;
    c.g[A0][0] = Addr(at_937(c.g[S2][0], 4)).lw(c);
    call_ptr(c, 0x003d_bca0, 0x001c_8150)?;
    c.g[A1][0] = 0x0046_0000;
    c.g[A0][0] = sx((c.g[V0][0] as u32).wrapping_add(1));
    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x6098));
    c.g[A2][0] = 0x100;
    c.g[A3][0] = 0;
    call_ptr(c, 0x0031_7e30, 0x001c_8168)?;
    c.g[S0][0] = c.g[V0][0];
    c.g[A1][0] = Addr(at_937(c.g[S2][0], 4)).lw(c);
    desc_copy_tail_937(c, frame)
}

/// Kind 3: a localised string through the string table (`vt[4]` of the
/// world's object); when there is none, a printf of its id.
pub(crate) fn desc_case3_937(c: &mut Cpu, frame: Frame) -> Flow {
    c.cycles += 11;
    c.g[V0][0] = Addr((c.g[GP][0] as u32).wrapping_sub(0x848)).lw(c);
    c.g[A1][0] = Addr(at_937(c.g[S2][0], 4)).lw(c);
    c.g[A2][0] = Addr(at_937(c.g[V0][0], 0x8c)).lw(c);
    c.g[V1][0] = Addr(at_937(c.g[A2][0], 4)).lw(c);
    c.g[A0][0] = Addr(at_937(c.g[V1][0], 0x20)).lh(c);
    c.g[V0][0] = Addr(at_937(c.g[V1][0], 0x24)).lw(c);
    let target = c.g[V0][0] as u32;
    c.g[A0][0] = sx((c.g[A2][0] as u32).wrapping_add(c.g[A0][0] as u32));
    call_ptr(c, target, 0x001c_81a8)?;
    c.g[S1][0] = c.g[V0][0];
    if c.g[S1][0] == 0 {
        c.g[A2][0] = Addr(at_937(c.g[S2][0], 4)).lw(c);
        // printf the id into a stack buffer, then copy it.
        c.cycles += 9;
        c.g[A1][0] = 0x0046_0000;
        c.g[A0][0] = c.g[SP][0];
        c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x60a8));
        call_ptr(c, 0x0041_7828, 0x001c_8218)?;
        c.g[A0][0] = c.g[S3][0];
        c.g[A1][0] = c.g[SP][0];
        call_ptr(c, 0x0031_84e8, 0x001c_8224)?;
        frame.restore(c, S0, 0x80);
        return desc_l1_tail_937(c, frame);
    }
    c.cycles += 10;
    c.g[A0][0] = c.g[S1][0];
    call_ptr(c, 0x003d_bca0, 0x001c_81bc)?;
    c.g[A1][0] = 0x0046_0000;
    c.g[A0][0] = sx((c.g[V0][0] as u32).wrapping_add(1));
    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x6098));
    c.g[A2][0] = 0x100;
    c.g[A3][0] = 0;
    call_ptr(c, 0x0031_7e30, 0x001c_81d4)?;
    c.g[S0][0] = c.g[V0][0];
    c.g[A1][0] = c.g[S1][0];
    desc_copy_tail_937(c, frame)
}

/// The shared tail of kinds 1 and 3: copy the source into the new buffer
/// (`S0`), set `dst` from it, free the buffer, and return.
pub(crate) fn desc_copy_tail_937(c: &mut Cpu, frame: Frame) -> Flow {
    c.cycles += 7;
    c.g[A0][0] = c.g[S0][0];
    call_ptr(c, 0x002c_2580, 0x001c_81e4)?;
    c.g[A0][0] = c.g[S3][0];
    c.g[A1][0] = c.g[S0][0];
    call_ptr(c, 0x0031_84e8, 0x001c_81f0)?;
    if c.g[S0][0] != 0 {
        c.cycles += 4;
        c.g[A0][0] = c.g[S0][0];
        call_ptr(c, 0x0031_7e98, 0x001c_8200)?;
    }
    frame.restore(c, S0, 0x80);
    desc_l1_tail_937(c, frame)
}

/// `cFEPopupConfirm_MeasureDesc(self, text, desc, out)` (0x1c8320): scales the
/// text's size vector and measures the description into `out` (width, height).
pub fn c_fe_popup_confirm_measure_desc(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 29;
        let frame = Frame::open(c, 0xa0);
        frame.save(c, S1, 0x80);
        frame.save(c, S2, 0x70);
        c.g[S1][0] = c.g[A1][0];
        frame.save(c, S3, 0x60);
        c.g[S2][0] = c.g[A2][0];
        frame.save(c, S0, 0x90);
        c.g[A0][0] = c.g[S1][0];
        frame.save_ra(c, 0x50);
        let text = c.g[S1][0] as u32;
        c.ldl(V0, text.wrapping_add(0x57));
        c.ldr(V0, text.wrapping_add(0x50));
        c.g[V1][0] = Addr(text.wrapping_add(0x58)).lw(c);
        let spv = sp(c);
        c.sdl(V0, spv.wrapping_add(7));
        c.sdr(V0, spv);
        let v1 = c.g[V1][0];
        Addr(spv.wrapping_add(8)).sw(c, v1);
        c.g[RA][0] = sx(0x001c_8364);
        c.g[S3][0] = c.g[A3][0];
        call_ptr(c, 0x003a_04f0, 0x001c_8364)?;
        let g = c.g[V0][0] as u32;
        c.lwc1(2, spv);
        c.g[V1][0] = 1;
        c.lwc1(3, spv.wrapping_add(4));
        c.lwc1(0, g.wrapping_add(0x30));
        c.lwc1(1, g.wrapping_add(0x34));
        let v = fpr_937(c, 0) * fpr_937(c, 2);
        abi::set_fpr(c, 0, v);
        let v = fpr_937(c, 1) * fpr_937(c, 3);
        abi::set_fpr(c, 1, v);
        c.swc1(0, g.wrapping_add(0x38));
        c.swc1(1, g.wrapping_add(0x3c));
        c.g[A0][0] = Addr(c.g[S2][0] as u32).lw(c);
        let t = c.g[A0][0] == c.g[V1][0];
        c.g[V0][0] = ((c.g[A0][0] as i64) < 2) as u64;
        if t {
            return measure_case1_937(c, &frame);
        }
        c.cycles += 2;
        if c.g[V0][0] == 0 {
            c.g[V0][0] = 2;
        } else {
            c.cycles += 2;
            let is_zero = c.g[A0][0] == 0;
            frame.restore(c, S0, 0x90);
            if is_zero {
                return measure_case0_937(c, &frame);
            }
            c.cycles += 2;
            frame.restore(c, S1, 0x80);
            return measure_epilogue_937(c, &frame);
        }
        c.cycles += 2;
        let is_two = c.g[A0][0] == c.g[V0][0];
        c.g[V0][0] = 3;
        if is_two {
            return measure_case2_937(c, &frame);
        }
        c.cycles += 2;
        let is_three = c.g[A0][0] == c.g[V0][0];
        frame.restore(c, S0, 0x90);
        if is_three {
            return measure_case3_937(c, &frame);
        }
        c.cycles += 2;
        frame.restore(c, S1, 0x80);
        measure_epilogue_937(c, &frame)
    })
}

/// The measure epilogue: `cycles += 5`, restore s2/s3/ra, return.
pub(crate) fn measure_epilogue_937(c: &mut Cpu, frame: &Frame) -> Flow {
    c.cycles += 5;
    frame.restore(c, S2, 0x70);
    frame.restore(c, S3, 0x60);
    frame.restore_ra(c, 0x50);
    frame.close(c);
    Ok(())
}

/// The `L1` tail of MeasureDesc: `cycles += 1; lq17`, then the epilogue.
pub(crate) fn measure_l1_tail_937(c: &mut Cpu, frame: &Frame) -> Flow {
    c.cycles += 1;
    frame.restore(c, S1, 0x80);
    measure_epilogue_937(c, frame)
}

/// Kind 0: an empty description measures 0 x 0.
pub(crate) fn measure_case0_937(c: &mut Cpu, frame: &Frame) -> Flow {
    c.cycles += 2;
    Addr(at_937(c.g[S3][0], 0xc)).sw(c, 0);
    Addr(at_937(c.g[S3][0], 8)).sw(c, 0);
    measure_l1_tail_937(c, frame)
}

/// Kind 1: a unicode string drawn by the text helper at 0x3921f0.
pub(crate) fn measure_case1_937(c: &mut Cpu, frame: &Frame) -> Flow {
    c.cycles += 5;
    c.g[RA][0] = sx(0x001c_83cc);
    c.g[A0][0] = c.g[S1][0];
    call_ptr(c, 0x003a_04f0, 0x001c_83cc)?;
    c.g[A0][0] = c.g[V0][0];
    c.g[A1][0] = Addr(at_937(c.g[S2][0], 4)).lw(c);
    measure_draw1_937(c, frame)
}

/// The kind-1 draw (0x3921f0) and its tail.
pub(crate) fn measure_draw1_937(c: &mut Cpu, frame: &Frame) -> Flow {
    c.cycles += 7;
    c.lwc1(12, at_937(c.g[A0][0], 0x38));
    c.g[A2][0] = c.g[S3][0];
    c.lwc1(13, at_937(c.g[A0][0], 0x3c));
    c.g[A3][0] = 0;
    call_ptr(c, 0x0039_21f0, 0x001c_843c)?;
    frame.restore(c, S0, 0x90);
    measure_l1_tail_937(c, frame)
}

/// Kind 2: a char string drawn by the text helper at 0x391fb0.
pub(crate) fn measure_case2_937(c: &mut Cpu, frame: &Frame) -> Flow {
    c.cycles += 5;
    c.g[RA][0] = sx(0x001c_83e0);
    c.g[A0][0] = c.g[S1][0];
    call_ptr(c, 0x003a_04f0, 0x001c_83e0)?;
    c.g[A0][0] = c.g[V0][0];
    c.g[A1][0] = Addr(at_937(c.g[S2][0], 4)).lw(c);
    measure_draw2_937(c, frame)
}

/// The kind-2 draw (0x391fb0) and its tail.
pub(crate) fn measure_draw2_937(c: &mut Cpu, frame: &Frame) -> Flow {
    c.cycles += 7;
    c.lwc1(12, at_937(c.g[A0][0], 0x38));
    c.g[A2][0] = c.g[S3][0];
    c.lwc1(13, at_937(c.g[A0][0], 0x3c));
    c.g[A3][0] = 0;
    call_ptr(c, 0x0039_1fb0, 0x001c_847c)?;
    frame.restore(c, S0, 0x90);
    measure_l1_tail_937(c, frame)
}

/// Kind 3: a localised string through the string table; a printf of the id
/// when the table has none.
pub(crate) fn measure_case3_937(c: &mut Cpu, frame: &Frame) -> Flow {
    c.cycles += 11;
    c.g[V0][0] = Addr((c.g[GP][0] as u32).wrapping_sub(0x848)).lw(c);
    c.g[A1][0] = Addr(at_937(c.g[S2][0], 4)).lw(c);
    c.g[A2][0] = Addr(at_937(c.g[V0][0], 0x8c)).lw(c);
    c.g[V1][0] = Addr(at_937(c.g[A2][0], 4)).lw(c);
    c.g[A0][0] = Addr(at_937(c.g[V1][0], 0x20)).lh(c);
    c.g[V0][0] = Addr(at_937(c.g[V1][0], 0x24)).lw(c);
    let target = c.g[V0][0] as u32;
    c.g[RA][0] = sx(0x001c_840c);
    c.g[A0][0] = sx((c.g[A2][0] as u32).wrapping_add(c.g[A0][0] as u32));
    call_ptr(c, target, 0x001c_840c)?;
    c.g[S0][0] = c.g[V0][0];
    if c.g[S0][0] == 0 {
        c.g[S0][0] = sx(sp(c).wrapping_add(0x10));
        return measure_sprintf_937(c, frame);
    }
    c.cycles += 4;
    c.g[RA][0] = sx(0x001c_8420);
    c.g[A0][0] = c.g[S1][0];
    call_ptr(c, 0x003a_04f0, 0x001c_8420)?;
    c.g[A0][0] = c.g[V0][0];
    c.g[A1][0] = c.g[S0][0];
    measure_draw1_937(c, frame)
}

/// The printf path of kind 3: format the id into the stack buffer at `S0`,
/// then draw it.
pub(crate) fn measure_sprintf_937(c: &mut Cpu, frame: &Frame) -> Flow {
    c.cycles += 9;
    c.g[A2][0] = Addr(at_937(c.g[S2][0], 4)).lw(c);
    c.g[A1][0] = 0x0046_0000;
    c.g[A0][0] = c.g[S0][0];
    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x60a8));
    call_ptr(c, 0x0041_7828, 0x001c_8458)?;
    c.g[A0][0] = c.g[S1][0];
    call_ptr(c, 0x003a_04f0, 0x001c_8460)?;
    c.g[A0][0] = c.g[V0][0];
    c.g[A1][0] = c.g[S0][0];
    measure_draw2_937(c, frame)
}

/// `cFEPopupConfirm_LayoutTitle(this, info)` (0x1c8678): sets the title text
/// from the info element, then lays it out and positions it when the popup
/// has a second line.
pub fn c_fe_popup_confirm_layout_title(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 8;
        let frame = Frame::open(c, 0x40);
        frame.save(c, S0, 0x30);
        frame.save(c, S1, 0x20);
        c.g[S0][0] = c.g[A0][0];
        frame.save_ra(c, 0x10);
        c.g[A3][0] = Addr(at_937(c.g[S0][0], 0x7c)).lw(c);
        if c.g[A3][0] == 0 {
            frame.restore(c, S0, 0x30);
            return layout_title_tail_937(c, &frame);
        }
        c.cycles += 3;
        c.g[V0][0] = Addr(at_937(c.g[A1][0], 0xc)).lw(c);
        c.g[S1][0] = sx(at_937(c.g[A1][0], 0xc));
        if c.g[V0][0] == 0 {
            // No info: the text gets an empty value (vt[9](text, 0)).
            c.cycles += 6;
            c.g[V0][0] = Addr(at_937(c.g[A3][0], 8)).lw(c);
            c.g[A1][0] = 0;
            c.g[A0][0] = Addr((c.g[V0][0] as u32).wrapping_add(0x48)).lh(c);
            c.g[V1][0] = Addr((c.g[V0][0] as u32).wrapping_add(0x4c)).lw(c);
            let target = c.g[V1][0] as u32;
            c.g[RA][0] = sx(0x001c_8740);
            c.g[A0][0] = sx(at_937(c.g[A3][0], 0).wrapping_add(c.g[A0][0] as u32));
            call_ptr(c, target, 0x001c_8740)?;
            c.cycles += 1;
            frame.restore(c, S0, 0x30);
            return layout_title_tail_937(c, &frame);
        }
        c.cycles += 26;
        c.g[A1][0] = c.g[A3][0];
        c.g[A2][0] = c.g[S1][0];
        call_ptr(c, 0x001c_8050, 0x001c_86b0)?;
        c.g[A2][0] = Addr(at_937(c.g[S0][0], 0x7c)).lw(c);
        c.g[A1][0] = 1;
        c.g[V0][0] = Addr(at_937(c.g[A2][0], 8)).lw(c);
        c.g[A0][0] = Addr((c.g[V0][0] as u32).wrapping_add(0x48)).lh(c);
        c.g[V1][0] = Addr((c.g[V0][0] as u32).wrapping_add(0x4c)).lw(c);
        let target = c.g[V1][0] as u32;
        c.g[A0][0] = sx(at_937(c.g[A2][0], 0).wrapping_add(c.g[A0][0] as u32));
        call_ptr(c, target, 0x001c_86cc)?;
        c.g[A1][0] = Addr(at_937(c.g[S0][0], 0x7c)).lw(c);
        c.g[A3][0] = c.g[SP][0];
        c.g[A2][0] = c.g[S1][0];
        c.g[A0][0] = c.g[S0][0];
        call_ptr(c, 0x001c_8320, 0x001c_86e0)?;
        c.g[A0][0] = c.g[S0][0];
        c.g[A1][0] = sx(at_937(c.g[S0][0], 0x260));
        c.g[A2][0] = c.g[SP][0];
        call_ptr(c, 0x001c_9b68, 0x001c_86f0)?;
        let s0 = at_937(c.g[S0][0], 0);
        c.lwc1(0, s0.wrapping_add(0x264));
        c.g[AT][0] = 0x40a0_0000;
        c.mtc1(1, 1);
        c.g[V0][0] = Addr(s0.wrapping_add(0x2cc)).lw(c);
        let v = fpr_937(c, 0) + fpr_937(c, 1);
        abi::set_fpr(c, 0, v);
        let is_zero = c.g[V0][0] == 0;
        c.swc1(0, s0.wrapping_add(0x264));
        if is_zero {
            c.cycles += 1;
            frame.restore(c, S0, 0x30);
            return layout_title_tail_937(c, &frame);
        }
        c.cycles += 7;
        c.g[A0][0] = c.g[S0][0];
        c.mtc1(0, 12);
        c.g[A1][0] = Addr(at_937(c.g[A0][0], 0x7c)).lw(c);
        c.g[RA][0] = sx(0x001c_8720);
        c.g[A2][0] = 0x11;
        call_ptr(c, 0x001c_8930, 0x001c_8720)?;
        frame.restore(c, S0, 0x30);
        layout_title_tail_937(c, &frame)
    })
}

/// Epilogue of `LayoutTitle`: `cycles += 4`, restore s1/ra, return.
pub(crate) fn layout_title_tail_937(c: &mut Cpu, frame: &Frame) -> Flow {
    c.cycles += 4;
    frame.restore(c, S1, 0x20);
    frame.restore_ra(c, 0x10);
    frame.close(c);
    Ok(())
}

/// `void cFEPopupConfirm_SetWidgetAlign(void *unused, cWidget *obj, uint8 state, float t)`
/// (0x1c8930; the peak3 fork calls it `cScreenPopup_changePivot`). The word at
/// `obj+0x14` holds the alignment in bits 13..18. When it already equals
/// `state` nothing changes. Otherwise the widget's size comes from its
/// vtable method 20, the new alignment is stored, and the x of the origin
/// (`obj+0x44`) moves by `t` (`size.x / 2` when `t` is zero): right for states
/// 17 and 18, left for 9 and 10. The origin and the alignment word go through
/// the stack frame, as the generated code copies them.
pub fn c_fe_popup_confirm_set_widget_align(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 12;
        let frame = Frame::open(c, 0x60);
        frame.save(c, S0, 0x40);
        frame.save(c, S1, 0x30);
        c.g[S0][0] = c.g[A1][0];
        frame.save_fpr(c, 20, 0x50);
        c.g[S1][0] = c.g[A2][0] & 0xff;
        frame.save_ra(c, 0x20);
        let obj = c.g[S0][0] as u32;
        c.g[V0][0] = Addr(obj.wrapping_add(0x14)).lw(c);
        c.g[V0][0] = sx((c.g[V0][0] as u32) >> 13);
        c.g[V0][0] &= 0x3f;
        // mov.s f20, f12
        c.f[20] = c.f[12];
        if c.g[V0][0] != c.g[S1][0] {
            set_widget_align_move(c, frame, obj)?;
        }
        c.cycles += 6;
        frame.restore(c, S0, 0x40);
        frame.restore(c, S1, 0x30);
        frame.restore_ra(c, 0x20);
        frame.restore_fpr(c, 20, 0x50);
        frame.close(c);
        Ok(())
    });
}

/// The changing branch of [`c_fe_popup_confirm_set_widget_align`]: calls the
/// widget's size method, stores the alignment word, scales `t` when it is
/// zero, moves the origin's x for the state, and copies the origin and the
/// z word back from the frame.
pub(crate) fn set_widget_align_move(c: &mut Cpu, frame: Frame, obj: u32) -> Flow {
    c.cycles += 23;
    let vt = Addr(obj.wrapping_add(8)).lw(c);
    c.g[V0][0] = vt;
    c.g[A1][0] = c.g[SP][0];
    c.g[A0][0] = Addr((vt as u32).wrapping_add(0xa0)).lh(c);
    c.g[V1][0] = Addr((vt as u32).wrapping_add(0xa4)).lw(c);
    let method = c.g[V1][0] as u32;
    c.g[A0][0] = sx(obj.wrapping_add(c.g[A0][0] as u32));
    // vtable method 20 (the widget's size into the frame at sp).
    call_ptr(c, method, 0x001c_8978)?;
    // Read the widget back from s0 after the call, as the generated code does.
    let obj = c.g[S0][0] as u32;

    // The alignment word: clear bits 13..18, insert the new state.
    c.g[A0][0] = Addr(obj.wrapping_add(0x14)).lw(c);
    c.g[V0][0] = 0xffff_ffff_fff8_0000 | 0x1fff;
    c.f[0] = 0; // mtc1 $zero, $f0
    c.g[V1][0] = c.g[S1][0] & 0x3f;
    c.g[A0][0] &= c.g[V0][0];
    c.g[V1][0] = sx((c.g[V1][0] as u32) << 13);
    c.c_eq_s(20, 0);
    c.g[A0][0] |= c.g[V1][0];

    // The origin (8 bytes at +0x44) and its z word, through the frame.
    c.ldl(V0, obj.wrapping_add(0x4b));
    c.ldr(V0, obj.wrapping_add(0x44));
    c.g[V1][0] = Addr(obj.wrapping_add(0x4c)).lw(c);
    let at_lo = frame.at(c, 0x17);
    c.sdl(V0, at_lo);
    let at_hi = frame.at(c, 0x10);
    c.sdr(V0, at_hi);
    let at_z = frame.at(c, 0x18);
    let z = c.g[V1][0];
    c.sw(at_z, z);

    // `t` is zero: use size.x / 2 (size.x is the first float of the frame).
    let word = c.g[A0][0];
    Addr(obj.wrapping_add(0x14)).sw(c, word);
    if c.fcc() {
        c.cycles += 4;
        let size_x = frame.at(c, 0);
        c.lwc1(1, size_x);
        c.g[AT][0] = 0x3f00_0000;
        c.mtc1(AT, 0);
        c.mul_s(20, 1, 0);
    }

    // Move the origin's x for the state (17/18 right, 9/10 left).
    c.cycles += 3;
    let state = c.g[S1][0] as i64;
    if state >= 9 {
        c.cycles += 2;
        let x_slot = frame.at(c, 0x10);
        c.lwc1(0, x_slot);
        let moved = if state < 11 {
            c.cycles += 1;
            c.sub_s(0, 0, 20);
            true
        } else {
            c.cycles += 3;
            if state < 19 {
                c.cycles += 2;
                if state >= 17 {
                    c.cycles += 2;
                    c.add_s(0, 0, 20);
                    true
                } else {
                    false
                }
            } else {
                false
            }
        };
        if moved {
            c.cycles += 1;
            c.swc1(0, x_slot);
        }
    }

    // Copy the origin and z back into the widget.
    c.cycles += 6;
    let lo = frame.at(c, 0x17);
    c.ldl(V0, lo);
    let hi = frame.at(c, 0x10);
    c.ldr(V0, hi);
    let z_at = frame.at(c, 0x18);
    c.g[V1][0] = Addr(z_at).lw(c);
    c.sdl(V0, obj.wrapping_add(0x4b));
    c.sdr(V0, obj.wrapping_add(0x44));
    let z_back = c.g[V1][0];
    Addr(obj.wrapping_add(0x4c)).sw(c, z_back);
    Ok(())
}










/// `cKeyboardPopup::AppendQuickMessage(this, key)` (0x1ce5e0): fills the
/// quick-message buffer on the stack with the option's text (or the default
/// quick-key message for the key), trims it to the room left after the
/// current text, appends it to `this+0x74`, and records the length in
/// `this+0x134` (clamped to `this+0x60 - 1`).
pub fn keyboard_popup_append_quick_message(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 22;
        let f = Frame::open(c, 0x90);
        f.save(c, 18, 0x60);
        f.save(c, 17, 0x70);
        c.g[S2][0] = c.g[A0][0];
        c.g[S1][0] = c.g[A1][0];
        f.save(c, 16, 0x80);
        f.save(c, 19, 0x50);
        f.save_ra(c, 0x40);
        let this = c.g[S2][0] as u32;
        c.g[RA][0] = sx(0x001c_e608);
        c.g[A0][0] = sx(this.wrapping_add(0x74));
        call_ptr(c, 0x0041_6810, 0x001c_e608)?;
        c.g[V1][0] = Addr(this.wrapping_add(0x60)).lw(c);
        c.g[RA][0] = sx(0x001c_e614);
        c.g[S3][0] = sx((c.g[V1][0] as u32).wrapping_sub(c.g[V0][0] as u32));
        call_ptr(c, 0x0014_dc80, 0x001c_e614)?;
        c.g[A0][0] = c.g[V0][0];
        c.g[RA][0] = sx(0x001c_e620);
        c.g[A1][0] = 4;
        call_ptr(c, 0x0014_dd58, 0x001c_e620)?;
        c.g[S0][0] = c.g[V0][0];
        c.g[A1][0] = c.g[S1][0];
        c.g[RA][0] = sx(0x001c_e630);
        c.g[A0][0] = c.g[S0][0];
        call_ptr(c, 0x0014_f6a8, 0x001c_e630)?;
        let buf = sp(c);
        if c.g[V0][0] != 0 {
            c.g[A1][0] = c.g[V0][0];
            // The option text: copy it into the buffer.
            c.cycles += 2;
            c.g[RA][0] = sx(0x001c_e690);
            c.g[A0][0] = c.g[SP][0];
            call_ptr(c, 0x0041_66f4, 0x001c_e690)?;
            c.cycles += 1;
            c.g[V0][0] = sx(buf.wrapping_add(c.g[S3][0] as u32));
        } else {
            // The default quick-key message of the key.
            c.cycles += 14;
            c.g[V0][0] = Addr((c.g[GP][0] as u32).wrapping_sub(0x848)).lw(c);
            c.g[A0][0] = c.g[S0][0];
            c.g[A1][0] = c.g[S1][0];
            c.g[S0][0] = Addr((c.g[V0][0] as u32).wrapping_add(0x8c)).lw(c);
            c.g[S1][0] = Addr((c.g[S0][0] as u32).wrapping_add(0x4)).lw(c);
            c.g[V0][0] = Addr((c.g[S1][0] as u32).wrapping_add(0x20)).lh(c);
            c.g[RA][0] = sx(0x001c_e658);
            c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[V0][0] as u32));
            call_ptr(c, 0x0014_f678, 0x001c_e658)?;
            c.g[V1][0] = Addr((c.g[S1][0] as u32).wrapping_add(0x24)).lw(c);
            c.g[A0][0] = c.g[S0][0];
            let target = c.g[V1][0] as u32;
            c.g[RA][0] = sx(0x001c_e668);
            c.g[A1][0] = c.g[V0][0];
            call_ptr(c, target, 0x001c_e668)?;
            c.g[A1][0] = c.g[V0][0];
            if c.g[V0][0] == 0 {
                c.cycles += 2;
                Addr(buf).sb(c, 0);
                c.cycles += 1;
                c.g[V0][0] = sx(buf.wrapping_add(c.g[S3][0] as u32));
            } else {
                c.cycles += 4;
                c.g[RA][0] = sx(0x001c_e678);
                c.g[A0][0] = c.g[SP][0];
                call_ptr(c, 0x003d_cb20, 0x001c_e678)?;
                c.g[V0][0] = sx(buf.wrapping_add(c.g[S3][0] as u32));
            }
        }
        // Trim: the room is the text's cursor, the text is cut at the room.
        c.cycles += 15;
        c.g[S0][0] = sx(this.wrapping_add(0x74));
        c.g[A0][0] = c.g[S0][0];
        c.g[A1][0] = c.g[SP][0];
        c.g[RA][0] = sx(0x001c_e6a8);
        Addr(c.g[V0][0] as u32).sb(c, 0);
        call_ptr(c, 0x0041_62d0, 0x001c_e6a8)?;
        c.g[RA][0] = sx(0x001c_e6b0);
        c.g[A0][0] = c.g[S0][0];
        call_ptr(c, 0x0041_6810, 0x001c_e6b0)?;
        c.g[A0][0] = c.g[V0][0];
        c.g[V1][0] = Addr(this.wrapping_add(0x60)).lw(c);
        c.g[V0][0] = sx((c.g[A0][0] as u32).wrapping_sub(1));
        c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_sub(1));
        let len_minus_1 = c.g[V0][0];
        Addr(this.wrapping_add(0x134)).sw(c, len_minus_1);
        c.g[V0][0] = ((c.g[V0][0] as i64) < (c.g[V1][0] as i64)) as u64;
        if c.g[V0][0] != 0 {
            let len = c.g[A0][0];
            Addr(this.wrapping_add(0x134)).sw(c, len);
        }
        c.cycles += 7;
        f.restore(c, 16, 0x80);
        f.restore(c, 17, 0x70);
        f.restore(c, 18, 0x60);
        f.restore(c, 19, 0x50);
        f.restore_ra(c, 0x40);
        f.close(c);
        Ok(())
    })
}









/// `void cFEPopupConfirm_CheckAndFixTextEntry(self, text, str)` (0x1ca6a0):
/// make a text entry fit its widget. Measures `str` and an ellipsis string with
/// the text object's font scale (font `+0x30/+0x34` times the text's scale at
/// `+0x50`, stored back at font `+0x38/+0x3c`); while the width left by the
/// ellipsis (`size.x - dots - 1.0`, `size` from the text vtable's `0xa0`
/// method) is smaller than the string, it cuts one character off a private
/// copy (`self+0x328` bytes + 4). If anything was cut, it appends the ellipsis
/// and sets the copy as the text, else it sets the original; then frees the copy.
pub fn oc971_check_and_fix_text_entry(c: &mut Cpu) {
    guest(c, |c| {
        'b_1ca838: {
            c.cycles += 80;
            c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0xc0));
            c.sq(16, (c.g[SP][0] as u32).wrapping_add(0xa0));
            c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x90));
            c.g[S0][0] = c.g[A0][0];
            c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x80));
            c.g[S1][0] = c.g[A1][0];
            c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x70));
            c.sq(20, (c.g[SP][0] as u32).wrapping_add(0x60));
            c.g[S3][0] = c.g[A2][0];
            c.sq(21, (c.g[SP][0] as u32).wrapping_add(0x50));
            c.sd((c.g[SP][0] as u32).wrapping_add(0x40), c.g[RA][0]);
            c.g[S5][0] = 0u64;
            c.swc1(20, (c.g[SP][0] as u32).wrapping_add(0xb0));
            c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
            c.ldl(2, (c.g[S1][0] as u32).wrapping_add(0x57));
            c.ldr(2, (c.g[S1][0] as u32).wrapping_add(0x50));
            c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x58));
            c.sdl(2, (c.g[SP][0] as u32).wrapping_add(0x7));
            c.sdr(2, c.g[SP][0] as u32);
            c.sw((c.g[SP][0] as u32).wrapping_add(0x8), c.g[A0][0]);
            c.g[A1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x10));
            c.g[A0][0] = c.lh((c.g[V1][0] as u32).wrapping_add(0xa0));
            c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0xa4));
            let t = c.g[V0][0] as u32;
            c.g[RA][0] = sx(0x001ca704);
            c.g[A0][0] = sx((c.g[S1][0] as u32).wrapping_add(c.g[A0][0] as u32));
            call_ptr(c, t, 0x001ca704)?;
            c.g[RA][0] = sx(0x001ca70c);
            c.g[A0][0] = c.g[S1][0];
            call_ptr(c, 0x003a04f0, 0x001ca70c)?;
            c.lwc1(2, c.g[SP][0] as u32);
            c.g[A1][0] = 0x460000;
            c.lwc1(3, (c.g[SP][0] as u32).wrapping_add(0x4));
            c.g[A2][0] = 0x100;
            c.lwc1(1, (c.g[V0][0] as u32).wrapping_add(0x30));
            c.g[A3][0] = 0u64;
            c.lwc1(0, (c.g[V0][0] as u32).wrapping_add(0x34));
            c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x61a0));
            c.mul_s(1, 1, 2);
            c.mul_s(0, 0, 3);
            c.swc1(1, (c.g[V0][0] as u32).wrapping_add(0x38));
            c.swc1(0, (c.g[V0][0] as u32).wrapping_add(0x3c));
            c.g[A0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x328));
            c.g[RA][0] = sx(0x001ca748);
            c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x4));
            call_ptr(c, 0x00317e30, 0x001ca748)?;
            c.g[S0][0] = c.g[V0][0];
            c.g[RA][0] = sx(0x001ca754);
            c.g[A0][0] = c.g[S3][0];
            call_ptr(c, 0x00416810, 0x001ca754)?;
            c.g[A1][0] = c.g[S3][0];
            c.g[A0][0] = c.g[S0][0];
            c.g[RA][0] = sx(0x001ca764);
            c.g[S2][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x1));
            call_ptr(c, 0x004166f4, 0x001ca764)?;
            c.g[V1][0] = 0x4a0000;
            c.g[A0][0] = c.g[S1][0];
            c.g[RA][0] = sx(0x001ca774);
            c.g[S4][0] = sx((c.g[V1][0] as u32).wrapping_add(0x1bd0));
            call_ptr(c, 0x003a04f0, 0x001ca774)?;
            c.g[A0][0] = c.g[V0][0];
            c.g[A2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x30));
            c.lwc1(12, (c.g[A0][0] as u32).wrapping_add(0x38));
            c.g[A1][0] = c.g[S4][0];
            c.lwc1(13, (c.g[A0][0] as u32).wrapping_add(0x3c));
            c.g[RA][0] = sx(0x001ca790);
            c.g[A3][0] = 0u64;
            call_ptr(c, 0x00391fb0, 0x001ca790)?;
            c.g[RA][0] = sx(0x001ca798);
            c.g[A0][0] = c.g[S1][0];
            call_ptr(c, 0x003a04f0, 0x001ca798)?;
            c.g[A0][0] = c.g[V0][0];
            c.g[A1][0] = c.g[S0][0];
            c.lwc1(12, (c.g[A0][0] as u32).wrapping_add(0x38));
            c.g[A2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x20));
            c.lwc1(13, (c.g[A0][0] as u32).wrapping_add(0x3c));
            c.g[RA][0] = sx(0x001ca7b4);
            c.g[A3][0] = 0u64;
            call_ptr(c, 0x00391fb0, 0x001ca7b4)?;
            c.lwc1(0, (c.g[SP][0] as u32).wrapping_add(0x10));
            c.lwc1(1, (c.g[SP][0] as u32).wrapping_add(0x38));
            c.g[AT][0] = 0x3f800000;
            c.mtc1(1, 3);
            c.sub_s(0, 0, 1);
            c.lwc1(2, (c.g[SP][0] as u32).wrapping_add(0x28));
            c.sub_s(0, 0, 3);
            c.c_lt_s(0, 2);
            let t = !c.fcc();
            c.g[V0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[S2][0] as u32));
            if t {
                break 'b_1ca838;
            } else {
                c.cycles += 2;
                c.mov_s(20, 3);
                c.g[S5][0] = 0x1;
                'l_1ca7e8: loop {
                    c.cycles += 20;
                    c.g[A0][0] = c.g[S1][0];
                    c.sb(c.g[V0][0] as u32, 0u64);
                    c.g[RA][0] = sx(0x001ca7f8);
                    c.g[S2][0] = sx((c.g[S2][0] as u32).wrapping_sub(0x1));
                    call_ptr(c, 0x003a04f0, 0x001ca7f8)?;
                    c.g[A0][0] = c.g[V0][0];
                    c.g[A1][0] = c.g[S0][0];
                    c.lwc1(12, (c.g[A0][0] as u32).wrapping_add(0x38));
                    c.g[A2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x20));
                    c.lwc1(13, (c.g[A0][0] as u32).wrapping_add(0x3c));
                    c.g[RA][0] = sx(0x001ca814);
                    c.g[A3][0] = 0u64;
                    call_ptr(c, 0x00391fb0, 0x001ca814)?;
                    c.lwc1(1, (c.g[SP][0] as u32).wrapping_add(0x10));
                    c.lwc1(0, (c.g[SP][0] as u32).wrapping_add(0x38));
                    c.lwc1(2, (c.g[SP][0] as u32).wrapping_add(0x28));
                    c.sub_s(1, 1, 0);
                    c.sub_s(1, 1, 20);
                    c.c_lt_s(1, 2);
                    let t = c.fcc();
                    c.g[V0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[S2][0] as u32));
                    if t {
                        if event_due(c) {
                            deliver_event_here(c, 0x001ca7e8);
                        }
                        continue 'l_1ca7e8;
                    } else {
                        break 'b_1ca838;
                    }
                }
            }
        }
        'b_1ca868: {
            'b_1ca85c: {
                c.cycles += 2;
                let t = c.g[S5][0] == 0u64;
                c.g[A1][0] = c.g[S4][0];
                if t {
                    break 'b_1ca85c;
                } else {
                    c.cycles += 7;
                    c.g[RA][0] = sx(0x001ca848);
                    c.g[A0][0] = c.g[S0][0];
                    call_ptr(c, 0x004162d0, 0x001ca848)?;
                    c.g[A0][0] = c.g[S1][0];
                    c.g[RA][0] = sx(0x001ca854);
                    c.g[A1][0] = c.g[S0][0];
                    call_ptr(c, 0x003a0c50, 0x001ca854)?;
                    let t = true;

                    if t {
                        break 'b_1ca868;
                    } else {
                        break 'b_1ca85c;
                    }
                }
            }
            c.cycles += 3;
            c.g[A0][0] = c.g[S1][0];
            c.g[RA][0] = sx(0x001ca868);
            c.g[A1][0] = c.g[S3][0];
            call_ptr(c, 0x003a0c50, 0x001ca868)?;
            break 'b_1ca868;
        }
        'b_1ca87c: {
            c.cycles += 2;
            if c.g[S0][0] == 0u64 {
                c.lq(16, (c.g[SP][0] as u32).wrapping_add(0xa0));
                break 'b_1ca87c;
            } else {
                c.cycles += 3;
                c.g[RA][0] = sx(0x001ca878);
                c.g[A0][0] = c.g[S0][0];
                call_ptr(c, 0x00317e98, 0x001ca878)?;
                c.lq(16, (c.g[SP][0] as u32).wrapping_add(0xa0));
                break 'b_1ca87c;
            }
        }
        c.cycles += 9;
        c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x90));
        c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x80));
        c.lq(19, (c.g[SP][0] as u32).wrapping_add(0x70));
        c.lq(20, (c.g[SP][0] as u32).wrapping_add(0x60));
        c.lq(21, (c.g[SP][0] as u32).wrapping_add(0x50));
        c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x40));
        c.lwc1(20, (c.g[SP][0] as u32).wrapping_add(0xb0));
        let t = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0xc0));
        c.pc = t;
        return Ok(());
    });
}

/// `void cFEPopupConfirm::MeasureDescBox(cFEPopupConfirm* self, int* item, float* size, int which)`
/// (0x001c8ef0): measure the text of a popup description item (`item[0]`
/// kind: 1 wide string, 2 narrow string, 3 string-table id, 0 nothing) into
/// `size` (x, y) with `GetTextBoxSize[W]`, then add the extra line height
/// (`f12`) to `size.y`. `which != 0` measures the box at `self+0x74`,
/// else the one at `self+0x78`; a missing box leaves `size` untouched.
pub fn measure_desc_box(c: &mut Cpu) {
    guest(c, |c| {
        'b_1c8f2c: {
            'b_1c8f28: {
                c.cycles += 12;
                c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0xa0));
                c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x80));
                c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x60));
                c.g[S0][0] = c.g[A1][0];
                c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x50));
                c.g[S2][0] = c.g[A0][0];
                c.swc1(20, (c.g[SP][0] as u32).wrapping_add(0x90));
                c.g[S3][0] = c.g[A2][0];
                c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x70));
                c.mov_s(20, 12);
                let t = c.g[A3][0] == 0u64;
                c.sd((c.g[SP][0] as u32).wrapping_add(0x40), c.g[RA][0]);
                if t {
                    break 'b_1c8f28;
                } else {
                    c.cycles += 2;
                    let t = true;
                    c.g[S1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x74));
                    if t {
                        break 'b_1c8f2c;
                    } else {
                        break 'b_1c8f28;
                    }
                }
            }
            c.cycles += 1;
            c.g[S1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x78));
            break 'b_1c8f2c;
        }
        'b_1c901c: {
            'b_1c9018: {
                c.cycles += 2;
                let t = c.g[S1][0] == 0u64;
                c.g[V0][0] = 0x1;
                if t {
                    break 'b_1c9018;
                } else {
                    'b_1c9010: {
                        'b_1c8fa8: {
                            'b_1c8f8c: {
                                c.cycles += 3;
                                c.g[V1][0] = c.lw(c.g[S0][0] as u32);
                                let t = c.g[V1][0] == c.g[V0][0];
                                c.g[V0][0] = ((c.g[V1][0] as i64) < 2i64) as u64;
                                if t {
                                    break 'b_1c8f8c;
                                } else {
                                    'b_1c8f58: {
                                        c.cycles += 2;
                                        if c.g[V0][0] == 0u64 {
                                            c.g[V0][0] = 0x2;
                                            break 'b_1c8f58;
                                        } else {
                                            c.cycles += 2;
                                            let t = c.g[V1][0] == 0u64;
                                            c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x80));
                                            if t {
                                                break 'b_1c901c;
                                            } else {
                                                c.cycles += 2;
                                                let t = true;
                                                c.lwc1(0, (c.g[S3][0] as u32).wrapping_add(0x4));
                                                if t {
                                                    break 'b_1c9010;
                                                } else {
                                                    break 'b_1c8f58;
                                                }
                                            }
                                        }
                                    }
                                    'b_1c8f70: {
                                        c.cycles += 2;
                                        let t = c.g[V1][0] == c.g[V0][0];
                                        c.g[V0][0] = 0x3;
                                        if t {
                                            break 'b_1c8f70;
                                        } else {
                                            c.cycles += 2;
                                            let t = c.g[V1][0] == c.g[V0][0];
                                            c.g[V0][0] =
                                                c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                                            if t {
                                                break 'b_1c8fa8;
                                            } else {
                                                c.cycles += 2;
                                                let t = true;
                                                c.lwc1(0, (c.g[S3][0] as u32).wrapping_add(0x4));
                                                if t {
                                                    break 'b_1c9010;
                                                } else {
                                                    break 'b_1c8f70;
                                                }
                                            }
                                        }
                                    }
                                    c.cycles += 7;
                                    c.g[A2][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x4));
                                    c.g[A0][0] = c.g[S2][0];
                                    c.g[A1][0] = c.g[S1][0];
                                    c.g[RA][0] = sx(0x001c8f84);
                                    c.g[A3][0] = c.g[S3][0];
                                    Callee {
                                        addr: 0x001c9210,
                                        f: ee::s03::cFEPopupConfirm_GetTextBoxSize,
                                    }
                                    .call(c, 0x001c8f84)?;
                                    let t = true;
                                    c.lwc1(0, (c.g[S3][0] as u32).wrapping_add(0x4));
                                    if t {
                                        break 'b_1c9010;
                                    } else {
                                        break 'b_1c8f8c;
                                    }
                                }
                            }
                            c.cycles += 7;
                            c.g[A2][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x4));
                            c.g[A0][0] = c.g[S2][0];
                            c.g[A1][0] = c.g[S1][0];
                            c.g[RA][0] = sx(0x001c8fa0);
                            c.g[A3][0] = c.g[S3][0];
                            Callee {
                                addr: 0x001c9038,
                                f: ee::s03::cFEPopupConfirm_GetTextBoxSizeW,
                            }
                            .call(c, 0x001c8fa0)?;
                            let t = true;
                            c.lwc1(0, (c.g[S3][0] as u32).wrapping_add(0x4));
                            if t {
                                break 'b_1c9010;
                            } else {
                                break 'b_1c8fa8;
                            }
                        }
                        'b_1c8ffc: {
                            c.cycles += 9;
                            c.g[A1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x4));
                            c.g[A2][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x8c));
                            c.g[V1][0] = c.lw((c.g[A2][0] as u32).wrapping_add(0x4));
                            c.g[A0][0] = c.lh((c.g[V1][0] as u32).wrapping_add(0x20));
                            c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x24));
                            let t = c.g[V0][0] as u32;
                            c.g[RA][0] = sx(0x001c8fc4);
                            c.g[A0][0] = sx((c.g[A2][0] as u32).wrapping_add(c.g[A0][0] as u32));
                            call_ptr(c, t, 0x001c8fc4)?;
                            let t = c.g[V0][0] != 0u64;
                            c.g[A0][0] = c.g[S2][0];
                            if t {
                                break 'b_1c8ffc;
                            } else {
                                c.cycles += 12;
                                c.g[A2][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x4));
                                c.g[A1][0] = 0x460000;
                                c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x60a8));
                                c.g[RA][0] = sx(0x001c8fe0);
                                c.g[A0][0] = c.g[SP][0];
                                call_ptr(c, 0x00417828, 0x001c8fe0)?;
                                c.g[A0][0] = c.g[S2][0];
                                c.g[A1][0] = c.g[S1][0];
                                c.g[A3][0] = c.g[S3][0];
                                c.g[RA][0] = sx(0x001c8ff4);
                                c.g[A2][0] = c.g[SP][0];
                                Callee {
                                    addr: 0x001c9210,
                                    f: ee::s03::cFEPopupConfirm_GetTextBoxSize,
                                }
                                .call(c, 0x001c8ff4)?;
                                let t = true;
                                c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x80));
                                if t {
                                    break 'b_1c901c;
                                } else {
                                    break 'b_1c8ffc;
                                }
                            }
                        }
                        c.cycles += 5;
                        c.g[A1][0] = c.g[S1][0];
                        c.g[A2][0] = c.g[V0][0];
                        c.g[RA][0] = sx(0x001c900c);
                        c.g[A3][0] = c.g[S3][0];
                        Callee {
                            addr: 0x001c9038,
                            f: ee::s03::cFEPopupConfirm_GetTextBoxSizeW,
                        }
                        .call(c, 0x001c900c)?;
                        c.lwc1(0, (c.g[S3][0] as u32).wrapping_add(0x4));
                        break 'b_1c9010;
                    }
                    c.cycles += 2;
                    c.add_s(0, 0, 20);
                    c.swc1(0, (c.g[S3][0] as u32).wrapping_add(0x4));
                    break 'b_1c9018;
                }
            }
            c.cycles += 1;
            c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x80));
            break 'b_1c901c;
        }
        c.cycles += 7;
        c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x70));
        c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x60));
        c.lq(19, (c.g[SP][0] as u32).wrapping_add(0x50));
        c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x40));
        c.lwc1(20, (c.g[SP][0] as u32).wrapping_add(0x90));
        let t = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0xa0));
        c.pc = t;
        return Ok(());
    });
}

/// `void cFEPopupConfirm::GetDescLineWrapSize(cFEPopupConfirm* self, int* msg, float* out)`
/// (0x001c93b0): width where the first line of a description message wraps
/// in the text box at `self+0x74`; dispatches on `msg[0]` (1 wide, 2 narrow,
/// 3 string-table id with a `sprintf` fallback) to `GetMessageLineWrapSize[W]`.
pub fn get_desc_line_wrap_size(c: &mut Cpu) {
    guest(c, |c| {
        'b_1c9498: {
            'b_1c9494: {
                c.cycles += 10;
                c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x80));
                c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x70));
                c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x60));
                c.g[S0][0] = c.g[A1][0];
                c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x50));
                c.g[S1][0] = c.g[A0][0];
                c.sd((c.g[SP][0] as u32).wrapping_add(0x40), c.g[RA][0]);
                c.g[A1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x74));
                let t = c.g[A1][0] == 0u64;
                c.g[S2][0] = c.g[A2][0];
                if t {
                    break 'b_1c9494;
                } else {
                    'b_1c946c: {
                        'b_1c945c: {
                            'b_1c9430: {
                                'b_1c9424: {
                                    c.cycles += 4;
                                    c.g[V1][0] = c.lw(c.g[S0][0] as u32);
                                    c.g[V0][0] = 0x1;
                                    let t = c.g[V1][0] == c.g[V0][0];
                                    c.g[V0][0] = ((c.g[V1][0] as i64) < 2i64) as u64;
                                    if t {
                                        break 'b_1c9424;
                                    } else {
                                        c.cycles += 2;
                                        if c.g[V0][0] != 0u64 {
                                            c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x70));
                                            break 'b_1c9498;
                                        } else {
                                            'b_1c940c: {
                                                c.cycles += 3;
                                                c.g[V0][0] = 0x2;
                                                let t = c.g[V1][0] == c.g[V0][0];
                                                c.g[V0][0] = 0x3;
                                                if t {
                                                    break 'b_1c940c;
                                                } else {
                                                    c.cycles += 2;
                                                    let t = c.g[V1][0] == c.g[V0][0];
                                                    c.g[V0][0] =
                                                        c.lw(
                                                            (c.g[GP][0] as u32).wrapping_sub(0x848)
                                                        );
                                                    if t {
                                                        break 'b_1c9430;
                                                    } else {
                                                        c.cycles += 2;
                                                        let t = true;
                                                        c.lq(
                                                            16,
                                                            (c.g[SP][0] as u32).wrapping_add(0x70),
                                                        );
                                                        if t {
                                                            break 'b_1c9498;
                                                        } else {
                                                            break 'b_1c940c;
                                                        }
                                                    }
                                                }
                                            }
                                            c.cycles += 6;
                                            c.g[A2][0] =
                                                c.lw((c.g[S0][0] as u32).wrapping_add(0x4));
                                            c.g[A0][0] = c.g[S1][0];
                                            c.g[RA][0] = sx(0x001c941c);
                                            c.g[A3][0] = c.g[S2][0];
                                            Callee {
                                                addr: 0x001c9648,
                                                f: ee::s03::cFEPopupConfirm_GetMessageLineWrapSize,
                                            }
                                            .call(c, 0x001c941c)?;
                                            let t = true;
                                            c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x70));
                                            if t {
                                                break 'b_1c9498;
                                            } else {
                                                break 'b_1c9424;
                                            }
                                        }
                                    }
                                }
                                c.cycles += 3;
                                c.g[A2][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x4));
                                let t = true;
                                c.g[A0][0] = c.g[S1][0];
                                if t {
                                    break 'b_1c945c;
                                } else {
                                    break 'b_1c9430;
                                }
                            }
                            c.cycles += 9;
                            c.g[A1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x4));
                            c.g[A2][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x8c));
                            c.g[V1][0] = c.lw((c.g[A2][0] as u32).wrapping_add(0x4));
                            c.g[A0][0] = c.lh((c.g[V1][0] as u32).wrapping_add(0x20));
                            c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x24));
                            let t = c.g[V0][0] as u32;
                            c.g[RA][0] = sx(0x001c944c);
                            c.g[A0][0] = sx((c.g[A2][0] as u32).wrapping_add(c.g[A0][0] as u32));
                            call_ptr(c, t, 0x001c944c)?;
                            let t = c.g[V0][0] == 0u64;
                            c.g[A0][0] = c.g[S1][0];
                            if t {
                                break 'b_1c946c;
                            } else {
                                c.cycles += 2;
                                c.g[A2][0] = c.g[V0][0];
                                c.g[A1][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x74));
                                break 'b_1c945c;
                            }
                        }
                        c.cycles += 4;
                        c.g[RA][0] = sx(0x001c9464);
                        c.g[A3][0] = c.g[S2][0];
                        Callee {
                            addr: 0x001c94b0,
                            f: ee::s03::cFEPopupConfirm_GetMessageLineWrapSizeW,
                        }
                        .call(c, 0x001c9464)?;
                        let t = true;
                        c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x70));
                        if t {
                            break 'b_1c9498;
                        } else {
                            break 'b_1c946c;
                        }
                    }
                    c.cycles += 10;
                    c.g[A2][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x4));
                    c.g[A1][0] = 0x460000;
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x60a8));
                    c.g[RA][0] = sx(0x001c9480);
                    c.g[A0][0] = c.g[SP][0];
                    call_ptr(c, 0x00417828, 0x001c9480)?;
                    c.g[A0][0] = c.g[S1][0];
                    c.g[A3][0] = c.g[S2][0];
                    c.g[A1][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x74));
                    c.g[RA][0] = sx(0x001c9494);
                    c.g[A2][0] = c.g[SP][0];
                    Callee {
                        addr: 0x001c9648,
                        f: ee::s03::cFEPopupConfirm_GetMessageLineWrapSize,
                    }
                    .call(c, 0x001c9494)?;
                    break 'b_1c9494;
                }
            }
            c.cycles += 1;
            c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x70));
            break 'b_1c9498;
        }
        c.cycles += 5;
        c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x60));
        c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x50));
        c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x40));
        let t = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x80));
        c.pc = t;
        return Ok(());
    });
}

/// `void cFEPopupConfirm::GetMessageLineWrapSizeW(self, text, ushort* str, float* out)`
/// (0x001c94b0): width at which the wide string `str` overflows the width of
/// the text box `text` (summing glyph widths times the box scale), or its total
/// width when it fits; a double `D_004A1C38` char resets the run.
pub fn get_message_line_wrap_size_w(c: &mut Cpu) {
    guest(c, |c| {
        'b_1c961c: {
            c.cycles += 22;
            c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0xc0));
            c.sq(16, (c.g[SP][0] as u32).wrapping_add(0xa0));
            c.sq(21, (c.g[SP][0] as u32).wrapping_add(0x50));
            c.g[S0][0] = c.g[A1][0];
            c.sq(22, (c.g[SP][0] as u32).wrapping_add(0x40));
            c.g[A0][0] = c.g[S0][0];
            c.sq(23, (c.g[SP][0] as u32).wrapping_add(0x30));
            c.g[S6][0] = c.g[A3][0];
            c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x90));
            c.g[S7][0] = c.g[A2][0];
            c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x80));
            c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x70));
            c.sq(20, (c.g[SP][0] as u32).wrapping_add(0x60));
            c.sd((c.g[SP][0] as u32).wrapping_add(0x20), c.g[RA][0]);
            c.swc1(20, (c.g[SP][0] as u32).wrapping_add(0xb0));
            c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x14));
            c.g[V0][0] = c.g[V0][0] | 0x80;
            c.g[RA][0] = sx(0x001c94fc);
            c.sw((c.g[S0][0] as u32).wrapping_add(0x14), c.g[V0][0]);
            call_ptr(c, 0x003a04f0, 0x001c94fc)?;
            c.g[S5][0] = c.g[V0][0];
            if c.g[S5][0] == 0u64 {
                c.lq(16, (c.g[SP][0] as u32).wrapping_add(0xa0));
                break 'b_1c961c;
            } else {
                'b_1c9600: {
                    c.cycles += 31;
                    c.g[A0][0] = c.g[S7][0];
                    c.g[RA][0] = sx(0x001c9514);
                    c.g[S1][0] = 0u64;
                    call_ptr(c, 0x003dbca0, 0x001c9514)?;
                    c.mtc1(0, 20);
                    c.g[S3][0] = c.g[V0][0];
                    c.g[A1][0] = 0x460000;
                    c.g[A0][0] = sx((c.g[S3][0] as u32).wrapping_add(0x1));
                    c.g[A2][0] = 0x100;
                    c.g[A3][0] = 0u64;
                    c.g[A0][0] = sx((c.g[A0][0] as u32) << 1);
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x60e8));
                    c.g[RA][0] = sx(0x001c953c);
                    c.g[S4][0] = 0u64;
                    call_ptr(c, 0x00317e30, 0x001c953c)?;
                    c.g[S2][0] = c.g[V0][0];
                    c.g[A1][0] = c.g[S7][0];
                    c.g[RA][0] = sx(0x001c954c);
                    c.g[A0][0] = c.g[S2][0];
                    call_ptr(c, 0x003dbe20, 0x001c954c)?;
                    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x8));
                    c.g[A1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x10));
                    c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0xa0));
                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0xa4));
                    let t = c.g[V1][0] as u32;
                    c.g[RA][0] = sx(0x001c9564);
                    c.g[A0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    call_ptr(c, t, 0x001c9564)?;
                    c.ldl(2, (c.g[S0][0] as u32).wrapping_add(0x57));
                    c.ldr(2, (c.g[S0][0] as u32).wrapping_add(0x50));
                    c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x58));
                    c.sdl(2, (c.g[SP][0] as u32).wrapping_add(0x7));
                    c.sdr(2, c.g[SP][0] as u32);
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x8), c.g[V1][0]);
                    let t = (c.g[S3][0] as i64) <= 0;

                    if t {
                        break 'b_1c9600;
                    } else {
                        c.cycles += 3;
                        c.g[S0][0] = c.g[S2][0];
                        c.g[V1][0] = c.lhu(c.g[S2][0] as u32);
                        'l_1c9590: loop {
                            'b_1c95f4: {
                                'b_1c95b8: {
                                    c.cycles += 3;
                                    c.g[V0][0] = c.lb((c.g[GP][0] as u32).wrapping_sub(0x14b8));
                                    if c.g[V1][0] != c.g[V0][0] {
                                        c.g[A1][0] = c.lhu(c.g[S0][0] as u32);
                                        break 'b_1c95b8;
                                    } else {
                                        c.cycles += 3;
                                        c.g[V0][0] = c.lhu((c.g[S0][0] as u32).wrapping_add(0x2));
                                        if c.g[V0][0] != c.g[V1][0] {
                                            c.g[A1][0] = c.lhu(c.g[S0][0] as u32);
                                            break 'b_1c95b8;
                                        } else {
                                            c.cycles += 4;
                                            c.mtc1(0, 20);
                                            c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x4));
                                            let t = true;
                                            c.g[S1][0] = sx((c.g[S1][0] as u32).wrapping_add(0x2));
                                            if t {
                                                break 'b_1c95f4;
                                            } else {
                                                break 'b_1c95b8;
                                            }
                                        }
                                    }
                                }
                                'b_1c95f0: {
                                    c.cycles += 10;
                                    c.g[RA][0] = sx(0x001c95c0);
                                    c.g[A0][0] = c.g[S5][0];
                                    call_ptr(c, 0x00392c60, 0x001c95c0)?;
                                    c.lwc1(1, c.g[SP][0] as u32);
                                    c.lwc1(2, (c.g[SP][0] as u32).wrapping_add(0x10));
                                    c.mul_s(0, 0, 1);
                                    c.add_s(20, 20, 0);
                                    c.c_lt_s(2, 20);
                                    if !c.fcc() {
                                        c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x2));
                                        break 'b_1c95f0;
                                    } else {
                                        c.cycles += 4;
                                        c.sub_s(0, 20, 0);
                                        c.g[S4][0] = 0x1;
                                        let t = true;
                                        c.swc1(0, c.g[S6][0] as u32);
                                        if t {
                                            break 'b_1c9600;
                                        } else {
                                            break 'b_1c95f0;
                                        }
                                    }
                                }
                                c.cycles += 1;
                                c.g[S1][0] = sx((c.g[S1][0] as u32).wrapping_add(0x1));
                                break 'b_1c95f4;
                            }
                            c.cycles += 3;
                            c.g[V0][0] = ((c.g[S1][0] as i64) < (c.g[S3][0] as i64)) as u64;
                            if c.g[V0][0] != 0u64 {
                                c.g[V1][0] = c.lhu(c.g[S0][0] as u32);
                                if event_due(c) {
                                    deliver_event_here(c, 0x001c9590);
                                }
                                continue 'l_1c9590;
                            } else {
                                break 'b_1c9600;
                            }
                        }
                    }
                }
                'b_1c9608: {
                    c.cycles += 2;
                    if c.g[S4][0] == 0u64 {
                        c.swc1(20, c.g[S6][0] as u32);
                        break 'b_1c9608;
                    } else {
                        break 'b_1c9608;
                    }
                }
                c.cycles += 2;
                let t = c.g[S2][0] == 0u64;
                c.lq(16, (c.g[SP][0] as u32).wrapping_add(0xa0));
                if t {
                    break 'b_1c961c;
                } else {
                    c.cycles += 3;
                    c.g[RA][0] = sx(0x001c9618);
                    c.g[A0][0] = c.g[S2][0];
                    call_ptr(c, 0x00317e98, 0x001c9618)?;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0xa0));
                    break 'b_1c961c;
                }
            }
        }
        c.cycles += 11;
        c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x90));
        c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x80));
        c.lq(19, (c.g[SP][0] as u32).wrapping_add(0x70));
        c.lq(20, (c.g[SP][0] as u32).wrapping_add(0x60));
        c.lq(21, (c.g[SP][0] as u32).wrapping_add(0x50));
        c.lq(22, (c.g[SP][0] as u32).wrapping_add(0x40));
        c.lq(23, (c.g[SP][0] as u32).wrapping_add(0x30));
        c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x20));
        c.lwc1(20, (c.g[SP][0] as u32).wrapping_add(0xb0));
        let t = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0xc0));
        c.pc = t;
        return Ok(());
    });
}

/// `void cFEPopupConfirm::GetMessageLineWrapSize(self, text, char* str, float* out)`
/// (0x001c9648): narrow-string twin of `GetMessageLineWrapSizeW` (a double backslash
/// and a carriage return reset the run).
pub fn get_message_line_wrap_size(c: &mut Cpu) {
    guest(c, |c| {
        'b_1c97b8: {
            c.cycles += 21;
            c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0xb0));
            c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x90));
            c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x70));
            c.g[S0][0] = c.g[A1][0];
            c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x60));
            c.g[A0][0] = c.g[S0][0];
            c.sq(20, (c.g[SP][0] as u32).wrapping_add(0x50));
            c.g[S3][0] = c.g[A2][0];
            c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x80));
            c.g[S4][0] = c.g[A3][0];
            c.sq(21, (c.g[SP][0] as u32).wrapping_add(0x40));
            c.sq(22, (c.g[SP][0] as u32).wrapping_add(0x30));
            c.sd((c.g[SP][0] as u32).wrapping_add(0x20), c.g[RA][0]);
            c.swc1(20, (c.g[SP][0] as u32).wrapping_add(0xa0));
            c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x14));
            c.g[V0][0] = c.g[V0][0] | 0x80;
            c.g[RA][0] = sx(0x001c9690);
            c.sw((c.g[S0][0] as u32).wrapping_add(0x14), c.g[V0][0]);
            call_ptr(c, 0x003a04f0, 0x001c9690)?;
            c.g[S2][0] = c.g[V0][0];
            if c.g[S2][0] == 0u64 {
                c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x90));
                break 'b_1c97b8;
            } else {
                'b_1c979c: {
                    c.cycles += 29;
                    c.mtc1(0, 20);
                    c.g[RA][0] = sx(0x001c96a8);
                    c.g[A0][0] = c.g[S3][0];
                    call_ptr(c, 0x00416810, 0x001c96a8)?;
                    c.g[S5][0] = 0u64;
                    c.g[A1][0] = 0x460000;
                    c.g[A2][0] = 0x100;
                    c.g[A3][0] = 0u64;
                    c.g[A0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x1));
                    c.g[RA][0] = sx(0x001c96c4);
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x60f8));
                    call_ptr(c, 0x00317e30, 0x001c96c4)?;
                    c.g[S1][0] = c.g[V0][0];
                    c.g[A1][0] = c.g[S3][0];
                    c.g[RA][0] = sx(0x001c96d4);
                    c.g[A0][0] = c.g[S1][0];
                    call_ptr(c, 0x004166f4, 0x001c96d4)?;
                    c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x8));
                    c.g[A1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x10));
                    c.g[A0][0] = c.lh((c.g[V1][0] as u32).wrapping_add(0xa0));
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0xa4));
                    let t = c.g[V0][0] as u32;
                    c.g[RA][0] = sx(0x001c96ec);
                    c.g[A0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    call_ptr(c, t, 0x001c96ec)?;
                    c.g[V1][0] = c.lb(c.g[S1][0] as u32);
                    c.ldl(2, (c.g[S0][0] as u32).wrapping_add(0x57));
                    c.ldr(2, (c.g[S0][0] as u32).wrapping_add(0x50));
                    c.g[A0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x58));
                    c.sdl(2, (c.g[SP][0] as u32).wrapping_add(0x7));
                    c.sdr(2, c.g[SP][0] as u32);
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x8), c.g[A0][0]);
                    let t = c.g[V1][0] == 0u64;

                    if t {
                        break 'b_1c979c;
                    } else {
                        c.cycles += 6;
                        c.g[S6][0] = 0x5c;
                        c.g[S3][0] = 0xd;
                        c.g[S0][0] = c.g[S1][0];
                        c.g[V0][0] = c.lb(c.g[S1][0] as u32);
                        c.g[A0][0] = c.g[S0][0];
                        'l_1c9728: loop {
                            'b_1c9790: {
                                'b_1c9744: {
                                    c.cycles += 2;
                                    let t = c.g[V0][0] != c.g[S6][0];
                                    c.g[V1][0] = c.lb((c.g[S0][0] as u32).wrapping_add(0x1));
                                    if t {
                                        break 'b_1c9744;
                                    } else {
                                        c.cycles += 2;
                                        let t = c.g[V1][0] != c.g[V0][0];

                                        if t {
                                            break 'b_1c9744;
                                        } else {
                                            c.cycles += 3;
                                            c.mtc1(0, 20);
                                            let t = true;
                                            c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x2));
                                            if t {
                                                break 'b_1c9790;
                                            } else {
                                                break 'b_1c9744;
                                            }
                                        }
                                    }
                                }
                                'b_1c9758: {
                                    c.cycles += 2;
                                    if c.g[V0][0] != c.g[S3][0] {
                                        c.g[A1][0] = c.lb(c.g[A0][0] as u32);
                                        break 'b_1c9758;
                                    } else {
                                        c.cycles += 3;
                                        c.mtc1(0, 20);
                                        let t = true;
                                        c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x1));
                                        if t {
                                            break 'b_1c9790;
                                        } else {
                                            break 'b_1c9758;
                                        }
                                    }
                                }
                                c.cycles += 10;
                                c.g[RA][0] = sx(0x001c9760);
                                c.g[A0][0] = c.g[S2][0];
                                call_ptr(c, 0x00392ba8, 0x001c9760)?;
                                c.lwc1(1, c.g[SP][0] as u32);
                                c.lwc1(2, (c.g[SP][0] as u32).wrapping_add(0x10));
                                c.mul_s(0, 0, 1);
                                c.add_s(20, 20, 0);
                                c.c_lt_s(2, 20);
                                if !c.fcc() {
                                    c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x1));
                                    break 'b_1c9790;
                                } else {
                                    c.cycles += 4;
                                    c.sub_s(0, 20, 0);
                                    c.g[S5][0] = 0x1;
                                    let t = true;
                                    c.swc1(0, c.g[S4][0] as u32);
                                    if t {
                                        break 'b_1c979c;
                                    } else {
                                        break 'b_1c9790;
                                    }
                                }
                            }
                            c.cycles += 3;
                            c.g[V0][0] = c.lb(c.g[S0][0] as u32);
                            let t = c.g[V0][0] != 0u64;
                            c.g[A0][0] = c.g[S0][0];
                            if t {
                                if event_due(c) {
                                    deliver_event_here(c, 0x001c9728);
                                }
                                continue 'l_1c9728;
                            } else {
                                break 'b_1c979c;
                            }
                        }
                    }
                }
                'b_1c97a4: {
                    c.cycles += 2;
                    if c.g[S5][0] == 0u64 {
                        c.swc1(20, c.g[S4][0] as u32);
                        break 'b_1c97a4;
                    } else {
                        break 'b_1c97a4;
                    }
                }
                c.cycles += 2;
                let t = c.g[S1][0] == 0u64;
                c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x90));
                if t {
                    break 'b_1c97b8;
                } else {
                    c.cycles += 3;
                    c.g[RA][0] = sx(0x001c97b4);
                    c.g[A0][0] = c.g[S1][0];
                    call_ptr(c, 0x00317e98, 0x001c97b4)?;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x90));
                    break 'b_1c97b8;
                }
            }
        }
        c.cycles += 10;
        c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x80));
        c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x70));
        c.lq(19, (c.g[SP][0] as u32).wrapping_add(0x60));
        c.lq(20, (c.g[SP][0] as u32).wrapping_add(0x50));
        c.lq(21, (c.g[SP][0] as u32).wrapping_add(0x40));
        c.lq(22, (c.g[SP][0] as u32).wrapping_add(0x30));
        c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x20));
        c.lwc1(20, (c.g[SP][0] as u32).wrapping_add(0xa0));
        let t = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0xb0));
        c.pc = t;
        return Ok(());
    });
}

/// `void cFEPopupConfirm::SetWrappedText(self, int* info, float* out, int which, float extra)`
/// (0x001c97e0): set the text of the box at `self+0x74` (`which != 0`) or
/// `self+0x78` from an item (`info[0]` 0 desc, 1 wide, 2 narrow, 3 table id):
/// word wrap / measure it, and add `extra` to `out[1]` unless the narrow
/// fallback or the desc case returned early.
pub fn set_wrapped_text(c: &mut Cpu) {
    guest(c, |c| {
        'b_1c981c: {
            'b_1c9818: {
                c.cycles += 12;
                c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0xa0));
                c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x80));
                c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x60));
                c.g[S0][0] = c.g[A0][0];
                c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x50));
                c.g[S2][0] = c.g[A1][0];
                c.swc1(20, (c.g[SP][0] as u32).wrapping_add(0x90));
                c.g[S3][0] = c.g[A2][0];
                c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x70));
                c.mov_s(20, 12);
                let t = c.g[A3][0] == 0u64;
                c.sd((c.g[SP][0] as u32).wrapping_add(0x40), c.g[RA][0]);
                if t {
                    break 'b_1c9818;
                } else {
                    c.cycles += 2;
                    let t = true;
                    c.g[S1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x74));
                    if t {
                        break 'b_1c981c;
                    } else {
                        break 'b_1c9818;
                    }
                }
            }
            c.cycles += 1;
            c.g[S1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x78));
            break 'b_1c981c;
        }
        'b_1c9918: {
            'b_1c9914: {
                c.cycles += 2;
                let t = c.g[S1][0] == 0u64;
                c.g[V0][0] = 0x1;
                if t {
                    break 'b_1c9914;
                } else {
                    'b_1c990c: {
                        'b_1c98f8: {
                            'b_1c98c8: {
                                'b_1c98b8: {
                                    'b_1c988c: {
                                        'b_1c987c: {
                                            c.cycles += 3;
                                            c.g[V1][0] = c.lw(c.g[S2][0] as u32);
                                            let t = c.g[V1][0] == c.g[V0][0];
                                            c.g[V0][0] = ((c.g[V1][0] as i64) < 2i64) as u64;
                                            if t {
                                                break 'b_1c987c;
                                            } else {
                                                'b_1c9848: {
                                                    c.cycles += 2;
                                                    if c.g[V0][0] == 0u64 {
                                                        c.g[V0][0] = 0x2;
                                                        break 'b_1c9848;
                                                    } else {
                                                        c.cycles += 2;
                                                        let t = c.g[V1][0] == 0u64;
                                                        c.g[A0][0] = c.g[S0][0];
                                                        if t {
                                                            break 'b_1c98f8;
                                                        } else {
                                                            c.cycles += 2;
                                                            let t = true;
                                                            c.lwc1(
                                                                0,
                                                                (c.g[S3][0] as u32)
                                                                    .wrapping_add(0x4),
                                                            );
                                                            if t {
                                                                break 'b_1c990c;
                                                            } else {
                                                                break 'b_1c9848;
                                                            }
                                                        }
                                                    }
                                                }
                                                'b_1c9860: {
                                                    c.cycles += 2;
                                                    let t = c.g[V1][0] == c.g[V0][0];
                                                    c.g[V0][0] = 0x3;
                                                    if t {
                                                        break 'b_1c9860;
                                                    } else {
                                                        c.cycles += 2;
                                                        let t = c.g[V1][0] == c.g[V0][0];
                                                        c.g[V0][0] = c
                                                            .lw((c.g[GP][0] as u32)
                                                                .wrapping_sub(0x848));
                                                        if t {
                                                            break 'b_1c988c;
                                                        } else {
                                                            c.cycles += 2;
                                                            let t = true;
                                                            c.lwc1(
                                                                0,
                                                                (c.g[S3][0] as u32)
                                                                    .wrapping_add(0x4),
                                                            );
                                                            if t {
                                                                break 'b_1c990c;
                                                            } else {
                                                                break 'b_1c9860;
                                                            }
                                                        }
                                                    }
                                                }
                                                c.cycles += 7;
                                                c.g[A2][0] =
                                                    c.lw((c.g[S2][0] as u32).wrapping_add(0x4));
                                                c.g[A0][0] = c.g[S0][0];
                                                c.g[A1][0] = c.g[S1][0];
                                                c.g[RA][0] = sx(0x001c9874);
                                                c.g[A3][0] = c.g[S3][0];
                                                Callee {
                                                    addr: 0x001c9b28,
                                                    f: ee::s03::cFEPopupConfirm_SetTextMeasured,
                                                }
                                                .call(c, 0x001c9874)?;
                                                let t = true;
                                                c.lwc1(0, (c.g[S3][0] as u32).wrapping_add(0x4));
                                                if t {
                                                    break 'b_1c990c;
                                                } else {
                                                    break 'b_1c987c;
                                                }
                                            }
                                        }
                                        c.cycles += 4;
                                        c.g[A2][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x4));
                                        c.g[A0][0] = c.g[S0][0];
                                        let t = true;
                                        c.g[A1][0] = c.g[S1][0];
                                        if t {
                                            break 'b_1c98b8;
                                        } else {
                                            break 'b_1c988c;
                                        }
                                    }
                                    c.cycles += 9;
                                    c.g[A1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x4));
                                    c.g[A2][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x8c));
                                    c.g[V1][0] = c.lw((c.g[A2][0] as u32).wrapping_add(0x4));
                                    c.g[A0][0] = c.lh((c.g[V1][0] as u32).wrapping_add(0x20));
                                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x24));
                                    let t = c.g[V0][0] as u32;
                                    c.g[RA][0] = sx(0x001c98a8);
                                    c.g[A0][0] =
                                        sx((c.g[A2][0] as u32).wrapping_add(c.g[A0][0] as u32));
                                    call_ptr(c, t, 0x001c98a8)?;
                                    let t = c.g[V0][0] == 0u64;
                                    c.g[A0][0] = c.g[S0][0];
                                    if t {
                                        break 'b_1c98c8;
                                    } else {
                                        c.cycles += 2;
                                        c.g[A1][0] = c.g[S1][0];
                                        c.g[A2][0] = c.g[V0][0];
                                        break 'b_1c98b8;
                                    }
                                }
                                c.cycles += 4;
                                c.g[RA][0] = sx(0x001c98c0);
                                c.g[A3][0] = c.g[S3][0];
                                Callee {
                                    addr: 0x001c9938,
                                    f: ee::s03::cFEPopupConfirm_WordWrapW,
                                }
                                .call(c, 0x001c98c0)?;
                                let t = true;
                                c.lwc1(0, (c.g[S3][0] as u32).wrapping_add(0x4));
                                if t {
                                    break 'b_1c990c;
                                } else {
                                    break 'b_1c98c8;
                                }
                            }
                            c.cycles += 12;
                            c.g[A2][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x4));
                            c.g[A1][0] = 0x460000;
                            c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x60a8));
                            c.g[RA][0] = sx(0x001c98dc);
                            c.g[A0][0] = c.g[SP][0];
                            call_ptr(c, 0x00417828, 0x001c98dc)?;
                            c.g[A0][0] = c.g[S0][0];
                            c.g[A1][0] = c.g[S1][0];
                            c.g[A3][0] = c.g[S3][0];
                            c.g[RA][0] = sx(0x001c98f0);
                            c.g[A2][0] = c.g[SP][0];
                            Callee {
                                addr: 0x001c9b28,
                                f: ee::s03::cFEPopupConfirm_SetTextMeasured,
                            }
                            .call(c, 0x001c98f0)?;
                            let t = true;
                            c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x80));
                            if t {
                                break 'b_1c9918;
                            } else {
                                break 'b_1c98f8;
                            }
                        }
                        c.cycles += 5;
                        c.g[A1][0] = c.g[S1][0];
                        c.g[RA][0] = sx(0x001c9904);
                        c.g[A2][0] = c.g[S2][0];
                        Callee {
                            addr: 0x001c8050,
                            f: ee::s03::cFEPopupConfirm_SetTextFromDesc,
                        }
                        .call(c, 0x001c9904)?;
                        let t = true;
                        c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x80));
                        if t {
                            break 'b_1c9918;
                        } else {
                            break 'b_1c990c;
                        }
                    }
                    c.cycles += 2;
                    c.add_s(0, 0, 20);
                    c.swc1(0, (c.g[S3][0] as u32).wrapping_add(0x4));
                    break 'b_1c9914;
                }
            }
            c.cycles += 1;
            c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x80));
            break 'b_1c9918;
        }
        c.cycles += 7;
        c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x70));
        c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x60));
        c.lq(19, (c.g[SP][0] as u32).wrapping_add(0x50));
        c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x40));
        c.lwc1(20, (c.g[SP][0] as u32).wrapping_add(0x90));
        let t = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0xa0));
        c.pc = t;
        return Ok(());
    });
}

/// `void cFEPopupConfirm::WordWrapW(self, text, ushort* str, float* out)`
/// (0x001c9938): copy `str` to a heap buffer, break it at the last space
/// (turned into `\r`) whenever the line outgrows the box width, measure the
/// result with `GetTextBoxSizeW`, set it on the text with `UIText_SetWideString`
/// and free the buffer.
pub fn word_wrap_w(c: &mut Cpu) {
    guest(c, |c| {
        'b_1c9af8: {
            c.cycles += 24;
            c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0xe0));
            c.sq(16, (c.g[SP][0] as u32).wrapping_add(0xc0));
            c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x90));
            c.g[S0][0] = c.g[A2][0];
            c.sq(23, (c.g[SP][0] as u32).wrapping_add(0x50));
            c.g[S3][0] = c.g[A1][0];
            c.sq(30, (c.g[SP][0] as u32).wrapping_add(0x40));
            c.sw((c.g[SP][0] as u32).wrapping_add(0x20), c.g[A0][0]);
            c.g[FP][0] = c.g[A3][0];
            c.sq(17, (c.g[SP][0] as u32).wrapping_add(0xb0));
            c.g[A0][0] = c.g[S3][0];
            c.sq(18, (c.g[SP][0] as u32).wrapping_add(0xa0));
            c.sq(20, (c.g[SP][0] as u32).wrapping_add(0x80));
            c.sq(21, (c.g[SP][0] as u32).wrapping_add(0x70));
            c.sq(22, (c.g[SP][0] as u32).wrapping_add(0x60));
            c.sd((c.g[SP][0] as u32).wrapping_add(0x30), c.g[RA][0]);
            c.swc1(20, (c.g[SP][0] as u32).wrapping_add(0xd0));
            c.g[V0][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0x14));
            c.g[V0][0] = c.g[V0][0] | 0x80;
            c.g[RA][0] = sx(0x001c998c);
            c.sw((c.g[S3][0] as u32).wrapping_add(0x14), c.g[V0][0]);
            call_ptr(c, 0x003a04f0, 0x001c998c)?;
            c.g[S7][0] = c.g[V0][0];
            if c.g[S7][0] == 0u64 {
                c.lq(16, (c.g[SP][0] as u32).wrapping_add(0xc0));
                break 'b_1c9af8;
            } else {
                'b_1c9ac8: {
                    c.cycles += 31;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x001c99a4);
                    c.g[S6][0] = 0xffffffffffffffff;
                    call_ptr(c, 0x003dbca0, 0x001c99a4)?;
                    c.mtc1(0, 20);
                    c.g[S5][0] = c.g[V0][0];
                    c.g[A1][0] = 0x460000;
                    c.g[A0][0] = sx((c.g[S5][0] as u32).wrapping_add(0x1));
                    c.g[A2][0] = 0x100;
                    c.g[A3][0] = 0u64;
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x60e8));
                    c.g[A0][0] = sx((c.g[A0][0] as u32) << 1);
                    c.g[RA][0] = sx(0x001c99cc);
                    c.g[S1][0] = 0u64;
                    call_ptr(c, 0x00317e30, 0x001c99cc)?;
                    c.g[S2][0] = c.g[V0][0];
                    c.g[A1][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x001c99dc);
                    c.g[A0][0] = c.g[S2][0];
                    call_ptr(c, 0x003dbe20, 0x001c99dc)?;
                    c.g[V0][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0x8));
                    c.g[A1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x10));
                    c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0xa0));
                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0xa4));
                    let t = c.g[V1][0] as u32;
                    c.g[RA][0] = sx(0x001c99f4);
                    c.g[A0][0] = sx((c.g[S3][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    call_ptr(c, t, 0x001c99f4)?;
                    c.ldl(2, (c.g[S3][0] as u32).wrapping_add(0x57));
                    c.ldr(2, (c.g[S3][0] as u32).wrapping_add(0x50));
                    c.g[V1][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0x58));
                    c.sdl(2, (c.g[SP][0] as u32).wrapping_add(0x7));
                    c.sdr(2, c.g[SP][0] as u32);
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x8), c.g[V1][0]);
                    let t = (c.g[S5][0] as i64) <= 0;
                    c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x20));
                    if t {
                        break 'b_1c9ac8;
                    } else {
                        c.cycles += 1;
                        c.g[V0][0] = sx((c.g[S1][0] as u32) << 1);
                        'l_1c9a18: loop {
                            'b_1c9ab8: {
                                'b_1c9a50: {
                                    'b_1c9a4c: {
                                        c.cycles += 6;
                                        c.g[V1][0] = c.lb((c.g[GP][0] as u32).wrapping_sub(0x14b8));
                                        c.g[A1][0] = c.g[V0][0];
                                        c.g[V0][0] =
                                            sx((c.g[V0][0] as u32).wrapping_add(c.g[S2][0] as u32));
                                        c.g[A0][0] = c.lhu(c.g[V0][0] as u32);
                                        let t = c.g[A0][0] != c.g[V1][0];
                                        c.g[S0][0] =
                                            sx((c.g[A1][0] as u32).wrapping_add(c.g[S2][0] as u32));
                                        if t {
                                            break 'b_1c9a4c;
                                        } else {
                                            c.cycles += 3;
                                            c.g[V0][0] =
                                                c.lhu((c.g[V0][0] as u32).wrapping_add(0x2));
                                            let t = c.g[V0][0] != c.g[A0][0];
                                            c.g[S4][0] = 0xd;
                                            if t {
                                                break 'b_1c9a50;
                                            } else {
                                                c.cycles += 4;
                                                c.g[S6][0] = 0xffffffffffffffff;
                                                c.mtc1(0, 20);
                                                let t = true;
                                                c.g[S1][0] =
                                                    sx((c.g[S1][0] as u32).wrapping_add(0x2));
                                                if t {
                                                    break 'b_1c9ab8;
                                                } else {
                                                    break 'b_1c9a4c;
                                                }
                                            }
                                        }
                                    }
                                    c.cycles += 1;
                                    c.g[S4][0] = 0xd;
                                    break 'b_1c9a50;
                                }
                                'b_1c9ab4: {
                                    'b_1c9a68: {
                                        c.cycles += 3;
                                        c.g[V0][0] = c.lhu(c.g[S0][0] as u32);
                                        if c.g[V0][0] != c.g[S4][0] {
                                            c.g[A1][0] = c.lhu(c.g[S0][0] as u32);
                                            break 'b_1c9a68;
                                        } else {
                                            c.cycles += 3;
                                            c.mtc1(0, 20);
                                            let t = true;
                                            c.g[S6][0] = 0xffffffffffffffff;
                                            if t {
                                                break 'b_1c9ab4;
                                            } else {
                                                break 'b_1c9a68;
                                            }
                                        }
                                    }
                                    c.cycles += 12;
                                    c.g[RA][0] = sx(0x001c9a70);
                                    c.g[A0][0] = c.g[S7][0];
                                    call_ptr(c, 0x00392c60, 0x001c9a70)?;
                                    c.lwc1(1, c.g[SP][0] as u32);
                                    c.lwc1(2, (c.g[SP][0] as u32).wrapping_add(0x10));
                                    c.mul_s(0, 0, 1);
                                    c.g[V0][0] = c.lhu(c.g[S0][0] as u32);
                                    c.g[V0][0] = c.g[V0][0] ^ 0x20;
                                    c.add_s(20, 20, 0);
                                    c.c_lt_s(2, 20);
                                    let t = !c.fcc();
                                    if c.g[V0][0] == 0 {
                                        c.g[S6][0] = c.g[S1][0];
                                    }
                                    if t {
                                        break 'b_1c9ab4;
                                    } else {
                                        c.cycles += 2;
                                        let t = (c.g[S6][0] as i64) < 0;
                                        c.g[V0][0] = sx((c.g[S6][0] as u32) << 1);
                                        if t {
                                            break 'b_1c9ab4;
                                        } else {
                                            c.cycles += 5;
                                            c.g[S1][0] = c.g[S6][0];
                                            c.g[V0][0] =
                                                sx((c.g[V0][0] as u32)
                                                    .wrapping_add(c.g[S2][0] as u32));
                                            c.mtc1(0, 20);
                                            c.sh(c.g[V0][0] as u32, c.g[S4][0]);
                                            c.g[S6][0] = 0xffffffffffffffff;
                                            break 'b_1c9ab4;
                                        }
                                    }
                                }
                                c.cycles += 1;
                                c.g[S1][0] = sx((c.g[S1][0] as u32).wrapping_add(0x1));
                                break 'b_1c9ab8;
                            }
                            c.cycles += 3;
                            c.g[V0][0] = ((c.g[S1][0] as i64) < (c.g[S5][0] as i64)) as u64;
                            let t = c.g[V0][0] != 0u64;
                            c.g[V0][0] = sx((c.g[S1][0] as u32) << 1);
                            if t {
                                if event_due(c) {
                                    deliver_event_here(c, 0x001c9a18);
                                }
                                continue 'l_1c9a18;
                            } else {
                                c.cycles += 1;
                                c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x20));
                                break 'b_1c9ac8;
                            }
                        }
                    }
                }
                c.cycles += 9;
                c.g[A1][0] = c.g[S3][0];
                c.g[A3][0] = c.g[FP][0];
                c.g[RA][0] = sx(0x001c9ad8);
                c.g[A2][0] = c.g[S2][0];
                Callee {
                    addr: 0x001c9038,
                    f: ee::s03::cFEPopupConfirm_GetTextBoxSizeW,
                }
                .call(c, 0x001c9ad8)?;
                c.g[A0][0] = c.g[S3][0];
                c.g[RA][0] = sx(0x001c9ae4);
                c.g[A1][0] = c.g[S2][0];
                call_ptr(c, 0x003a0e90, 0x001c9ae4)?;
                let t = c.g[S2][0] == 0u64;
                c.lq(16, (c.g[SP][0] as u32).wrapping_add(0xc0));
                if t {
                    break 'b_1c9af8;
                } else {
                    c.cycles += 3;
                    c.g[RA][0] = sx(0x001c9af4);
                    c.g[A0][0] = c.g[S2][0];
                    call_ptr(c, 0x00317e98, 0x001c9af4)?;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0xc0));
                    break 'b_1c9af8;
                }
            }
        }
        c.cycles += 12;
        c.lq(17, (c.g[SP][0] as u32).wrapping_add(0xb0));
        c.lq(18, (c.g[SP][0] as u32).wrapping_add(0xa0));
        c.lq(19, (c.g[SP][0] as u32).wrapping_add(0x90));
        c.lq(20, (c.g[SP][0] as u32).wrapping_add(0x80));
        c.lq(21, (c.g[SP][0] as u32).wrapping_add(0x70));
        c.lq(22, (c.g[SP][0] as u32).wrapping_add(0x60));
        c.lq(23, (c.g[SP][0] as u32).wrapping_add(0x50));
        c.lq(30, (c.g[SP][0] as u32).wrapping_add(0x40));
        c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x30));
        c.lwc1(20, (c.g[SP][0] as u32).wrapping_add(0xd0));
        let t = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0xe0));
        c.pc = t;
        return Ok(());
    });
}






#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::difftest::check;

    use crate::difftest::compare;

    use crate::difftest::fakes;
    use crate::difftest::fakes::covered;

    use crate::difftest::fakes::machine;

    use crate::difftest::fakes::vtable;
    use crate::difftest::fakes::FAKE;

    use crate::difftest::fill;

    use crate::difftest::scramble;

    use crate::difftest::Rng;
    use crate::difftest::DATA;
    use crate::difftest::GAME_GP;






    pub(crate) use crate::game::dirtysock::tagsunk::tests::alloc_ready;

    pub(crate) use crate::game::dirtysock::tagsunk::tests::common;
    pub(crate) use crate::game::scripter::ssxscriptengine::tests::clear;

    pub(crate) use crate::game::dirtysock::tagsunk::tests::SEEDS_7 as SEEDS_2;




    pub(crate) use crate::game::fe::feasyncfile::tests::base_6 as base_5;









    pub(crate) use crate::game::fe::feasyncfile::tests::slot;














    pub(crate) use crate::game::fe::festatetrophyroom::tests::w;






    pub(crate) use crate::game::scripter::ssxscriptengine::tests::base as base_7;
    pub(crate) use crate::game::scripter::ssxscriptengine::tests::globals_4 as globals_5;



    pub(crate) use crate::game::util::menu::tests::wf_2 as wf;


    use ssx3_ee as ee;
    use ssx3_ee_rt::funcs::GuestFn;





    /// A byte of test data.
    pub(crate) fn b(c: &mut Cpu, a: u32, v: u8) {
        c.bus.write8(a, v);
    }



    // ------------------------------------------------------------ v24 popups

    pub(crate) fn popup_v24_machine(c: &mut Cpu, seed: u32, salt: u64, flag_off: u32) {
        let mut r = machine(c, seed, salt, 2);
        let this = DATA + 0x100;
        c.g[A0][0] = sx(this);
        c.g[A1][0] = sx(r.next_u32() & 0xffff);
        c.g[A2][0] = sx(r.next_u32() & 0xffff);
        c.bus
            .write32(this + flag_off, if seed % 3 == 0 { 0 } else { 1 });
        let widget = if seed % 4 == 1 { 0 } else { DATA + 0x200 };
        c.bus.write32(this + 0x20, widget);
        if widget != 0 {
            let vt = DATA + 0x800;
            c.bus.write32(widget + 8, vt);
            slot(c, &mut r, vt, 0xc0, FAKE + 0x10);
        }
    }


    // -----------------------------------------------------------------------
    // 0x1c8628 cFEPopupConfirm_GetWidgetSize.

    #[test]
    fn c_fe_popup_confirm_get_widget_size_matches() {
        check(
            ee::s03::f_001c8628__generated,
            c_fe_popup_confirm_get_widget_size,
            16,
            &|c, seed| {
                let mut r = machine(c, seed, 0x1c86_28, 1);
                let widget = DATA + 0x200;
                let out = DATA + 0x400;
                c.g[A0][0] = 0;
                c.g[A1][0] = sx(widget);
                c.g[A2][0] = sx(out);
                let vt = vtable(c, &mut r, &[0xa0]);
                c.bus.write32(widget + 8, vt);
                c.bus.write32(DATA + 0xff0, r.next_u32());
            },
        );
    }

    // -----------------------------------------------------------------------
    // 0x1ca528 cFEPopupConfirm_Update.


    // ------------------------------------------------------ keyboard popup




    #[test]
    fn c_keyboard_popup_on_activate_matches() {
        check(
            ee::s04::f_001cd2f0__generated,
            c_keyboard_popup_on_activate,
            SEEDS_2,
            &|c, seed| {
                let _ = common(c, seed, 0x1cd2f0, 1);
                alloc_ready(c);
                let this = DATA + 0x100;
                clear(c, this, 0x400);
                // The cursor must never go negative: OnActivate decrements it
                // at the limit, and UpdateCursor uses `cursor - length` as the
                // memcpy length. Keep `length` at 0 and the cursor positive.
                let v = 1 + (seed % 15);
                c.bus.write32(this + 0x60, v);
                c.bus
                    .write32(this + 0x134, if seed % 2 == 0 { v } else { v + 1 });
                c.bus.write32(this + 0x138, 0);
                c.bus.write32(this + 0x70, 0);
                c.g[A0][0] = sx(this);
                c.g[A1][0] = (seed as u64) | 1;
            },
        );
    }

















    #[test]
    fn c_keyboard_popup_type_current_key_matches() {
        check(
            ee::s04::f_001cc7c8__generated,
            c_keyboard_popup_type_current_key,
            80,
            &|c, seed| {
                let mut r = base_5(c, seed, 0x1cc7, 2);
                let p = DATA;
                fill(c, &mut r, p + 0x60, 8);
                w(c, p + 0x68, if seed % 3 == 0 { 0 } else { 1 });
                w(c, p + 0x6c, if seed % 2 == 0 { 0 } else { 1 });
                w(
                    c,
                    p + 0x140,
                    match seed % 4 {
                        0 => 0xf,
                        1 => 0x12,
                        2 => 0x1a,
                        _ => 0x20,
                    },
                );
                w(c, p + 0x134, (seed % 8) as u32);
                w(c, p + 0x60, 0x10);
                c.g[A0][0] = sx(p);
                c.g[A1][0] = sx(DATA + 0x200);
            },
        );
    }


    /// `StrHash(addr)` (0x317670), for fixtures that must match a hash name.
    pub(crate) fn str_hash(c: &mut Cpu, addr: u32) -> u64 {
        const RET: u32 = 0xdead_0200;
        c.g[A0][0] = sx(addr);
        c.g[RA][0] = RET as u64;
        c.pc = 0x0031_7670;
        ee::s10::f_00317670(c);
        assert_eq!(c.pc, RET, "StrHash did not return");
        c.g[V0][0]
    }

    #[test]
    fn c_keyboard_popup_refresh_entry_text_matches() {
        check(
            ee::s04::f_001cc848__generated,
            c_keyboard_popup_refresh_entry_text,
            120,
            &|c, seed| {
                let _ = base_7(c, seed, 0x1c_c848);
                globals_5(c);
                const SCREEN: u32 = DATA + 0x1000;
                const NODE: u32 = DATA + 0x2000;
                if seed % 2 == 0 {
                    // No screen at all: the text lookup fails.
                    w(c, DATA + 0x40, 0);
                } else {
                    // A one-object screen whose entry matches the hash name.
                    let hash = str_hash(c, 0x0046_6530);
                    w(c, DATA + 0x40, SCREEN);
                    w(c, SCREEN + 0x3c, 1);
                    w(c, SCREEN + 0x38, DATA + 0x2100);
                    w(c, DATA + 0x2100, NODE);
                    w(c, NODE + 0x38, hash as u32);
                    // The list at +0x74 stays empty.
                    w(c, DATA + 0x74, 0);
                }
                w(c, DATA + 0x70, [0, 1][seed as usize % 2]);
                c.g[A0][0] = sx(DATA);
                c.g[A1][0] = 0;
            },
        );
    }




    // ------------------------------------------------------------ keyboard




    // --------------------------------------------------------- popup confirm












    // -- 0x0018eb40 FEScreenSelectProfile_OnWidgetAction ----------------

    // -- 0x001c7258 cFEPopupConfirm_LayoutBodyText ----------------------

    static LBT_PREV_RESIZE: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    const LBT_CTRL: u32 = DATA + 0x6000;
    const LBT_MAGIC: u32 = 0x1c72_5800;

    /// Gated fake of `cFEPopupConfirm_ResizeTextWidgets` (the real body walks
    /// allocator lists on test data): logs the call, returns.
    fn lbt_fake_resize(c: &mut Cpu) {
        if c.bus.read32(LBT_CTRL) != LBT_MAGIC {
            return fakes::fall_back(c, &LBT_PREV_RESIZE, ee::s03::f_001c70f0__generated);
        }
        fakes::fake_call(c, 0x001c_70f0);
    }

    #[test]
    fn c_fe_popup_confirm_layout_body_text_matches() {
        // No text widget; a text widget alone; with the second widget, both
        // with and without the height overflow (`+0x260` against the wrap
        // size). The callees are faked (Resize through a gated hook; its real
        // body walks allocator lists on test data).
        check(
            ee::s03::f_001c7258__generated,
            c_fe_popup_confirm_layout_body_text,
            120,
            &|c, seed| {
                fakes::hook(
                    std::ptr::addr_of_mut!(ee::s03::OVERRIDE_001C70F0),
                    lbt_fake_resize,
                    &LBT_PREV_RESIZE,
                );
                let mut r = fakes::machine_rt(c, seed, 0x1c7258, 4);
                c.bus.write32(LBT_CTRL, LBT_MAGIC);
                let this = DATA + 0x1000;
                let text = DATA + 0x3000;
                c.g[A0][0] = sx(this);
                c.g[A1][0] = sx(DATA + 0x2000);
                fill(c, &mut r, this + 0x1b8, 4);
                fill(c, &mut r, this + 0x260, 4);
                wf(c, this + 0x264, r.f32(20.0));
                wf(c, this + 0x1bc, r.f32(50.0));
                wf(
                    c,
                    this + 0x260,
                    if seed & 2 == 0 {
                        (-1.0e30f32).to_bits()
                    } else {
                        1.0e30f32.to_bits()
                    },
                );
                fill(c, &mut r, text, 0x40);
                let has_text = seed % 5 != 0;
                w(c, this + 0x74, if has_text { text } else { 0 });
                w(c, this + 0x78, 0);
                w(c, this + 0x7c, 0);
                w(
                    c,
                    this + 0x2cc,
                    if seed & 1 == 0 { 0 } else { DATA + 0x4000 },
                );
                if has_text {
                    let vt = DATA + 0x5000;
                    w(c, text + 8, vt);
                    c.bus.write16(vt + 0xa0, 0);
                    w(c, vt + 0xa4, FAKE);
                    c.bus.write16(vt + 0xa8, 0);
                    w(c, vt + 0xac, FAKE + 0x40);
                }
            },
        );
    }

    // -- 0x001c70f0 cFEPopupConfirm_ResizeTextWidgets -------------------

    #[test]
    fn cfe_popup_confirm_resize_text_widgets_matches() {
        check(
            ssx3_ee::s03::f_001c70f0__generated,
            cfe_popup_confirm_resize_text_widgets,
            120,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x1c70f0, 8);
                let this = DATA + 0x1000;
                let size = DATA + 0x2000;
                c.g[A0][0] = sx(this);
                c.g[A1][0] = sx(size);
                wf(c, size, r.f32(50.0));
                wf(
                    c,
                    size + 4,
                    if seed % 3 == 0 { 0 } else { 12.0f32.to_bits() },
                );
                for (i, slot) in [0x74u32, 0x78, 0x7c].into_iter().enumerate() {
                    let wid = if (seed >> i) & 1 == 0 {
                        0
                    } else {
                        DATA + 0x3000 + 0x100 * i as u32
                    };
                    w(c, this + slot, wid);
                    if wid != 0 {
                        let vt = DATA + 0x5000 + 0x100 * i as u32;
                        w(c, wid + 8, vt);
                        c.bus.write16(vt + 0xa0, 0);
                        w(c, vt + 0xa4, FAKE + 0x10 * i as u32);
                        c.bus.write16(vt + 0xa8, 0);
                        w(c, vt + 0xac, FAKE + 0x40 + 0x10 * i as u32);
                    }
                }
            },
        );
    }


    /// Float bits at `a`.
    pub(crate) fn f_2(c: &mut Cpu, a: u32, bits: u32) {
        c.bus.write32(a, bits);
    }




    pub(crate) const BEL: u32 = DATA + 0x10_0000;

    pub(crate) const WORLD_4: u32 = DATA + 0x11_0000;

    pub(crate) const AUX: u32 = DATA + 0x12_0000;

    pub(crate) const SYS: u32 = DATA + 0x13_0000;

    pub(crate) const RACE: u32 = DATA + 0x14_0000;

    pub(crate) const RMAN_2: u32 = DATA + 0x15_0000;

    /// Stricter than `check`: caller-saved registers and LO/HI must
    /// match too (a fake callee hashes every GPR and the cycles).
    pub(crate) fn check_all_3(
        generated: GuestFn,
        hand: GuestFn,
        seeds: u32,
        setup: &dyn Fn(&mut Cpu, u32),
    ) {
        for seed in 0..crate::difftest::seed_count(seeds) {
            let r = compare(generated, hand, &|c| setup(c, seed));
            assert!(r.hard.is_empty(), "seed {seed}: {:#?}", r.hard);
            assert!(r.soft.is_empty(), "seed {seed} (soft): {:#?}", r.soft);
            assert!(r.lohi.is_empty(), "seed {seed} (LO/HI): {:#?}", r.lohi);
        }
    }

    /// The scaffolding most of these functions read: fake callees, the
    /// BELibrary singleton, the world chain (`world -> +0x84 -> race ->
    /// +0xc -> race manager`, rider count at `+0x7c`), the script
    /// engine at `gp-0x84c` and a dummy at `gp-0x854`.
    pub(crate) fn base_14(c: &mut Cpu, seed: u32, salt: u64, calls: u32) -> Rng {
        let r = machine(c, seed, salt, calls);
        c.bus.write32(GAME_GP - 0x1f04, BEL);
        c.bus.write32(GAME_GP - 0x848, WORLD_4);
        c.bus.write32(GAME_GP - 0x854, AUX);
        c.bus.write32(GAME_GP - 0x84c, SYS);
        c.bus.write32(WORLD_4 + 0x84, RACE);
        c.bus.write32(RACE + 0xc, RMAN_2);
        c.bus.write32(RMAN_2 + 0x7c, 1);
        r
    }

    pub(crate) const POPUP: u32 = DATA + 0x1_0000;


    pub(crate) const POPUP2: u32 = DATA + 0x1_0000;

    pub(crate) const POPUP2_TEXT: u32 = DATA + 0x1_1000;

    pub(crate) const POPUP2_STR: u32 = DATA + 0x1_2000;

    pub(crate) const POPUP2_SIZE: u32 = DATA + 0x1_3000;

    #[test]
    fn c_fe_popup_confirm_get_text_box_size_matches() {
        check_all_3(
            ee::s03::f_001c9210__generated,
            c_fe_popup_confirm_get_text_box_size,
            20,
            &|c, seed| {
                let mut r = base_14(c, seed, 0x1c92_10, 10);
                c.g[A0][0] = sx(POPUP2);
                c.g[A1][0] = sx(POPUP2_TEXT);
                c.g[A2][0] = sx(POPUP2_STR);
                c.g[A3][0] = sx(POPUP2_SIZE);
                let s: &[u8] = match seed % 4 {
                    0 => b"ab\r\ncd",
                    1 => b"hello",
                    2 => b"a\\\\b",
                    _ => b"\r\r",
                };
                for (i, b) in s.iter().enumerate() {
                    c.bus.write8(POPUP2_STR + i as u32, *b);
                }
                c.bus.write8(POPUP2_STR + s.len() as u32, 0);
                c.bus.write32(POPUP2_SIZE, r.f32(1.0));
                c.bus.write32(POPUP2_SIZE + 4, r.f32(1.0));
            },
        );
    }

    pub(crate) const POPUP3: u32 = DATA + 0x1_0000;

    pub(crate) const POPUP3_TEXT: u32 = DATA + 0x1_1000;

    pub(crate) const POPUP3_STR: u32 = DATA + 0x1_2000;

    pub(crate) const POPUP3_SIZE: u32 = DATA + 0x1_3000;

    #[test]
    fn c_fe_popup_confirm_get_text_box_size_w_matches() {
        check_all_3(
            ee::s03::f_001c9038__generated,
            c_fe_popup_confirm_get_text_box_size_w,
            20,
            &|c, seed| {
                let mut r = base_14(c, seed, 0x1c90_38, 10);
                c.g[A0][0] = sx(POPUP3);
                c.g[A1][0] = sx(POPUP3_TEXT);
                c.g[A2][0] = sx(POPUP3_STR);
                c.g[A3][0] = sx(POPUP3_SIZE);
                let s: &[u16] = match seed % 4 {
                    0 => &[b'a' as u16, b'b' as u16, 13, b'c' as u16, b'd' as u16],
                    1 => &[b'h' as u16, b'i' as u16],
                    2 => &[b'a' as u16, 92, 92, b'b' as u16],
                    _ => &[13, 13],
                };
                for (i, w) in s.iter().enumerate() {
                    c.bus.write16(POPUP3_STR + 2 * i as u32, *w);
                }
                c.bus.write16(POPUP3_STR + 2 * s.len() as u32, 0);
                c.bus.write32(POPUP3_SIZE, r.f32(1.0));
                c.bus.write32(POPUP3_SIZE + 4, r.f32(1.0));
            },
        );
    }

    // -------------------------------------------- cFEPopupConfirm_v07 (grow-in)

    /// A confirm popup at `POPUP` in its grow-in (`a1 = 0`): background
    /// `+0x31c`, step `+0xa4` of `+0xa8`, scales, no widgets.
    fn transition_in_setup(c: &mut Cpu, seed: u32) {
        let mut r = base_14(c, seed, 0x1c_5c30, 3);
        let p = POPUP;
        c.bus.write32(p + 0x31c, if seed % 4 == 0 { 0 } else { 1 });
        let steps = 2 + seed % 30;
        c.bus.write32(p + 0xa8, steps);
        c.bus.write32(
            p + 0xa4,
            if seed % 5 == 0 {
                steps
            } else {
                r.next_u32() % steps
            },
        );
        for off in [0xac, 0xb0, 0x278, 0x27c, 0x280] {
            c.bus.write32(p + off, r.f32(2.0));
        }
        c.bus.write32(GAME_GP - 0x5900, r.f32(1.0));
        c.bus.write32(p + 0x58, DATA + 0x2_0000);
        for k in 0..4 {
            c.bus.write32(DATA + 0x2_0000 + 0x44 + 4 * k, r.next_u32());
        }
        c.g[A0][0] = sx(p);
        c.g[A1][0] = 0;
    }

    #[test]
    fn cfe_popup_confirm_transition_in_matches() {
        check(
            ee::s03::f_001c5c30__generated,
            cfe_popup_confirm_transition_in,
            200,
            &|c, seed| transition_in_setup(c, seed),
        );
    }

    #[test]
    fn cfe_popup_confirm_transition_in_open_matches() {
        // The first call (`a1 != 0`): the popup's config (as
        // `cFEPopupConfirm_Rebuild`'s test lays it out), no screen.
        check(
            ee::s03::f_001c5c30__generated,
            cfe_popup_confirm_transition_in,
            8,
            &|c, seed| {
                let _ = crate::game::movie::movieplayer::tests::alloc_base(c, seed, 0x1c_5c31, 6);
                let p = DATA;
                let child = DATA + 0x1000;
                c.bus.write32(p + 0x8, child);
                crate::game::movie::movieplayer::tests::ret_slot(
                    c,
                    child,
                    0x30,
                    crate::game::movie::movieplayer::tests::RET_ZERO,
                );
                c.bus.write32(p + 0x278, 0x3f00_0000);
                c.bus.write32(p + 0x27c, 0x3fc0_0000);
                c.bus.write32(p + 0x280, 0x3f80_0000);
                c.bus.write32(p + 0xbc, 0);
                // The background style (config word 0x30 -> +0x31c).
                c.bus.write32(p + 0xbc + 0xc0, (seed % 2) as u32);
                c.g[A0][0] = p as u64;
                c.g[A1][0] = 1;
            },
        );
    }

    #[test]
    fn cfe_popup_confirm_transition_in_rate() {
        // The grow-in takes as long at any rate: 25 calls at 60 (24 steps and
        // the last), about rate/60 times as many calls above.
        let calls = |hz: u32| -> u32 {
            let mut c = crate::difftest::fresh();
            let c = &mut *c;
            transition_in_setup(c, 1);
            crate::difftest::fakes::machine(c, 1, 0x1c_5c30, 0);
            c.bus.write32(GAME_GP - 0x1f04, BEL);
            crate::tick::set_for_test(c, hz);
            let p = POPUP;
            c.bus.write32(p + 0x31c, 1);
            c.bus.write32(p + 0xa8, 25);
            c.bus.write32(p + 0xa4, 1);
            let mut n = 0;
            loop {
                n += 1;
                c.g[A0][0] = sx(p);
                c.g[A1][0] = 0;
                c.g[RA][0] = crate::difftest::RA as u64;
                cfe_popup_confirm_transition_in(c);
                assert_eq!(c.pc, crate::difftest::RA);
                if c.g[V0][0] == 1 {
                    return n;
                }
                assert!(n < 1000);
            }
        };
        assert_eq!(calls(60), 25);
        for hz in [120u32, 240] {
            let n = calls(hz);
            let k = hz / 60;
            assert!(n >= 24 * k - (k - 1) && n <= 25 * k, "{hz} Hz: {n} calls");
        }
    }

    /// Random registers, the game's gp, and the object (`this`) at
    /// `DATA + 0x1000` in a0. The object's memory stays zero.
    pub(crate) fn oc508_setup(c: &mut Cpu, seed: u32, salt: u64) -> Rng {
        let mut r = Rng(0x9e37_79b9_7f4a_7c15 ^ ((seed as u64) << 8) ^ salt);
        scramble(c, &mut r);
        c.g[GP][0] = GAME_GP as u64;
        c.g[A0][0] = sx(DATA + 0x1000);
        r
    }







    use crate::difftest::elf_image;
    use crate::difftest::fakes::fall_back;
    use crate::difftest::fakes::hook;
    use crate::difftest::fakes::machine_rt;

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

    /// Every key 0..0x60 (special keys by table, digit keys through
    /// `sprintf`, characters from the key character table, `*` keys that
    /// return 0, keys past the table) with and without the shifted prefix.
    #[test]
    fn c_keyboard_popup_get_key_widget_name_matches() {
        check(
            ee::s04::f_001cd0d8__generated,
            c_keyboard_popup_get_key_widget_name,
            194,
            &|c, seed| {
                let _ = machine(c, seed, 0x1cd0d8, 0);
                elf_image(c);
                c.pc = 0x001c_d0d8;
                c.g[A0][0] = sx(OC930_SELF);
                c.g[A1][0] = (seed % 97) as u64;
                c.g[A2][0] = sx(OC930_OUT);
                c.g[A3][0] = (seed / 97) as u64;
            },
        );
    }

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

    /// Colour (enabled or disabled), then the label of every special key by
    /// text id, the digit keys by caps state and `sprintf`; null text exits.
    #[test]
    fn c_keyboard_popup_set_special_key_label_matches() {
        check(
            ee::s04::f_001cd9a0__generated,
            c_keyboard_popup_set_special_key_label,
            240,
            &|c, seed| oc930_label_fixture(c, seed, 6),
        );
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

    /// Every key action of the keyboard (backspace, caps, shift, clear, left,
    /// right, accept, quick messages, typed characters), with the key
    /// enabled or not, a pending accept, and the entry-text refresh.
    #[test]
    fn c_keyboard_popup_press_key_matches() {
        check(
            ee::s04::f_001cc1e0__generated,
            c_keyboard_popup_press_key,
            320,
            &|c, seed| oc930_press_fixture(c, seed, 12),
        );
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

    /// Cursor moves, press, help popup, close, modifier toggles, PC keys
    /// (mapped, F-keys, typed characters), with and without the owner's
    /// sound object; returns 1.
    #[test]
    fn c_keyboard_popup_handle_input_matches() {
        check(
            ee::s04::f_001cdb98__generated,
            c_keyboard_popup_handle_input,
            264,
            &|c, seed| oc930_input_fixture(c, seed, 24),
        );
    }

    #[test]
    fn c_keyboard_popup_handle_input_paths() {
        oc930_paths(ee::s04::f_001cdb98__generated, 264, 25, &|c, seed| {
            oc930_input_fixture(c, seed, 0)
        });
    }

    /// Gate word of this module's fakes (in the machine's RAM) and its magic;
    /// the mask word after it says which `UIScreen_FindObject` calls find a widget.
    pub(crate) const OC932_CTRL: u32 = DATA + 0x20_4000;

    pub(crate) const OC932_MAGIC: u32 = 0x0932_f00d;

    /// The popup object, its widgets, the shared widget vtable, the config/info block.
    pub(crate) const OC932_SELF: u32 = DATA + 0x20_0000;

    pub(crate) const OC932_WID: u32 = DATA + 0x20_1000;

    pub(crate) const OC932_VT: u32 = DATA + 0x20_2000;

    pub(crate) const OC932_CFG: u32 = DATA + 0x20_3000;

    /// A gated fake callee at `addr`: logs the call like `fakes::fake_call`;
    /// `UIScreen_FindObject` (0x39d860) then answers a widget or null from
    /// the mask, by the index of the call.
    pub(crate) fn oc932_fake_call(c: &mut Cpu, addr: u32) {
        let n = c.bus.read32(fakes::LOG_COUNT);
        let ra = c.g[RA][0] as u32;
        fakes::fake_call(c, addr);
        if addr == 0x0039_d860 && c.pc == ra {
            let mask = c.bus.read32(OC932_CTRL + 4);
            c.g[V0][0] = if (mask >> (n % 32)) & 1 != 0 {
                oc932_widget(n) as u64
            } else {
                0
            };
        }
    }

    pub(crate) fn oc932_widget(i: u32) -> u32 {
        OC932_WID + 0x100 * (i % 8)
    }

    macro_rules! oc932_fakes {
        ($($fake:ident, $prev:ident, $slot:path, $gen:path, $addr:literal;)*) => {
            $(
                static $prev: AtomicUsize = AtomicUsize::new(0);
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(OC932_CTRL) != OC932_MAGIC {
                        return fakes::fall_back(c, &$prev, $gen);
                    }
                    oc932_fake_call(c, $addr);
                }
            )*
            fn oc932_install_fakes() {
                $( fakes::hook(addr_of_mut!($slot), $fake, &$prev); )*
            }
        };
    }

    oc932_fakes! {
        oc932_f_317670, OC932_P_317670, ee::s10::OVERRIDE_00317670, ee::s10::f_00317670__generated, 0x0031_7670;
        oc932_f_39d860, OC932_P_39D860, ee::s13::OVERRIDE_0039D860, ee::s13::f_0039d860__generated, 0x0039_d860;
        oc932_f_417828, OC932_P_417828, ee::s15::OVERRIDE_00417828, ee::s15::f_00417828__generated, 0x0041_7828;
        oc932_f_1ca488, OC932_P_1CA488, ee::s03::OVERRIDE_001CA488, ee::s03::f_001ca488__generated, 0x001c_a488;
        oc932_f_1ca4c0, OC932_P_1CA4C0, ee::s03::OVERRIDE_001CA4C0, ee::s03::f_001ca4c0__generated, 0x001c_a4c0;
        oc932_f_1c6230, OC932_P_1C6230, ee::s03::OVERRIDE_001C6230, ee::s03::f_001c6230__generated, 0x001c_6230;
        oc932_f_1c66e8, OC932_P_1C66E8, ee::s03::OVERRIDE_001C66E8, ee::s03::f_001c66e8__generated, 0x001c_66e8;
        oc932_f_1c58d0, OC932_P_1C58D0, ee::s03::OVERRIDE_001C58D0, ee::s03::f_001c58d0__generated, 0x001c_58d0;
        oc932_f_1c8678, OC932_P_1C8678, ee::s03::OVERRIDE_001C8678, ee::s03::f_001c8678__generated, 0x001c_8678;
        oc932_f_1c7258, OC932_P_1C7258, ee::s03::OVERRIDE_001C7258, ee::s03::f_001c7258__generated, 0x001c_7258;
        oc932_f_1c7388, OC932_P_1C7388, ee::s03::OVERRIDE_001C7388, ee::s03::f_001c7388__generated, 0x001c_7388;
        oc932_f_1c8758, OC932_P_1C8758, ee::s03::OVERRIDE_001C8758, ee::s03::f_001c8758__generated, 0x001c_8758;
        oc932_f_1c88c8, OC932_P_1C88C8, ee::s03::OVERRIDE_001C88C8, ee::s03::f_001c88c8__generated, 0x001c_88c8;
        oc932_f_1c7040, OC932_P_1C7040, ee::s03::OVERRIDE_001C7040, ee::s03::f_001c7040__generated, 0x001c_7040;
        oc932_f_1c9cd0, OC932_P_1C9CD0, ee::s03::OVERRIDE_001C9CD0, ee::s03::f_001c9cd0__generated, 0x001c_9cd0;
        oc932_f_1c7c20, OC932_P_1C7C20, ee::s03::OVERRIDE_001C7C20, ee::s03::f_001c7c20__generated, 0x001c_7c20;
        oc932_f_1c7eb0, OC932_P_1C7EB0, ee::s03::OVERRIDE_001C7EB0, ee::s03::f_001c7eb0__generated, 0x001c_7eb0;
        oc932_f_1ca6a0, OC932_P_1CA6A0, ee::s03::OVERRIDE_001CA6A0, ee::s03::f_001ca6a0__generated, 0x001c_a6a0;
        oc932_f_1c8050, OC932_P_1C8050, ee::s03::OVERRIDE_001C8050, ee::s03::f_001c8050__generated, 0x001c_8050;
        oc932_f_1c80e8, OC932_P_1C80E8, ee::s03::OVERRIDE_001C80E8, ee::s03::f_001c80e8__generated, 0x001c_80e8;
        oc932_f_1c8320, OC932_P_1C8320, ee::s03::OVERRIDE_001C8320, ee::s03::f_001c8320__generated, 0x001c_8320;
        oc932_f_1c8628, OC932_P_1C8628, ee::s03::OVERRIDE_001C8628, ee::s03::f_001c8628__generated, 0x001c_8628;
        oc932_f_1c9b68, OC932_P_1C9B68, ee::s03::OVERRIDE_001C9B68, ee::s03::f_001c9b68__generated, 0x001c_9b68;
    }

    /// The popup world: scrambled machine with the fakes' gate open, eight
    /// widgets (random colour/position data, one shared vtable whose slots
    /// are all fake calls), and a popup object of random words. `mask`
    /// (seed-driven: all, none or random bits) says which widget fields of
    /// the popup and which `FindObject` calls are non-null.
    pub(crate) fn oc932_world(c: &mut Cpu, seed: u32, salt: u64, calls: u32) -> (Rng, u32) {
        oc932_install_fakes();
        let mut r = machine(c, seed, salt, calls);
        let mask = match seed % 4 {
            0 => !0,
            1 => 0,
            _ => r.next_u32(),
        };
        c.bus.write32(OC932_CTRL, OC932_MAGIC);
        c.bus.write32(OC932_CTRL + 4, mask);
        for i in 0..0x40u32 {
            c.bus
                .write16(OC932_VT + 8 * i, (0x10 * (r.next_u32() % 3)) as u16);
            c.bus.write32(OC932_VT + 8 * i + 4, FAKE + 0x10 * (i % 4));
        }
        for k in 0..8u32 {
            let w = oc932_widget(k);
            fill(c, &mut r, w, 0x40);
            c.bus.write32(w + 8, OC932_VT);
        }
        fill(c, &mut r, OC932_SELF, 0x100);
        // Globals the popup code copies (colours, default position).
        fill(c, &mut r, 0x004c_6700, 0x80);
        fill(c, &mut r, 0x004f_f0d8, 4);
        c.g[A0][0] = sx(OC932_SELF);
        c.pc = 0;
        (r, mask)
    }

    /// Store widget pointer `i` (or null by the mask) at `OC932_SELF + off`.
    pub(crate) fn oc932_field(c: &mut Cpu, mask: u32, off: u32, i: u32) {
        let v = if (mask >> (i % 32)) & 1 != 0 {
            oc932_widget(i)
        } else {
            0
        };
        c.bus.write32(OC932_SELF + off, v);
    }





    /// `LayoutTextEntry(self, info)`: first call (info[0] == -1: lay out and
    /// show the four entry widgets) and later calls (hide them), widgets
    /// present or missing.
    #[test]
    fn c_fe_popup_confirm_layout_text_entry_matches() {
        covered(
            ee::s03::f_001c6d30__generated,
            c_fe_popup_confirm_layout_text_entry,
            128,
            &|c, seed| {
                let (mut r, mask) = oc932_world(c, seed, 0x1c6d30, 24);
                fill(c, &mut r, OC932_CFG, 0x40);
                c.bus
                    .write32(OC932_CFG, if seed & 1 != 0 { 0xffff_ffff } else { 0 });
                for (i, off) in [0x80u32, 0x84, 0x88, 0x8c].into_iter().enumerate() {
                    oc932_field(c, mask.rotate_left(seed / 2), off, i as u32);
                }
                c.g[A1][0] = sx(OC932_CFG);
                c.pc = 0x001c_6d30;
            },
        );
    }

    /// Gate word of this module's callee fakes (in the machine's own RAM) and
    /// its magic value; mailbox words follow at `+4`, `+8`, ...
    pub(crate) const OC933_CTRL: u32 = DATA + 0x7f00;

    pub(crate) const OC933_MAGIC: u32 = 0x0933_c0de;

    /// A gated fake of a direct callee: logs the call like `fakes::fake_call`
    /// and, when `$mailbox` (an offset from `OC933_CTRL`, 0 for none) is
    /// given, returns the mailbox word in `v0`.
    macro_rules! oc933_fake {
        ($fake:ident, $prev:ident, $addr:expr, $gen:path, $mailbox:expr) => {
            static $prev: AtomicUsize = AtomicUsize::new(0);
            fn $fake(c: &mut Cpu) {
                if c.bus.read32(OC933_CTRL) != OC933_MAGIC {
                    return fakes::fall_back(c, &$prev, $gen);
                }
                fakes::fake_call(c, $addr);
                let mailbox: u32 = $mailbox;
                if mailbox != 0 {
                    let word = c.bus.read32(OC933_CTRL + mailbox);
                    c.g[V0][0] = sx(word);
                }
            }
        };
    }

    oc933_fake!(
        oc933_fake_layout_text_entry,
        OC933_PREV_LTE,
        0x001c_6d30,
        ee::s03::f_001c6d30__generated,
        4
    );

    oc933_fake!(
        oc933_fake_set_text_from_desc,
        OC933_PREV_STFD,
        0x001c_8050,
        ee::s03::f_001c8050__generated,
        0
    );

    oc933_fake!(
        oc933_fake_measure_desc,
        OC933_PREV_MD,
        0x001c_8320,
        ee::s03::f_001c8320__generated,
        0
    );

    oc933_fake!(
        oc933_fake_compute_bg_scale,
        OC933_PREV_CBS,
        0x001c_7620,
        ee::s03::f_001c7620__generated,
        0
    );

    oc933_fake!(
        oc933_fake_position_bg,
        OC933_PREV_PBG,
        0x001c_78c0,
        ee::s03::f_001c78c0__generated,
        0
    );

    oc933_fake!(
        oc933_fake_set_widget_align,
        OC933_PREV_SWA,
        0x001c_8930,
        ee::s03::f_001c8930__generated,
        0
    );

    oc933_fake!(
        oc933_fake_resize_text,
        OC933_PREV_RTW,
        0x001c_70f0,
        ee::s03::f_001c70f0__generated,
        0
    );

    oc933_fake!(
        oc933_fake_adjust_layer,
        OC933_PREV_ADL,
        0x001c_9cd0,
        ee::s03::f_001c9cd0__generated,
        0
    );

    pub(crate) fn oc933_install() {
        fakes::hook(
            addr_of_mut!(ee::s03::OVERRIDE_001C6D30),
            oc933_fake_layout_text_entry,
            &OC933_PREV_LTE,
        );
        fakes::hook(
            addr_of_mut!(ee::s03::OVERRIDE_001C8050),
            oc933_fake_set_text_from_desc,
            &OC933_PREV_STFD,
        );
        fakes::hook(
            addr_of_mut!(ee::s03::OVERRIDE_001C8320),
            oc933_fake_measure_desc,
            &OC933_PREV_MD,
        );
        fakes::hook(
            addr_of_mut!(ee::s03::OVERRIDE_001C7620),
            oc933_fake_compute_bg_scale,
            &OC933_PREV_CBS,
        );
        fakes::hook(
            addr_of_mut!(ee::s03::OVERRIDE_001C78C0),
            oc933_fake_position_bg,
            &OC933_PREV_PBG,
        );
        fakes::hook(
            addr_of_mut!(ee::s03::OVERRIDE_001C8930),
            oc933_fake_set_widget_align,
            &OC933_PREV_SWA,
        );
        fakes::hook(
            addr_of_mut!(ee::s03::OVERRIDE_001C70F0),
            oc933_fake_resize_text,
            &OC933_PREV_RTW,
        );
        fakes::hook(
            addr_of_mut!(ee::s03::OVERRIDE_001C9CD0),
            oc933_fake_adjust_layer,
            &OC933_PREV_ADL,
        );
    }

    /// A vtable at `vt` whose slots `offs` hold `{delta, FAKE + 0x10 * k}`.
    pub(crate) fn oc933_vtable(c: &mut Cpu, vt: u32, offs: &[u32], delta: u16) {
        for (k, off) in offs.iter().enumerate() {
            c.bus.write16(vt + off, delta);
            c.bus.write32(vt + off + 4, FAKE + 0x10 * k as u32);
        }
    }

    /// A widget at `at` with its own vtable (slots 0x40 setStatic, 0x48
    /// setVisible, 0xa0 size) and random words in `+0..0x60`.
    pub(crate) fn oc933_widget(c: &mut Cpu, r: &mut Rng, at: u32, delta: u16) {
        fill(c, r, at, 0x18);
        let vt = at + 0x1000;
        c.bus.write32(at + 8, vt);
        oc933_vtable(c, vt, &[0x40, 0x48, 0xa0], delta);
    }

    // -- 0x001c7388 cFEPopupConfirm_LayoutOptions ----------------------

    #[test]
    fn c_fe_popup_confirm_layout_options_matches() {
        // Option counts 0..6 (flag 8 set / cleared, +0x70 shown or hidden,
        // used and unused widgets), absent widgets, wider / narrower
        // measured widths, and both answers of the text-entry layout.
        check(
            ee::s03::f_001c7388__generated,
            c_fe_popup_confirm_layout_options,
            140,
            &|c, seed| {
                oc933_install();
                let mut r = fakes::machine(c, seed, 0x1c7388, 16);
                c.bus.write32(OC933_CTRL, OC933_MAGIC);
                c.bus
                    .write32(OC933_CTRL + 4, if seed % 2 == 0 { 0 } else { 5 });
                let this = DATA + 0x1000;
                let info = DATA + 0x2000;
                let bg = DATA + 0x2400;
                let counts = [0u32, 1, 2, 3, 4, 5, 6];
                let count = counts[(seed as usize / 2) % counts.len()];
                c.g[A0][0] = sx(this);
                c.g[A1][0] = sx(info);
                c.bus.write32(info, count);
                fill(c, &mut r, info + 4, 0x40);
                fill(c, &mut r, this + 0x260, 4);
                c.bus.write32(this + 0x264, r.f32(20.0));
                c.bus.write32(this + 0x29c, r.f32(100.0));
                c.bus.write32(this + 0x6c, bg);
                c.bus.write32(bg + 0x90, r.next_u32());
                let shown = DATA + 0x2800;
                oc933_widget(c, &mut r, shown, 0);
                c.bus.write32(this + 0x70, shown);
                for i in 0..5u32 {
                    let present = (seed >> (i + 1)) & 3 != 0;
                    let w = DATA + 0x3000 + 0x100 * i;
                    c.bus
                        .write32(this + 0x90 + 4 * i, if present { w } else { 0 });
                    if present {
                        oc933_widget(c, &mut r, w, (4 * (seed % 3)) as u16);
                    }
                }
                // The measured item size the faked `MeasureDesc` leaves on the stack.
                let frame = c.g[SP][0] as u32 - 0xa0;
                c.bus.write32(frame + 0x18, r.f32(100.0));
                fill(c, &mut r, frame, 4);
            },
        );
    }

    // -- 0x001c7c20 cFEPopupConfirm_LayoutFrame ------------------------


    // -- 0x001c8a38 cFEPopupConfirm_ResetLayout ------------------------


    // -- 0x001c9cd0 cFEPopupConfirm_AdjustDrawLayer --------------------



    /// The fakes' gate word and its magic (both machines of a diff get their own).
    pub(crate) const OC934_CTRL: u32 = DATA + 0x2f_1000;

    pub(crate) const OC934_MAGIC: u32 = 0x4f43_3934;

    /// Per-run salt of the fakes' dice and the count of fake calls so far.
    pub(crate) const OC934_SALT: u32 = OC934_CTRL + 4;

    pub(crate) const OC934_CALLS: u32 = OC934_CTRL + 8;

    /// The widget every object lookup returns, and its vtable.
    pub(crate) const OC934_OBJ: u32 = DATA + 0x2f_2000;

    pub(crate) const OC934_VT: u32 = DATA + 0x2f_3000;

    /// A fake callee: the logged fake call, then the result the function under
    /// test branches on. Lookups return null, keys report absent or disabled
    /// about a quarter of the time (a die per call, salted per run).
    pub(crate) fn oc934_fake(c: &mut Cpu, addr: u32) {
        let ra = c.g[RA][0] as u32;
        let (a1, a2) = (c.g[A1][0] as u32, c.g[A2][0] as u32);
        let n = c.bus.read32(OC934_CALLS);
        c.bus.write32(OC934_CALLS, n + 1);
        let salt = c.bus.read32(OC934_SALT) as u64;
        let roll = fakes::mix(salt << 20 ^ n as u64) & 3;
        fakes::fake(c, addr, ra);
        if c.pc != ra {
            return;
        }
        match addr {
            // cUIScreen_getObjectByHashName
            0x0039_d860 => c.g[V0][0] = if roll == 0 { 0 } else { OC934_OBJ as u64 },
            // cKeyboardPopup_GetKeyWidgetName: a name, or no such key.
            0x001c_d0d8 => {
                c.bus.write8(a2, b'k');
                c.bus.write8(a2 + 1, 0);
                c.g[V0][0] = (roll != 0) as u64;
            }
            // cKeyboardPopup_IsKeyEnabled
            0x001c_e560 => c.g[V0][0] = (roll != 0) as u64,
            // cUIScreen_getFrameByLabel: 0xffff means no such frame.
            0x0039_c778 => c.g[V0][0] = if roll == 0 { 0xffff } else { 3 },
            // Font::Measure: ten units per character, into rect.w (+8).
            0x0039_1fb0 => {
                let mut len = 0u32;
                while len < 255 && c.bus.read8(a1 + len) != 0 {
                    len += 1;
                }
                c.bus.write32(a2 + 8, (10.0f32 * len as f32).to_bits());
            }
            _ => {}
        }
    }

    macro_rules! oc934_fakes {
        ($install:ident; $(($fake:ident, $prev:ident, $slot:expr, $gen:expr, $addr:expr)),* $(,)?) => {
            $(
                static $prev: AtomicUsize = AtomicUsize::new(0);
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(OC934_CTRL) != OC934_MAGIC {
                        return fakes::fall_back(c, &$prev, $gen);
                    }
                    oc934_fake(c, $addr);
                }
            )*
            fn $install() {
                use std::ptr::addr_of_mut;
                $( fakes::hook(addr_of_mut!($slot), $fake, &$prev); )*
            }
        };
    }

    oc934_fakes!(
        oc934_install;
        (oc934_fake_317e98, OC934_PREV_317E98, ee::s10::OVERRIDE_00317E98, ee::s10::f_00317e98__generated, 0x0031_7e98),
        (oc934_fake_3180b8, OC934_PREV_3180B8, ee::s10::OVERRIDE_003180B8, ee::s10::f_003180b8__generated, 0x0031_80b8),
        (oc934_fake_198af0, OC934_PREV_198AF0, ee::s03::OVERRIDE_00198AF0, ee::s03::f_00198af0__generated, 0x0019_8af0),
        (oc934_fake_417828, OC934_PREV_417828, ee::s15::OVERRIDE_00417828, ee::s15::f_00417828__generated, 0x0041_7828),
        (oc934_fake_39d860, OC934_PREV_39D860, ee::s13::OVERRIDE_0039D860, ee::s13::f_0039d860__generated, 0x0039_d860),
        (oc934_fake_39c778, OC934_PREV_39C778, ee::s13::OVERRIDE_0039C778, ee::s13::f_0039c778__generated, 0x0039_c778),
        (oc934_fake_39c870, OC934_PREV_39C870, ee::s13::OVERRIDE_0039C870, ee::s13::f_0039c870__generated, 0x0039_c870),
        (oc934_fake_3a0c50, OC934_PREV_3A0C50, ee::s13::OVERRIDE_003A0C50, ee::s13::f_003a0c50__generated, 0x003a_0c50),
        (oc934_fake_3a0e90, OC934_PREV_3A0E90, ee::s13::OVERRIDE_003A0E90, ee::s13::f_003a0e90__generated, 0x003a_0e90),
        (oc934_fake_3a1000, OC934_PREV_3A1000, ee::s13::OVERRIDE_003A1000, ee::s13::f_003a1000__generated, 0x003a_1000),
        (oc934_fake_3a04f0, OC934_PREV_3A04F0, ee::s13::OVERRIDE_003A04F0, ee::s13::f_003a04f0__generated, 0x003a_04f0),
        (oc934_fake_391fb0, OC934_PREV_391FB0, ee::s12::OVERRIDE_00391FB0, ee::s12::f_00391fb0__generated, 0x0039_1fb0),
        (oc934_fake_1cd0d8, OC934_PREV_1CD0D8, ee::s04::OVERRIDE_001CD0D8, ee::s04::f_001cd0d8__generated, 0x001c_d0d8),
        (oc934_fake_1cd9a0, OC934_PREV_1CD9A0, ee::s04::OVERRIDE_001CD9A0, ee::s04::f_001cd9a0__generated, 0x001c_d9a0),
        (oc934_fake_1ce520, OC934_PREV_1CE520, ee::s04::OVERRIDE_001CE520, ee::s04::f_001ce520__generated, 0x001c_e520),
        (oc934_fake_1ce560, OC934_PREV_1CE560, ee::s04::OVERRIDE_001CE560, ee::s04::f_001ce560__generated, 0x001c_e560),
        (oc934_fake_1ce4c8, OC934_PREV_1CE4C8, ee::s04::OVERRIDE_001CE4C8, ee::s04::f_001ce4c8__generated, 0x001c_e4c8),
        (oc934_fake_1cd020, OC934_PREV_1CD020, ee::s04::OVERRIDE_001CD020, ee::s04::f_001cd020__generated, 0x001c_d020),
        (oc934_fake_1ccf70, OC934_PREV_1CCF70, ee::s04::OVERRIDE_001CCF70, ee::s04::f_001ccf70__generated, 0x001c_cf70),
        (oc934_fake_1ccf00, OC934_PREV_1CCF00, ee::s04::OVERRIDE_001CCF00, ee::s04::f_001ccf00__generated, 0x001c_cf00),
        (oc934_fake_1cb418, OC934_PREV_1CB418, ee::s04::OVERRIDE_001CB418, ee::s04::f_001cb418__generated, 0x001c_b418),
        (oc934_fake_1cce98, OC934_PREV_1CCE98, ee::s04::OVERRIDE_001CCE98, ee::s04::f_001cce98__generated, 0x001c_ce98),
        (oc934_fake_1ccc30, OC934_PREV_1CCC30, ee::s04::OVERRIDE_001CCC30, ee::s04::f_001ccc30__generated, 0x001c_cc30),
        (oc934_fake_1cd708, OC934_PREV_1CD708, ee::s04::OVERRIDE_001CD708, ee::s04::f_001cd708__generated, 0x001c_d708),
    );

    /// A scrambled machine with the game image, the fakes' gate open and the
    /// shared widget (random contents, vtable `OC934_VT` whose slots +0x48,
    /// +0x58, +0xa0 and +0xa8 are fake methods).
    pub(crate) fn oc934_machine(c: &mut Cpu, seed: u32, salt: u64, calls: u32) -> Rng {
        oc934_install();
        let mut r = fakes::machine(c, seed, salt, calls);
        elf_image(c);
        c.bus.write32(OC934_CTRL, OC934_MAGIC);
        c.bus.write32(OC934_SALT, r.next_u32());
        c.bus.write32(OC934_CALLS, 0);
        fill(c, &mut r, OC934_OBJ, 0x40);
        c.bus.write32(OC934_OBJ + 8, OC934_VT);
        for (i, off) in [0x48u32, 0x58, 0xa0, 0xa8].into_iter().enumerate() {
            let delta = (r.next_u32() as i16 as i32 & !3) as u32;
            c.bus.write16(OC934_VT + off, delta as u16);
            c.bus.write32(OC934_VT + off + 4, FAKE + 0x10 * i as u32);
        }
        r
    }

    pub(crate) fn oc934_put_str(c: &mut Cpu, at: u32, s: &[u8]) {
        for (i, b) in s.iter().enumerate() {
            c.bus.write8(at + i as u32, *b);
        }
        c.bus.write8(at + s.len() as u32, 0);
    }

    pub(crate) fn oc934_text(r: &mut Rng, len: u32) -> Vec<u8> {
        (0..len).map(|_| b'a' + (r.next_u32() % 26) as u8).collect()
    }


    /// Scroll window: window text, margins and direction vary; the measured
    /// width is ten units per character (a fake), so the fit loops end.
    #[test]
    fn c_keyboard_popup_update_scroll_window_matches() {
        covered(
            ee::s04::f_001cc8d8__generated,
            c_keyboard_popup_update_scroll_window,
            160,
            &|c, seed| {
                let mut r = oc934_machine(c, seed, 0x001c_c8d8, 24);
                let this = DATA + 0x1000;
                let len = [0u32, 3, 8, 14, 20][((seed / 2) % 5) as usize];
                let text = oc934_text(&mut r, len);
                oc934_put_str(c, this + 0x74, &text);
                for i in 0..0x40 {
                    c.bus.write8(this + 0xb4 + i, 0);
                }
                let start = if len == 0 {
                    0
                } else {
                    r.next_u32() % (len / 2 + 1)
                };
                let end = start + r.next_u32() % (len - start + 1);
                c.bus.write32(this + 0x138, start);
                c.bus.write32(this + 0x13c, end);
                let cursor = if (seed / 10) % 2 == 0 {
                    len
                } else {
                    r.next_u32() % (len + 1)
                };
                c.bus.write32(this + 0x134, cursor);
                c.bus.write32(this + 0x60, len + (seed / 3) % 3);
                c.bus.write32(this + 0x40, DATA + 0x5000);
                let width = [40.0f32, 90.0, 160.0, 400.0][((seed / 5) % 4) as usize];
                let margin = [0.0f32, 6.0, 12.0][((seed / 7) % 3) as usize];
                c.bus.write32(this + 0x3f4, width.to_bits());
                c.bus.write32(this + 0x400, margin.to_bits());
                c.g[A0][0] = this as u64;
                c.g[A1][0] = (seed & 1) as u64;
            },
        );
    }

    /// Cursor: text object found or not, character under the cursor (none,
    /// letter, space), masked or plain text.
    #[test]
    fn c_keyboard_popup_update_cursor_matches() {
        covered(
            ee::s04::f_001ccc30__generated,
            c_keyboard_popup_update_cursor,
            120,
            &|c, seed| {
                let mut r = oc934_machine(c, seed, 0x001c_cc30, 14);
                let this = DATA + 0x1000;
                fill(c, &mut r, this + 0x3e8, 0x20);
                let cursor = r.next_u32() % 18;
                let start = r.next_u32() % (cursor + 1);
                let mut text = oc934_text(&mut r, 20);
                text[cursor as usize] = [0u8, b'a', b' ', b'@', b'Z'][(seed % 5) as usize];
                // The text ends at the cursor character when it is NUL.
                oc934_put_str(c, this + 0x74, &text);
                c.bus.write8(this + 0x74 + cursor, text[cursor as usize]);
                let plain = oc934_text(&mut r, 20);
                oc934_put_str(c, this + 0xb4, &plain);
                let masked = oc934_text(&mut r, 20);
                oc934_put_str(c, this + 0xf4, &masked);
                c.bus.write32(this + 0x70, (seed / 5) % 2);
                c.bus.write32(this + 0x134, cursor);
                c.bus.write32(this + 0x138, start);
                c.bus.write32(this + 0x40, DATA + 0x5000);
                c.g[A0][0] = this as u64;
            },
        );
    }

    /// Transition in: first or not, caps state, keyboard type, which key-set
    /// objects exist, and which initial text (text, text id, wide string,
    /// string object or the empty default) is given.
    #[test]
    fn c_keyboard_popup_transition_in_matches() {
        covered(
            ee::s04::f_001cd348__generated,
            c_keyboard_popup_transition_in,
            192,
            &|c, seed| {
                let mut r = oc934_machine(c, seed, 0x001c_d348, 16);
                let this = DATA + 0x1000;
                fill(c, &mut r, this, 0x110);
                let ty = [1u32, 0, 2, 3, u32::MAX, 9][(seed % 6) as usize];
                let bits = seed / 6;
                c.bus.write32(this + 0x43c, ty);
                c.bus.write32(this + 0x40, DATA + 0x5000);
                for (k, off) in [0x48u32, 0x4c, 0x50].into_iter().enumerate() {
                    let have = (r.next_u32() >> k) & 1;
                    c.bus
                        .write32(this + off, if have != 0 { OC934_OBJ } else { 0 });
                }
                c.bus
                    .write32(GAME_GP_300, if bits & 1 != 0 { DATA + 0x7000 } else { 0 });
                c.bus.write32(DATA + 0x7000 + 0x88, r.next_u32());
                c.bus.write32(this + 0x418, (bits >> 1) & 1);
                c.bus.write32(
                    this + 0x42c,
                    if bits & 4 != 0 { r.next_u32() | 1 } else { 0 },
                );
                c.bus
                    .write32(this + 0x428, if bits & 8 != 0 { DATA + 0x6100 } else { 0 });
                c.bus.write32(this + 0x424, DATA + 0x6008);
                c.bus.write32(DATA + 0x6000, (bits >> 4) & 1);
                c.g[A0][0] = this as u64;
                c.g[A1][0] = (seed % 24 != 7) as u64;
            },
        );
    }

    /// `gp + 0x300`: the pointer to the game-wide control block whose flag
    /// word (+0x88) gives the caps state.
    pub(crate) const GAME_GP_300: u32 = crate::difftest::GAME_GP + 0x300;

    /// Refresh keys: 84 keys, each present or absent, plain or special, enabled
    /// or not, with and without its text and frame objects.
    #[test]
    fn c_keyboard_popup_refresh_keys_matches() {
        covered(
            ee::s04::f_001cd708__generated,
            c_keyboard_popup_refresh_keys,
            24,
            &|c, seed| {
                let mut r = oc934_machine(c, seed, 0x001c_d708, 300);
                let this = DATA + 0x1000;
                c.bus
                    .write32(this + 0x40, if seed % 12 == 0 { 0 } else { DATA + 0x5000 });
                c.bus.write32(this + 0x68, r.next_u32() & 1);
                c.bus.write32(this + 0x6c, r.next_u32() & 1);
                c.bus.write32(this + 0x140, r.next_u32() % 84);
                c.bus.write32(
                    this + 0x43c,
                    if seed % 3 == 0 { 1 } else { r.next_u32() % 3 },
                );
                c.g[A0][0] = this as u64;
            },
        );
    }

    /// The popup object (0x360 bytes) in the fixture area.
    pub(crate) const POPUP_937: u32 = DATA + 0x20_0000;

    /// Gate word of the LayoutTitle fakes, in the machine's own RAM.
    pub(crate) const LAYOUT_TITLE_GATE_937: u32 = DATA + 0x2e_0000;

    pub(crate) const LAYOUT_TITLE_MAGIC_937: u32 = 0x9370_0c0d;

    pub(crate) static PREV_SET_TEXT_937: AtomicUsize = AtomicUsize::new(0);

    pub(crate) static PREV_ACCUMULATE_937: AtomicUsize = AtomicUsize::new(0);

    pub(crate) static PREV_SET_WIDGET_ALIGN_937: AtomicUsize = AtomicUsize::new(0);

    /// SetTextFromDesc (0x1c8050) with the gate on: returns at once. With the
    /// gate off it runs the body found in the slot when it was hooked.
    pub(crate) fn layout_title_set_text_fake_937(c: &mut Cpu) {
        if c.bus.read32(LAYOUT_TITLE_GATE_937) != LAYOUT_TITLE_MAGIC_937 {
            return fall_back(c, &PREV_SET_TEXT_937, ee::s03::f_001c8050__generated);
        }
        abi::ret(c);
    }

    /// AccumulateSize (0x1c9b68) with the gate on: returns at once.
    pub(crate) fn layout_title_accumulate_fake_937(c: &mut Cpu) {
        if c.bus.read32(LAYOUT_TITLE_GATE_937) != LAYOUT_TITLE_MAGIC_937 {
            return fall_back(c, &PREV_ACCUMULATE_937, ee::s03::f_001c9b68__generated);
        }
        abi::ret(c);
    }

    /// SetWidgetAlign (0x1c8930) with the gate on: returns at once.
    pub(crate) fn layout_title_set_widget_align_fake_937(c: &mut Cpu) {
        if c.bus.read32(LAYOUT_TITLE_GATE_937) != LAYOUT_TITLE_MAGIC_937 {
            return fall_back(
                c,
                &PREV_SET_WIDGET_ALIGN_937,
                ee::s03::f_001c8930__generated,
            );
        }
        abi::ret(c);
    }

    /// Puts the three gated fakes in their override slots (once per process).
    pub(crate) fn layout_title_install_937() {
        hook(
            addr_of_mut!(ee::s03::OVERRIDE_001C8050),
            layout_title_set_text_fake_937,
            &PREV_SET_TEXT_937,
        );
        hook(
            addr_of_mut!(ee::s03::OVERRIDE_001C9B68),
            layout_title_accumulate_fake_937,
            &PREV_ACCUMULATE_937,
        );
        hook(
            addr_of_mut!(ee::s03::OVERRIDE_001C8930),
            layout_title_set_widget_align_fake_937,
            &PREV_SET_WIDGET_ALIGN_937,
        );
    }





    #[test]
    fn c_fe_popup_confirm_layout_text_entry_box_matches() {
        check(
            ee::s03::f_001c7eb0__generated,
            c_fe_popup_confirm_layout_text_entry_box,
            16,
            &|c, seed| {
                let mut r = fakes::machine_rt(c, seed, 0x1c7eb0, 0);
                let vt = fakes::vtable(c, &mut r, &[0xa0, 0xa8]);
                fill(c, &mut r, POPUP_937, 0xd8);
                let o80 = POPUP_937 + 0x1000;
                let o6c = POPUP_937 + 0x1100;
                let o84 = POPUP_937 + 0x1200;
                let o8c = POPUP_937 + 0x1300;
                for o in [o80, o6c, o84, o8c] {
                    fill(c, &mut r, o, 0x40);
                }
                c.bus.write32(o80 + 8, vt);
                c.bus.write32(POPUP_937 + 0x80, o80);
                c.bus.write32(POPUP_937 + 0x6c, o6c);
                c.bus.write32(POPUP_937 + 0x84, o84);
                c.bus
                    .write32(POPUP_937 + 0x8c, if seed % 2 == 0 { 0 } else { o8c });
                c.bus.write32(o8c + 0x4, 0);
                c.g[A0][0] = POPUP_937 as u64;
            },
        );
    }

    #[test]
    fn c_fe_popup_confirm_desc_to_string_matches() {
        check(
            ee::s03::f_001c80e8__generated,
            c_fe_popup_confirm_desc_to_string,
            20,
            &|c, seed| {
                let mut r = fakes::machine_rt(c, seed, 0x1c80e8, 2);
                elf_image(c);
                let desc = POPUP_937 + 0x2000;
                let text = POPUP_937 + 0x2100;
                let dst = POPUP_937 + 0x2200;
                let ty = match seed % 5 {
                    4 => 9,
                    k => k,
                };
                c.bus.write32(desc, ty);
                c.bus.write32(desc + 4, text);
                c.bus.write16(text, 0x41);
                c.bus.write16(text + 2, 0x42);
                c.bus.write16(text + 4, 0);
                c.bus.write8(text + 8, 0);
                let vt = fakes::vtable(c, &mut r, &[0x20]);
                let world = POPUP_937 + 0x3000;
                let obj = POPUP_937 + 0x3100;
                c.bus.write32(GAME_GP.wrapping_sub(0x848), world);
                c.bus.write32(world + 0x8c, obj);
                c.bus.write32(obj + 4, vt);
                c.g[A0][0] = POPUP_937 as u64;
                c.g[A1][0] = dst as u64;
                c.g[A2][0] = desc as u64;
            },
        );
    }

    #[test]
    fn c_fe_popup_confirm_measure_desc_matches() {
        check(
            ee::s03::f_001c8320__generated,
            c_fe_popup_confirm_measure_desc,
            16,
            &|c, seed| {
                let mut r = fakes::machine_rt(c, seed, 0x1c8320, 2);
                elf_image(c);
                let text = POPUP_937 + 0x3000;
                fill(c, &mut r, text, 0x40);
                let desc = POPUP_937 + 0x2000;
                let ty = match seed % 5 {
                    4 => 9,
                    k => k,
                };
                c.bus.write32(desc, ty);
                c.bus.write32(desc + 4, POPUP_937 + 0x2100);
                let vt = fakes::vtable(c, &mut r, &[0x20]);
                let world = POPUP_937 + 0x4000;
                let obj = POPUP_937 + 0x4100;
                c.bus.write32(GAME_GP.wrapping_sub(0x848), world);
                c.bus.write32(world + 0x8c, obj);
                c.bus.write32(obj + 4, vt);
                c.g[A0][0] = POPUP_937 as u64;
                c.g[A1][0] = text as u64;
                c.g[A2][0] = desc as u64;
                c.g[A3][0] = (POPUP_937 + 0x2800) as u64;
            },
        );
    }

    #[test]
    fn c_fe_popup_confirm_layout_title_matches() {
        check(
            ee::s03::f_001c8678__generated,
            c_fe_popup_confirm_layout_title,
            16,
            &|c, seed| {
                layout_title_install_937();
                let mut r = fakes::machine_rt(c, seed, 0x1c8678, 3);
                c.bus.write32(LAYOUT_TITLE_GATE_937, LAYOUT_TITLE_MAGIC_937);
                elf_image(c);
                fill(c, &mut r, POPUP_937, 0xd8);
                let text = POPUP_937 + 0x3000;
                fill(c, &mut r, text, 0x40);
                let vt = fakes::vtable(c, &mut r, &[0x48]);
                c.bus.write32(text + 8, vt);
                c.bus
                    .write32(POPUP_937 + 0x7c, if seed % 7 == 0 { 0 } else { text });
                c.bus
                    .write32(POPUP_937 + 0x2cc, if seed % 3 == 0 { 0 } else { 1 });
                let info = POPUP_937 + 0x2000;
                c.bus
                    .write32(info + 0xc, [0u32, 1, 2, 3][(seed % 4) as usize]);
                c.bus.write32(info + 0x10, POPUP_937 + 0x2100);
                c.g[A0][0] = POPUP_937 as u64;
                c.g[A1][0] = info as u64;
            },
        );
    }

    #[test]
    fn c_fe_popup_confirm_set_widget_align_matches() {
        check(
            ee::s03::f_001c8930__generated,
            c_fe_popup_confirm_set_widget_align,
            300,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x001c_8930, 0);
                let obj = DATA + 0x20_0000;
                // Every state 0..23 (so 9/10, 17/18 and the no-move cases),
                // the alignment equal to it for half the seeds, and t zero
                // for a quarter of them.
                let state = seed % 24;
                let old = if seed % 2 == 0 {
                    state
                } else {
                    r.next_u32() % 64
                };
                let vt = fakes::vtable(c, &mut r, &[0xa0]);
                let word = (r.next_u32() & !(0x3f << 13)) | (old << 13);
                c.bus.write32(obj + 0x14, word);
                c.bus.write32(obj + 8, vt);
                for k in 0..3 {
                    c.bus.write32(obj + 0x44 + 4 * k, r.edge_f32());
                }
                c.g[A1][0] = obj as u64;
                c.g[A2][0] = (state as u64) | ((r.next_u32() as u64) << 8);
                c.f[12] = if seed % 4 == 0 { 0 } else { r.edge_f32() };
            },
        );
    }






    /// The world pointer the reward gallery code reads at `gp - 0x848`.
    pub(crate) const WORLD: u32 = DATA + 0x2000;


    #[test]
    fn keyboard_popup_append_quick_message_matches() {
        check(
            ee::s04::f_001ce5e0__generated,
            keyboard_popup_append_quick_message,
            40,
            &|c, seed| {
                elf_image(c);
                let _ = machine_rt(c, seed, 0x1c_e5e0, 2);
                c.bus.write32(GAME_GP.wrapping_sub(0x848), WORLD);
                let this = DATA + 0x100;
                c.bus.write8(this + 0x74, b'o');
                c.bus.write8(this + 0x75, 0);
                c.bus.write32(this + 0x60, 0x20 + seed % 8);
                c.g[A0][0] = sx(this);
                c.g[A1][0] = (seed % 0x54) as u64;
            },
        );
    }


    use crate::difftest::fakes::LOG_RESULTS;

    /// Gate word and magic of this module's fakes (own words, so other tests
    /// that reach the same slots fall through to the real bodies).
    pub(crate) const OC971_CTRL: u32 = DATA + 0xe_7100;

    pub(crate) const OC971_MAGIC: u32 = 0x0971_f00d;

    pub(crate) const OC971_SELF: u32 = DATA + 0x9_0000;

    pub(crate) const OC971_TEXT: u32 = DATA + 0x9_1000;

    pub(crate) const OC971_P1: u32 = DATA + 0x9_2000;

    pub(crate) const OC971_Q: u32 = DATA + 0x9_2100;

    pub(crate) const OC971_A1: u32 = DATA + 0x9_2200;

    pub(crate) const OC971_TBL: u32 = DATA + 0x9_2300;

    pub(crate) const OC971_FONT: u32 = DATA + 0x9_2400;

    pub(crate) const OC971_VT: u32 = DATA + 0x9_3000;

    pub(crate) const OC971_STR: u32 = DATA + 0x9_4000;

    /// The ellipsis string `D_004A1BD0` in the game image.
    pub(crate) const OC971_DOTS: u32 = 0x004a_1bd0;

    /// Width of one character in the fake `Font_MeasureText`.
    pub(crate) const OC971_CHAR_W: f32 = 4.0;

    pub(crate) fn oc971_strlen(c: &mut Cpu, mut p: u32) -> u32 {
        let mut n = 0;
        while c.bus.read8(p) != 0 && n < 4096 {
            p += 1;
            n += 1;
        }
        n
    }

    /// Logged `Font_MeasureText(font, str, out, 0)`: writes the measured width
    /// (characters times a fixed width) to `out[2]` like the real one does.
    pub(crate) fn oc971_fake_measure(c: &mut Cpu) {
        if c.bus.read32(OC971_CTRL) != OC971_MAGIC {
            return fakes::fall_back(c, &OC971_PREV_MEASURE, ee::s12::f_00391fb0__generated);
        }
        let ra = c.g[RA][0] as u32;
        let s = c.g[A1][0] as u32;
        let out = c.g[A2][0] as u32;
        fakes::fake(c, 0x0039_1fb0, ra);
        if c.pc != ra {
            return;
        }
        let w = oc971_strlen(c, s) as f32 * OC971_CHAR_W;
        c.bus.write32(out + 8, w.to_bits());
    }

    pub(crate) static OC971_PREV_MEASURE: AtomicUsize = AtomicUsize::new(0);

    /// Logged `UIText_SetString(text, str)`.
    pub(crate) fn oc971_fake_set_string(c: &mut Cpu) {
        if c.bus.read32(OC971_CTRL) != OC971_MAGIC {
            return fakes::fall_back(c, &OC971_PREV_SET_STRING, ee::s13::f_003a0c50__generated);
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, 0x003a_0c50, ra);
    }

    pub(crate) static OC971_PREV_SET_STRING: AtomicUsize = AtomicUsize::new(0);

    pub(crate) fn oc971_world(c: &mut Cpu, seed: u32) {
        fakes::hook(
            addr_of_mut!(ee::s12::OVERRIDE_00391FB0),
            oc971_fake_measure,
            &OC971_PREV_MEASURE,
        );
        fakes::hook(
            addr_of_mut!(ee::s13::OVERRIDE_003A0C50),
            oc971_fake_set_string,
            &OC971_PREV_SET_STRING,
        );
        let mut r: Rng = fakes::machine_rt(c, seed, 0x1ca6a0, 4);
        elf_image(c);
        c.bus.write32(OC971_CTRL, OC971_MAGIC);
        fill(c, &mut r, OC971_SELF, 0x340);
        fill(c, &mut r, OC971_TEXT, 0x80);
        c.bus.write32(OC971_SELF + 0x328, 64);
        // text -> +0x5c -> +0xd0 -> +0x10 -> +8 -> table[(text+0x74 & 3) * 12 + 0xc] = font
        c.bus.write32(OC971_TEXT + 0x8, OC971_VT);
        c.bus.write32(OC971_TEXT + 0x50, r.f32(3.0));
        c.bus.write32(OC971_TEXT + 0x54, r.f32(3.0));
        c.bus.write32(OC971_TEXT + 0x58, r.f32(3.0));
        c.bus.write32(OC971_TEXT + 0x5c, OC971_P1);
        c.bus.write32(OC971_P1 + 0xd0, OC971_Q);
        c.bus.write32(OC971_Q + 0x10, OC971_A1);
        c.bus.write32(OC971_A1 + 8, OC971_TBL);
        for k in 0..4 {
            c.bus.write32(OC971_TBL + 12 * k + 0xc, OC971_FONT);
        }
        fill(c, &mut r, OC971_FONT, 0x40);
        // The vtable method at 0xa0 is a logged fake (the size is on the stack).
        c.bus.write16(OC971_VT + 0xa0, (r.next_u32() & 0x3c) as u16);
        c.bus.write32(OC971_VT + 0xa4, fakes::FAKE);
        // The string: seed picks length 0, short (fits), or long (gets cut).
        let len = match seed % 6 {
            0 => 0,
            1 => 1,
            2 => 3,
            3 => 12,
            4 => 30,
            _ => 3 + r.next_u32() % 50,
        };
        for i in 0..len {
            c.bus
                .write8(OC971_STR + i, b'a' + (r.next_u32() % 26) as u8);
        }
        c.bus.write8(OC971_STR + len, 0);
        // `size.x` (the callee's out slot at sp-0xc0+0x10): the ellipsis width
        // plus at least 1.0, plus room for 0..15 characters.
        let dots = oc971_strlen(c, OC971_DOTS) as f32 * OC971_CHAR_W;
        let room =
            (dots + 1.0) + OC971_CHAR_W * (r.next_u32() % 16) as f32 + (r.next_u32() % 4) as f32;
        let sp0 = c.g[SP][0] as u32;
        c.bus.write32(sp0.wrapping_sub(0xc0) + 0x10, room.to_bits());
        c.g[A0][0] = OC971_SELF as u64;
        c.g[A1][0] = OC971_TEXT as u64;
        c.g[A2][0] = OC971_STR as u64;
    }

    /// `CheckAndFixTextEntry`: the string fits (set as is), is cut and gets the
    /// ellipsis, or is empty; also unwinds out of any logged call. Callees:
    /// real allocator, `strlen`/`strcpy`/`strcat`, `UIText_GetFont`; faked
    /// (gated): the text vtable's size method, `Font_MeasureText`,
    /// `UIText_SetString`.
    #[test]
    fn oc971_check_and_fix_text_entry_matches() {
        covered(
            ee::s03::f_001ca6a0__generated,
            oc971_check_and_fix_text_entry,
            48,
            &oc971_world,
        );
    }

    /// Both arms really run: the loop's measure call (return `0x1ca814`) and
    /// both `UIText_SetString` calls (`0x1ca854` cut copy, `0x1ca868` original).
    #[test]
    fn oc971_check_and_fix_text_entry_paths() {
        fakes::check_reaching(
            ee::s03::f_001ca6a0__generated,
            oc971_check_and_fix_text_entry,
            48,
            &[0x001c_a814, 0x001c_a854, 0x001c_a868],
            &oc971_world,
        );
    }

    // Fixture layout (clear of the test allocator's DATA+0x40000..0x80000 arena
    // and of the fakes' call log at DATA+0x100000).
    pub(crate) const OC972_SELF: u32 = DATA + 0x1_0000;

    pub(crate) const OC972_TEXT_A: u32 = DATA + 0x1_1000;

    pub(crate) const OC972_TEXT_B: u32 = DATA + 0x1_2000;

    pub(crate) const OC972_VT: u32 = DATA + 0x1_3000;

    pub(crate) const OC972_F1: u32 = DATA + 0x1_3400;

    pub(crate) const OC972_F2: u32 = DATA + 0x1_3500;

    pub(crate) const OC972_F3: u32 = DATA + 0x1_3600;

    pub(crate) const OC972_F4: u32 = DATA + 0x1_3700;

    pub(crate) const OC972_FONT: u32 = DATA + 0x1_4000;

    pub(crate) const OC972_GLYPHS: u32 = DATA + 0x1_4100;

    pub(crate) const OC972_ITEM: u32 = DATA + 0x1_5000;

    pub(crate) const OC972_STRW: u32 = DATA + 0x1_5100;

    pub(crate) const OC972_STRN: u32 = DATA + 0x1_5300;

    pub(crate) const OC972_OUT: u32 = DATA + 0x1_5400;

    pub(crate) const OC972_WORLD: u32 = DATA + 0x1_5500;

    pub(crate) const OC972_OBJ: u32 = DATA + 0x1_5600;

    pub(crate) const OC972_TVT: u32 = DATA + 0x1_5700;

    /// Machine with the allocator runtime, the string-table object chain
    /// (`gp-0x848 -> +0x8c -> +4 = vtable, slot +0x20/+0x24`) and the
    /// `sprintf` format `D_004660A8`.
    pub(crate) fn oc972_base(c: &mut Cpu, seed: u32, salt: u64, calls: u32, entry: u32) -> Rng {
        let r = machine_rt(c, seed, salt, calls);
        c.pc = entry;
        c.bus.write32(GAME_GP - 0x848, OC972_WORLD);
        c.bus.write32(OC972_WORLD + 0x8c, OC972_OBJ);
        c.bus.write32(OC972_OBJ + 4, OC972_TVT);
        c.bus.write16(OC972_TVT + 0x20, 0);
        for (i, b) in b"id%d\0".iter().enumerate() {
            c.bus.write8(0x0046_60a8 + i as u32, *b);
        }
        // D_004A1C38: the escape character of the wide-string wrappers.
        c.bus.write8(GAME_GP - 0x14b8, 0x5c);
        r
    }

    /// A text box (`cUIText`) whose font chain, glyph widths and box-size
    /// method (a fake in the vtable at +0xa0/+0xa4) `UIText_GetFont`,
    /// `Font_GetCharWidth[W]` and the callers read. `font_ok = false` makes
    /// `UIText_GetFont` return null (the early exit).
    pub(crate) fn oc972_text(c: &mut Cpu, r: &mut Rng, text: u32, seed: u32, font_ok: bool) {
        let idx = seed % 4;
        c.bus.write32(text + 0x14, r.next_u32());
        c.bus.write32(text + 0x08, OC972_VT);
        c.bus.write16(OC972_VT + 0xa0, 0);
        c.bus.write32(OC972_VT + 0xa4, FAKE + 0x10);
        c.bus.write32(text + 0x5c, OC972_F1);
        c.bus.write32(OC972_F1 + 0xd0, OC972_F2);
        c.bus
            .write32(OC972_F2 + 0x10, if font_ok { OC972_F3 } else { 0 });
        c.bus.write32(OC972_F3 + 8, OC972_F4);
        c.bus.write32(text + 0x74, idx);
        for k in 0..4 {
            c.bus.write32(OC972_F4 + 12 * k + 0xc, OC972_FONT);
        }
        for k in 0..3 {
            let scale = 0.5 + (r.next_u32() % 100) as f32 / 100.0;
            c.bus.write32(text + 0x50 + 4 * k, scale.to_bits());
        }
        // Direct-indexed glyph table: min code 0, max 0x7f, width byte at +8.
        c.bus.write32(OC972_FONT, 0);
        c.bus.write32(OC972_FONT + 4, OC972_GLYPHS);
        c.bus.write32(OC972_FONT + 0xc, 0);
        c.bus.write32(OC972_FONT + 0x10, 0x7f);
        for ch in 0..0x80u32 {
            c.bus.write8(OC972_GLYPHS + 12 * ch + 8, (2 + ch % 5) as u8);
        }
    }

    /// Wide string at `at`: spaces, letters, `\r` and doubled escapes.
    pub(crate) fn oc972_wide(c: &mut Cpu, r: &mut Rng, at: u32) {
        let len = r.next_u32() % 16;
        let mut i = 0;
        while i < len {
            let ch = match r.next_u32() % 8 {
                0 | 1 => 0x20,
                2 => 0x0d,
                3 => {
                    c.bus.write16(at + 2 * i, 0x5c);
                    i += 1;
                    0x5c
                }
                _ => 0x41 + (r.next_u32() % 26) as u16,
            };
            c.bus.write16(at + 2 * i, ch);
            i += 1;
        }
        c.bus.write16(at + 2 * i, 0);
    }

    /// Narrow string at `at`: letters, spaces, `\r` and doubled backslashes.
    pub(crate) fn oc972_narrow(c: &mut Cpu, r: &mut Rng, at: u32) {
        let len = r.next_u32() % 16;
        let mut i = 0;
        while i < len {
            let ch = match r.next_u32() % 8 {
                0 | 1 => b' ',
                2 => 0x0d,
                3 => {
                    c.bus.write8(at + i, b'\\');
                    i += 1;
                    b'\\'
                }
                _ => b'A' + (r.next_u32() % 26) as u8,
            };
            c.bus.write8(at + i, ch);
            i += 1;
        }
        c.bus.write8(at + i, 0);
    }

    /// A message item `{kind, payload}` at `OC972_ITEM` by `sel`: 0 nothing,
    /// 1 wide string, 2 narrow string, 3 table id answered with a string (the
    /// fake returns `OC972_STRW`), 4 table id answered with 0 (the real leaf
    /// 0x1406c0: the `sprintf` fallback), 5 an unknown kind.
    pub(crate) fn oc972_item(c: &mut Cpu, r: &mut Rng, sel: u32) {
        oc972_wide(c, r, OC972_STRW);
        oc972_narrow(c, r, OC972_STRN);
        let (kind, payload) = match sel % 6 {
            0 => (0, 0),
            1 => (1, OC972_STRW),
            2 => (2, OC972_STRN),
            3 | 4 => (3, r.next_u32() % 1000),
            _ => (7, 0),
        };
        c.bus.write32(OC972_ITEM, kind);
        c.bus.write32(OC972_ITEM + 4, payload);
        let method = if sel % 6 == 4 {
            0x0014_06c0
        } else {
            FAKE + 0x20
        };
        c.bus.write32(OC972_TVT + 0x24, method);
        if sel % 6 == 3 {
            c.bus.write32(LOG_RESULTS, OC972_STRW);
        }
    }

    /// The popup: boxes at `+0x74`/`+0x78` (each missing now and then).
    pub(crate) fn oc972_popup(c: &mut Cpu, r: &mut Rng, seed: u32) {
        let a = if seed % 11 == 0 { 0 } else { OC972_TEXT_A };
        let b = if seed % 13 == 0 { 0 } else { OC972_TEXT_B };
        c.bus.write32(OC972_SELF + 0x74, a);
        c.bus.write32(OC972_SELF + 0x78, b);
        oc972_text(c, r, OC972_TEXT_A, seed, seed % 7 != 0);
        oc972_text(c, r, OC972_TEXT_B, seed / 3, seed % 5 != 0);
        c.bus.write32(OC972_OUT, r.f32(10.0));
        c.bus.write32(OC972_OUT + 4, r.f32(10.0));
    }

    /// Box width the (fake) size method leaves on the stack at `sp + 0x10`
    /// of a frame of `frame` bytes opened at the function's entry.
    pub(crate) fn oc972_box_width(c: &mut Cpu, r: &mut Rng, frame: u32) {
        let w = (8 + r.next_u32() % 90) as f32;
        let at = (c.g[SP][0] as u32).wrapping_sub(frame) + 0x10;
        c.bus.write32(at, w.to_bits());
    }

    /// `MeasureDescBox`: every item kind, both boxes, a missing box, a null
    /// font, the string-table fallback, and unwinds in the callees.
    #[test]
    fn measure_desc_box_matches() {
        check(
            ee::s03::f_001c8ef0__generated,
            measure_desc_box,
            240,
            &|c, seed| {
                let mut r = oc972_base(c, seed, 0x1c_8ef0, 6, 0x001c_8ef0);
                oc972_popup(c, &mut r, seed);
                oc972_item(c, &mut r, seed);
                c.g[A0][0] = sx(OC972_SELF);
                c.g[A1][0] = sx(OC972_ITEM);
                c.g[A2][0] = sx(OC972_OUT);
                c.g[A3][0] = ((seed / 6) % 3) as u64;
                c.f[12] = r.f32(8.0);
            },
        );
    }

    /// `GetDescLineWrapSize`: the same item kinds against the box at `+0x74`.
    #[test]
    fn get_desc_line_wrap_size_matches() {
        check(
            ee::s03::f_001c93b0__generated,
            get_desc_line_wrap_size,
            240,
            &|c, seed| {
                let mut r = oc972_base(c, seed, 0x1c_93b0, 6, 0x001c_93b0);
                oc972_popup(c, &mut r, seed);
                oc972_item(c, &mut r, seed);
                c.g[A0][0] = sx(OC972_SELF);
                c.g[A1][0] = sx(OC972_ITEM);
                c.g[A2][0] = sx(OC972_OUT);
            },
        );
    }

    /// `GetMessageLineWrapSizeW`: wide string against box widths that it does
    /// and does not overflow, with a null font now and then.
    #[test]
    fn get_message_line_wrap_size_w_matches() {
        check(
            ee::s03::f_001c94b0__generated,
            get_message_line_wrap_size_w,
            240,
            &|c, seed| {
                let mut r = oc972_base(c, seed, 0x1c_94b0, 6, 0x001c_94b0);
                oc972_text(c, &mut r, OC972_TEXT_A, seed, seed % 9 != 0);
                oc972_wide(c, &mut r, OC972_STRW);
                oc972_box_width(c, &mut r, 0xc0);
                c.bus.write32(OC972_OUT, r.f32(10.0));
                c.g[A0][0] = sx(OC972_SELF);
                c.g[A1][0] = sx(OC972_TEXT_A);
                c.g[A2][0] = sx(OC972_STRW);
                c.g[A3][0] = sx(OC972_OUT);
            },
        );
    }

    /// `GetMessageLineWrapSize`: the narrow twin.
    #[test]
    fn get_message_line_wrap_size_matches() {
        check(
            ee::s03::f_001c9648__generated,
            get_message_line_wrap_size,
            240,
            &|c, seed| {
                let mut r = oc972_base(c, seed, 0x1c_9648, 6, 0x001c_9648);
                oc972_text(c, &mut r, OC972_TEXT_A, seed, seed % 9 != 0);
                oc972_narrow(c, &mut r, OC972_STRN);
                oc972_box_width(c, &mut r, 0xb0);
                c.bus.write32(OC972_OUT, r.f32(10.0));
                c.g[A0][0] = sx(OC972_SELF);
                c.g[A1][0] = sx(OC972_TEXT_A);
                c.g[A2][0] = sx(OC972_STRN);
                c.g[A3][0] = sx(OC972_OUT);
            },
        );
    }

    /// `SetWrappedText`: the four item kinds into either box, then `out.y +=
    /// extra` (not after the table-id fallback or the desc case).
    #[test]
    fn set_wrapped_text_matches() {
        check(
            ee::s03::f_001c97e0__generated,
            set_wrapped_text,
            240,
            &|c, seed| {
                let mut r = oc972_base(c, seed, 0x1c_97e0, 8, 0x001c_97e0);
                oc972_popup(c, &mut r, seed);
                oc972_item(c, &mut r, seed);
                c.g[A0][0] = sx(OC972_SELF);
                c.g[A1][0] = sx(OC972_ITEM);
                c.g[A2][0] = sx(OC972_OUT);
                c.g[A3][0] = ((seed / 6) % 3) as u64;
                c.f[12] = r.f32(8.0);
            },
        );
    }

    /// `WordWrapW`: wide strings with spaces wrapped at the box width (break
    /// at the last space), carriage returns and doubled escapes.
    #[test]
    fn word_wrap_w_matches() {
        check(
            ee::s03::f_001c9938__generated,
            word_wrap_w,
            240,
            &|c, seed| {
                let mut r = oc972_base(c, seed, 0x1c_9938, 6, 0x001c_9938);
                oc972_text(c, &mut r, OC972_TEXT_A, seed, seed % 9 != 0);
                oc972_wide(c, &mut r, OC972_STRW);
                oc972_box_width(c, &mut r, 0xe0);
                c.bus.write32(OC972_OUT, r.f32(10.0));
                c.bus.write32(OC972_OUT + 4, r.f32(10.0));
                c.g[A0][0] = sx(OC972_SELF);
                c.g[A1][0] = sx(OC972_TEXT_A);
                c.g[A2][0] = sx(OC972_STRW);
                c.g[A3][0] = sx(OC972_OUT);
            },
        );
    }






}
