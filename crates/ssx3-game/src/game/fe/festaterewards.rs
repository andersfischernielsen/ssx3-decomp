//! `src/fe/festaterewards.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::abi;
use crate::abi::r32;

use crate::abi::set_fpr;
use crate::call::call_ptr;
use crate::call::guest;
use crate::call::sp;
use crate::call::Callee;
use crate::call::Flow;
use crate::call::Frame;






pub(crate) use crate::game::fe::feasyncfile::p_6 as p_3;



pub(crate) use crate::game::fe::festatetrophyroom::r;

pub(crate) use crate::game::fe::ovstatelodge::fe_state_world;

pub(crate) use crate::game::fe::ovstatepause::p;











use crate::guest::Addr;
use callee::*;
use ssx3_ee as ee;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[
    (
        0x001c_f168,
        cfe_state_reward_gallery_on_activate,
        "cFEStateRewardGallery_OnActivate",
    ),
    (
        0x001d_1340,
        c_fe_state_reward_gallery_trading_cards_v26,
        "cFEStateRewardGalleryTradingCards_v26",
    ),
    (
        0x001d_14d8,
        c_fe_state_reward_gallery_concept_arts_v26,
        "cFEStateRewardGalleryConceptArts_v26",
    ),
    (
        0x001d_0f30,
        fe_state_reward_gallery_update_selection,
        "cFEStateRewardGallery_UpdateSelection",
    ),
    (
        0x001d_2198,
        cfe_state_preview_reward_poll_image_load,
        "cFEStatePreviewReward_PollImageLoad",
    ),
];

// ---------------------------------------------------------------------------
// Direct-call targets (the generated body's `c.pc = addr; Name(c)` calls).

pub(crate) mod callee {
    use super::ee;
    use super::Callee;





































    pub const C_FE_STATE_REWARD_GALLERY_FIND_TEXTURE_BY_NAME: Callee = Callee {
        addr: 0x001c_fdd0,
        f: ee::s04::f_001cfdd0,
    };

    pub const SEQ_LISTENER_ON_START: Callee = Callee {
        addr: 0x0028_29d0,
        f: ee::s07::f_002829d0,
    };

    pub const GET_SEQ_PROCESS_ID: Callee = Callee {
        addr: 0x0028_2be0,
        f: ee::s07::f_00282be0,
    };

    pub const SCRIPT_LIST_ON_SEQ_START: Callee = Callee {
        addr: 0x0027_72c0,
        f: ee::s07::f_002772c0,
    };

    pub const LIGHT_MAN_EMPTY_HOOK: Callee = Callee {
        addr: 0x0038_dc60,
        f: ee::s12::f_0038dc60,
    };


    pub const AI_VISUAL_EFFECTS_MAN_CTOR: Callee = Callee {
        addr: 0x002f_0368,
        f: ee::s09::f_002f0368,
    };

    pub const IS_DJ_SPEECH_ON_2: Callee = Callee {
        addr: 0x0029_f0d8,
        f: ee::s08::SSXAudioSystem_IsDJSpeechOn,
    };

    pub const IS_ARCADE_SPEECH_ON: Callee = Callee {
        addr: 0x0029_f160,
        f: ee::s08::SSXAudioSystem_IsArcadeSpeechOn,
    };

    pub const GET_LANGUAGE_MASK_2: Callee = Callee {
        addr: 0x0029_f198,
        f: ee::s08::SSXAudioSystem_GetLanguageMask,
    };

    pub const SPEECH_STOP_INSTANCE: Callee = Callee {
        addr: 0x002b_11b0,
        f: ee::s08::SpeechSystem_StopInstance,
    };

    pub const SPEECH_SET_EVENT_CONTEXT: Callee = Callee {
        addr: 0x002b_1458,
        f: ee::s08::SpeechSystem_SetEventContext,
    };

    pub const MOD_OBJ_RUN_SCRIPT_EVENT: Callee = Callee {
        addr: 0x0034_fe00,
        f: ee::s11::ModObj_RunScriptEvent19b8,
    };





    pub const TAG_FIELD_COPY_TAG: Callee = Callee {
        addr: 0x003e_b198,
        f: ee::s14::TagFieldCopyTag,
    };

    pub const TAG_FIELD_SET_RAW: Callee = Callee {
        addr: 0x003e_b1e0,
        f: ee::s14::TagFieldSetRaw,
    };

    pub const BRAGGING_RIGHTS_UPDATE_ROW_COLORS: Callee = Callee {
        addr: 0x0019_27b0,
        f: ee::s02::cFEStateBraggingRights_UpdateRowColors,
    };

    pub const BENEWPLAYER_IS_SHARING_CHAR_RECORD: Callee = Callee {
        addr: 0x0014_77e8,
        f: ee::s01::BENewPlayerInt_IsSharingCharRecord,
    };

    pub const BECHAR_GET_OVERALL_RATING: Callee = Callee {
        addr: 0x0014_8950,
        f: ee::s01::BECharInt_GetOverallRating,
    };

    pub const VFX_PLANTS_GET_SWAY_MATRIX: Callee = Callee {
        addr: 0x0038_f2a8,
        f: ee::s12::VfxPlants_GetSwayMatrix,
    };
}

/// Addresses the generator emitted as `call_indirect` (outside the shard's
/// own direct-call set, so no readable alias is needed here).
pub(crate) mod addr {}

/// `GetHashValue32` (0x317670) and the UI object lookups, which the generator
/// emitted as cross-shard `call_indirect`s.
pub(crate) mod table_callee {

    pub const GET_HASH_VALUE32: u32 = 0x0031_7670;


    pub const STRLEN: u32 = 0x0031_7f98;

    pub const OPERATOR_NEW: u32 = 0x0031_7e30;

    pub const STRCPY: u32 = 0x003e_1b68;

    pub const UI_ENGINE_ADD_SCREEN_BY_HASH_NAME: u32 = 0x0039_7cc0;

    pub const UI_SCREEN_PLAY_FRAME: u32 = 0x0039_c870;


    pub const UI_ENGINE_GET_INTERFACE: u32 = 0x0025_6c50;

    pub const TAG_FIELD_SET_STRING: u32 = 0x003e_c180;

    pub const TAG_FIELD_FIND: u32 = 0x003e_b6d8;

    pub const TAG_FIELD_GET_STRING4: u32 = 0x003e_d378;

    pub const BUDDY_PRODUCT_COMPARE: u32 = 0x0041_65a8;

    pub const RIDER_GET_MAIN_STATE: u32 = 0x0011_fe98;

    pub const SSX_AUDIO_GET_RACE_MAN: u32 = 0x0028_b1d8;


    pub const CODEC_DECODE_FRAME: u32 = 0x0040_2a10;

    pub const BE_GET: u32 = 0x0014_dc80;

    pub const BE_GET_INTERFACE_FV: u32 = 0x0014_dd58;









    pub const UI_SCREEN_FIND_OBJECT: u32 = 0x0039_d860;

    pub const UI_OPEN_FINISH_SCREEN: u32 = 0x0039_f840;

    pub const OPERATOR_DELETE: u32 = 0x0031_7e50;

    pub const AI_SET_AI_STATE: u32 = 0x0011_3b10;

    pub const BE_SET_STATE: u32 = 0x0014_de68;

    pub const FE_STATE_CTOR: u32 = 0x0039_e2a0;

    pub const BE_GET_TEXT_FROM_ID: u32 = 0x001a_1cd0;

    pub const BENEW_PLAYER_INT_GET_CHAR_ID: u32 = 0x0014_7488;

    pub const MUSIC_SLOT_RELEASE: u32 = 0x0019_dc20;

    pub const UI_STATE_DTOR: u32 = 0x0039_e390;

    pub const BXSTRING_CTOR: u32 = 0x0031_82d8;

    pub const BXSTRING_DTOR: u32 = 0x0031_8260;

    pub const SECTION_TABLE_CTOR: u32 = 0x002b_b1d0;
}

/// The shared body of the five `cFEStateRewardGallery*_InitButtons`
/// handlers: copy the first four characters of the `slot`-th entry's name
/// (`(self + slot*4 + 0xa28)` -> `+8`) into a stack buffer and look the
/// texture up by that name.
pub(crate) fn reward_gallery_init_button(c: &mut Cpu, slot: u32, ret1: u32, ret2: u32) {
    guest(c, |c| {
        c.cycles += 19;
        let frame = Frame::open(c, 0x30);
        c.g[A1][0] = sx(slot << 2);
        frame.save(c, S0, 0x20);
        c.g[A2][0] = 0x4;
        frame.save_ra(c, 0x10);
        c.g[S0][0] = c.g[A0][0];
        let this = c.g[S0][0] as u32;
        c.g[A1][0] = sx(this.wrapping_add(slot << 2));
        c.g[A0][0] = c.g[SP][0];
        c.g[V0][0] = Addr((this.wrapping_add(slot << 2)).wrapping_add(0xa28)).lw(c);
        c.g[A1][0] = Addr(c.g[V0][0] as u32).off(8).lw(c);
        call_ptr(c, 0x0041_6ce0, ret1)?;
        c.g[A0][0] = c.g[S0][0];
        Addr((c.g[SP][0] as u32).wrapping_add(4)).sb(c, 0);
        c.g[A1][0] = c.g[SP][0];
        C_FE_STATE_REWARD_GALLERY_FIND_TEXTURE_BY_NAME.call(c, ret2)?;
        frame.restore(c, S0, 0x20);
        c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x10));
        frame.close(c);
        Ok(())
    })
}

/// `void cFEStateRewardGalleryTradingCards_InitButtons(self, slot)`
/// (0x1d1340).
pub fn c_fe_state_reward_gallery_trading_cards_v26(c: &mut Cpu) {
    let slot = c.g[A1][0] as u32;
    reward_gallery_init_button(c, slot, 0x001d_136c, 0x001d_137c);
}

/// `void cFEStateRewardGalleryConceptArts_InitButtons(self, slot)` (0x1d14d8).
pub fn c_fe_state_reward_gallery_concept_arts_v26(c: &mut Cpu) {
    let slot = c.g[A1][0] as u32;
    reward_gallery_init_button(c, slot, 0x001d_1504, 0x001d_1514);
}

// ---------------------------------------------------------------------------
// Reward gallery (fe/festaterewardgallery.cpp).

// ---------------------------------------------------------------------------
// Video player, AI riders and renderer misc.

// ---------------------------------------------------------------------------
// Small helpers.

/// The address `reg + off`.
#[inline(always)]
pub(crate) fn at_4(c: &Cpu, reg: usize, off: u32) -> u32 {
    abi::r32(c, reg).wrapping_add(off)
}

/// `lw_3 reg + off`.
#[inline(always)]
pub(crate) fn lw_3(c: &mut Cpu, reg: usize, off: u32) -> u64 {
    Addr(at_4(c, reg, off)).lw(c)
}

// ---------------------------------------------------------------------------
// Reward preview.

// ---------------------------------------------------------------------------
// FE state: reward gallery.

// ---------------------------------------------------------------------------
// FE state: child events.

/// `void cFEStateRewardGallery_OnActivate(cFEStateRewardGallery *self)`
/// (0x1cf168): take the reward object's screen position into the state's
/// scroll anchor, then update the selected page.
pub fn cfe_state_reward_gallery_on_activate(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 7;
        let frame = Frame::open(c, 0x40);
        frame.save(c, S0, 0x30);
        frame.save_ra(c, 0x20);
        c.g[S0][0] = c.g[A0][0];
        c.g[A0][0] = Addr(p_3(c.g[S0][0], 0x924)).lw(c);
        if c.g[A0][0] == 0 {
            c.g[V1][0] = Addr(p_3(c.g[S0][0], 0x48)).lw(c);
        } else {
            c.cycles += 5;
            c.g[A1][0] = c.g[SP][0];
            call_ptr(c, 0x003a_0290, 0x001c_f18c)?;
            c.g[A0][0] = Addr(p_3(c.g[S0][0], 0x8f8)).lw(c);
            if c.g[A0][0] == 0 {
                c.g[V1][0] = Addr(p_3(c.g[S0][0], 0x48)).lw(c);
            } else {
                c.cycles += 11;
                c.g[A1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x10));
                call_ptr(c, 0x003a_0290, 0x001c_f1a0)?;
                c.lwc1(1, p_3(c.g[SP][0], 0x14));
                c.lwc1(3, p_3(c.g[SP][0], 0x4));
                c.lwc1(0, p_3(c.g[SP][0], 0x10));
                c.lwc1(2, c.g[SP][0] as u32);
                c.sub_s(1, 1, 3);
                c.sub_s(0, 0, 2);
                c.swc1(1, p_3(c.g[S0][0], 0x74));
                c.swc1(0, p_3(c.g[S0][0], 0x70));
                c.g[V1][0] = Addr(p_3(c.g[S0][0], 0x48)).lw(c);
            }
        }
        c.cycles += 4;
        c.g[V0][0] = sx((((c.g[V1][0] as u32) as i32) >> 3) as u32);
        c.g[V0][0] &= 1;
        let no_page = c.g[V0][0] == 0;
        Addr(p_3(c.g[S0][0], 0x64)).sw(c, 0);
        if !no_page {
            c.cycles += 4;
            c.g[V0][0] = sx((((c.g[V1][0] as u32) as i32) >> 1) as u32);
            c.g[V0][0] &= 1;
            if c.g[V0][0] == 0 {
                frame.restore(c, S0, 0x30);
                c.cycles += 3;
                frame.restore_ra(c, 0x20);
                frame.close(c);
                return Ok(());
            }
            c.cycles += 3;
            c.g[V0][0] = Addr(p_3(c.g[S0][0], 0x8fc)).lw(c);
            if c.g[V0][0] != 0 {
                c.g[V0][0] = Addr(p_3(c.g[S0][0], 0x8)).lw(c);
            } else {
                c.cycles += 3;
                c.g[V0][0] = Addr(p_3(c.g[S0][0], 0x924)).lw(c);
                Addr(p_3(c.g[S0][0], 0x8fc)).sw(c, c.g[V0][0]);
                c.g[V0][0] = Addr(p_3(c.g[S0][0], 0x8)).lw(c);
            }
            c.cycles += 10;
            c.g[A0][0] = Addr(p_3(c.g[V0][0], 0x140)).lh(c);
            c.g[V1][0] = Addr(p_3(c.g[V0][0], 0x144)).lw(c);
            let target = c.g[V1][0] as u32;
            c.g[A0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[A0][0] as u32));
            call_ptr(c, target, 0x001c_f20c)?;
            c.g[V0][0] = Addr(p_3(c.g[S0][0], 0x8)).lw(c);
            c.g[A1][0] = 0;
            c.g[A0][0] = Addr(p_3(c.g[V0][0], 0x108)).lh(c);
            c.g[V1][0] = Addr(p_3(c.g[V0][0], 0x10c)).lw(c);
            let target = c.g[V1][0] as u32;
            c.g[A0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[A0][0] as u32));
            call_ptr(c, target, 0x001c_f224)?;
        }
        c.cycles += 1;
        frame.restore(c, S0, 0x30);
        c.cycles += 3;
        frame.restore_ra(c, 0x20);
        frame.close(c);
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// Reward gallery.

// ---------------------------------------------------------------------------
// cFEStateRewardGallery_CheckRewardsReady (0x00001d0238).

/// A `gp_4`-relative global address.
#[inline(always)]
pub(crate) fn gp_4(c: &Cpu, off: i32) -> u32 {
    (c.g[GP][0] as u32).wrapping_add(off as u32)
}

// ---------------------------------------------------------------------------
// Front-end screens.

/// `s0` (the gallery object), read from the register each time: a callee
/// can change it, so no Rust copy is kept across a call.
#[inline]
pub(crate) fn reward_gallery_self(c: &Cpu) -> u32 {
    r32(c, S0)
}

// ---------------------------------------------------------------------------
// cFEStateRewardGallery_ViewItem (0x1d03f8).

// ---------------------------------------------------------------------------
// cFEStateRewardGallery_UpdateItemInfo (0x1d0d30).

// ---------------------------------------------------------------------------
// cFEStateRewardGallery_UpdateSelection (0x1d0f30).

/// `void cFEStateRewardGallery_UpdateSelection(cFEStateRewardGallery* self)`
/// (0x1d0f30): move the selection's icon and the grid's selection state. The
/// icon is placed at the grid cell (offset of the grid's (x, y) plus the
/// icon's own (x, y) at +0x70/+0x74); a selected item sets the grid's
/// (+0x78, +0x7c) selection pair, and the grid's own vtable is told the
/// selection frame.
pub fn fe_state_reward_gallery_update_selection(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 8;
        let frame = Frame::open(c, 0x50);
        frame.save(c, S0, 0x40);
        frame.save(c, S1, 0x30);
        c.g[S0][0] = c.g[A0][0];
        frame.save_ra(c, 0x20);

        c.g[A2][0] = Addr(reward_gallery_self(c).wrapping_add(0x8f8)).lw(c);
        let no_icon = c.g[A2][0] == 0;
        c.g[A0][0] = Addr(reward_gallery_self(c).wrapping_add(0x8fc)).lw(c);
        if !no_icon {
            selection_icon(c)?;
        }
        selection_grid(c, frame)?;

        // Epilogue (after 'b_1d1098).
        c.cycles += 4;
        frame.restore(c, S1, 0x30);
        frame.restore_ra(c, 0x20);
        frame.close(c);
        Ok(())
    })
}

/// The icon half of UpdateSelection (`a0` = the grid, `a2` = the icon).
pub(crate) fn selection_icon(c: &mut Cpu) -> Flow {
    c.cycles += 2;
    if c.g[A0][0] == 0 {
        // No grid: the icon's slot 9 with 0.
        c.g[V0][0] = Addr((c.g[A2][0] as u32).wrapping_add(8)).lw(c);
        c.cycles += 6;
        c.g[A1][0] = 0;
        let vt = c.g[V0][0] as u32;
        c.g[A0][0] = Addr(vt.wrapping_add(0x48)).lh(c);
        c.g[V1][0] = Addr(vt.wrapping_add(0x4c)).lw(c);
        let target = c.g[V1][0] as u32;
        c.g[A0][0] = sx((c.g[A2][0] as u32).wrapping_add(c.g[A0][0] as u32));
        call_ptr(c, target, 0x001d_0fe0)?;
        c.g[A0][0] = Addr(reward_gallery_self(c).wrapping_add(0x8fc)).lw(c);
        return Ok(());
    }

    // The grid's cell: the grid's centre (a) plus the icon's offset (b).
    c.cycles += 29;
    c.g[A1][0] = c.g[SP][0];
    call_ptr(c, 0x003a_0290, 0x001d_0f60)?;
    c.g[A0][0] = Addr(reward_gallery_self(c).wrapping_add(0x8f8)).lw(c);
    let s = sp(c);
    c.g[A1][0] = sx(s.wrapping_add(0x10));
    call_ptr(c, 0x003a_0290, 0x001d_0f6c)?;

    let f2 = Addr(reward_gallery_self(c).wrapping_add(0x74)).read_fpu(c);
    c.g[A1][0] = 1;
    let f3 = Addr(reward_gallery_self(c).wrapping_add(0x70)).read_fpu(c);
    let a_y = Addr(s.wrapping_add(4)).read_fpu(c);
    let a_x = Addr(s).read_fpu(c);
    let b_y = a_y + f2;
    c.g[V0][0] = Addr(reward_gallery_self(c).wrapping_add(0x8f8)).lw(c);
    let b_x = a_x + f3;
    set_fpr(c, 3, f3);
    set_fpr(c, 2, f2);
    set_fpr(c, 1, b_y);
    set_fpr(c, 0, b_x);
    Addr(s.wrapping_add(0x14)).write_fpu(c, b_y);
    Addr(s.wrapping_add(0x10)).write_fpu(c, b_x);

    // The 12-byte vector b is copied to the icon at +0x44.
    c.ldl(3, s.wrapping_add(0x17));
    c.ldr(3, s.wrapping_add(0x10));
    c.g[A0][0] = Addr(s.wrapping_add(0x18)).lw(c);
    let icon = c.g[V0][0] as u32;
    c.sdl(3, icon.wrapping_add(0x4b));
    c.sdr(3, icon.wrapping_add(0x44));
    let z = c.g[A0][0];
    Addr(icon.wrapping_add(0x4c)).sw(c, z);

    // vt[9] of the icon, with a 1.
    c.g[A2][0] = Addr(reward_gallery_self(c).wrapping_add(0x8f8)).lw(c);
    c.g[V0][0] = Addr((c.g[A2][0] as u32).wrapping_add(8)).lw(c);
    let vt = c.g[V0][0] as u32;
    c.g[A0][0] = Addr(vt.wrapping_add(0x48)).lh(c);
    c.g[V1][0] = Addr(vt.wrapping_add(0x4c)).lw(c);
    let target = c.g[V1][0] as u32;
    c.g[A0][0] = sx((c.g[A2][0] as u32).wrapping_add(c.g[A0][0] as u32));
    call_ptr(c, target, 0x001d_0fc4)?;
    c.g[A0][0] = Addr(reward_gallery_self(c).wrapping_add(0x8fc)).lw(c);
    Ok(())
}

/// The grid half of UpdateSelection: the selection pair of the grid cell
/// (`a0` = the grid when this starts), then the grid's own vt[11] call.
pub(crate) fn selection_grid(c: &mut Cpu, frame: Frame) -> Flow {
    c.cycles += 2;
    if c.g[A0][0] == 0 {
        frame.restore(c, S0, 0x40);
        return Ok(());
    }
    selection_cell(c)?;

    // Tail: the grid's vt[11] with the selection frame colour (0x4c6808).
    c.cycles += 9;
    c.g[A2][0] = Addr(reward_gallery_self(c).wrapping_add(0x8fc)).lw(c);
    c.g[A1][0] = sx(0x004c_0000u32.wrapping_add(0x6808));
    c.g[V0][0] = Addr((c.g[A2][0] as u32).wrapping_add(8)).lw(c);
    let vt = c.g[V0][0] as u32;
    c.g[A0][0] = Addr(vt.wrapping_add(0x58)).lh(c);
    c.g[V1][0] = Addr(vt.wrapping_add(0x5c)).lw(c);
    let target = c.g[V1][0] as u32;
    c.g[A0][0] = sx((c.g[A2][0] as u32).wrapping_add(c.g[A0][0] as u32));
    call_ptr(c, target, 0x001d_1094)?;
    frame.restore(c, S0, 0x40);
    Ok(())
}

/// The cell lookup of UpdateSelection: the item index, the selection pair
/// of the grid (+0x78, +0x7c), set from the item's vt[26] and vt[27].
pub(crate) fn selection_cell(c: &mut Cpu) -> Flow {
    c.cycles += 13;
    c.g[V0][0] = Addr(reward_gallery_self(c).wrapping_add(0x5c)).lw(c);
    c.g[V1][0] = Addr(reward_gallery_self(c).wrapping_add(0x64)).lw(c);
    c.g[A1][0] = Addr(reward_gallery_self(c).wrapping_add(8)).lw(c);
    c.mult(0, 3, 3, 2);
    c.g[A2][0] = Addr((c.g[A0][0] as u32).wrapping_add(0x18)).lw(c);
    let vt = c.g[A1][0] as u32;
    c.g[A0][0] = Addr(vt.wrapping_add(0x130)).lh(c);
    c.g[V0][0] = Addr(vt.wrapping_add(0x134)).lw(c);
    c.g[A0][0] = sx(reward_gallery_self(c).wrapping_add(c.g[A0][0] as u32));
    c.g[S1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[A2][0] as u32));
    let target = c.g[V0][0] as u32;
    c.g[A1][0] = c.g[S1][0];
    call_ptr(c, target, 0x001d_1018)?;
    let no_item = c.g[V0][0] == 0;
    c.g[A1][0] = c.g[S1][0];
    if no_item {
        return Ok(());
    }

    // vt[26]: the item's row; a row at or after 0 is stored as is.
    c.cycles += 8;
    c.g[V1][0] = Addr(reward_gallery_self(c).wrapping_add(8)).lw(c);
    let vt = c.g[V1][0] as u32;
    c.g[A0][0] = Addr(vt.wrapping_add(0xd0)).lh(c);
    c.g[V0][0] = Addr(vt.wrapping_add(0xd4)).lw(c);
    let target = c.g[V0][0] as u32;
    c.g[A0][0] = sx(reward_gallery_self(c).wrapping_add(c.g[A0][0] as u32));
    call_ptr(c, target, 0x001d_1034)?;
    c.g[V1][0] = c.g[V0][0];
    if (c.g[V1][0] as i64) >= 0 {
        c.g[V0][0] = Addr(reward_gallery_self(c).wrapping_add(0x8fc)).lw(c);
        c.cycles += 2;
        let grid = c.g[V0][0] as u32;
        let row = c.g[V1][0];
        Addr(grid.wrapping_add(0x78)).sw(c, row);
        Addr(grid.wrapping_add(0x7c)).sw(c, 0);
        return Ok(());
    }

    // vt[27]: a negative row, the item's index is stored at +0x7c.
    c.cycles += 11;
    c.g[V1][0] = Addr(reward_gallery_self(c).wrapping_add(8)).lw(c);
    c.g[A1][0] = c.g[S1][0];
    let vt = c.g[V1][0] as u32;
    c.g[A0][0] = Addr(vt.wrapping_add(0xd8)).lh(c);
    c.g[V0][0] = Addr(vt.wrapping_add(0xdc)).lw(c);
    let target = c.g[V0][0] as u32;
    c.g[A0][0] = sx(reward_gallery_self(c).wrapping_add(c.g[A0][0] as u32));
    call_ptr(c, target, 0x001d_1058)?;
    c.g[V1][0] = Addr(reward_gallery_self(c).wrapping_add(0x8fc)).lw(c);
    c.g[A0][0] = 0xffff_ffff_ffff_ffff;
    let grid = c.g[V1][0] as u32;
    let count = c.g[V0][0];
    Addr(grid.wrapping_add(0x7c)).sw(c, count);
    Addr(grid.wrapping_add(0x78)).sw(c, c.g[A0][0]);
    Ok(())
}

// ---------------------------------------------------------------------------
// The five page constructors (0x1d12c8, 0x1d1460, 0x1d15f8, 0x1d1790, 0x1d1928).







// Offsets of the preview-reward state (`self`): the bolt bank and handle of its
// texture, the texture id, the load state (0 equal, 1 b < a, 2 a < b, which
// also indexes the two per-state arrays at +0x48 and +0x54).
pub(crate) const RWD_BANK: u32 = 0x64;

pub(crate) const RWD_HANDLE: u32 = 0x6c;

pub(crate) const RWD_TEX: u32 = 0x70;

pub(crate) const RWD_STATE: u32 = 0x74;

pub(crate) const RWD_SLOTS: u32 = 0x48;

pub(crate) const RWD_OBJS: u32 = 0x54;

/// The `'b_1d2224` part of `cFEStatePreviewReward_PollImageLoad`: fetch the
/// entry of the loaded item and store the state at `self + 0x74`: 1 when the
/// second 16-bit value is below the first, 2 when the first is below the
/// second, 0 when they are equal.
pub(crate) fn rwd_poll_state(c: &mut Cpu) -> Flow {
    c.cycles += 12;
    c.g[A1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(RWD_BANK));
    c.g[A0][0] = c.g[S2][0];
    c.g[A2][0] = c.lw((c.g[S0][0] as u32).wrapping_add(RWD_HANDLE));
    call_ptr(c, 0x0019_e2b0, 0x001d_21e4)?;
    c.g[A0][0] = c.g[V0][0];
    c.g[V0][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x14));
    c.g[S1][0] = sx((c.g[A0][0] as u32).wrapping_add(c.g[V0][0] as u32));
    c.g[A1][0] = c.lh((c.g[S1][0] as u32).wrapping_add(0x4));
    c.g[V1][0] = c.lh((c.g[S1][0] as u32).wrapping_add(0x6));
    c.g[V0][0] = ((c.g[V1][0] as i64) < (c.g[A1][0] as i64)) as u64;
    let b_below_a = c.g[V0][0] != 0;
    c.g[V0][0] = 1;
    if b_below_a {
        c.cycles += 2;
        c.sw((c.g[S0][0] as u32).wrapping_add(RWD_STATE), c.g[V0][0]);
    } else {
        c.cycles += 3;
        c.g[V0][0] = ((c.g[A1][0] as i64) < (c.g[V1][0] as i64)) as u64;
        let a_below_b = c.g[V0][0] != 0;
        c.g[V0][0] = 2;
        if a_below_b {
            c.cycles += 2;
            c.sw((c.g[S0][0] as u32).wrapping_add(RWD_STATE), c.g[V0][0]);
        } else {
            c.cycles += 1;
            c.sw((c.g[S0][0] as u32).wrapping_add(RWD_STATE), 0);
        }
    }
    Ok(())
}

/// The `'b_1d22d4` part of `cFEStatePreviewReward_PollImageLoad`: create the
/// render texture for the entry (3b3d00 fills the name, the render vtable
/// call makes the texture), release the bolt handle and attach the texture
/// to the per-state object, if there is one.
pub(crate) fn rwd_poll_attach(c: &mut Cpu) -> Flow {
    c.cycles += 28;
    c.g[A2][0] = c.g[SP][0];
    c.g[A1][0] = 0;
    call_ptr(c, 0x003b_3d00, 0x001d_2230)?;
    c.sb((c.g[SP][0] as u32).wrapping_add(0x4), 0);
    c.g[A2][0] = c.g[SP][0];
    c.g[T2][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x854));
    c.g[A3][0] = 0;
    c.g[T0][0] = 1;
    c.g[T1][0] = 0xffff_ffff_ffff_ffff;
    c.g[V1][0] = c.lw((c.g[T2][0] as u32).wrapping_add(0x10d8));
    c.g[A1][0] = c.g[S1][0];
    c.g[A0][0] = c.lh((c.g[V1][0] as u32).wrapping_add(0x170));
    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x174));
    let target = c.g[V0][0] as u32;
    c.g[A0][0] = sx((c.g[T2][0] as u32).wrapping_add(c.g[A0][0] as u32));
    call_ptr(c, target, 0x001d_2260)?;
    c.g[A1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(RWD_BANK));
    c.g[A0][0] = c.g[S2][0];
    c.g[A2][0] = c.lw((c.g[S0][0] as u32).wrapping_add(RWD_HANDLE));
    c.sw((c.g[S0][0] as u32).wrapping_add(RWD_TEX), c.g[V0][0]);
    call_ptr(c, 0x0019_dc20, 0x001d_2274)?;
    c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(RWD_STATE));
    c.g[V0][0] = 0xffff_ffff_ffff_ffff;
    c.sw((c.g[S0][0] as u32).wrapping_add(RWD_HANDLE), c.g[V0][0]);
    c.g[V1][0] = sx((c.g[V1][0] as u32) << 2);
    c.g[V0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[V1][0] as u32));
    c.g[A0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(RWD_SLOTS));
    let no_slot = c.g[A0][0] == 0;
    c.g[A2][0] = sx((c.g[S0][0] as u32).wrapping_add(RWD_OBJS));
    if no_slot {
        return Ok(());
    }
    c.cycles += 4;
    c.g[V0][0] = sx((c.g[A2][0] as u32).wrapping_add(c.g[V1][0] as u32));
    c.g[V1][0] = c.lw(c.g[V0][0] as u32);
    let no_obj = c.g[V1][0] == 0;
    c.g[A1][0] = 1;
    if no_obj {
        return Ok(());
    }
    c.cycles += 12;
    c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(RWD_TEX));
    c.sw((c.g[A0][0] as u32).wrapping_add(0x7c), 0);
    c.sw((c.g[A0][0] as u32).wrapping_add(0x78), c.g[V1][0]);
    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(RWD_STATE));
    c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
    c.g[V0][0] = sx((c.g[A2][0] as u32).wrapping_add(c.g[V0][0] as u32));
    c.g[A2][0] = c.lw(c.g[V0][0] as u32);
    c.g[V1][0] = c.lw((c.g[A2][0] as u32).wrapping_add(0x8));
    c.g[A0][0] = c.lh((c.g[V1][0] as u32).wrapping_add(0x48));
    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x4c));
    let method = c.g[V0][0] as u32;
    c.g[A0][0] = sx((c.g[A2][0] as u32).wrapping_add(c.g[A0][0] as u32));
    call_ptr(c, method, 0x001d_22d4)?;
    Ok(())
}

/// `void cFEStatePreviewReward_PollImageLoad(self)` (0x1d2198): while the
/// texture request is pending, ask the bolt manager whether it has finished
/// (0x19e238). When it has, read the entry's state, attach the texture, and
/// clear the handle.
pub fn cfe_state_preview_reward_poll_image_load(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 15;
        let frame = Frame::open(c, 0x50);
        c.g[V1][0] = fe_state_world(c);
        frame.save(c, S0, 0x40);
        frame.save(c, S2, 0x20);
        c.g[S0][0] = c.g[A0][0];
        frame.save(c, S1, 0x30);
        frame.save_ra(c, 0x10);
        c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x7c));
        c.g[A1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(RWD_BANK));
        c.g[S2][0] = sx((c.g[V0][0] as u32).wrapping_add(0x1a70));
        c.g[A2][0] = c.lw((c.g[S0][0] as u32).wrapping_add(RWD_HANDLE));
        c.g[A0][0] = c.g[S2][0];
        call_ptr(c, 0x0019_e238, 0x001d_21cc)?;
        if c.g[V0][0] != 0 {
            rwd_poll_state(c)?;
            rwd_poll_attach(c)?;
            c.cycles += 1;
        }
        frame.restore(c, S0, 0x40);
        c.cycles += 5;
        frame.restore(c, S1, 0x30);
        frame.restore(c, S2, 0x20);
        frame.restore_ra(c, 0x10);
        frame.close(c);
        Ok(())
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::difftest::check;


    use crate::difftest::fakes;

    use crate::difftest::fakes::machine;
    use crate::difftest::fakes::ptr;
    use crate::difftest::fakes::vtable;
    use crate::difftest::fakes::FAKE;

    use crate::difftest::seed_count;
    use crate::difftest::Rng;
    use crate::difftest::DATA;
    use crate::difftest::GAME_GP;

    pub(crate) use crate::game::ai::ai::tests::w16;










    pub(crate) use crate::game::dirtysock::tagsunk::tests::run_2 as run;



    pub(crate) use crate::game::dirtysock::tagsunk::tests::MEM_HEAP;







    pub(crate) use crate::game::fe::feasyncfile::tests::base_17 as base_7;




    pub(crate) use crate::game::fe::festatetrophyroom::tests::w;








    pub(crate) use crate::game::movie::movieplayer::tests::W;






    use ssx3_ee as ee;
    use ssx3_ee_rt::funcs::GuestFn;

    /// A real block of `size` bytes from the main heap.
    pub(crate) fn heap_block(c: &mut Cpu, size: u32) -> u32 {
        run(
            c,
            0x0032_0058,
            ee::s10::MEM_HeapMemalign,
            &[MEM_HEAP as u64, 16, size as u64],
        ) as u32
    }

    // -----------------------------------------------------------------------
    // 0x1d11a8 .. 0x1d1808 reward gallery InitButtons.

    pub(crate) fn reward_button_setup(c: &mut Cpu, seed: u32, salt: u64) {
        let mut r = machine(c, seed, salt, 1);
        let this = DATA + 0x1000;
        let slot = seed % 8;
        c.g[A0][0] = sx(this);
        c.g[A1][0] = slot as u64;
        let entry = DATA + 0x300;
        let name = DATA + 0x400;
        c.bus.write32(this + 0xa28 + slot * 4, entry);
        c.bus.write32(entry + 8, name);
        for i in 0..4u32 {
            c.bus.write8(name + i, (r.next_u32() % 0x40 + 1) as u8);
        }
        c.bus.write8(name + 4, 0);
        c.bus.write32(this + 0x78, 0); // no texture entries: the lookup ends at -1
        let _ = ptr(&mut r);
    }

    #[test]
    fn c_fe_state_reward_gallery_trading_cards_v26_matches() {
        check(
            ee::s04::f_001d1340__generated,
            c_fe_state_reward_gallery_trading_cards_v26,
            8,
            &|c, seed| reward_button_setup(c, seed, 0x1d13_40),
        );
    }

    #[test]
    fn c_fe_state_reward_gallery_concept_arts_v26_matches() {
        check(
            ee::s04::f_001d14d8__generated,
            c_fe_state_reward_gallery_concept_arts_v26,
            8,
            &|c, seed| reward_button_setup(c, seed, 0x1d14_d8),
        );
    }

    // ------------------------------------------------------------------
    // Reward gallery.


    // -------------------------------------------------------- video and misc


    // ---------------------------------------------------------------- gallery

    /// A `{ short delta; short; void (*fn)(); }` slot_2 at_4 `vt + off`.
    pub(crate) fn slot_2(c: &mut Cpu, vt: u32, off: u32, delta: i16, func: u32) {
        w16(c, vt + off, delta as u16);
        w(c, vt + off + 4, func);
    }

    /// The BELibrary singleton (`gp - 0x1f04`, a zeroed dummy so nothing reads
    /// the disc) and the world (`gp - 0x848`, with no riders).
    pub(crate) fn globals_3(c: &mut Cpu) {
        let be = DATA + 0x30_0000;
        let world = DATA + 0x8_0000;
        w(c, GAME_GP.wrapping_sub(0x1f04), be);
        w(c, GAME_GP.wrapping_sub(0x848), world);
        let game = world + 0x1000;
        w(c, world + 0x84, game);
        let race = world + 0x2000;
        w(c, game + 0xc, race);
        w(c, race + 0x7c, 0);
    }

    /// The engine's size-class pool_4 allocator: `gp + 0xdd8` ready plus eight
    /// free nodes per size class (a zeroed heap walks garbage).
    pub(crate) fn pool_4(c: &mut Cpu) {
        const POOLS: [(u32, u32); 7] = [
            (0x2a70, 0x800),
            (0x2a60, 0x2000),
            (0x2a6c, 0x6000),
            (0x2a7c, 0x32000),
            (0x2a84, 0x25800),
            (0x2a78, 0x20000),
            (0x2a68, 0x20000),
        ];
        w(c, GAME_GP.wrapping_add(0xdd8), 1);
        for (i, (slot_2, head)) in POOLS.into_iter().enumerate() {
            let i = i as u32;
            let p = DATA + 0x40_0000 + 0x4_0000 * i;
            let base_4 = DATA + 0x80_0000 + 0x4000 * i;
            for n in 0..8u32 {
                let node = base_4 + 0x400 * n;
                w(c, node, if n == 7 { 0 } else { node + 0x400 });
            }
            w(c, p + head, base_4);
            w(c, GAME_GP + slot_2, p);
        }
    }

    /// `DLHeap_InitArena(&MEM_HEAP, arena, size)` over a test arena, for paths
    /// that allocate beyond the size-class pools.
    pub(crate) fn heap_init_3(c: &mut Cpu) {
        const MEM_HEAP: u32 = 0x004f_f250;
        const RET: u64 = 0x0012_3450;
        c.g[A0][0] = MEM_HEAP as u64;
        c.g[A1][0] = (DATA + 0x4_0000) as u64;
        c.g[A2][0] = 0x20_0000;
        c.g[RA][0] = RET;
        c.pc = 0x0031_ff60;
        ee::s10::DLHeap_InitArena(c);
        assert_eq!(c.pc, RET as u32, "DLHeap_InitArena did not return");
    }

    /// Scrambled state, fake call hooks, the game `gp`, a working heap and the
    /// standard fixtures.
    pub(crate) fn base_4(c: &mut Cpu, seed: u32, salt: u64, calls: u32) -> Rng {
        c.g[GP][0] = GAME_GP as u64;
        heap_init_3(c);
        let r = machine(c, seed, salt, calls);
        globals_3(c);
        pool_4(c);
        r
    }


    // ------------------------------------------------------- reward preview

    #[test]
    fn cfe_state_reward_gallery_on_activate_matches() {
        check(
            ee::s04::f_001cf168__generated,
            cfe_state_reward_gallery_on_activate,
            60,
            &|c, seed| {
                let _r = base_7(c, seed, 0x1cf1);
                c.g[A0][0] = DATA as u64;
                c.bus.write32(DATA + 0x48, (seed as u32) | 0x2);
                c.bus
                    .write32(DATA + 0x924, if seed % 4 == 0 { 0 } else { DATA + 0x3000 });
                c.bus
                    .write32(DATA + 0x8f8, if seed % 4 <= 1 { 0 } else { DATA + 0x3100 });
                c.bus
                    .write32(DATA + 0x8fc, if seed % 2 == 0 { 0 } else { DATA + 0x4000 });
                c.bus.write32(DATA + 8, DATA + 0x2000);
                c.bus.write16(DATA + 0x2000 + 0x140, 0);
                c.bus.write32(DATA + 0x2000 + 0x144, FAKE);
                c.bus.write16(DATA + 0x2000 + 0x108, 0);
                c.bus.write32(DATA + 0x2000 + 0x10c, FAKE);
            },
        );
    }

    /// The zeroed BELibrary dummy and the world singleton.
    pub(crate) const BE_7: u32 = DATA + 0x1_0000;

    /// `{ target, v0, f0 }` overrides applied after a fake call; `f0` ==
    /// `KEEP_F0` leaves the fake's value alone.
    pub(crate) const HOOKS: u32 = DATA + 0x7_0000;

    pub(crate) const KEEP_F0: u32 = 0xdead_beef;

    /// The `miss` hook: the shared fake, then the queued per-target results.
    pub(crate) fn hook(c: &mut Cpu, target: u32) {
        let ret = c.g[RA][0] as u32;
        fakes::fake(c, target, ret);
        if c.pc != ret {
            return;
        }
        let mut p = HOOKS;
        loop {
            let t = c.bus.read32(p);
            if t == 0 {
                return;
            }
            if t == target {
                c.g[V0][0] = c.bus.read32(p + 4) as u64;
                let f0 = c.bus.read32(p + 8);
                if f0 != KEEP_F0 {
                    c.f[0] = f0;
                }
                return;
            }
            p += 0xc;
        }
    }

    /// Queue the results an indirect call to `target` returns.
    pub(crate) fn force(c: &mut Cpu, slot: u32, target: u32, v0: u32, f0: u32) {
        let p = HOOKS + 0xc * slot;
        w(c, p, target);
        w(c, p + 4, v0);
        w(c, p + 8, f0);
        w(c, p + 0xc, 0);
    }

    /// Strict comparison: hard, soft and LO/HI must all match.
    pub(crate) fn strict(
        generated: GuestFn,
        hand: GuestFn,
        seeds: u32,
        setup: &dyn Fn(&mut Cpu, u32),
    ) {
        for seed in 0..seed_count(seeds) {
            let report = crate::difftest::compare(generated, hand, &|c| setup(c, seed));
            assert!(
                report.hard.is_empty(),
                "seed {seed}: hard {:#?}",
                report.hard
            );
            assert!(
                report.soft.is_empty(),
                "seed {seed}: soft {:#?}",
                report.soft
            );
            assert!(
                report.lohi.is_empty(),
                "seed {seed}: LO/HI {:#?}",
                report.lohi
            );
        }
    }

    /// Scrambled registers, a game-like `gp_4`, the BE_7 singleton, a world with
    /// no riders and the result-queueing miss hook.
    pub(crate) fn base_9(c: &mut Cpu, seed: u32, salt: u64, calls: u32) -> Rng {
        let r = machine(c, seed, salt, calls);
        c.hooks.miss = hook;
        w(c, GAME_GP.wrapping_sub(0x1f04), BE_7);
        w(c, GAME_GP.wrapping_sub(0x1efc), 0);
        w(c, GAME_GP.wrapping_sub(0x848), W);
        let game = W + 0x1000;
        w(c, W + 0x84, game);
        let race = W + 0x2000;
        w(c, game + 0xc, race);
        w(c, race + 0x78, 0);
        r
    }

    // -------------------------------------------------------- front-end FE

    use crate::difftest::fakes::fake;

    use crate::difftest::fakes::LOG_COUNT;
    use crate::difftest::fakes::LOG_RESULTS;
    use crate::difftest::fakes::LOG_START;
    use crate::difftest::fill;
    use crate::difftest::fresh;
    use crate::difftest::run_generated;

    pub(crate) use crate::game::fe::ovstatelodge::tests::oc942_cell;
    pub(crate) use crate::game::fe::ovstatelodge::tests::oc942_entry;
    pub(crate) use crate::game::fe::ovstatelodge::tests::oc942_install_base;
    pub(crate) use crate::game::fe::ovstatelodge::tests::ENTRY;

    pub(crate) use crate::game::fe::ovstatelodge::tests::OBJ2_2;
    pub(crate) use crate::game::fe::ovstatelodge::tests::OBJ_2 as OBJ_3;
    pub(crate) use crate::game::fe::ovstatelodge::tests::OC942_GATE;
    pub(crate) use crate::game::fe::ovstatelodge::tests::OC942_MAGIC;
    pub(crate) use crate::game::fe::ovstatelodge::tests::OC942_RES;

    pub(crate) use crate::game::fe::ovstatelodge::tests::SELF;

    use std::ptr::addr_of_mut;
    use std::sync::atomic::AtomicUsize;

    /// Gate word of this module's callee fakes (the machine's RAM, never
    /// `DATA+0x100000`).
    pub(crate) const OC928_CTRL: u32 = DATA + 0x0020_0000;

    pub(crate) const OC928_MAGIC: u32 = 0x0928_c0de;

    // Fixture layout (the state `self` is DATA, 0xa00 bytes).
    pub(crate) const OC928_EV: u32 = DATA + 0x1000;

    pub(crate) const OC928_EV_VT: u32 = DATA + 0x1100;

    pub(crate) const OC928_HOLDER: u32 = DATA + 0x1200;

    pub(crate) const OC928_DEF_OBJ: u32 = DATA + 0x1300;

    pub(crate) const OC928_DEF_VT: u32 = DATA + 0x1400;

    pub(crate) const OC928_KID_VT: u32 = DATA + 0x1500;

    pub(crate) const OC928_CELL: u32 = DATA + 0x1600;

    pub(crate) const OC928_SCREEN: u32 = DATA + 0x1700;

    pub(crate) const OC928_SELF_VT: u32 = DATA + 0x2000;

    pub(crate) const OC928_KIDS: u32 = DATA + 0x3000;

    pub(crate) fn oc928_open(c: &mut Cpu) -> bool {
        c.bus.read32(OC928_CTRL) == OC928_MAGIC
    }

    /// `StrHash`, `UIScreen_LookupValue`, `UIScreen_StartThread` and
    /// `UIStateMgr_SwitchState` are faked while the gate word is set (they run
    /// real UI code on fixture data otherwise).
    pub(crate) fn oc928_fake_317670(c: &mut Cpu) {
        if !oc928_open(c) {
            return fakes::fall_back(
                c,
                fakes::prev_cell(oc928_fake_317670),
                ee::s10::f_00317670__generated,
            );
        }
        fakes::fake_call(c, 0x0031_7670);
    }

    pub(crate) fn oc928_fake_39c778(c: &mut Cpu) {
        if !oc928_open(c) {
            return fakes::fall_back(
                c,
                fakes::prev_cell(oc928_fake_39c778),
                ee::s13::f_0039c778__generated,
            );
        }
        fakes::fake_call(c, 0x0039_c778);
    }

    pub(crate) fn oc928_fake_39c870(c: &mut Cpu) {
        if !oc928_open(c) {
            return fakes::fall_back(
                c,
                fakes::prev_cell(oc928_fake_39c870),
                ee::s13::f_0039c870__generated,
            );
        }
        fakes::fake_call(c, 0x0039_c870);
    }

    pub(crate) fn oc928_fake_39f400(c: &mut Cpu) {
        if !oc928_open(c) {
            return fakes::fall_back(
                c,
                fakes::prev_cell(oc928_fake_39f400),
                ee::s13::f_0039f400__generated,
            );
        }
        fakes::fake_call(c, 0x0039_f400);
    }

    pub(crate) fn oc928_install() {
        fakes::hook(
            std::ptr::addr_of_mut!(ee::s10::OVERRIDE_00317670),
            oc928_fake_317670,
            fakes::prev_cell(oc928_fake_317670),
        );
        fakes::hook(
            std::ptr::addr_of_mut!(ee::s13::OVERRIDE_0039C778),
            oc928_fake_39c778,
            fakes::prev_cell(oc928_fake_39c778),
        );
        fakes::hook(
            std::ptr::addr_of_mut!(ee::s13::OVERRIDE_0039C870),
            oc928_fake_39c870,
            fakes::prev_cell(oc928_fake_39c870),
        );
        fakes::hook(
            std::ptr::addr_of_mut!(ee::s13::OVERRIDE_0039F400),
            oc928_fake_39f400,
            fakes::prev_cell(oc928_fake_39f400),
        );
    }

    pub(crate) fn oc928_w(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    /// A reward gallery with its event: `seed % 9` picks the pad event that is
    /// "pressed" (back, confirm, left, right, up, down, page up, page down,
    /// none); the grid, cursor and reward kind are random. `kids` fills the
    /// 4 x 8 cell table (the back path calls each cell), `calls` bounds the
    /// call index at which a fake unwinds.
    pub(crate) fn oc928_fix(c: &mut Cpu, seed: u32, calls: u32, kids: bool) {
        oc928_install();
        let mut r: Rng = base_9(c, seed, 0x1cf270, calls);
        oc928_w(c, OC928_CTRL, OC928_MAGIC);
        let me = DATA;
        c.g[A0][0] = me as u64;
        c.g[A1][0] = OC928_EV as u64;

        // The state, its vtable and the default object.
        oc928_w(c, me + 8, OC928_SELF_VT);
        oc928_w(c, me + 0x10, OC928_HOLDER);
        oc928_w(
            c,
            OC928_HOLDER + 0x14,
            if seed % 4 == 0 { 0 } else { OC928_DEF_OBJ },
        );
        oc928_w(c, OC928_DEF_OBJ, OC928_DEF_VT);
        oc928_w(c, GAME_GP + 0x2968, OC928_DEF_VT);
        c.bus.write16(OC928_DEF_VT + 0x10, 0);
        oc928_w(c, OC928_DEF_VT + 0x14, FAKE + 0x100);
        oc928_w(c, me + 0x40, OC928_SCREEN);

        let cols = 1 + r.next_u32() % 4;
        let rows = 1 + r.next_u32() % 3;
        oc928_w(c, me + 0x5c, cols);
        oc928_w(c, me + 0x58, rows);
        oc928_w(c, me + 0x60, 1 + r.next_u32() % 8);
        oc928_w(c, me + 0x64, r.next_u32() % 4);
        oc928_w(c, me + 0x68, r.next_u32() % 31);
        oc928_w(c, me + 0x54, r.next_u32() % 10);
        let k4c = r.next_u32();
        oc928_w(c, me + 0x4c, if k4c % 2 == 0 { 8 } else { k4c % 8 });
        let kind = if seed % 3 == 0 {
            (-5i32) as u32
        } else {
            r.next_u32() % 7
        };
        oc928_w(c, me + 0x8f0, kind);
        oc928_w(c, me + 0x8fc, if seed % 5 == 0 { 0 } else { OC928_CELL });
        oc928_w(c, OC928_CELL + 0x18, r.next_u32() % (cols * rows + 3));

        // The 4 x 8 cell table at +0x924 (row stride 0x20), each cell with a
        // vtable slot +0x4c.
        oc928_w(c, OC928_KID_VT + 0x48, 0);
        oc928_w(c, OC928_KID_VT + 0x4c, FAKE + 0x110);
        if kids {
            for row in 0..4u32 {
                for col in 0..8u32 {
                    let k = OC928_KIDS + 0x40 * (row * 8 + col);
                    let here = r.next_u32() % 3 != 0;
                    oc928_w(
                        c,
                        me + 0x924 + 0x20 * row + 4 * col,
                        if here { k } else { 0 },
                    );
                    oc928_w(c, k + 8, OC928_KID_VT);
                }
            }
        }

        // The event's vtable: pad queries (delta, function) at off, off+4.
        oc928_w(c, OC928_EV + 8, OC928_EV_VT);
        const EV_SLOTS: [u32; 8] = [0x30, 0x28, 0x98, 0xa0, 0x88, 0x90, 0xd8, 0xc8];
        let active = seed % 9;
        for (i, &off) in EV_SLOTS.iter().enumerate() {
            let target = FAKE + 0x10 * i as u32;
            oc928_w(c, OC928_EV_VT + off, 0);
            oc928_w(c, OC928_EV_VT + off + 4, target);
            let i = i as u32;
            let v = if i < active {
                0
            } else if i == active {
                1
            } else {
                r.next_u32() & 1
            };
            force(c, i, target, v, KEEP_F0);
        }

        // The state's vtable: the item queries and notifications.
        const SELF_SLOTS: [u32; 8] = [0x130, 0x110, 0x120, 0x118, 0xf8, 0x100, 0x140, 0x108];
        for (i, &off) in SELF_SLOTS.iter().enumerate() {
            let target = FAKE + 0x80 + 0x10 * i as u32;
            oc928_w(c, OC928_SELF_VT + off, 0);
            oc928_w(c, OC928_SELF_VT + off + 4, target);
        }
        let same_kind = r.next_u32() & 1 != 0;
        force(c, 8, FAKE + 0x80, r.next_u32() & 1, KEEP_F0);
        force(c, 9, FAKE + 0x90, r.next_u32() % 40, KEEP_F0);
        force(
            c,
            10,
            FAKE + 0xa0,
            if same_kind && (kind as i32) >= 0 {
                kind
            } else {
                r.next_u32() % 7
            },
            KEEP_F0,
        );
        force(c, 11, FAKE + 0xb0, r.next_u32() % 10, KEEP_F0);
    }

    /// The fixture reaches many distinct paths (total cycle costs of the
    /// generated body over the seeds: no unwinds, no cell table).
    #[test]
    fn c_fe_state_reward_gallery_handle_input_paths() {
        let mut seen = std::collections::BTreeSet::new();
        for seed in 0..400u32 {
            let mut c = fresh();
            oc928_fix(&mut c, seed, 0, false);
            let before = c.cycles;
            run_generated(&mut c, ee::s04::f_001cf270__generated);
            seen.insert(c.cycles - before);
        }
        assert!(seen.len() >= 16, "only {} paths: {seen:?}", seen.len());
    }

    pub(crate) const OC931_CTRL: u32 = DATA + 0x20_0000;

    pub(crate) const OC931_GATE: u32 = OC931_CTRL + 4;

    pub(crate) const OC931_FOUND: u32 = OC931_CTRL + 8;

    pub(crate) const OC931_SEEN: u32 = OC931_CTRL + 12;

    pub(crate) const OC931_MAGIC: u32 = 0x4f43_3933;

    pub(crate) const OC931_SELF: u32 = DATA + 0x1_0000;

    pub(crate) const OC931_SCREEN: u32 = DATA + 0x2_0000;

    pub(crate) const OC931_OBJ: u32 = DATA + 0x3_0000;

    pub(crate) const OC931_VT: u32 = DATA + 0x4_0000;

    pub(crate) const OC931_TEXT: u32 = DATA + 0x5_0000;

    pub(crate) const OC931_WIDGET: u32 = DATA + 0x6_0000;

    pub(crate) const OC931_WVT: u32 = DATA + 0x7_0000;

    /// The fake callee: logs like the plain fake; `getObjectByHashName`
    /// answers with a widget or none, as the fixture's `OC931_FOUND` bits say.
    pub(crate) fn oc931_hook(c: &mut Cpu, target: u32) {
        let ra = c.g[RA][0] as u32;
        fakes::fake_call(c, target);
        if c.pc != ra || target != 0x0039_d860 {
            return;
        }
        let k = c.bus.read32(OC931_SEEN);
        c.bus.write32(OC931_SEEN, k + 1);
        let found = c.bus.read32(OC931_FOUND) >> (k & 31) & 1;
        c.g[V0][0] = if found == 1 { OC931_WIDGET as u64 } else { 0 };
    }

    macro_rules! oc931_fakes {
        ($(($fake:ident, $prev:ident, $slot:expr, $gen:expr, $addr:expr)),* $(,)?) => {
            $(
                static $prev: AtomicUsize = AtomicUsize::new(0);
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(OC931_GATE) != OC931_MAGIC {
                        return fakes::fall_back(c, &$prev, $gen);
                    }
                    oc931_hook(c, $addr);
                }
            )*
            pub(crate) fn oc931_install_fakes() {
                $( fakes::hook(addr_of_mut!($slot), $fake, &$prev); )*
            }
        };
    }

    oc931_fakes!(
        (
            oc931_fk_00317670,
            OC931_PREV_00317670,
            ee::s10::OVERRIDE_00317670,
            ee::s10::f_00317670__generated,
            0x00317670
        ),
        (
            oc931_fk_002c26d0,
            OC931_PREV_002C26D0,
            ee::s08::OVERRIDE_002C26D0,
            ee::s08::f_002c26d0__generated,
            0x002C26D0
        ),
        (
            oc931_fk_003a0e90,
            OC931_PREV_003A0E90,
            ee::s13::OVERRIDE_003A0E90,
            ee::s13::f_003a0e90__generated,
            0x003A0E90
        ),
        (
            oc931_fk_0039d860,
            OC931_PREV_0039D860,
            ee::s13::OVERRIDE_0039D860,
            ee::s13::f_0039d860__generated,
            0x0039D860
        ),
        (
            oc931_fk_003a0c50,
            OC931_PREV_003A0C50,
            ee::s13::OVERRIDE_003A0C50,
            ee::s13::f_003a0c50__generated,
            0x003A0C50
        ),
    );

    /// Fixture: seed picks the path (no text widget; no screen text object;
    /// format string method returning none; full path with both, one or no
    /// arrow widgets found), the page numbers (including per = 0, 1 page and
    /// many) and, through `machine`, the unwinds of the calls.
    pub(crate) fn oc931_fixture(c: &mut Cpu, seed: u32, unwind: bool) {
        let mut r = machine(c, seed, 0x0931_1d0b, 10);
        if !unwind {
            c.bus.write32(fakes::LOG_UNWIND_AT, u32::MAX);
        }
        oc931_install_fakes();
        c.bus.write32(OC931_GATE, OC931_MAGIC);
        c.pc = 0x001d_0bc8;
        c.g[A0][0] = sx(OC931_SELF);
        let class = seed % 9;
        let w = |c: &mut Cpu, a: u32, v: u32| c.bus.write32(a, v);
        w(
            c,
            OC931_SELF + 0x904,
            if class == 0 { 0 } else { OC931_TEXT },
        );
        w(c, OC931_SELF + 0x40, OC931_SCREEN);
        w(c, OC931_SCREEN + 0xd0, OC931_SCREEN + 0x100);
        w(c, OC931_SCREEN + 0x100 + 0x10, OC931_SCREEN + 0x200);
        w(
            c,
            OC931_SCREEN + 0x200 + 0x10,
            if class == 1 { 0 } else { OC931_OBJ },
        );
        w(c, OC931_OBJ + 4, OC931_VT);
        c.bus.write16(OC931_VT + 0x20, (r.next_u32() & 0x3c) as u16);
        // Format string method: a fake (non-zero result) or a real leaf that
        // returns 0.
        w(
            c,
            OC931_VT + 0x24,
            if class == 2 { 0x0014_06c0 } else { fakes::FAKE },
        );
        let (per, total, cur) = match seed / 9 % 6 {
            0 => (4, 10, 3),
            1 => (4, 3, 1),
            2 => (1, 7, 6),
            3 => (0, 5, 2),
            4 => (3, 0, 0),
            _ => (8, 9, 100),
        };
        w(c, OC931_SELF + 0x58, per);
        w(c, OC931_SELF + 0x60, total);
        w(c, OC931_SELF + 0x64, cur);
        w(c, OC931_FOUND, if class < 6 { 0 } else { (seed / 9) % 4 });
        w(c, OC931_SEEN, 0);
        // The arrow widget: vtable with the visibility method at slot 9.
        w(c, OC931_WIDGET + 8, OC931_WVT);
        c.bus.write16(OC931_WVT + 0x48, 0);
        w(c, OC931_WVT + 0x4c, fakes::FAKE + 0x10);
    }

    /// The fixture reaches every path of the generated body (distinct fake
    /// call counts without unwinds: 0, 1, 2 and the full path with 0, 1 or 2
    /// arrows found).
    #[test]
    fn c_fe_state_reward_gallery_update_page_text_paths() {
        let mut seen = std::collections::BTreeSet::new();
        for seed in 0..108 {
            let mut c = fresh();
            oc931_fixture(&mut c, seed, false);
            ee::s04::f_001d0bc8__generated(&mut c);
            seen.insert(c.bus.read32(fakes::LOG_COUNT));
        }
        assert!(seen.len() >= 6, "fake call counts {seen:?}");
    }

    /// Gate word of this module's fakes (in the machine's RAM: off in every
    /// other test) and the magic that turns them on.
    pub(crate) const OC935_CTRL: u32 = DATA + 0x20_0000;

    pub(crate) const OC935_MAGIC: u32 = 0x0935_c0de;

    /// Number of `GetHashValue32` calls so far, and the call that matches.
    pub(crate) const OC935_HASH_N: u32 = OC935_CTRL + 4;

    pub(crate) const OC935_HASH_TARGET: u32 = OC935_CTRL + 8;

    /// Result mailboxes (0x20 bytes per fake callee index).
    pub(crate) const OC935_MAIL: u32 = OC935_CTRL + 0x100;

    /// The hash every widget carries at `+0x38` (what a matching call returns).
    pub(crate) const OC935_HASH: u32 = 0x8765_4321;

    pub(crate) const OC935_ZERO: u32 = 1;

    pub(crate) const OC935_NEG1: u32 = 2;

    pub(crate) const OC935_SELF: u32 = DATA + 0x1000;




    /// Mailbox word returning `v` (0 leaves the fake's own result).
    pub(crate) fn oc935_val(v: u32) -> u32 {
        v + 3
    }

    /// The fake callee `idx` answers its calls from these four words in turn.
    pub(crate) fn oc935_mail(c: &mut Cpu, idx: u32, words: [u32; 4]) {
        for (i, w) in words.iter().enumerate() {
            c.bus.write32(OC935_MAIL + 0x20 * idx + 4 * i as u32, *w);
        }
    }

    pub(crate) fn oc935_apply_mail(c: &mut Cpu, idx: u32) {
        let base = OC935_MAIL + 0x20 * idx;
        let k = c.bus.read32(base + 0x10);
        c.bus.write32(base + 0x10, k + 1);
        match c.bus.read32(base + 4 * (k % 4)) {
            0 => {}
            OC935_ZERO => c.g[V0][0] = 0,
            OC935_NEG1 => c.g[V0][0] = !0,
            m => c.g[V0][0] = sx(m - 3),
        }
    }

    /// `miss` hook: the vtable fakes (`FAKE + 0x10 * idx`) answer from their
    /// mailbox once the gate is on.
    pub(crate) fn oc935_miss(c: &mut Cpu, target: u32) {
        let ra = c.g[RA][0] as u32;
        fakes::fake_call(c, target);
        if c.pc == ra
            && c.bus.read32(OC935_CTRL) == OC935_MAGIC
            && (FAKE..FAKE + 0x200).contains(&target)
        {
            oc935_apply_mail(c, (target - FAKE) / 0x10);
        }
    }

    /// `GetHashValue32` fake: call number `OC935_HASH_TARGET` returns the
    /// widgets' hash (a match), every other call something else.
    pub(crate) fn oc935_fake_hash(c: &mut Cpu) {
        if c.bus.read32(OC935_CTRL) != OC935_MAGIC {
            return fakes::fall_back(
                c,
                fakes::prev_cell(oc935_fake_hash),
                ee::s10::f_00317670__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        let n = c.bus.read32(OC935_HASH_N);
        c.bus.write32(OC935_HASH_N, n + 1);
        fakes::fake(c, 0x0031_7670, ra);
        if c.pc == ra {
            let hit = n == c.bus.read32(OC935_HASH_TARGET);
            c.g[V0][0] = sx(if hit { OC935_HASH } else { OC935_HASH ^ 1 });
        }
    }

    /// Gated fakes in the override slots of the direct callees: each logs its
    /// call like `fakes::fake`, then answers from its mailbox; gate off, the
    /// slot runs the body it held.
    macro_rules! oc935_gated {
        ($($fake:ident => $addr:literal, $idx:literal, $slot:path, $generated:path;)*) => {
            $(
                pub(crate) fn $fake(c: &mut Cpu) {
                    if c.bus.read32(OC935_CTRL) != OC935_MAGIC {
                        return fakes::fall_back(c, fakes::prev_cell($fake), $generated);
                    }
                    let ra = c.g[RA][0] as u32;
                    fakes::fake(c, $addr, ra);
                    if c.pc == ra {
                        oc935_apply_mail(c, $idx);
                    }
                }
            )*

            pub(crate) fn oc935_install_fakes() {
                fakes::hook(
                    addr_of_mut!(ee::s10::OVERRIDE_00317670),
                    oc935_fake_hash,
                    fakes::prev_cell(oc935_fake_hash),
                );
                $( fakes::hook(addr_of_mut!($slot), $fake, fakes::prev_cell($fake)); )*
            }
        };
    }

    oc935_gated! {
        oc935_fake_398380 => 0x0039_8380, 24, ee::s13::OVERRIDE_00398380, ee::s13::f_00398380__generated;
        oc935_fake_3a0c50 => 0x003a_0c50, 25, ee::s13::OVERRIDE_003A0C50, ee::s13::f_003a0c50__generated;
        oc935_fake_3a1000 => 0x003a_1000, 26, ee::s13::OVERRIDE_003A1000, ee::s13::f_003a1000__generated;
        oc935_fake_417828 => 0x0041_7828, 27, ee::s15::OVERRIDE_00417828, ee::s15::f_00417828__generated;
        oc935_fake_145f90 => 0x0014_5f90, 28, ee::s01::OVERRIDE_00145F90, ee::s01::f_00145f90__generated;
        oc935_fake_147488 => 0x0014_7488, 29, ee::s01::OVERRIDE_00147488, ee::s01::f_00147488__generated;
        oc935_fake_148950 => 0x0014_8950, 29, ee::s01::OVERRIDE_00148950, ee::s01::f_00148950__generated;
        oc935_fake_14a130 => 0x0014_a130, 29, ee::s01::OVERRIDE_0014A130, ee::s01::f_0014a130__generated;
        oc935_fake_14dc80 => 0x0014_dc80, 29, ee::s01::OVERRIDE_0014DC80, ee::s01::f_0014dc80__generated;
        oc935_fake_14dd58 => 0x0014_dd58, 29, ee::s01::OVERRIDE_0014DD58, ee::s01::f_0014dd58__generated;
        oc935_fake_156b28 => 0x0015_6b28, 29, ee::s01::OVERRIDE_00156B28, ee::s01::f_00156b28__generated;
        oc935_fake_1a1cd0 => 0x001a_1cd0, 29, ee::s03::OVERRIDE_001A1CD0, ee::s03::f_001a1cd0__generated;
        oc935_fake_1d3160 => 0x001d_3160, 29, ee::s04::OVERRIDE_001D3160, ee::s04::f_001d3160__generated;
        oc935_fake_39e2a0 => 0x0039_e2a0, 29, ee::s13::OVERRIDE_0039E2A0, ee::s13::f_0039e2a0__generated;
    }

    /// Turn the fakes on: gate, mailbox-aware `miss` hook, and the call
    /// number of `GetHashValue32` that matches the widget's hash.
    pub(crate) fn oc935_arm(c: &mut Cpu, hash_target: u32) {
        oc935_install_fakes();
        c.hooks.miss = oc935_miss;
        c.bus.write32(OC935_CTRL, OC935_MAGIC);
        c.bus.write32(OC935_HASH_N, 0);
        c.bus.write32(OC935_HASH_TARGET, hash_target);
    }




    /// Distinct call-target sequences the generated body makes over `seeds`
    /// (a path count: the setups must reach at least `at_least` of them).
    pub(crate) fn oc935_require_sequences(
        generated: GuestFn,
        seeds: u32,
        at_least: usize,
        setup: &dyn Fn(&mut Cpu, u32),
    ) {
        let mut seen = std::collections::BTreeSet::new();
        for seed in 0..seeds {
            let mut c = fresh();
            setup(&mut c, seed);
            run_generated(&mut c, generated);
            let n = c.bus.read32(LOG_COUNT).min(64);
            let seq: Vec<u32> = (0..n)
                .map(|i| c.bus.read32(LOG_START + 0x220 * i))
                .collect();
            seen.insert(seq);
        }
        assert!(
            seen.len() >= at_least,
            "only {} distinct call sequences (want {at_least})",
            seen.len()
        );
    }






    /// The fake callee with sentinel results. Fakes zero-extend the forced
    /// results, so 0xffff_fffe forces 0 and 0xffff_ffff forces -1 here.
    pub(crate) fn oc941_sentinel_miss(c: &mut Cpu, target: u32) {
        let ra = c.g[RA][0] as u32;
        let n = c.bus.read32(LOG_COUNT);
        let forced = if n < 8 {
            c.bus.read32(LOG_RESULTS + 4 * n)
        } else {
            0
        };
        fake(c, target, ra);
        if c.pc == ra {
            match forced {
                0xffff_fffe => c.g[V0][0] = 0,
                0xffff_ffff => c.g[V0][0] = u64::MAX,
                _ => {}
            }
        }
    }

    /// Forced results for the first eight fake calls, chosen by the seed:
    /// zero, -1, a hash (0 = not forced) or a data pointer.
    pub(crate) fn oc941_force_results(c: &mut Cpu, seed: u32) {
        for n in 0..8u32 {
            let v = match (seed >> (2 * n)) & 3 {
                0 => 0xffff_fffe,
                1 => 0xffff_ffff,
                2 => 0,
                _ => DATA + 0x4000,
            };
            c.bus.write32(LOG_RESULTS + 4 * n, v);
        }
    }


    #[test]
    fn fe_state_reward_gallery_update_selection_matches() {
        check(
            ee::s04::f_001d0f30__generated,
            fe_state_reward_gallery_update_selection,
            200,
            &|c, seed| {
                let mut r = fakes::machine_rt(c, seed, 0x1d0f30, 6);
                c.hooks.miss = oc941_sentinel_miss;
                oc941_force_results(c, seed);
                let this = DATA + 0x1000;
                let icon = DATA + 0x5000;
                let grid = DATA + 0x5400;
                let vt_self = vtable(c, &mut r, &[0xd0, 0xd8, 0x130]);
                let vt_icon = vtable(c, &mut r, &[0x48]);
                let vt_grid = vtable(c, &mut r, &[0x58]);
                c.bus.write32(this + 8, vt_self);
                c.bus.write32(this + 0x5c, r.next_u32() & 0xf);
                c.bus.write32(this + 0x64, r.next_u32() & 0xf);
                c.bus.write32(this + 0x70, r.f32(10.0));
                c.bus.write32(this + 0x74, r.f32(10.0));
                c.bus
                    .write32(this + 0x8f8, if seed % 4 == 0 { 0 } else { icon });
                c.bus
                    .write32(this + 0x8fc, if seed % 3 == 0 { 0 } else { grid });
                c.bus.write32(icon + 8, vt_icon);
                fill(c, &mut r, icon + 0x40, 4);
                c.bus.write32(grid + 8, vt_grid);
                c.bus.write32(grid + 0x18, r.next_u32() & 0x1f);
                c.bus.write32(grid + 0x78, r.next_u32());
                c.bus.write32(grid + 0x7c, r.next_u32());
                c.g[A0][0] = sx(this);
            },
        );
    }


    /// The fake callee body: log the call, then return the cell `idx` (only
    /// when it returns to its caller).
    pub(crate) fn oc942_call(c: &mut Cpu, target: u32, idx: u32) {
        let ra = c.g[RA][0] as u32;
        fakes::fake_call(c, target);
        if c.pc == ra {
            c.g[V0][0] = sx(c.bus.read32(OC942_RES + 4 * idx));
        }
    }

    macro_rules! oc942_fakes {
        ($(($fake:ident, $prev:ident, $slot:path, $gen:path, $addr:expr, $idx:expr)),* $(,)?) => {
            $(
                static $prev: AtomicUsize = AtomicUsize::new(0);
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(OC942_GATE) != OC942_MAGIC {
                        return fakes::fall_back(c, &$prev, $gen);
                    }
                    oc942_call(c, $addr, $idx);
                }
            )*
            pub(crate) fn oc942_install() {
                $( fakes::hook(addr_of_mut!($slot), $fake, &$prev); )*
            }
        };
    }

    oc942_fakes!(
        (
            oc942_fk_0019da10,
            OC942_PREV_0019DA10,
            ee::s03::OVERRIDE_0019DA10,
            ee::s03::f_0019da10__generated,
            0x0019_da10,
            0
        ),
        (
            oc942_fk_0019e238,
            OC942_PREV_0019E238,
            ee::s03::OVERRIDE_0019E238,
            ee::s03::f_0019e238__generated,
            0x0019_e238,
            1
        ),
        (
            oc942_fk_0019e2b0,
            OC942_PREV_0019E2B0,
            ee::s03::OVERRIDE_0019E2B0,
            ee::s03::f_0019e2b0__generated,
            0x0019_e2b0,
            2
        ),
        (
            oc942_fk_0019dc20,
            OC942_PREV_0019DC20,
            ee::s03::OVERRIDE_0019DC20,
            ee::s03::f_0019dc20__generated,
            0x0019_dc20,
            3
        ),
        (
            oc942_fk_003b3d00,
            OC942_PREV_003B3D00,
            ee::s13::OVERRIDE_003B3D00,
            ee::s13::f_003b3d00__generated,
            0x003b_3d00,
            4
        ),
        (
            oc942_fk_00317670,
            OC942_PREV_00317670,
            ee::s10::OVERRIDE_00317670,
            ee::s10::f_00317670__generated,
            0x0031_7670,
            5
        ),
        (
            oc942_fk_00397cc0,
            OC942_PREV_00397CC0,
            ee::s13::OVERRIDE_00397CC0,
            ee::s13::f_00397cc0__generated,
            0x0039_7cc0,
            6
        ),
        (
            oc942_fk_0039c870,
            OC942_PREV_0039C870,
            ee::s13::OVERRIDE_0039C870,
            ee::s13::f_0039c870__generated,
            0x0039_c870,
            7
        ),
        (
            oc942_fk_0039d860,
            OC942_PREV_0039D860,
            ee::s13::OVERRIDE_0039D860,
            ee::s13::f_0039d860__generated,
            0x0039_d860,
            8
        ),
        (
            oc942_fk_003a0c50,
            OC942_PREV_003A0C50,
            ee::s13::OVERRIDE_003A0C50,
            ee::s13::f_003a0c50__generated,
            0x003a_0c50,
            9
        ),
        (
            oc942_fk_0028b180,
            OC942_PREV_0028B180,
            ee::s07::OVERRIDE_0028B180,
            ee::s07::f_0028b180__generated,
            0x0028_b180,
            10
        ),
        (
            oc942_fk_0028f140,
            OC942_PREV_0028F140,
            ee::s07::OVERRIDE_0028F140,
            ee::s07::f_0028f140__generated,
            0x0028_f140,
            11
        ),
        (
            oc942_fk_001d25e8,
            OC942_PREV_001D25E8,
            ee::s04::OVERRIDE_001D25E8,
            ee::s04::f_001d25e8__generated,
            0x001d_25e8,
            12
        ),
        (
            oc942_fk_001d32e0,
            OC942_PREV_001D32E0,
            ee::s04::OVERRIDE_001D32E0,
            ee::s04::f_001d32e0__generated,
            0x001d_32e0,
            13
        ),
        (
            oc942_fk_0014dc80,
            OC942_PREV_0014DC80,
            ee::s01::OVERRIDE_0014DC80,
            ee::s01::f_0014dc80__generated,
            0x0014_dc80,
            14
        ),
        (
            oc942_fk_0014dd58,
            OC942_PREV_0014DD58,
            ee::s01::OVERRIDE_0014DD58,
            ee::s01::f_0014dd58__generated,
            0x0014_dd58,
            15
        ),
        (
            oc942_fk_00147488,
            OC942_PREV_00147488,
            ee::s01::OVERRIDE_00147488,
            ee::s01::f_00147488__generated,
            0x0014_7488,
            16
        ),
        (
            oc942_fk_001a1cd0,
            OC942_PREV_001A1CD0,
            ee::s03::OVERRIDE_001A1CD0,
            ee::s03::f_001a1cd0__generated,
            0x001a_1cd0,
            17
        ),
        (
            oc942_fk_0039e2a0,
            OC942_PREV_0039E2A0,
            ee::s13::OVERRIDE_0039E2A0,
            ee::s13::f_0039e2a0__generated,
            0x0039_e2a0,
            18
        ),
        (
            oc942_fk_0039e4c0,
            OC942_PREV_0039E4C0,
            ee::s13::OVERRIDE_0039E4C0,
            ee::s13::f_0039e4c0__generated,
            0x0039_e4c0,
            19
        ),
        (
            oc942_fk_00317d70,
            OC942_PREV_00317D70,
            ee::s10::OVERRIDE_00317D70,
            ee::s10::f_00317d70__generated,
            0x0031_7d70,
            20
        ),
        (
            oc942_fk_002533c8,
            OC942_PREV_002533C8,
            ee::s06::OVERRIDE_002533C8,
            ee::s06::f_002533c8__generated,
            0x0025_33c8,
            21
        ),
    );

    #[test]
    fn cfe_state_preview_reward_poll_image_load_matches() {
        check(
            ee::s04::f_001d2198__generated,
            cfe_state_preview_reward_poll_image_load,
            60,
            &|c, seed| {
                let _r = oc942_install_base(c, seed, 0x1d_2198);
                c.g[A0][0] = sx(SELF);
                c.bus.write32(SELF + RWD_BANK, seed % 3);
                c.bus.write32(SELF + RWD_HANDLE, 0x55 + seed);
                oc942_entry(c, seed);
                oc942_cell(c, 1, if seed % 4 == 0 { 0 } else { 1 });
                oc942_cell(c, 2, ENTRY);
                oc942_cell(c, 3, seed);
                for k in 0..3 {
                    let slot = k * 4;
                    if seed % 5 == 0 {
                        c.bus.write32(SELF + RWD_SLOTS + slot, 0);
                    } else {
                        c.bus.write32(SELF + RWD_SLOTS + slot, OBJ_3);
                        c.bus.write32(SELF + RWD_OBJS + slot, OBJ2_2);
                    }
                }
                c.bus.write32(SELF + RWD_STATE, seed % 3);
            },
        );
    }



}
