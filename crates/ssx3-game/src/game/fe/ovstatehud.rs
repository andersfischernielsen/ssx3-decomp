//! `src/fe/ovstatehud.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::abi::r32;

use crate::call::call_ptr;
use crate::call::guest;
use crate::call::sp;
use crate::call::Callee;
use crate::call::Flow;
use crate::call::Frame;
use crate::events::back_edge_unwinds;
use crate::events::deliver_event_here;
use crate::events::event_due;
pub(crate) use crate::game::be::beintnetwork::ldl;
pub(crate) use crate::game::be::beintnetwork::sdl;

pub(crate) use crate::game::fe::fepopup::lb;
pub(crate) use crate::game::fe::fepopup::ld;
pub(crate) use crate::game::fe::fepopup::lq;
pub(crate) use crate::game::fe::fepopup::lw_9 as lw;
pub(crate) use crate::game::fe::fepopup::sq;
pub(crate) use crate::game::fe::fepopup::sw_4 as sw_3;

pub(crate) use crate::game::render::particle::add32;
pub(crate) use crate::game::render::particle::at;

pub(crate) use crate::game::render::particle::fconst;
pub(crate) use crate::game::render::particle::fr;
pub(crate) use crate::game::render::particle::gp;
pub(crate) use crate::game::render::particle::ldf;
pub(crate) use crate::game::render::particle::le;
pub(crate) use crate::game::render::particle::lt;
pub(crate) use crate::game::render::particle::p;
pub(crate) use crate::game::render::particle::setf;
pub(crate) use crate::game::render::particle::shl32;
pub(crate) use crate::game::render::particle::sra32;
pub(crate) use crate::game::ui::uiengine::oc391_at;

use crate::guest::Addr;
use crate::ps2f::FpuF32;
use ssx3_ee as ee;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::vu0::Src;
use ssx3_ee_rt::vu0::X;
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[
    (0x001e_c3f8, c_ov_state_hud1p_render, "cOVStateHUD1P_Render"),
    (0x001f_22e8, hud_draw_text_elem_w, "HUD_DrawTextElemW"),
    (
        0x0021_ed48,
        hud_draw_position_panel,
        "HUD_DrawPositionPanel",
    ),
    (0x001f_1840, hud_draw_time, "HUD_DrawTime"),
    (0x001f_1b30, hud_draw_text_elem, "HUD_DrawTextElem"),
    (0x001f_16c0, hud_draw_time_elem, "HUD_DrawTimeElem"),
    (0x0021_ea00, hud_draw_panel_segment, "HUD_DrawPanelSegment"),
    (0x001f_1e28, hud_draw_text_lerp, "HUD_DrawTextLerp"),
    (0x001f_2aa0, hud_draw_wrapped_text, "HUD_DrawWrappedText"),
    (0x0021_d9a0, hud_draw_control_hint, "HUD_DrawControlHint"),
    (0x0021_f338, hud_draw_pip_meter, "HUD_DrawPipMeter"),
    (0x0022_04a0, hud_draw_fading_text, "HUD_DrawFadingText"),
    (
        0x0022_0ad0,
        hud_draw_option_icon_text,
        "HUD_DrawOptionIconText",
    ),
    (0x001f_25e0, hud_draw_text_lerp_w, "HUD_DrawTextLerpW"),
    (0x001f_2db0, hud_draw_wrapped_text_w, "HUD_DrawWrappedTextW"),
    (
        0x0021_f660,
        c_ov_state_hud1p_draw_race_time,
        "cOVStateHUD1P_DrawRaceTime",
    ),
    (
        0x0021_f9b0,
        c_ov_state_hud1p_draw_collected_count,
        "cOVStateHUD1P_DrawCollectedCount",
    ),
    (
        0x0021_fd38,
        c_ov_state_hud1p_draw_mission_status,
        "cOVStateHUD1P_DrawMissionStatus",
    ),
];

// ---------------------------------------------------------------------------
// Callees (direct calls, same shard or cross-shard through the table).

pub(crate) mod callee {
    use super::ee;
    use super::Callee;

    pub(crate) use crate::game::fe::fepopup::callee::C001E91A8;
    pub(crate) use crate::game::fe::fepopup::callee::C001E91F8;
    pub(crate) use crate::game::fe::fepopup::callee::C001E9290;
    pub(crate) use crate::game::fe::fepopup::callee::C001F10F8;

    pub(crate) use crate::game::render::particle::callee::FONT_DRAW_TEXT;

    pub(crate) use crate::game::render::particle::callee::HUD_ALIGN_ELEM_POS;
    pub(crate) use crate::game::render::particle::callee::HUD_DRAW_PANEL_SEGMENT;
    pub(crate) use crate::game::render::particle::callee::HUD_DRAW_SPRITE;
    pub(crate) use crate::game::render::particle::callee::HUD_GET_ELEM_COLOR;
    pub(crate) use crate::game::render::particle::callee::HUD_GET_ELEM_POS;
    pub(crate) use crate::game::render::particle::callee::HUD_GET_ELEM_SIZE;

    /// `Trick_BuildName` (0x00116950).
    pub const TRICK_BUILD_NAME: Callee = Callee {
        addr: 0x0011_6950,
        f: ee::s00::f_00116950,
    };

    /// `BELibrary_GetInstance` (0x0014dc80).
    pub const BE_LIBRARY_GET_INSTANCE: Callee = Callee {
        addr: 0x0014_dc80,
        f: ee::s01::f_0014dc80,
    };

    /// `BELibrary_GetInterface` (0x0014dd58).
    pub const BE_LIBRARY_GET_INTERFACE: Callee = Callee {
        addr: 0x0014_dd58,
        f: ee::s01::f_0014dd58,
    };

    /// `BE_GetRiderDisplayName` (0x0014ee58).
    pub const BE_GET_RIDER_DISPLAY_NAME: Callee = Callee {
        addr: 0x0014_ee58,
        f: ee::s01::f_0014ee58,
    };

    /// `FE_FormatMoney` (0x00198af0).
    pub const FE_FORMAT_MONEY: Callee = Callee {
        addr: 0x0019_8af0,
        f: ee::s03::f_00198af0,
    };

    /// `HUD_GetElemColor` (0x001e91a8).
    pub const HUD_GET_ELEM_COLOR_2: Callee = Callee {
        addr: 0x001e_91a8,
        f: ee::s04::f_001e91a8,
    };

    /// `HUD_GetElemColorRotated` (0x001e91d0).
    pub const HUD_GET_ELEM_COLOR_ROTATED: Callee = Callee {
        addr: 0x001e_91d0,
        f: ee::s04::f_001e91d0,
    };

    /// `HUD_GetElemPos` (0x001e91f8).
    pub const HUD_GET_ELEM_POS_2: Callee = Callee {
        addr: 0x001e_91f8,
        f: ee::s04::f_001e91f8,
    };

    /// `HUD_GetElemSize` (0x001e9220).
    pub const HUD_GET_ELEM_SIZE_2: Callee = Callee {
        addr: 0x001e_9220,
        f: ee::s04::f_001e9220,
    };

    /// `HUD_GetElemScale` (0x001e9290).
    pub const HUD_GET_ELEM_SCALE: Callee = Callee {
        addr: 0x001e_9290,
        f: ee::s04::f_001e9290,
    };

    /// `HUD_DrawIconText` (0x001e95a0).
    pub const HUD_DRAW_ICON_TEXT: Callee = Callee {
        addr: 0x001e_95a0,
        f: ee::s04::f_001e95a0,
    };

    /// `HUD_AlignElemPos` (0x001f10f8).
    pub const HUD_ALIGN_ELEM_POS_2: Callee = Callee {
        addr: 0x001f_10f8,
        f: ee::s04::f_001f10f8,
    };

    /// `HUD_DrawSprite` (0x001f1190).
    pub const HUD_DRAW_SPRITE_2: Callee = Callee {
        addr: 0x001f_1190,
        f: ee::s04::f_001f1190,
    };

    /// `HUD_DrawRect` (0x001f1338).
    pub const HUD_DRAW_RECT: Callee = Callee {
        addr: 0x001f_1338,
        f: ee::s04::f_001f1338,
    };

    /// `HUD_DrawWobbleText` (0x001f14b0).
    pub const HUD_DRAW_WOBBLE_TEXT: Callee = Callee {
        addr: 0x001f_14b0,
        f: ee::s04::f_001f14b0,
    };

    /// `HUD_DrawTimeElem` (0x001f16c0).
    pub const HUD_DRAW_TIME_ELEM: Callee = Callee {
        addr: 0x001f_16c0,
        f: ee::s04::f_001f16c0,
    };

    /// `HUD_DrawTime` (0x001f1840).
    pub const HUD_DRAW_TIME: Callee = Callee {
        addr: 0x001f_1840,
        f: ee::s04::f_001f1840,
    };

    /// `HUD_DrawTextElem` (0x001f1b30).
    pub const HUD_DRAW_TEXT_ELEM: Callee = Callee {
        addr: 0x001f_1b30,
        f: ee::s04::f_001f1b30,
    };

    /// `HUD_DrawTextLerp` (0x001f1e28).
    pub const HUD_DRAW_TEXT_LERP: Callee = Callee {
        addr: 0x001f_1e28,
        f: ee::s04::f_001f1e28,
    };

    /// `HUD_DrawTextElemW` (0x001f22e8).
    pub const HUD_DRAW_TEXT_ELEM_W: Callee = Callee {
        addr: 0x001f_22e8,
        f: ee::s04::f_001f22e8,
    };

    /// `HUD_DrawWrappedText` (0x001f2aa0).
    pub const HUD_DRAW_WRAPPED_TEXT: Callee = Callee {
        addr: 0x001f_2aa0,
        f: ee::s04::f_001f2aa0,
    };

    /// `HUD_DrawWrappedTextW` (0x001f2db0).
    pub const HUD_DRAW_WRAPPED_TEXT_W: Callee = Callee {
        addr: 0x001f_2db0,
        f: ee::s04::f_001f2db0,
    };

    /// `cOVStateHUD1P_DrawProgressMeter` (0x0020eda0).
    pub const C_OV_STATE_HUD1_P_DRAW_PROGRESS_METER: Callee = Callee {
        addr: 0x0020_eda0,
        f: ee::s05::f_0020eda0,
    };

    /// `cOVStateHUD1P_DrawProgressMeterMP` (0x0020fb40).
    pub const C_OV_STATE_HUD1_P_DRAW_PROGRESS_METER_MP: Callee = Callee {
        addr: 0x0020_fb40,
        f: ee::s05::f_0020fb40,
    };

    /// `HUD_DrawMeterBar` (0x0021d1a0).
    pub const HUD_DRAW_METER_BAR: Callee = Callee {
        addr: 0x0021_d1a0,
        f: ee::s05::f_0021d1a0,
    };

    /// `HUD_DrawControlHint` (0x0021d9a0).
    pub const HUD_DRAW_CONTROL_HINT: Callee = Callee {
        addr: 0x0021_d9a0,
        f: ee::s05::f_0021d9a0,
    };

    /// `HUD_DrawRiderIndicator` (0x0021e1b0).
    pub const HUD_DRAW_RIDER_INDICATOR: Callee = Callee {
        addr: 0x0021_e1b0,
        f: ee::s05::f_0021e1b0,
    };

    /// `HUD_AlignX` (0x0021e750).
    pub const HUD_ALIGN_X: Callee = Callee {
        addr: 0x0021_e750,
        f: ee::s05::f_0021e750,
    };

    /// `HUD_AlignY` (0x0021e7a8).
    pub const HUD_ALIGN_Y: Callee = Callee {
        addr: 0x0021_e7a8,
        f: ee::s05::f_0021e7a8,
    };

    /// `HUD_DrawStretchedPanel` (0x0021e7e0).
    pub const HUD_DRAW_STRETCHED_PANEL: Callee = Callee {
        addr: 0x0021_e7e0,
        f: ee::s05::f_0021e7e0,
    };

    /// `HUD_DrawPositionPanel` (0x0021ed48).
    pub const HUD_DRAW_POSITION_PANEL: Callee = Callee {
        addr: 0x0021_ed48,
        f: ee::s05::f_0021ed48,
    };

    /// `HUD_DrawPipMeter` (0x0021f338).
    pub const HUD_DRAW_PIP_METER: Callee = Callee {
        addr: 0x0021_f338,
        f: ee::s05::f_0021f338,
    };

    /// `cOVStateHUD1P_DrawRaceTime` (0x0021f660).
    pub const C_OV_STATE_HUD1_P_DRAW_RACE_TIME: Callee = Callee {
        addr: 0x0021_f660,
        f: ee::s05::f_0021f660,
    };

    /// `cOVStateHUD1P_DrawCollectedCount` (0x0021f9b0).
    pub const C_OV_STATE_HUD1_P_DRAW_COLLECTED_COUNT: Callee = Callee {
        addr: 0x0021_f9b0,
        f: ee::s05::f_0021f9b0,
    };

    /// `cOVStateHUD1P_DrawMissionStatus` (0x0021fd38).
    pub const C_OV_STATE_HUD1_P_DRAW_MISSION_STATUS: Callee = Callee {
        addr: 0x0021_fd38,
        f: ee::s05::f_0021fd38,
    };

    /// `HUD_DrawSpeedometer` (0x002200c0).
    pub const HUD_DRAW_SPEEDOMETER: Callee = Callee {
        addr: 0x0022_00c0,
        f: ee::s05::f_002200c0,
    };

    /// `HUD_DrawFadingText` (0x002204a0).
    pub const HUD_DRAW_FADING_TEXT: Callee = Callee {
        addr: 0x0022_04a0,
        f: ee::s05::f_002204a0,
    };

    /// `HUD_DrawOptionIconText` (0x00220ad0).
    pub const HUD_DRAW_OPTION_ICON_TEXT: Callee = Callee {
        addr: 0x0022_0ad0,
        f: ee::s05::f_00220ad0,
    };

    /// `WScriptMan_GetHudTargetHeight` (0x00309ba8).
    pub const W_SCRIPT_MAN_GET_HUD_TARGET_HEIGHT: Callee = Callee {
        addr: 0x0030_9ba8,
        f: ee::s10::f_00309ba8,
    };

    /// `StrHash` (0x00317670).
    pub const STR_HASH: Callee = Callee {
        addr: 0x0031_7670,
        f: ee::s10::f_00317670,
    };

    /// `Font_DrawText` (0x00391cb0).
    pub const FONT_DRAW_TEXT_2: Callee = Callee {
        addr: 0x0039_1cb0,
        f: ee::s12::f_00391cb0,
    };

    /// `Font_MeasureText` (0x00391fb0).
    pub const FONT_MEASURE_TEXT: Callee = Callee {
        addr: 0x0039_1fb0,
        f: ee::s12::f_00391fb0,
    };

    /// `Font_FindLineBreak` (0x00392430).
    pub const FONT_FIND_LINE_BREAK: Callee = Callee {
        addr: 0x0039_2430,
        f: ee::s12::f_00392430,
    };

    /// `Font_DrawTextCentered` (0x00392908).
    pub const FONT_DRAW_TEXT_CENTERED: Callee = Callee {
        addr: 0x0039_2908,
        f: ee::s12::f_00392908,
    };

    /// `strcpy` (0x004166f4).
    pub const STRCPY: Callee = Callee {
        addr: 0x0041_66f4,
        f: ee::s15::f_004166f4,
    };

    /// `sprintf` (0x00417828).
    pub const SPRINTF_2: Callee = Callee {
        addr: 0x0041_7828,
        f: ee::s15::f_00417828,
    };
}

/// HUD fields used by the position panel.
pub(crate) mod hud {

    /// The text object (`+0x30` size, `+0x38` scaled size, `+0x40` colour).
    pub const TEXT: u32 = 0x42c;

    pub const PANEL_FLAGS: u32 = 0x474;

    pub const PANEL_X: u32 = 0x480;

    pub const PANEL_TOP: u32 = 0x484;

    pub const PANEL_BOTTOM: u32 = 0x488;

    pub const PANEL_DEPTH: u32 = 0x48c;

    pub const SPRITE: u32 = 0x494;
}

// ---------------------------------------------------------------------------
// Loading indicator.

// ---------------------------------------------------------------------------
// HUD.

/// `ldl/ldr reg, a` (an unaligned doubleword load).
#[inline(always)]
pub(crate) fn ld_d(c: &mut Cpu, reg: usize, a: u32) {
    c.ldl(reg, p(a, 7));
    c.ldr(reg, a);
}

/// `sdl/sdr reg, a` (an unaligned doubleword store).
#[inline(always)]
pub(crate) fn sd_d(c: &mut Cpu, reg: usize, a: u32) {
    c.sdl(reg, p(a, 7));
    c.sdr(reg, a);
}

/// `void HUD_DrawPositionPanel(Hud* hud, Elem* elems, Rider* rider, int
/// ordinal /*a3*/, int place /*t0*/, Vec2* scale /*t1*/, Vec2* scale2
/// /*t2*/, int mode /*t3*/, int row /*stack*/)` (0x21ed48): the race
/// position: the place number (text, from the place-name table or the
/// ordinal digits), in mode 2 its sprite with a gauge panel (one or three
/// `HUD_DrawPanelSegment`s by the gauge width).
pub fn hud_draw_position_panel(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 54;
        let frame = Frame::open(c, 0x190);
        let sp = sp(c);
        fconst(c, 0, 0x3f80_0000);
        frame.save(c, S0, 0x160);
        c.g[V0][0] = 0x0047_0000;
        frame.save(c, S7, 0xf0);
        c.g[S0][0] = c.g[A0][0];
        frame.save(c, S1, 0x150);
        c.g[S7][0] = c.g[A1][0];
        frame.save(c, S3, 0x130);
        c.g[V1][0] = 0x004a_0000;
        frame.save(c, FP, 0xe0);
        c.g[S3][0] = c.g[T0][0];
        frame.save(c, S2, 0x140);
        c.g[FP][0] = c.g[A3][0];
        frame.save(c, S4, 0x120);
        c.g[S1][0] = c.g[T1][0];
        frame.save(c, S5, 0x110);
        frame.save(c, S6, 0x100);
        frame.save_ra(c, 0xd0);
        frame.save_fpr(c, 22, 0x180);
        frame.save_fpr(c, 21, 0x178);
        frame.save_fpr(c, 20, 0x170);
        c.swc1(0, p(sp, 4));
        c.swc1(0, sp);
        let v = c.g[A2][0];
        c.sw(p(sp, 0xc0), v);
        // The ordinal digit table (0x24 bytes at 0x46ed40) to sp+0x10.
        c.g[T4][0] = 0x0046_ed40;
        let table = 0x0046_ed40u32;
        ld_d(c, A0, table);
        ld_d(c, A1, p(table, 8));
        ld_d(c, A2, p(table, 0x10));
        sd_d(c, A0, p(sp, 0x10));
        sd_d(c, A1, p(sp, 0x18));
        sd_d(c, A2, p(sp, 0x20));
        ld_d(c, A0, p(table, 0x18));
        c.g[A1][0] = c.lw(p(table, 0x20));
        sd_d(c, A0, p(sp, 0x28));
        let v = c.g[A1][0];
        c.sw(p(sp, 0x30), v);
        let v = c.g[T2][0];
        c.sw(p(sp, 0xc4), v);
        let v = c.g[T3][0];
        c.sw(p(sp, 0xc8), v);
        // A two-character string at sp+0x40 (from 0x4a22e8).
        c.g[A3][0] = 0x004a_22e8;
        c.g[V0][0] = c.lb(0x004a_22e8);
        c.g[A1][0] = c.lb(0x004a_22e9);
        let v = c.g[V0][0];
        c.sb(p(sp, 0x40), v);
        let v = c.g[A1][0];
        c.sb(p(sp, 0x41), v);
        let ordinal = c.g[FP][0] != 0;
        c.g[A0][0] = sx(p(sp, 0x10));
        if ordinal {
            c.cycles += 3;
            c.g[V0][0] = shl32(c.g[S3][0], 2);
            c.g[V0][0] = add32(c.g[A0][0], c.g[V0][0]);
            c.g[S5][0] = c.lb(r32(c, V0));
        } else {
            c.cycles += 5;
            c.g[V0][0] = shl32(c.g[S3][0], 1);
            c.g[V0][0] = add32(c.g[V0][0], 0x1e);
            c.g[V0][0] = shl32(c.g[V0][0], 24);
            c.g[S5][0] = sra32(c.g[V0][0], 24);
        }
        // Colour (1, k, 1, 1) at sp+0x80; mode 2 takes the element's.
        c.cycles += 12;
        fconst(c, 20, 0x3f80_0000);
        c.g[T0][0] = sx(p(sp, 0x80));
        ldf(c, 0, gp(c, -0x5358));
        c.g[T4][0] = 2;
        c.g[T2][0] = c.lw(p(sp, 0xc8));
        let v = c.g[T0][0];
        c.sw(p(sp, 0xcc), v);
        c.swc1(20, p(sp, 0x84));
        c.swc1(0, p(sp, 0x80));
        c.swc1(20, p(sp, 0x88));
        let mode2 = c.g[T2][0] == c.g[T4][0];
        c.swc1(20, p(sp, 0x8c));
        if mode2 {
            c.cycles += 5;
            c.g[A0][0] = 0x24;
            c.g[A1][0] = c.g[T0][0];
            c.mult(0, V0, S5, A0);
            c.g[A0][0] = add32(c.g[V0][0], c.g[S7][0]);
            call_ptr(c, callee::HUD_GET_ELEM_COLOR, 0x0021_ee84)?;
        }
        hud_draw_place(c, sp)?;
        // (false: the gauge code went straight to the epilogue, s0 restored)
        let tail = c.g[A0][0] == 0 || hud_draw_gauge(c, sp, frame)?;
        if tail {
            c.cycles += 1;
            frame.restore(c, S0, 0x160);
        }
        c.cycles += 14;
        frame.restore(c, S1, 0x150);
        frame.restore(c, S2, 0x140);
        frame.restore(c, S3, 0x130);
        frame.restore(c, S4, 0x120);
        frame.restore(c, S5, 0x110);
        frame.restore(c, S6, 0x100);
        frame.restore(c, S7, 0xf0);
        frame.restore(c, FP, 0xe0);
        frame.restore_ra(c, 0xd0);
        frame.restore_fpr(c, 22, 0x180);
        frame.restore_fpr(c, 21, 0x178);
        frame.restore_fpr(c, 20, 0x170);
        frame.close(c);
        Ok(())
    })
}

/// The place text: element s5 (0x24 bytes in s7) gives position and size,
/// aligned (`HUD_AlignElemPos`), scaled, drawn with `Font_DrawText`.
/// Leaves a0 = mode (sp+0xc8) and v1 = 0x24 as the original.
pub(crate) fn hud_draw_place(c: &mut Cpu, sp: u32) -> Flow {
    c.cycles += 84;
    c.g[V1][0] = 0x24;
    c.g[V0][0] = c.lw(gp(c, -0xf28));
    c.mult(0, V1, S5, V1);
    c.g[S4][0] = sx(p(sp, 0x50));
    c.g[V0][0] = add32(c.g[V0][0], c.g[S3][0]);
    c.g[A1][0] = c.g[S4][0];
    c.g[S2][0] = add32(c.g[V1][0], c.g[S7][0]);
    c.g[V1][0] = c.lbu(r32(c, V0));
    c.g[A0][0] = c.g[S2][0];
    let v = c.g[V1][0];
    c.sb(p(sp, 0x40), v);
    call_ptr(c, callee::HUD_GET_ELEM_POS, 0x0021_eeb0)?;
    c.g[S3][0] = sx(p(sp, 0x60));
    c.g[A0][0] = c.g[S2][0];
    c.g[A1][0] = c.g[S3][0];
    c.g[A2][0] = 0;
    call_ptr(c, callee::HUD_GET_ELEM_SIZE, 0x0021_eec4)?;
    c.g[S6][0] = sx(p(sp, 0x70));
    let elem = r32(c, S2);
    c.g[T2][0] = c.lb(p(elem, 0x21));
    c.g[T1][0] = c.lb(p(elem, 0x20));
    c.g[A0][0] = c.g[S0][0];
    c.g[A2][0] = c.g[S4][0];
    c.g[A3][0] = c.g[S3][0];
    c.g[T0][0] = c.g[S1][0];
    c.g[A1][0] = c.g[S6][0];
    c.g[T3][0] = c.g[FP][0];
    call_ptr(c, callee::HUD_ALIGN_ELEM_POS, 0x0021_eeec)?;
    // scale *= k * size
    let scale_at = r32(c, S1);
    let sx_ = ldf(c, 1, scale_at);
    c.g[A3][0] = 0xffff_ffff_ffff_fc1f;
    let sy = ldf(c, 0, p(scale_at, 4));
    c.g[A1][0] = sx(p(sp, 0x40));
    let k = ldf(c, 3, gp(c, -0x5354));
    let h = ldf(c, 2, p(sp, 0x64));
    let w = ldf(c, 4, p(sp, 0x60));
    let ny = sy * k * h;
    setf(c, 0, ny);
    let nx = sx_ * k * w;
    setf(c, 1, nx);
    c.swc1(0, p(scale_at, 4));
    c.swc1(1, scale_at);
    // Draw row: bits 5..9 of the draw context flags = elem row + row.
    c.g[V1][0] = c.lw(gp(c, -0x854));
    c.g[V0][0] = c.lb(p(elem, 0x22));
    c.g[A0][0] = c.lw(at(c, V1, 0xe84));
    c.g[A2][0] = c.lw(p(sp, 0x190));
    c.g[V1][0] = c.lw(at(c, A0, 8));
    c.g[V0][0] = add32(c.g[V0][0], c.g[A2][0]);
    c.g[V0][0] = shl32(c.g[V0][0], 5);
    c.g[V1][0] &= c.g[A3][0];
    c.g[V0][0] &= 0x3e0;
    c.g[V1][0] |= c.g[V0][0];
    let v = c.g[V1][0];
    c.sw(at(c, A0, 8), v);
    // Text colour from sp+0x80.
    c.g[V0][0] = c.lw(p(r32(c, S0), hud::TEXT));
    let text = r32(c, V0);
    ld_d(c, T0, p(sp, 0x80));
    ld_d(c, T2, p(sp, 0x88));
    sd_d(c, T0, p(text, 0x40));
    sd_d(c, T2, p(text, 0x48));
    scale_text(c, scale_at, V1);
    c.g[A0][0] = c.lw(p(r32(c, S0), hud::TEXT));
    ldf(c, 12, p(sp, 0x70));
    ldf(c, 13, p(sp, 0x74));
    call_ptr(c, callee::FONT_DRAW_TEXT, 0x0021_efa4)?;
    // Back to unit text scale (sp+0).
    scale_text(c, sp, V0);
    c.g[A0][0] = c.lw(p(sp, 0xc8));
    c.g[V1][0] = 0x24;
    Ok(())
}

/// `t = hud->text (reg); t->scaled = t->size * scale` (x, y).
#[inline(always)]
pub(crate) fn scale_text(c: &mut Cpu, scale_at: u32, reg: usize) {
    c.g[reg][0] = c.lw(p(r32(c, S0), hud::TEXT));
    let text = r32(c, reg);
    let s0 = ldf(c, 1, scale_at);
    let w = ldf(c, 0, p(text, 0x30));
    let h = ldf(c, 2, p(text, 0x34));
    let sw = w * s0;
    setf(c, 0, sw);
    c.swc1(0, p(text, 0x38));
    let s1 = ldf(c, 1, p(scale_at, 4));
    let sh = h * s1;
    setf(c, 2, sh);
    c.swc1(2, p(text, 0x3c));
}

/// Modes other than 0: the place sprite (element s5 + 1), then in mode 2
/// the gauge panel when the rider's gauge (+0x64) is positive. `Ok(false)`
/// where the original goes straight to the epilogue with s0 restored.
pub(crate) fn hud_draw_gauge(
    c: &mut Cpu,
    sp: u32,
    frame: Frame,
) -> Result<bool, crate::call::Unwound> {
    c.cycles += 63;
    c.g[A1][0] = c.g[S4][0];
    c.lo[0] = c.g[V1][0];
    c.madd(0, V0, S5, V1);
    c.g[S1][0] = add32(c.g[S7][0], c.g[V0][0]);
    c.g[A0][0] = c.g[S1][0];
    call_ptr(c, callee::HUD_GET_ELEM_POS, 0x0021_efec)?;
    c.g[A0][0] = c.g[S1][0];
    c.g[A1][0] = c.g[S3][0];
    c.g[A2][0] = 0;
    call_ptr(c, callee::HUD_GET_ELEM_SIZE, 0x0021_effc)?;
    c.g[A0][0] = c.lw(p(sp, 0xc4));
    c.g[T0][0] = c.g[SP][0];
    let w = ldf(c, 1, p(sp, 0x60));
    c.g[A2][0] = c.g[S4][0];
    let scale2 = r32(c, A0);
    let ky = ldf(c, 3, p(scale2, 4));
    c.g[A3][0] = c.g[S3][0];
    let kx = ldf(c, 2, scale2);
    c.g[T3][0] = c.g[FP][0];
    let h = ldf(c, 0, p(sp, 0x64));
    c.g[A0][0] = c.g[S0][0];
    setf(c, 1, w * kx);
    c.g[A1][0] = c.g[S6][0];
    setf(c, 0, h * ky);
    c.swc1(1, p(sp, 0x60));
    c.swc1(0, p(sp, 0x64));
    let place_elem = r32(c, S2);
    c.g[T2][0] = c.lb(p(place_elem, 0x21));
    c.g[T1][0] = c.lb(p(place_elem, 0x20));
    call_ptr(c, callee::HUD_ALIGN_ELEM_POS, 0x0021_f044)?;
    c.g[A1][0] = c.lw(p(sp, 0xcc));
    c.g[A0][0] = c.g[S1][0];
    call_ptr(c, callee::HUD_GET_ELEM_COLOR, 0x0021_f050)?;
    c.g[V0][0] = c.lw(p(r32(c, S0), hud::TEXT));
    let text = r32(c, V0);
    c.g[A2][0] = c.g[S6][0];
    c.g[T1][0] = c.lw(p(sp, 0xcc));
    c.g[A3][0] = c.g[S3][0];
    ld_d(c, A1, p(sp, 0x80));
    ld_d(c, T0, p(sp, 0x88));
    sd_d(c, A1, p(text, 0x40));
    sd_d(c, T0, p(text, 0x48));
    c.g[A0][0] = c.g[S0][0];
    c.g[T2][0] = 0xffff_ffff_ffff_fc1f;
    c.g[T0][0] = c.g[SP][0];
    c.g[V1][0] = c.lw(gp(c, -0x854));
    c.g[V0][0] = c.lb(at(c, S1, 0x22));
    c.g[A1][0] = c.lw(at(c, V1, 0xe84));
    c.g[V1][0] = c.lw(p(sp, 0x190));
    c.g[V0][0] = add32(c.g[V0][0], c.g[V1][0]);
    c.g[V1][0] = c.lw(at(c, A1, 8));
    c.g[V0][0] = shl32(c.g[V0][0], 5);
    c.g[V0][0] &= 0x3e0;
    c.g[V1][0] &= c.g[T2][0];
    c.g[V1][0] |= c.g[V0][0];
    let v = c.g[V1][0];
    c.sw(at(c, A1, 8), v);
    c.g[A1][0] = c.lw(p(r32(c, S0), hud::SPRITE));
    call_ptr(c, callee::HUD_DRAW_SPRITE, 0x0021_f0c0)?;
    c.g[T4][0] = c.lw(p(sp, 0xc8));
    c.g[V0][0] = 2;
    if c.g[T4][0] != c.g[V0][0] {
        frame.restore(c, S0, 0x160);
        return Ok(false);
    }
    c.cycles += 7;
    c.g[V1][0] = c.lw(p(sp, 0xc0));
    setf(c, 0, FpuF32::ZERO);
    let gauge = ldf(c, 1, at(c, V1, 0x64));
    let positive = le(c, FpuF32::ZERO, gauge);
    c.g[A1][0] = c.lw(p(sp, 0x190));
    if !positive {
        return Ok(true);
    }
    hud_draw_gauge_panel(c, sp, frame)
}

/// The gauge panel: row - 1, the rider's gauge rectangle (+0x54) widened
/// by the gauge (doubled past 1), then one `HUD_DrawPanelSegment` when it
/// is at most 72 wide, else three (36-wide ends and the middle).
pub(crate) fn hud_draw_gauge_panel(
    c: &mut Cpu,
    sp: u32,
    frame: Frame,
) -> Result<bool, crate::call::Unwound> {
    c.cycles += 36;
    c.g[A2][0] = 0xffff_ffff_ffff_fc1f;
    c.g[V1][0] = c.lw(gp(c, -0x854));
    c.g[A0][0] = sx(r32(c, A1).wrapping_sub(1));
    c.g[V0][0] = c.lb(at(c, S1, 0x22));
    c.g[A1][0] = c.lw(at(c, V1, 0xe84));
    c.g[V0][0] = add32(c.g[V0][0], c.g[A0][0]);
    let base = ldf(c, 4, gp(c, -0x5350));
    c.g[V1][0] = c.lw(at(c, A1, 8));
    c.g[V0][0] = shl32(c.g[V0][0], 5);
    c.g[V0][0] &= 0x3e0;
    let k = ldf(c, 3, gp(c, -0x534c));
    c.g[V1][0] &= c.g[A2][0];
    c.g[V1][0] |= c.g[V0][0];
    let v = c.g[V1][0];
    c.sw(at(c, A1, 8), v);
    c.g[A3][0] = c.lw(p(sp, 0xc0));
    let rider = r32(c, A3);
    ld_d(c, T0, p(rider, 0x54));
    ld_d(c, T2, p(rider, 0x5c));
    sd_d(c, T0, p(sp, 0x90));
    sd_d(c, T2, p(sp, 0x98));
    let gauge = ldf(c, 1, p(rider, 0x64));
    ld_d(c, V1, p(sp, 0x70));
    sd_d(c, V1, p(sp, 0xa0));
    ld_d(c, A3, p(sp, 0x60));
    sd_d(c, A3, p(sp, 0xb0));
    let over = lt(c, fr(c, 20), gauge);
    let rect_w = ldf(c, 2, p(sp, 0x90));
    let t = if over {
        c.cycles += 5;
        let two = fconst(c, 0, 0x4000_0000);
        let d = two - gauge;
        setf(c, 0, d);
        d * k
    } else {
        c.cycles += 1;
        gauge * k
    };
    setf(c, 0, t);
    // Rectangle at sp+0x90 (w), position sp+0xa0, size sp+0xb0.
    c.cycles += 33;
    let t = t + base;
    setf(c, 0, t);
    let w = rect_w * t;
    setf(c, 5, w);
    let sy = ldf(c, 4, p(sp, 0xb4));
    let m = ldf(c, 0, gp(c, -0x5348));
    let sxz = ldf(c, 3, p(sp, 0xb0));
    let gy = sy * m;
    setf(c, 7, gy);
    let half = fconst(c, 8, 0x3f00_0000);
    let gx = sxz * m;
    setf(c, 0, gx);
    c.swc1(5, p(sp, 0x90));
    let px = ldf(c, 2, p(sp, 0xa0));
    let hy = gy * half;
    setf(c, 6, hy);
    let py = ldf(c, 1, p(sp, 0xa4));
    let hx = gx * half;
    setf(c, 5, hx);
    c.g[V1][0] = c.lw(at(c, S0, hud::PANEL_FLAGS));
    setf(c, 3, sxz + gx);
    c.g[A0][0] = c.lw(gp(c, -0x854));
    setf(c, 1, py - hy);
    let end_w = fconst(c, 22, 0x4290_0000);
    setf(c, 2, px - hx);
    setf(c, 4, sy + gy);
    c.swc1(3, p(sp, 0xb0));
    c.swc1(1, p(sp, 0xa4));
    c.swc1(2, p(sp, 0xa0));
    c.swc1(4, p(sp, 0xb4));
    c.g[V0][0] = c.lw(at(c, A0, 0xe84));
    let v = c.g[V1][0];
    c.sh(at(c, V0, 0x10), v);
    let width = ldf(c, 12, p(sp, 0xb0));
    let wide = lt(c, end_w, width);
    c.g[S1][0] = sx(p(sp, 0xa0));
    let hud_at = r32(c, S0);
    if !wide {
        c.cycles += 9;
        c.g[A0][0] = c.g[S0][0];
        ldf(c, 13, p(sp, 0xb4));
        ldf(c, 14, p(hud_at, hud::PANEL_TOP));
        c.g[A2][0] = c.g[S1][0];
        ldf(c, 15, p(hud_at, hud::PANEL_X));
        c.g[A1][0] = sx(p(sp, 0x90));
        ldf(c, 16, p(hud_at, hud::PANEL_BOTTOM));
        ldf(c, 17, p(hud_at, hud::PANEL_DEPTH));
        callee::HUD_DRAW_PANEL_SEGMENT.call(c, 0x0021_f2f8)?;
        return Ok(true);
    }
    // Three segments: left end, right end, middle.
    c.cycles += 47;
    let top = ldf(c, 20, p(hud_at, hud::PANEL_TOP));
    c.g[A1][0] = sx(p(sp, 0x90));
    let bottom = ldf(c, 0, p(hud_at, hud::PANEL_BOTTOM));
    c.g[A0][0] = c.g[S0][0];
    c.mov_s(14, 20);
    let end = fconst(c, 21, 0x4210_0000);
    let mid = (top + bottom) * half;
    ldf(c, 13, p(sp, 0xb4));
    ldf(c, 15, p(hud_at, hud::PANEL_X));
    setf(c, 12, end);
    ldf(c, 17, p(hud_at, hud::PANEL_DEPTH));
    c.g[A2][0] = c.g[S1][0];
    setf(c, 20, mid);
    setf(c, 16, mid);
    callee::HUD_DRAW_PANEL_SEGMENT.call(c, 0x0021_f258)?;
    let x = ldf(c, 0, p(sp, 0xa0));
    c.g[A0][0] = c.g[S0][0];
    let width = ldf(c, 12, p(sp, 0xb0));
    c.g[A1][0] = sx(p(sp, 0x90));
    let x = x + fr(c, 21);
    setf(c, 0, x);
    ldf(c, 15, p(hud_at, hud::PANEL_X));
    setf(c, 12, width - fr(c, 22));
    ldf(c, 17, p(hud_at, hud::PANEL_DEPTH));
    ldf(c, 13, p(sp, 0xb4));
    c.g[A2][0] = c.g[S1][0];
    c.swc1(0, p(sp, 0xa0));
    c.mov_s(14, 20);
    c.mov_s(16, 20);
    callee::HUD_DRAW_PANEL_SEGMENT.call(c, 0x0021_f290)?;
    let width = ldf(c, 1, p(sp, 0xb0));
    c.g[A0][0] = c.g[S0][0];
    let x = ldf(c, 0, p(sp, 0xa0));
    c.g[A2][0] = c.g[S1][0];
    let rest = width - fr(c, 22);
    setf(c, 1, rest);
    ldf(c, 13, p(sp, 0xb4));
    c.mov_s(12, 21);
    c.mov_s(14, 20);
    c.g[A1][0] = sx(p(sp, 0x90));
    setf(c, 0, x + rest);
    c.swc1(0, p(sp, 0xa0));
    let hud_at = r32(c, A0);
    ldf(c, 15, p(hud_at, hud::PANEL_X));
    ldf(c, 16, p(hud_at, hud::PANEL_BOTTOM));
    ldf(c, 17, p(hud_at, hud::PANEL_DEPTH));
    callee::HUD_DRAW_PANEL_SEGMENT.call(c, 0x0021_f2cc)?;
    frame.restore(c, S0, 0x160);
    Ok(false)
}

// ---------------------------------------------------------------------------
// HUD and pause screens.

/// `void cOVStateHUD1P_Render(cOVStateHUD1P* self)` (0x001ec3f8): the 1P HUD's
/// 2D render pass, block for block (see the module docs).  Every `pc` in the
/// `match` is a block label of the original, so the function can be entered at
/// any of them.
pub fn c_ov_state_hud1p_render(c: &mut Cpu) {
    let mut pc: u32 = c.pc;
    loop {
        match pc {
            0x001ec3f8 => {
                c.cycles += 32;
                c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x470));
                c.g[AT][0] = 0x3f800000;
                c.mtc1(1, 0);
                c.sq(22, (c.g[SP][0] as u32).wrapping_add(0x3b0));
                c.g[V0][0] = Addr((c.g[GP][0] as u32).wrapping_add(0x1450)).lw(c);
                c.g[S6][0] = c.g[A0][0];
                c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x410));
                c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x400));
                c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x3f0));
                c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x3e0));
                c.sq(20, (c.g[SP][0] as u32).wrapping_add(0x3d0));
                c.sq(21, (c.g[SP][0] as u32).wrapping_add(0x3c0));
                c.sq(23, (c.g[SP][0] as u32).wrapping_add(0x3a0));
                c.sq(30, (c.g[SP][0] as u32).wrapping_add(0x390));
                Addr((c.g[SP][0] as u32).wrapping_add(0x380)).sd(c, c.g[RA][0]);
                c.swc1(29, (c.g[SP][0] as u32).wrapping_add(0x468));
                c.swc1(28, (c.g[SP][0] as u32).wrapping_add(0x460));
                c.swc1(27, (c.g[SP][0] as u32).wrapping_add(0x458));
                c.swc1(26, (c.g[SP][0] as u32).wrapping_add(0x450));
                c.swc1(25, (c.g[SP][0] as u32).wrapping_add(0x448));
                c.swc1(24, (c.g[SP][0] as u32).wrapping_add(0x440));
                c.swc1(23, (c.g[SP][0] as u32).wrapping_add(0x438));
                c.swc1(22, (c.g[SP][0] as u32).wrapping_add(0x430));
                c.swc1(21, (c.g[SP][0] as u32).wrapping_add(0x428));
                c.swc1(20, (c.g[SP][0] as u32).wrapping_add(0x420));
                c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0x40));
                c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0x30));
                c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0x34));
                Addr((c.g[SP][0] as u32).wrapping_add(0x44)).sw(c, 0u64);
                Addr((c.g[SP][0] as u32).wrapping_add(0x48)).sw(c, 0u64);
                let t = c.g[V0][0] != 0u64;
                Addr((c.g[SP][0] as u32).wrapping_add(0x4c)).sw(c, 0u64);
                if t {
                    pc = 0x001f10a0;
                    continue;
                }
                pc = 0x001ec478;
                continue;
            }
            0x001ec478 => {
                c.cycles += 94;
                if callee::BE_LIBRARY_GET_INSTANCE.call(c, 0x001ec480).is_err() {
                    return;
                }
                c.g[A1][0] = 0x4;
                c.g[A0][0] = c.g[V0][0];
                if callee::BE_LIBRARY_GET_INTERFACE
                    .call(c, 0x001ec48c)
                    .is_err()
                {
                    return;
                }
                c.g[A0][0] = Addr((c.g[GP][0] as u32).wrapping_sub(0x854)).lw(c);
                c.g[V0][0] = Addr((c.g[A0][0] as u32).wrapping_add(0xe84)).lw(c);
                c.ldl(3, (c.g[V0][0] as u32).wrapping_add(0x7));
                c.ldr(3, c.g[V0][0] as u32);
                c.ldl(5, (c.g[V0][0] as u32).wrapping_add(0xf));
                c.ldr(5, (c.g[V0][0] as u32).wrapping_add(0x8));
                c.g[A2][0] = Addr((c.g[V0][0] as u32).wrapping_add(0x10)).lw(c);
                c.sdl(3, (c.g[V0][0] as u32).wrapping_add(0x1b));
                c.sdr(3, (c.g[V0][0] as u32).wrapping_add(0x14));
                c.sdl(5, (c.g[V0][0] as u32).wrapping_add(0x23));
                c.sdr(5, (c.g[V0][0] as u32).wrapping_add(0x1c));
                Addr((c.g[V0][0] as u32).wrapping_add(0x24)).sw(c, c.g[A2][0]);
                c.g[V1][0] = Addr((c.g[A0][0] as u32).wrapping_add(0xe84)).lw(c);
                c.g[A1][0] = Addr((c.g[GP][0] as u32).wrapping_sub(0x854)).lw(c);
                c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x14));
                Addr((c.g[A0][0] as u32).wrapping_add(0xe84)).sw(c, c.g[V1][0]);
                c.g[V0][0] = Addr((c.g[A1][0] as u32).wrapping_add(0x10d8)).lw(c);
                c.g[A0][0] = Addr((c.g[V0][0] as u32).wrapping_add(0xa8)).lh(c);
                c.g[V1][0] = Addr((c.g[V0][0] as u32).wrapping_add(0xac)).lw(c);
                let t = c.g[V1][0] as u32;
                c.g[A0][0] = sx((c.g[A1][0] as u32).wrapping_add(c.g[A0][0] as u32));
                if call_ptr(c, t, 0x001ec4e0).is_err() {
                    return;
                }
                c.g[A1][0] = Addr((c.g[GP][0] as u32).wrapping_sub(0x854)).lw(c);
                c.g[V0][0] = Addr((c.g[A1][0] as u32).wrapping_add(0x10d8)).lw(c);
                c.g[A0][0] = Addr((c.g[V0][0] as u32).wrapping_add(0xf8)).lh(c);
                c.g[V1][0] = Addr((c.g[V0][0] as u32).wrapping_add(0xfc)).lw(c);
                let t = c.g[V1][0] as u32;
                c.g[A0][0] = sx((c.g[A1][0] as u32).wrapping_add(c.g[A0][0] as u32));
                if call_ptr(c, t, 0x001ec4f8).is_err() {
                    return;
                }
                c.g[V0][0] = Addr((c.g[GP][0] as u32).wrapping_sub(0x854)).lw(c);
                c.g[A0][0] = 0x500000;
                c.g[A2][0] = 0xfffffffffe7f0000;
                c.g[T3][0] = 0x1000000;
                c.g[V1][0] = Addr((c.g[V0][0] as u32).wrapping_add(0xe84)).lw(c);
                c.g[A2][0] = c.g[A2][0] | 0xffff;
                c.g[T0][0] = 0xffffffffffcf0000;
                c.g[T2][0] = 0xfffffffffff00000;
                c.g[T6][0] = sx((c.g[A0][0] as u32).wrapping_add(0x1420));
                c.ldl(9, (c.g[T6][0] as u32).wrapping_add(0x7));
                c.ldr(9, c.g[T6][0] as u32);
                c.ldl(12, (c.g[T6][0] as u32).wrapping_add(0xf));
                c.ldr(12, (c.g[T6][0] as u32).wrapping_add(0x8));
                c.g[T5][0] = Addr((c.g[T6][0] as u32).wrapping_add(0x10)).lw(c);
                c.sdl(9, (c.g[V1][0] as u32).wrapping_add(0x7));
                c.sdr(9, c.g[V1][0] as u32);
                c.sdl(12, (c.g[V1][0] as u32).wrapping_add(0xf));
                c.sdr(12, (c.g[V1][0] as u32).wrapping_add(0x8));
                Addr((c.g[V1][0] as u32).wrapping_add(0x10)).sw(c, c.g[T5][0]);
                c.g[T0][0] = c.g[T0][0] | 0xffff;
                c.g[T2][0] = c.g[T2][0] | 0xfff;
                c.g[T1][0] = 0x10000;
                c.g[A3][0] = Addr((c.g[GP][0] as u32).wrapping_sub(0x854)).lw(c);
                c.g[T1][0] = c.g[T1][0] | 0x4000;
                c.g[T4][0] = 0xffffffffffffff83;
                c.g[A1][0] = 0x500000;
                c.g[A0][0] = Addr((c.g[A3][0] as u32).wrapping_add(0xe84)).lw(c);
                c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0xe60));
                c.g[V0][0] = Addr((c.g[A0][0] as u32).wrapping_add(0x4)).lw(c);
                c.g[V0][0] = c.g[V0][0] & c.g[A2][0];
                c.g[V0][0] = c.g[V0][0] | c.g[T3][0];
                Addr((c.g[A0][0] as u32).wrapping_add(0x4)).sw(c, c.g[V0][0]);
                c.g[V1][0] = Addr((c.g[A3][0] as u32).wrapping_add(0xe84)).lw(c);
                c.g[V0][0] = Addr((c.g[V1][0] as u32).wrapping_add(0x4)).lw(c);
                c.g[V0][0] = c.g[V0][0] & c.g[T0][0];
                Addr((c.g[V1][0] as u32).wrapping_add(0x4)).sw(c, c.g[V0][0]);
                c.g[A0][0] = Addr((c.g[A3][0] as u32).wrapping_add(0xe84)).lw(c);
                c.g[V0][0] = Addr((c.g[A0][0] as u32).wrapping_add(0x4)).lw(c);
                c.g[V0][0] = c.g[V0][0] & c.g[T2][0];
                c.g[V0][0] = c.g[V0][0] | c.g[T1][0];
                Addr((c.g[A0][0] as u32).wrapping_add(0x4)).sw(c, c.g[V0][0]);
                c.g[A2][0] = Addr((c.g[A3][0] as u32).wrapping_add(0xe84)).lw(c);
                c.g[V0][0] = Addr((c.g[A2][0] as u32).wrapping_add(0x4)).lw(c);
                c.g[V0][0] = c.g[V0][0] & c.g[T4][0];
                c.g[V0][0] = c.g[V0][0] | 0x14;
                Addr((c.g[A2][0] as u32).wrapping_add(0x4)).sw(c, c.g[V0][0]);
                c.g[V1][0] = Addr((c.g[A3][0] as u32).wrapping_add(0x10d8)).lw(c);
                c.g[A0][0] = Addr((c.g[V1][0] as u32).wrapping_add(0x110)).lh(c);
                c.g[V0][0] = Addr((c.g[V1][0] as u32).wrapping_add(0x114)).lw(c);
                let t = c.g[V0][0] as u32;
                c.g[A0][0] = sx((c.g[A3][0] as u32).wrapping_add(c.g[A0][0] as u32));
                if call_ptr(c, t, 0x001ec5c4).is_err() {
                    return;
                }
                c.g[A0][0] = Addr((c.g[GP][0] as u32).wrapping_sub(0x854)).lw(c);
                c.g[V1][0] = Addr((c.g[A0][0] as u32).wrapping_add(0x10d8)).lw(c);
                c.g[V0][0] = Addr((c.g[V1][0] as u32).wrapping_add(0xb8)).lh(c);
                c.g[S1][0] = sx((c.g[V1][0] as u32).wrapping_add(0xbc));
                c.g[A1][0] = Addr((c.g[V1][0] as u32).wrapping_add(0x50)).lh(c);
                c.g[S0][0] = sx((c.g[A0][0] as u32).wrapping_add(c.g[V0][0] as u32));
                c.g[V0][0] = Addr((c.g[V1][0] as u32).wrapping_add(0x54)).lw(c);
                let t = c.g[V0][0] as u32;
                c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(c.g[A1][0] as u32));
                if call_ptr(c, t, 0x001ec5e8).is_err() {
                    return;
                }
                let t = (c.g[V0][0] as i64) < 0;
                c.g[A1][0] = Addr((c.g[GP][0] as u32).wrapping_sub(0x854)).lw(c);
                if t {
                    pc = 0x001ec600;
                    continue;
                }
                pc = 0x001ec5f0;
                continue;
            }
            0x001ec5f0 => {
                c.cycles += 4;
                c.mtc1(2, 20);
                c.cvt_s_w(20, 20);
                let t = true;
                c.g[V1][0] = Addr((c.g[A1][0] as u32).wrapping_add(0x10d8)).lw(c);
                if t {
                    pc = 0x001ec61c;
                    continue;
                }
                pc = 0x001ec600;
                continue;
            }
            0x001ec600 => {
                c.cycles += 7;
                c.g[V1][0] = sx((c.g[V0][0] as u32) >> 1);
                c.g[V0][0] = c.g[V0][0] & 0x1;
                c.g[V0][0] = c.g[V0][0] | c.g[V1][0];
                c.mtc1(2, 20);
                c.cvt_s_w(20, 20);
                c.add_s(20, 20, 20);
                c.g[V1][0] = Addr((c.g[A1][0] as u32).wrapping_add(0x10d8)).lw(c);
                pc = 0x001ec61c;
                continue;
            }
            0x001ec61c => {
                c.cycles += 6;
                c.g[A0][0] = Addr((c.g[V1][0] as u32).wrapping_add(0x58)).lh(c);
                c.g[V0][0] = Addr((c.g[V1][0] as u32).wrapping_add(0x5c)).lw(c);
                let t = c.g[V0][0] as u32;
                c.g[A0][0] = sx((c.g[A1][0] as u32).wrapping_add(c.g[A0][0] as u32));
                if call_ptr(c, t, 0x001ec62c).is_err() {
                    return;
                }
                let t = (c.g[V0][0] as i64) < 0;
                c.g[V1][0] = sx((c.g[V0][0] as u32) >> 1);
                if t {
                    pc = 0x001ec644;
                    continue;
                }
                pc = 0x001ec634;
                continue;
            }
            0x001ec634 => {
                c.cycles += 4;
                c.mtc1(2, 15);
                c.cvt_s_w(15, 15);
                let t = true;

                if t {
                    pc = 0x001ec658;
                    continue;
                }
                pc = 0x001ec644;
                continue;
            }
            0x001ec644 => {
                c.cycles += 5;
                c.g[V0][0] = c.g[V0][0] & 0x1;
                c.g[V0][0] = c.g[V0][0] | c.g[V1][0];
                c.mtc1(2, 15);
                c.cvt_s_w(15, 15);
                c.add_s(15, 15, 15);
                pc = 0x001ec658;
                continue;
            }
            0x001ec658 => {
                c.cycles += 31;
                c.mtc1(0, 12);
                c.g[A0][0] = c.g[S0][0];
                c.g[V0][0] = Addr(c.g[S1][0] as u32).lw(c);
                c.mov_s(14, 20);
                c.mov_s(13, 12);
                let t = c.g[V0][0] as u32;
                c.g[A1][0] = 0x1;
                if call_ptr(c, t, 0x001ec674).is_err() {
                    return;
                }
                c.g[A3][0] = Addr((c.g[GP][0] as u32).wrapping_sub(0x854)).lw(c);
                c.g[A1][0] = 0x1;
                c.mtc1(0, 12);
                c.g[A2][0] = 0u64;
                c.g[V0][0] = Addr((c.g[A3][0] as u32).wrapping_add(0x10d8)).lw(c);
                c.g[AT][0] = 0x44200000;
                c.mtc1(1, 14);
                c.mov_s(13, 12);
                c.g[A0][0] = Addr((c.g[V0][0] as u32).wrapping_add(0xd0)).lh(c);
                c.mov_s(16, 12);
                c.g[V1][0] = Addr((c.g[V0][0] as u32).wrapping_add(0xd4)).lw(c);
                c.g[AT][0] = 0x43f00000;
                c.mtc1(1, 15);
                c.g[AT][0] = 0x3f800000;
                c.mtc1(1, 17);
                let t = c.g[V1][0] as u32;
                c.g[A0][0] = sx((c.g[A3][0] as u32).wrapping_add(c.g[A0][0] as u32));
                if call_ptr(c, t, 0x001ec6b8).is_err() {
                    return;
                }
                c.g[A0][0] = Addr((c.g[GP][0] as u32).wrapping_sub(0x848)).lw(c);
                c.g[A1][0] = 0x1;
                c.g[V0][0] = Addr((c.g[A0][0] as u32).wrapping_add(0x84)).lw(c);
                c.g[V1][0] = Addr((c.g[V0][0] as u32).wrapping_add(0x84)).lw(c);
                c.g[V1][0] = Addr((c.g[V1][0] as u32).wrapping_add(0x10)).lw(c);
                let t = c.g[V1][0] != c.g[A1][0];
                Addr((c.g[SP][0] as u32).wrapping_add(0x320)).sw(c, c.g[V1][0]);
                if t {
                    pc = 0x001ec6f4;
                    continue;
                }
                pc = 0x001ec6d4;
                continue;
            }
            0x001ec6d4 => {
                c.cycles += 8;
                c.g[V0][0] = 0x470000;
                c.g[V1][0] = sx((c.g[S6][0] as u32).wrapping_add(0x53c));
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x68b0));
                c.g[A0][0] = sx((c.g[S6][0] as u32).wrapping_add(0x54c));
                Addr((c.g[SP][0] as u32).wrapping_add(0x328)).sw(c, c.g[V1][0]);
                Addr((c.g[SP][0] as u32).wrapping_add(0x324)).sw(c, c.g[V0][0]);
                let t = true;
                Addr((c.g[SP][0] as u32).wrapping_add(0x32c)).sw(c, c.g[A0][0]);
                if t {
                    pc = 0x001ec710;
                    continue;
                }
                pc = 0x001ec6f4;
                continue;
            }
            0x001ec6f4 => {
                c.cycles += 7;
                c.g[V0][0] = 0x470000;
                c.g[A1][0] = sx((c.g[S6][0] as u32).wrapping_add(0x544));
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x73f0));
                c.g[A2][0] = sx((c.g[S6][0] as u32).wrapping_add(0x554));
                Addr((c.g[SP][0] as u32).wrapping_add(0x328)).sw(c, c.g[A1][0]);
                Addr((c.g[SP][0] as u32).wrapping_add(0x324)).sw(c, c.g[V0][0]);
                Addr((c.g[SP][0] as u32).wrapping_add(0x32c)).sw(c, c.g[A2][0]);
                pc = 0x001ec710;
                continue;
            }
            0x001ec710 => {
                c.cycles += 5;
                c.g[V0][0] = Addr((c.g[S6][0] as u32).wrapping_add(0x3cc)).lw(c);
                c.g[V1][0] = 0x20000;
                c.g[V0][0] = c.g[V0][0] & c.g[V1][0];
                let t = c.g[V0][0] == 0u64;
                c.g[T1][0] = 0u64;
                if t {
                    pc = 0x001ec810;
                    continue;
                }
                pc = 0x001ec724;
                continue;
            }
            0x001ec724 => {
                c.cycles += 59;
                c.g[A1][0] = Addr((c.g[S6][0] as u32).wrapping_add(0x428)).lw(c);
                c.g[A2][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x324)).lw(c);
                c.g[A0][0] = c.g[S6][0];
                c.g[A3][0] = 0x3e;
                c.g[T0][0] = sx((c.g[S6][0] as u32).wrapping_add(0x944));
                c.g[T2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x50));
                if callee::HUD_DRAW_WRAPPED_TEXT_W.call(c, 0x001ec740).is_err() {
                    return;
                }
                c.lwc1(4, (c.g[SP][0] as u32).wrapping_add(0x50));
                c.g[V0][0] = 0x4d0000;
                c.lwc1(1, (c.g[SP][0] as u32).wrapping_add(0x54));
                c.g[T2][0] = 0xfffffffffffffc1f;
                c.lwc1(2, (c.g[SP][0] as u32).wrapping_add(0x58));
                c.g[A0][0] = c.g[S6][0];
                c.lwc1(0, (c.g[SP][0] as u32).wrapping_add(0x5c));
                c.g[A1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x70));
                c.g[AT][0] = 0x41200000;
                c.mtc1(1, 3);
                c.g[A2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x80));
                c.g[AT][0] = 0x40a00000;
                c.mtc1(1, 5);
                c.g[A3][0] = sx((c.g[SP][0] as u32).wrapping_add(0x30));
                c.add_s(0, 0, 3);
                c.g[V1][0] = Addr((c.g[GP][0] as u32).wrapping_sub(0x854)).lw(c);
                c.add_s(2, 2, 3);
                c.g[T0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x60));
                c.sub_s(1, 1, 5);
                c.sub_s(4, 4, 5);
                c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0x5c));
                c.swc1(2, (c.g[SP][0] as u32).wrapping_add(0x58));
                c.swc1(1, (c.g[SP][0] as u32).wrapping_add(0x54));
                c.swc1(4, (c.g[SP][0] as u32).wrapping_add(0x50));
                c.g[T5][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x7838));
                c.ldl(9, (c.g[T5][0] as u32).wrapping_add(0x7));
                c.ldr(9, c.g[T5][0] as u32);
                c.ldl(11, (c.g[T5][0] as u32).wrapping_add(0xf));
                c.ldr(11, (c.g[T5][0] as u32).wrapping_add(0x8));
                c.sdl(9, (c.g[SP][0] as u32).wrapping_add(0x67));
                c.sdr(9, (c.g[SP][0] as u32).wrapping_add(0x60));
                c.sdl(11, (c.g[SP][0] as u32).wrapping_add(0x6f));
                c.sdr(11, (c.g[SP][0] as u32).wrapping_add(0x68));
                c.lwc1(0, (c.g[SP][0] as u32).wrapping_add(0x50));
                c.lwc1(1, (c.g[SP][0] as u32).wrapping_add(0x54));
                c.lwc1(2, (c.g[SP][0] as u32).wrapping_add(0x58));
                c.lwc1(3, (c.g[SP][0] as u32).wrapping_add(0x5c));
                c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0x70));
                c.swc1(1, (c.g[SP][0] as u32).wrapping_add(0x74));
                c.swc1(2, (c.g[SP][0] as u32).wrapping_add(0x80));
                c.swc1(3, (c.g[SP][0] as u32).wrapping_add(0x84));
                c.g[T6][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x324)).lw(c);
                c.g[T1][0] = Addr((c.g[V1][0] as u32).wrapping_add(0xe84)).lw(c);
                c.g[V0][0] = Addr((c.g[T6][0] as u32).wrapping_add(0x8da)).lb(c);
                c.g[V1][0] = Addr((c.g[T1][0] as u32).wrapping_add(0x8)).lw(c);
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x1));
                c.g[V0][0] = sx((c.g[V0][0] as u32) << 5);
                c.g[V1][0] = c.g[V1][0] & c.g[T2][0];
                c.g[V0][0] = c.g[V0][0] & 0x3e0;
                c.g[V1][0] = c.g[V1][0] | c.g[V0][0];
                Addr((c.g[T1][0] as u32).wrapping_add(0x8)).sw(c, c.g[V1][0]);
                if callee::HUD_DRAW_RECT.call(c, 0x001ec810).is_err() {
                    return;
                }
                pc = 0x001ec810;
                continue;
            }
            0x001ec810 => {
                c.cycles += 5;
                c.g[V0][0] = Addr((c.g[S6][0] as u32).wrapping_add(0x3cc)).lw(c);
                c.g[V1][0] = 0x40000;
                c.g[V0][0] = c.g[V0][0] & c.g[V1][0];
                let t = c.g[V0][0] == 0u64;
                c.g[A0][0] = c.g[S6][0];
                if t {
                    pc = 0x001ec840;
                    continue;
                }
                pc = 0x001ec824;
                continue;
            }
            0x001ec824 => {
                c.cycles += 7;
                c.g[A1][0] = Addr((c.g[S6][0] as u32).wrapping_add(0x428)).lw(c);
                c.g[A2][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x324)).lw(c);
                c.g[A3][0] = 0x3f;
                c.g[T0][0] = sx((c.g[S6][0] as u32).wrapping_add(0xa48));
                c.g[T1][0] = 0u64;
                c.g[T2][0] = 0u64;
                if callee::HUD_DRAW_WRAPPED_TEXT_W.call(c, 0x001ec840).is_err() {
                    return;
                }
                pc = 0x001ec840;
                continue;
            }
            0x001ec840 => {
                c.cycles += 3;
                c.g[V0][0] = Addr((c.g[S6][0] as u32).wrapping_add(0x3d8)).lw(c);

                if c.g[V0][0] != 0u64 {
                    c.lwc1(12, (c.g[S6][0] as u32).wrapping_add(0xc94));
                    pc = 0x001ec890;
                    continue;
                }
                pc = 0x001ec84c;
                continue;
            }
            0x001ec84c => {
                c.cycles += 5;
                c.g[V0][0] = Addr((c.g[S6][0] as u32).wrapping_add(0x3cc)).lw(c);
                c.g[V1][0] = 0x10000;
                c.g[V0][0] = c.g[V0][0] & c.g[V1][0];

                if c.g[V0][0] == 0u64 {
                    c.lwc1(12, (c.g[S6][0] as u32).wrapping_add(0xc94));
                    pc = 0x001ec890;
                    continue;
                }
                pc = 0x001ec860;
                continue;
            }
            0x001ec860 => {
                c.cycles += 6;
                c.lwc1(1, (c.g[S6][0] as u32).wrapping_add(0x190));
                c.mtc1(0, 0);
                c.c_lt_s(0, 1);
                let t = !c.fcc();
                c.g[V0][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x320)).lw(c);
                if t {
                    pc = 0x001ec88c;
                    continue;
                }
                pc = 0x001ec878;
                continue;
            }
            0x001ec878 => {
                c.cycles += 5;
                c.g[A0][0] = c.g[S6][0];
                c.g[A1][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x324)).lw(c);
                c.g[A2][0] = c.g[V0][0] ^ 0x1;
                c.g[A2][0] = (c.g[A2][0] < 0x1u64) as u64;
                if callee::HUD_DRAW_FADING_TEXT.call(c, 0x001ec88c).is_err() {
                    return;
                }
                pc = 0x001ec88c;
                continue;
            }
            0x001ec88c => {
                c.cycles += 1;
                c.lwc1(12, (c.g[S6][0] as u32).wrapping_add(0xc94));
                pc = 0x001ec890;
                continue;
            }
            0x001ec890 => {
                c.cycles += 5;
                c.mtc1(0, 0);
                c.c_le_s(0, 12);
                let t = !c.fcc();
                c.g[A1][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x324)).lw(c);
                if t {
                    pc = 0x001ec8ac;
                    continue;
                }
                pc = 0x001ec8a4;
                continue;
            }
            0x001ec8a4 => {
                c.cycles += 2;
                c.g[A0][0] = c.g[S6][0];
                if callee::HUD_DRAW_OPTION_ICON_TEXT
                    .call(c, 0x001ec8ac)
                    .is_err()
                {
                    return;
                }
                pc = 0x001ec8ac;
                continue;
            }
            0x001ec8ac => {
                c.cycles += 5;
                c.g[V0][0] = 0x530000;
                c.g[A0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x5610));
                c.g[V0][0] = c.g[A0][0] & 0x7;
                let t = c.g[V0][0] == 0u64;
                c.g[V1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x90));
                if t {
                    pc = 0x001ec918;
                    continue;
                }
                pc = 0x001ec8c0;
                continue;
            }
            0x001ec8c0 => {
                c.cycles += 1;
                c.g[V0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x280));
                pc = 0x001ec8c4;
                continue;
            }
            0x001ec8c4 => {
                c.cycles += 19;
                c.ldl(5, (c.g[A0][0] as u32).wrapping_add(0x7));
                c.ldr(5, c.g[A0][0] as u32);
                c.ldl(6, (c.g[A0][0] as u32).wrapping_add(0xf));
                c.ldr(6, (c.g[A0][0] as u32).wrapping_add(0x8));
                c.ldl(7, (c.g[A0][0] as u32).wrapping_add(0x17));
                c.ldr(7, (c.g[A0][0] as u32).wrapping_add(0x10));
                c.ldl(8, (c.g[A0][0] as u32).wrapping_add(0x1f));
                c.ldr(8, (c.g[A0][0] as u32).wrapping_add(0x18));
                c.sdl(5, (c.g[V1][0] as u32).wrapping_add(0x7));
                c.sdr(5, c.g[V1][0] as u32);
                c.sdl(6, (c.g[V1][0] as u32).wrapping_add(0xf));
                c.sdr(6, (c.g[V1][0] as u32).wrapping_add(0x8));
                c.sdl(7, (c.g[V1][0] as u32).wrapping_add(0x17));
                c.sdr(7, (c.g[V1][0] as u32).wrapping_add(0x10));
                c.sdl(8, (c.g[V1][0] as u32).wrapping_add(0x1f));
                c.sdr(8, (c.g[V1][0] as u32).wrapping_add(0x18));
                c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x20));
                let t = c.g[A0][0] != c.g[V0][0];
                c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x20));
                if t {
                    if back_edge_unwinds(c, 0x001ec8c4) {
                        return;
                    }
                    pc = 0x001ec8c4;
                    continue;
                }
                pc = 0x001ec910;
                continue;
            }
            0x001ec910 => {
                c.cycles += 2;
                let t = true;

                if t {
                    pc = 0x001ec948;
                    continue;
                }
                pc = 0x001ec918;
                continue;
            }
            0x001ec918 => {
                c.cycles += 1;
                c.g[V0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x280));
                pc = 0x001ec91c;
                continue;
            }
            0x001ec91c => {
                c.cycles += 11;
                c.g[T1][0] = Addr(c.g[A0][0] as u32).ld(c);
                c.g[T2][0] = Addr((c.g[A0][0] as u32).wrapping_add(0x8)).ld(c);
                c.g[T3][0] = Addr((c.g[A0][0] as u32).wrapping_add(0x10)).ld(c);
                c.g[T4][0] = Addr((c.g[A0][0] as u32).wrapping_add(0x18)).ld(c);
                Addr(c.g[V1][0] as u32).sd(c, c.g[T1][0]);
                Addr((c.g[V1][0] as u32).wrapping_add(0x8)).sd(c, c.g[T2][0]);
                Addr((c.g[V1][0] as u32).wrapping_add(0x10)).sd(c, c.g[T3][0]);
                Addr((c.g[V1][0] as u32).wrapping_add(0x18)).sd(c, c.g[T4][0]);
                c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x20));
                let t = c.g[A0][0] != c.g[V0][0];
                c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x20));
                if t {
                    if back_edge_unwinds(c, 0x001ec91c) {
                        return;
                    }
                    pc = 0x001ec91c;
                    continue;
                }
                pc = 0x001ec948;
                continue;
            }
            0x001ec948 => {
                c.cycles += 13;
                c.ldl(13, (c.g[A0][0] as u32).wrapping_add(0x7));
                c.ldr(13, c.g[A0][0] as u32);
                c.sdl(13, (c.g[V1][0] as u32).wrapping_add(0x7));
                c.sdr(13, c.g[V1][0] as u32);
                c.g[V0][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x90)).lw(c);
                c.g[A0][0] = 0xffffffffc0000000;
                c.g[V1][0] = 0xffffffff80000000;
                c.g[A1][0] = Addr((c.g[S6][0] as u32).wrapping_add(0x3d4)).lw(c);
                c.g[V0][0] = c.g[V0][0] & c.g[A0][0];
                c.g[V1][0] = c.g[V0][0] ^ c.g[V1][0];
                c.g[V1][0] = (c.g[V1][0] < 0x1u64) as u64;
                let t = c.g[A1][0] != 0u64;
                Addr((c.g[SP][0] as u32).wrapping_add(0x330)).sw(c, c.g[V1][0]);
                if t {
                    pc = 0x001ec9ac;
                    continue;
                }
                pc = 0x001ec97c;
                continue;
            }
            0x001ec97c => {
                c.cycles += 3;
                c.g[V0][0] = Addr((c.g[S6][0] as u32).wrapping_add(0x3d8)).lw(c);
                let t = c.g[V0][0] != 0u64;
                c.g[A0][0] = Addr((c.g[GP][0] as u32).wrapping_sub(0x854)).lw(c);
                if t {
                    pc = 0x001ec9b0;
                    continue;
                }
                pc = 0x001ec988;
                continue;
            }
            0x001ec988 => {
                c.cycles += 6;
                c.g[V0][0] = Addr((c.g[GP][0] as u32).wrapping_sub(0x848)).lw(c);
                c.g[V1][0] = Addr((c.g[V0][0] as u32).wrapping_add(0x84)).lw(c);
                c.g[A0][0] = Addr((c.g[V1][0] as u32).wrapping_add(0x28)).lw(c);
                c.g[A0][0] = Addr(c.g[A0][0] as u32).lw(c);
                let t = c.g[A0][0] == 0u64;
                c.g[A1][0] = 0u64;
                if t {
                    pc = 0x001ec9a4;
                    continue;
                }
                pc = 0x001ec9a0;
                continue;
            }
            0x001ec9a0 => {
                c.cycles += 1;
                c.g[A1][0] = ((c.g[A0][0] as i64) < 10i64) as u64;
                pc = 0x001ec9a4;
                continue;
            }
            0x001ec9a4 => {
                c.cycles += 2;

                if c.g[A1][0] == 0u64 {
                    c.g[V0][0] = Addr((c.g[S6][0] as u32).wrapping_add(0x428)).lw(c);
                    pc = 0x001ec9f0;
                    continue;
                }
                pc = 0x001ec9ac;
                continue;
            }
            0x001ec9ac => {
                c.cycles += 1;
                c.g[A0][0] = Addr((c.g[GP][0] as u32).wrapping_sub(0x854)).lw(c);
                pc = 0x001ec9b0;
                continue;
            }
            0x001ec9b0 => {
                c.cycles += 16;
                c.g[V0][0] = Addr((c.g[A0][0] as u32).wrapping_add(0xe84)).lw(c);
                c.g[A1][0] = Addr((c.g[A0][0] as u32).wrapping_add(0x10d8)).lw(c);
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x14));
                Addr((c.g[A0][0] as u32).wrapping_add(0xe84)).sw(c, c.g[V0][0]);
                c.g[V1][0] = Addr((c.g[A1][0] as u32).wrapping_add(0xb0)).lh(c);
                c.g[V0][0] = Addr((c.g[A1][0] as u32).wrapping_add(0xb4)).lw(c);
                let t = c.g[V0][0] as u32;
                c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(c.g[V1][0] as u32));
                if call_ptr(c, t, 0x001ec9d0).is_err() {
                    return;
                }
                c.g[A1][0] = Addr((c.g[GP][0] as u32).wrapping_sub(0x854)).lw(c);
                c.g[V0][0] = Addr((c.g[A1][0] as u32).wrapping_add(0x10d8)).lw(c);
                c.g[A0][0] = Addr((c.g[V0][0] as u32).wrapping_add(0x100)).lh(c);
                c.g[V1][0] = Addr((c.g[V0][0] as u32).wrapping_add(0x104)).lw(c);
                let t = c.g[V1][0] as u32;
                c.g[A0][0] = sx((c.g[A1][0] as u32).wrapping_add(c.g[A0][0] as u32));
                if call_ptr(c, t, 0x001ec9e8).is_err() {
                    return;
                }
                let t = true;
                c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x410));
                if t {
                    pc = 0x001f10a4;
                    continue;
                }
                pc = 0x001ec9f0;
                continue;
            }
            0x001ec9f0 => {
                c.cycles += 48;
                c.g[A2][0] = sx((c.g[S6][0] as u32).wrapping_add(0x48));
                Addr((c.g[SP][0] as u32).wrapping_add(0x334)).sw(c, 0u64);
                Addr((c.g[SP][0] as u32).wrapping_add(0x338)).sw(c, c.g[A2][0]);
                c.g[AT][0] = 0x40000000;
                c.mtc1(1, 0);
                c.ldl(7, (c.g[SP][0] as u32).wrapping_add(0x47));
                c.ldr(7, (c.g[SP][0] as u32).wrapping_add(0x40));
                c.ldl(8, (c.g[SP][0] as u32).wrapping_add(0x4f));
                c.ldr(8, (c.g[SP][0] as u32).wrapping_add(0x48));
                c.sdl(7, (c.g[V0][0] as u32).wrapping_add(0x57));
                c.sdr(7, (c.g[V0][0] as u32).wrapping_add(0x50));
                c.sdl(8, (c.g[V0][0] as u32).wrapping_add(0x5f));
                c.sdr(8, (c.g[V0][0] as u32).wrapping_add(0x58));
                c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0x50));
                c.g[V1][0] = Addr((c.g[S6][0] as u32).wrapping_add(0x428)).lw(c);
                c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0x54));
                c.ldl(11, (c.g[SP][0] as u32).wrapping_add(0x57));
                c.ldr(11, (c.g[SP][0] as u32).wrapping_add(0x50));
                c.sdl(11, (c.g[V1][0] as u32).wrapping_add(0x2f));
                c.sdr(11, (c.g[V1][0] as u32).wrapping_add(0x28));
                c.g[V0][0] = Addr((c.g[S6][0] as u32).wrapping_add(0x42c)).lw(c);
                c.ldl(3, (c.g[SP][0] as u32).wrapping_add(0x47));
                c.ldr(3, (c.g[SP][0] as u32).wrapping_add(0x40));
                c.ldl(4, (c.g[SP][0] as u32).wrapping_add(0x4f));
                c.ldr(4, (c.g[SP][0] as u32).wrapping_add(0x48));
                c.sdl(3, (c.g[V0][0] as u32).wrapping_add(0x57));
                c.sdr(3, (c.g[V0][0] as u32).wrapping_add(0x50));
                c.sdl(4, (c.g[V0][0] as u32).wrapping_add(0x5f));
                c.sdr(4, (c.g[V0][0] as u32).wrapping_add(0x58));
                c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0x54));
                c.g[V0][0] = Addr((c.g[S6][0] as u32).wrapping_add(0x42c)).lw(c);
                c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0x50));
                c.ldl(7, (c.g[SP][0] as u32).wrapping_add(0x57));
                c.ldr(7, (c.g[SP][0] as u32).wrapping_add(0x50));
                c.sdl(7, (c.g[V0][0] as u32).wrapping_add(0x2f));
                c.sdr(7, (c.g[V0][0] as u32).wrapping_add(0x28));
                c.g[V1][0] = Addr((c.g[S6][0] as u32).wrapping_add(0x42c)).lw(c);
                c.lwc1(1, (c.g[SP][0] as u32).wrapping_add(0x30));
                c.lwc1(0, (c.g[V1][0] as u32).wrapping_add(0x30));
                c.lwc1(2, (c.g[V1][0] as u32).wrapping_add(0x34));
                c.mul_s(0, 0, 1);
                c.swc1(0, (c.g[V1][0] as u32).wrapping_add(0x38));
                c.lwc1(1, (c.g[SP][0] as u32).wrapping_add(0x34));
                c.mul_s(2, 2, 1);
                c.swc1(2, (c.g[V1][0] as u32).wrapping_add(0x3c));
                c.g[V0][0] = Addr((c.g[S6][0] as u32).wrapping_add(0x48)).lw(c);

                if (c.g[V0][0] as i64) < 0 {
                    c.g[V1][0] = Addr((c.g[S6][0] as u32).wrapping_add(0x3c4)).lw(c);
                    pc = 0x001f07f0;
                    continue;
                }
                pc = 0x001ecab0;
                continue;
            }
            0x001ecab0 => {
                c.cycles += 2;
                Addr((c.g[SP][0] as u32).wrapping_add(0x33c)).sw(c, 0u64);
                pc = 0x001ecab8;
                continue;
            }
            0x001ecab8 => {
                c.cycles += 19;
                c.g[T3][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x338)).lw(c);
                c.g[T4][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x334)).lw(c);
                c.g[V1][0] = Addr(c.g[T3][0] as u32).lw(c);
                c.g[T4][0] = sx((c.g[T4][0] as u32).wrapping_add(0x1));
                c.g[V0][0] = Addr((c.g[GP][0] as u32).wrapping_sub(0x848)).lw(c);
                Addr((c.g[SP][0] as u32).wrapping_add(0x370)).sw(c, c.g[T4][0]);
                c.g[V1][0] = sx((c.g[V1][0] as u32) << 2);
                c.g[T6][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x320)).lw(c);
                c.g[A0][0] = Addr((c.g[V0][0] as u32).wrapping_add(0x84)).lw(c);
                c.g[V0][0] = Addr((c.g[A0][0] as u32).wrapping_add(0xc)).lw(c);
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[V1][0] as u32));
                c.g[V0][0] = Addr((c.g[V0][0] as u32).wrapping_add(0x28)).lw(c);
                Addr((c.g[SP][0] as u32).wrapping_add(0x340)).sw(c, c.g[V0][0]);
                c.g[T5][0] = Addr((c.g[V0][0] as u32).wrapping_add(0x790)).lw(c);
                Addr((c.g[SP][0] as u32).wrapping_add(0x344)).sw(c, c.g[T5][0]);
                c.g[V0][0] = Addr((c.g[V0][0] as u32).wrapping_add(0x870)).lw(c);
                c.g[V0][0] = ((c.g[V0][0] as i64) < (c.g[T6][0] as i64)) as u64;
                let t = c.g[V0][0] == 0u64;
                c.g[A1][0] = 0x100000;
                if t {
                    pc = 0x001f07b0;
                    continue;
                }
                pc = 0x001ecb04;
                continue;
            }
            0x001ecb04 => {
                c.cycles += 9;
                c.g[V1][0] = Addr((c.g[T3][0] as u32).wrapping_add(0x80)).lw(c);
                c.g[V0][0] = Addr((c.g[S6][0] as u32).wrapping_add(0x3cc)).lw(c);
                c.g[A0][0] = Addr((c.g[T3][0] as u32).wrapping_add(0x84)).lw(c);
                c.g[V1][0] = !(0u64 | c.g[V1][0]);
                c.g[V0][0] = c.g[V0][0] & c.g[V1][0];
                c.g[V0][0] = c.g[V0][0] | c.g[A0][0];
                c.g[A1][0] = c.g[V0][0] & c.g[A1][0];
                let t = c.g[A1][0] == 0u64;
                Addr((c.g[SP][0] as u32).wrapping_add(0x348)).sw(c, c.g[V0][0]);
                if t {
                    pc = 0x001ecb78;
                    continue;
                }
                pc = 0x001ecb28;
                continue;
            }
            0x001ecb28 => {
                c.cycles += 4;
                c.g[V1][0] = Addr((c.g[T3][0] as u32).wrapping_add(0x88)).lw(c);
                c.g[V0][0] = 0x2;
                let t = c.g[V1][0] != c.g[V0][0];
                c.g[V0][0] = 0x1;
                if t {
                    pc = 0x001ecb58;
                    continue;
                }
                pc = 0x001ecb38;
                continue;
            }
            0x001ecb38 => {
                c.cycles += 8;
                c.g[A1][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x324)).lw(c);
                c.g[A0][0] = c.g[S6][0];
                c.g[A3][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x334)).lw(c);
                c.g[A2][0] = c.g[T3][0];
                c.g[T0][0] = 0x1;
                if callee::C_OV_STATE_HUD1_P_DRAW_RACE_TIME
                    .call(c, 0x001ecb50)
                    .is_err()
                {
                    return;
                }
                let t = true;
                c.g[V0][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x344)).lw(c);
                if t {
                    pc = 0x001ecb7c;
                    continue;
                }
                pc = 0x001ecb58;
                continue;
            }
            0x001ecb58 => {
                c.cycles += 2;
                let t = c.g[V1][0] != c.g[V0][0];
                c.g[V0][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x344)).lw(c);
                if t {
                    pc = 0x001ecb7c;
                    continue;
                }
                pc = 0x001ecb60;
                continue;
            }
            0x001ecb60 => {
                c.cycles += 6;
                c.g[A1][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x324)).lw(c);
                c.g[A0][0] = c.g[S6][0];
                c.g[A2][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x338)).lw(c);
                c.g[T0][0] = 0u64;
                c.g[A3][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x334)).lw(c);
                if callee::C_OV_STATE_HUD1_P_DRAW_RACE_TIME
                    .call(c, 0x001ecb78)
                    .is_err()
                {
                    return;
                }
                pc = 0x001ecb78;
                continue;
            }
            0x001ecb78 => {
                c.cycles += 1;
                c.g[V0][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x344)).lw(c);
                pc = 0x001ecb7c;
                continue;
            }
            0x001ecb7c => {
                c.cycles += 14;
                c.g[A0][0] = 0u64;
                c.g[AT][0] = 0xffffffffbf800000;
                c.mtc1(1, 26);
                c.g[V1][0] = Addr((c.g[V0][0] as u32).wrapping_add(0x1b0)).lw(c);
                Addr((c.g[SP][0] as u32).wrapping_add(0x34c)).sw(c, 0u64);
                c.g[V0][0] = sx((c.g[V1][0] as u32).wrapping_add(0xea0));
                c.mtc1(0, 28);
                if c.g[V1][0] != 0 {
                    c.g[A0][0] = c.g[V0][0];
                }
                c.g[AT][0] = 0x3f800000;
                c.mtc1(1, 25);
                c.g[V0][0] = Addr(c.g[A0][0] as u32).lw(c);
                c.g[V0][0] = c.g[V0][0] ^ 0x34;
                let t = c.g[V0][0] == 0u64;
                c.mov_s(27, 26);
                if t {
                    pc = 0x001ecc08;
                    continue;
                }
                pc = 0x001ecbb4;
                continue;
            }
            0x001ecbb4 => {
                c.cycles += 21;
                c.lwc1(3, (c.g[A0][0] as u32).wrapping_add(0x4));
                c.g[V1][0] = 0x500000;
                c.lwc1(1, (c.g[A0][0] as u32).wrapping_add(0x8));
                c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x4fb8));
                c.lwc1(0, (c.g[GP][0] as u32).wrapping_sub(0x5704));
                c.div_s(27, 1, 3);
                c.lwc1(2, (c.g[GP][0] as u32).wrapping_sub(0x5700));
                c.lwc1(3, (c.g[GP][0] as u32).wrapping_sub(0x56fc));
                c.mul_s(0, 27, 0);
                c.mul_s(1, 27, 27);
                c.mul_s(0, 0, 2);
                c.sub_s(1, 25, 1);
                c.cvt_w_s(2, 0);
                c.mfc1(2, 2);
                c.g[V0][0] = c.g[V0][0] & 0x1ff;
                c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[V1][0] as u32));
                c.lwc1(0, c.g[V0][0] as u32);
                c.mul_s(0, 0, 3);
                c.mul_s(0, 0, 1);
                c.add_s(25, 0, 25);
                pc = 0x001ecc08;
                continue;
            }
            0x001ecc08 => {
                c.cycles += 8;
                c.g[V0][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x334)).lw(c);
                c.g[V1][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x330)).lw(c);
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x1));
                c.g[AT][0] = 0x3f800000;
                c.mtc1(1, 29);
                Addr((c.g[SP][0] as u32).wrapping_add(0x350)).sw(c, 0u64);
                let t = c.g[V1][0] != 0u64;
                Addr((c.g[SP][0] as u32).wrapping_add(0x370)).sw(c, c.g[V0][0]);
                if t {
                    pc = 0x001f07b0;
                    continue;
                }
                pc = 0x001ecc28;
                continue;
            }
            0x001ecc28 => {
                c.cycles += 5;
                c.g[A0][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x344)).lw(c);
                c.g[V0][0] = Addr((c.g[A0][0] as u32).wrapping_add(0x1b4)).lw(c);
                c.g[V0][0] = ((c.g[V1][0] as i64) < (c.g[V0][0] as i64)) as u64;
                let t = c.g[V0][0] == 0u64;
                Addr((c.g[SP][0] as u32).wrapping_add(0x354)).sw(c, 0u64);
                if t {
                    pc = 0x001efad4;
                    continue;
                }
                pc = 0x001ecc3c;
                continue;
            }
            0x001ecc3c => {
                c.cycles += 1;
                pc = 0x001ecc40;
                continue;
            }
            0x001ecc40 => {
                c.cycles += 4;
                c.g[A1][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x344)).lw(c);
                c.g[V1][0] = Addr((c.g[A1][0] as u32).wrapping_add(0x1b0)).lw(c);
                let t = c.g[V1][0] == 0u64;
                c.g[A0][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x354)).lw(c);
                if t {
                    pc = 0x001ecc60;
                    continue;
                }
                pc = 0x001ecc50;
                continue;
            }
            0x001ecc50 => {
                c.cycles += 4;
                c.g[V0][0] = 0x9c;
                c.mult(0, 4, 4, 2);
                let t = true;
                c.g[S4][0] = sx((c.g[A0][0] as u32).wrapping_add(c.g[V1][0] as u32));
                if t {
                    pc = 0x001ecc64;
                    continue;
                }
                pc = 0x001ecc60;
                continue;
            }
            0x001ecc60 => {
                c.cycles += 1;
                c.g[S4][0] = 0u64;
                pc = 0x001ecc64;
                continue;
            }
            0x001ecc64 => {
                c.cycles += 14;
                c.lwc1(1, (c.g[S4][0] as u32).wrapping_add(0x8));
                c.g[A1][0] = sx((c.g[S4][0] as u32).wrapping_add(0x18));
                Addr((c.g[SP][0] as u32).wrapping_add(0x358)).sw(c, c.g[A1][0]);
                c.g[A2][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x354)).lw(c);
                c.g[A3][0] = Addr((c.g[S4][0] as u32).wrapping_add(0xc)).lw(c);
                c.lwc1(0, (c.g[S4][0] as u32).wrapping_add(0x4));
                c.g[S5][0] = sx((c.g[A2][0] as u32).wrapping_add(0x1));
                c.g[V1][0] = Addr(c.g[S4][0] as u32).lw(c);
                Addr((c.g[SP][0] as u32).wrapping_add(0x35c)).sw(c, c.g[A3][0]);
                c.div_s(22, 1, 0);
                c.g[V0][0] = (c.g[V1][0] < 0x34u64) as u64;
                c.g[T0][0] = Addr((c.g[S4][0] as u32).wrapping_add(0x10)).lw(c);
                let t = c.g[V0][0] == 0u64;
                Addr((c.g[SP][0] as u32).wrapping_add(0x360)).sw(c, c.g[T0][0]);
                if t {
                    pc = 0x001efac0;
                    continue;
                }
                pc = 0x001ecc9c;
                continue;
            }
            0x001ecc9c => {
                c.cycles += 7;
                c.g[V0][0] = 0x470000;
                c.g[V1][0] = sx((c.g[V1][0] as u32) << 2);
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x1390));
                c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                c.g[A0][0] = Addr(c.g[V1][0] as u32).lw(c);
                let t = c.g[A0][0] as u32;

                pc = t;
                continue;
            }
            0x001eccb8 => {
                c.cycles += 6;
                c.g[T1][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x354)).lw(c);
                c.g[V0][0] = 0x200000;
                c.g[T2][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x348)).lw(c);
                c.g[V0][0] = c.g[T2][0] & c.g[V0][0];
                let t = c.g[V0][0] == 0u64;
                c.g[S5][0] = sx((c.g[T1][0] as u32).wrapping_add(0x1));
                if t {
                    pc = 0x001efac0;
                    continue;
                }
                pc = 0x001eccd0;
                continue;
            }
            0x001eccd0 => {
                c.cycles += 7;
                c.g[T3][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x338)).lw(c);
                c.mtc1(0, 0);
                c.lwc1(1, (c.g[T3][0] as u32).wrapping_add(0x64));
                c.c_le_s(0, 1);
                let t = !c.fcc();
                c.g[V0][0] = 0x4d0000;
                if t {
                    pc = 0x001ecd18;
                    continue;
                }
                pc = 0x001eccec;
                continue;
            }
            0x001eccec => {
                c.cycles += 11;
                c.g[V1][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x7b58));
                c.ldl(12, (c.g[V1][0] as u32).wrapping_add(0x7));
                c.ldr(12, c.g[V1][0] as u32);
                c.ldl(13, (c.g[V1][0] as u32).wrapping_add(0xf));
                c.ldr(13, (c.g[V1][0] as u32).wrapping_add(0x8));
                c.sdl(12, (c.g[SP][0] as u32).wrapping_add(0x57));
                c.sdr(12, (c.g[SP][0] as u32).wrapping_add(0x50));
                c.sdl(13, (c.g[SP][0] as u32).wrapping_add(0x5f));
                c.sdr(13, (c.g[SP][0] as u32).wrapping_add(0x58));
                let t = true;
                c.g[S2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x50));
                if t {
                    pc = 0x001ecd30;
                    continue;
                }
                pc = 0x001ecd18;
                continue;
            }
            0x001ecd18 => {
                c.cycles += 6;
                c.g[A1][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x324)).lw(c);
                c.g[S0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x50));
                c.g[S2][0] = c.g[S0][0];
                c.g[A0][0] = sx((c.g[A1][0] as u32).wrapping_add(0xfc));
                c.g[A1][0] = c.g[S0][0];
                if callee::HUD_GET_ELEM_COLOR_2.call(c, 0x001ecd30).is_err() {
                    return;
                }
                pc = 0x001ecd30;
                continue;
            }
            0x001ecd30 => {
                c.cycles += 12;
                c.g[T4][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x354)).lw(c);
                c.mov_s(12, 22);
                c.g[AT][0] = 0x3f800000;
                c.mtc1(1, 14);
                c.g[T1][0] = c.g[S2][0];
                c.g[A1][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x324)).lw(c);
                c.g[A0][0] = c.g[S6][0];
                c.g[T0][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x328)).lw(c);
                c.g[A2][0] = 0x7;
                c.g[T2][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x334)).lw(c);
                let t = true;
                c.g[A3][0] = 0x4;
                if t {
                    pc = 0x001ecfe4;
                    continue;
                }
                pc = 0x001ecd60;
                continue;
            }
            0x001ecd60 => {
                c.cycles += 6;
                c.g[T5][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x354)).lw(c);
                c.g[V0][0] = 0x200000;
                c.g[T6][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x348)).lw(c);
                c.g[V0][0] = c.g[T6][0] & c.g[V0][0];
                let t = c.g[V0][0] == 0u64;
                c.g[S5][0] = sx((c.g[T5][0] as u32).wrapping_add(0x1));
                if t {
                    pc = 0x001efac0;
                    continue;
                }
                pc = 0x001ecd78;
                continue;
            }
            0x001ecd78 => {
                c.cycles += 7;
                c.g[V0][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x338)).lw(c);
                c.mtc1(0, 0);
                c.lwc1(1, (c.g[V0][0] as u32).wrapping_add(0x64));
                c.c_le_s(0, 1);
                let t = !c.fcc();
                c.g[V0][0] = 0x4d0000;
                if t {
                    pc = 0x001ecdc0;
                    continue;
                }
                pc = 0x001ecd94;
                continue;
            }
            0x001ecd94 => {
                c.cycles += 11;
                c.g[A2][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x7b58));
                c.ldl(3, (c.g[A2][0] as u32).wrapping_add(0x7));
                c.ldr(3, c.g[A2][0] as u32);
                c.ldl(4, (c.g[A2][0] as u32).wrapping_add(0xf));
                c.ldr(4, (c.g[A2][0] as u32).wrapping_add(0x8));
                c.sdl(3, (c.g[SP][0] as u32).wrapping_add(0x57));
                c.sdr(3, (c.g[SP][0] as u32).wrapping_add(0x50));
                c.sdl(4, (c.g[SP][0] as u32).wrapping_add(0x5f));
                c.sdr(4, (c.g[SP][0] as u32).wrapping_add(0x58));
                let t = true;
                c.g[T4][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x354)).lw(c);
                if t {
                    pc = 0x001ecfbc;
                    continue;
                }
                pc = 0x001ecdc0;
                continue;
            }
            0x001ecdc0 => {
                c.cycles += 5;
                c.lwc1(0, (c.g[GP][0] as u32).wrapping_sub(0x56f8));
                c.c_le_s(22, 0);
                let t = !c.fcc();
                c.g[V0][0] = 0x4d0000;
                if t {
                    pc = 0x001ece00;
                    continue;
                }
                pc = 0x001ecdd4;
                continue;
            }
            0x001ecdd4 => {
                c.cycles += 11;
                c.g[T2][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x7b38));
                c.ldl(7, (c.g[T2][0] as u32).wrapping_add(0x7));
                c.ldr(7, c.g[T2][0] as u32);
                c.ldl(8, (c.g[T2][0] as u32).wrapping_add(0xf));
                c.ldr(8, (c.g[T2][0] as u32).wrapping_add(0x8));
                c.sdl(7, (c.g[SP][0] as u32).wrapping_add(0x57));
                c.sdr(7, (c.g[SP][0] as u32).wrapping_add(0x50));
                c.sdl(8, (c.g[SP][0] as u32).wrapping_add(0x5f));
                c.sdr(8, (c.g[SP][0] as u32).wrapping_add(0x58));
                let t = true;
                c.g[T4][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x354)).lw(c);
                if t {
                    pc = 0x001ecfbc;
                    continue;
                }
                pc = 0x001ece00;
                continue;
            }
            0x001ece00 => {
                c.cycles += 5;
                c.lwc1(0, (c.g[GP][0] as u32).wrapping_sub(0x56f4));
                c.c_lt_s(22, 0);
                let t = !c.fcc();
                c.g[V1][0] = 0x4d0000;
                if t {
                    pc = 0x001ece74;
                    continue;
                }
                pc = 0x001ece14;
                continue;
            }
            0x001ece14 => {
                c.cycles += 24;
                c.lwc1(0, (c.g[GP][0] as u32).wrapping_sub(0x56f0));
                c.lwc1(1, (c.g[GP][0] as u32).wrapping_sub(0x56ec));
                c.g[V0][0] = 0x4d0000;
                c.g[T6][0] = sx((c.g[V1][0] as u32).wrapping_sub(0x7b38));
                c.ldl(11, (c.g[T6][0] as u32).wrapping_add(0x7));
                c.ldr(11, c.g[T6][0] as u32);
                c.ldl(12, (c.g[T6][0] as u32).wrapping_add(0xf));
                c.ldr(12, (c.g[T6][0] as u32).wrapping_add(0x8));
                c.sdl(11, (c.g[SP][0] as u32).wrapping_add(0x67));
                c.sdr(11, (c.g[SP][0] as u32).wrapping_add(0x60));
                c.sdl(12, (c.g[SP][0] as u32).wrapping_add(0x6f));
                c.sdr(12, (c.g[SP][0] as u32).wrapping_add(0x68));
                c.lwc1(3, (c.g[GP][0] as u32).wrapping_sub(0x56e8));
                c.g[A2][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x7b18));
                c.ldl(3, (c.g[A2][0] as u32).wrapping_add(0x7));
                c.ldr(3, c.g[A2][0] as u32);
                c.ldl(4, (c.g[A2][0] as u32).wrapping_add(0xf));
                c.ldr(4, (c.g[A2][0] as u32).wrapping_add(0x8));
                c.sdl(3, (c.g[SP][0] as u32).wrapping_add(0x77));
                c.sdr(3, (c.g[SP][0] as u32).wrapping_add(0x70));
                c.sdl(4, (c.g[SP][0] as u32).wrapping_add(0x7f));
                c.sdr(4, (c.g[SP][0] as u32).wrapping_add(0x78));
                let t = true;
                c.sub_s(0, 22, 0);
                if t {
                    pc = 0x001ecf24;
                    continue;
                }
                pc = 0x001ece74;
                continue;
            }
            0x001ece74 => {
                c.cycles += 5;
                c.lwc1(0, (c.g[GP][0] as u32).wrapping_sub(0x56e4));
                c.c_le_s(22, 0);
                let t = !c.fcc();
                c.g[V0][0] = 0x4d0000;
                if t {
                    pc = 0x001eceb4;
                    continue;
                }
                pc = 0x001ece88;
                continue;
            }
            0x001ece88 => {
                c.cycles += 11;
                c.g[T2][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x7b18));
                c.ldl(7, (c.g[T2][0] as u32).wrapping_add(0x7));
                c.ldr(7, c.g[T2][0] as u32);
                c.ldl(8, (c.g[T2][0] as u32).wrapping_add(0xf));
                c.ldr(8, (c.g[T2][0] as u32).wrapping_add(0x8));
                c.sdl(7, (c.g[SP][0] as u32).wrapping_add(0x57));
                c.sdr(7, (c.g[SP][0] as u32).wrapping_add(0x50));
                c.sdl(8, (c.g[SP][0] as u32).wrapping_add(0x5f));
                c.sdr(8, (c.g[SP][0] as u32).wrapping_add(0x58));
                let t = true;
                c.g[T4][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x354)).lw(c);
                if t {
                    pc = 0x001ecfbc;
                    continue;
                }
                pc = 0x001eceb4;
                continue;
            }
            0x001eceb4 => {
                c.cycles += 5;
                c.lwc1(0, (c.g[GP][0] as u32).wrapping_sub(0x56e0));
                c.c_lt_s(22, 0);
                let t = !c.fcc();
                c.g[V1][0] = 0x4d0000;
                if t {
                    pc = 0x001ecf90;
                    continue;
                }
                pc = 0x001ecec8;
                continue;
            }
            0x001ecec8 => {
                c.cycles += 23;
                c.lwc1(0, (c.g[GP][0] as u32).wrapping_sub(0x56dc));
                c.lwc1(1, (c.g[GP][0] as u32).wrapping_sub(0x56d8));
                c.g[V0][0] = 0x4d0000;
                c.sub_s(0, 22, 0);
                c.g[T6][0] = sx((c.g[V1][0] as u32).wrapping_sub(0x7b18));
                c.ldl(11, (c.g[T6][0] as u32).wrapping_add(0x7));
                c.ldr(11, c.g[T6][0] as u32);
                c.ldl(12, (c.g[T6][0] as u32).wrapping_add(0xf));
                c.ldr(12, (c.g[T6][0] as u32).wrapping_add(0x8));
                c.sdl(11, (c.g[SP][0] as u32).wrapping_add(0x67));
                c.sdr(11, (c.g[SP][0] as u32).wrapping_add(0x60));
                c.sdl(12, (c.g[SP][0] as u32).wrapping_add(0x6f));
                c.sdr(12, (c.g[SP][0] as u32).wrapping_add(0x68));
                c.lwc1(3, (c.g[GP][0] as u32).wrapping_sub(0x56d4));
                c.g[A2][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x7af8));
                c.ldl(3, (c.g[A2][0] as u32).wrapping_add(0x7));
                c.ldr(3, c.g[A2][0] as u32);
                c.ldl(4, (c.g[A2][0] as u32).wrapping_add(0xf));
                c.ldr(4, (c.g[A2][0] as u32).wrapping_add(0x8));
                c.sdl(3, (c.g[SP][0] as u32).wrapping_add(0x77));
                c.sdr(3, (c.g[SP][0] as u32).wrapping_add(0x70));
                c.sdl(4, (c.g[SP][0] as u32).wrapping_add(0x7f));
                c.sdr(4, (c.g[SP][0] as u32).wrapping_add(0x78));
                pc = 0x001ecf24;
                continue;
            }
            0x001ecf24 => {
                c.cycles += 27;
                c.add_s(0, 0, 1);
                c.lwc1(5, (c.g[SP][0] as u32).wrapping_add(0x60));
                c.lwc1(6, (c.g[SP][0] as u32).wrapping_add(0x64));
                c.mul_s(0, 0, 3);
                c.lwc1(7, (c.g[SP][0] as u32).wrapping_add(0x68));
                c.lwc1(8, (c.g[SP][0] as u32).wrapping_add(0x6c));
                c.lwc1(2, (c.g[SP][0] as u32).wrapping_add(0x70));
                c.lwc1(3, (c.g[SP][0] as u32).wrapping_add(0x74));
                c.lwc1(4, (c.g[SP][0] as u32).wrapping_add(0x78));
                c.sub_s(2, 2, 5);
                c.lwc1(1, (c.g[SP][0] as u32).wrapping_add(0x7c));
                c.sub_s(3, 3, 6);
                c.sub_s(4, 4, 7);
                c.sub_s(1, 1, 8);
                c.mul_s(2, 2, 0);
                c.mul_s(3, 3, 0);
                c.mul_s(1, 1, 0);
                c.mul_s(4, 4, 0);
                c.add_s(5, 5, 2);
                c.add_s(6, 6, 3);
                c.add_s(7, 7, 4);
                c.add_s(8, 8, 1);
                c.swc1(5, (c.g[SP][0] as u32).wrapping_add(0x50));
                c.swc1(6, (c.g[SP][0] as u32).wrapping_add(0x54));
                c.swc1(7, (c.g[SP][0] as u32).wrapping_add(0x58));
                let t = true;
                c.swc1(8, (c.g[SP][0] as u32).wrapping_add(0x5c));
                if t {
                    pc = 0x001ecfb8;
                    continue;
                }
                pc = 0x001ecf90;
                continue;
            }
            0x001ecf90 => {
                c.cycles += 10;
                c.g[V0][0] = 0x4d0000;
                c.g[T2][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x7af8));
                c.ldl(7, (c.g[T2][0] as u32).wrapping_add(0x7));
                c.ldr(7, c.g[T2][0] as u32);
                c.ldl(8, (c.g[T2][0] as u32).wrapping_add(0xf));
                c.ldr(8, (c.g[T2][0] as u32).wrapping_add(0x8));
                c.sdl(7, (c.g[SP][0] as u32).wrapping_add(0x57));
                c.sdr(7, (c.g[SP][0] as u32).wrapping_add(0x50));
                c.sdl(8, (c.g[SP][0] as u32).wrapping_add(0x5f));
                c.sdr(8, (c.g[SP][0] as u32).wrapping_add(0x58));
                pc = 0x001ecfb8;
                continue;
            }
            0x001ecfb8 => {
                c.cycles += 1;
                c.g[T4][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x354)).lw(c);
                pc = 0x001ecfbc;
                continue;
            }
            0x001ecfbc => {
                c.cycles += 10;
                c.mov_s(12, 22);
                c.g[AT][0] = 0x3f800000;
                c.mtc1(1, 14);
                c.g[A0][0] = c.g[S6][0];
                c.g[A1][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x324)).lw(c);
                c.g[A2][0] = 0x6;
                c.g[T0][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x328)).lw(c);
                c.g[A3][0] = 0x2;
                c.g[T2][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x334)).lw(c);
                c.g[T1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x50));
                pc = 0x001ecfe4;
                continue;
            }
            0x001ecfe4 => {
                c.cycles += 6;
                c.mov_s(13, 25);
                c.g[T3][0] = 0u64;
                c.g[S5][0] = sx((c.g[T4][0] as u32).wrapping_add(0x1));
                if callee::HUD_DRAW_METER_BAR.call(c, 0x001ecff4).is_err() {
                    return;
                }
                let t = true;
                c.g[A3][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x344)).lw(c);
                if t {
                    pc = 0x001efac4;
                    continue;
                }
                pc = 0x001ecffc;
                continue;
            }
            0x001ecffc => {
                c.cycles += 5;
                c.g[T5][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x348)).lw(c);
                c.g[T6][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x354)).lw(c);
                c.g[V0][0] = c.g[T5][0] & 0x402;
                let t = c.g[V0][0] == 0u64;
                c.g[S5][0] = sx((c.g[T6][0] as u32).wrapping_add(0x1));
                if t {
                    pc = 0x001efac0;
                    continue;
                }
                pc = 0x001ed010;
                continue;
            }
            0x001ed010 => {
                c.cycles += 6;
                c.g[A1][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x338)).lw(c);
                c.g[A0][0] = c.g[T5][0] & 0x400;
                c.g[V0][0] = Addr((c.g[S4][0] as u32).wrapping_add(0x14)).lw(c);
                c.g[V1][0] = Addr((c.g[A1][0] as u32).wrapping_add(0x7c)).lw(c);
                let t = c.g[A0][0] == 0u64;
                c.g[A2][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[V1][0] as u32));
                if t {
                    pc = 0x001ed030;
                    continue;
                }
                pc = 0x001ed028;
                continue;
            }
            0x001ed028 => {
                c.cycles += 2;
                c.g[V0][0] = Addr((c.g[GP][0] as u32).wrapping_add(0xce8)).lw(c);
                c.g[A2][0] = Addr((c.g[V0][0] as u32).wrapping_add(0x8)).lw(c);
                pc = 0x001ed030;
                continue;
            }
            0x001ed030 => {
                c.cycles += 10;
                c.g[S0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x50));
                c.g[A1][0] = 0x4a0000;
                c.g[A0][0] = c.g[S0][0];
                c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x2138));
                if callee::SPRINTF_2.call(c, 0x001ed044).is_err() {
                    return;
                }
                c.mtc1(0, 0);
                c.c_lt_s(27, 0);
                let t = !c.fcc();
                c.g[S2][0] = c.g[S0][0];
                if t {
                    pc = 0x001ed098;
                    continue;
                }
                pc = 0x001ed058;
                continue;
            }
            0x001ed058 => {
                c.cycles += 16;
                c.g[A1][0] = Addr((c.g[S6][0] as u32).wrapping_add(0x42c)).lw(c);
                c.g[V0][0] = 0x7f;
                c.g[A2][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x324)).lw(c);
                c.g[T0][0] = c.g[S2][0];
                c.g[T1][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x334)).lw(c);
                c.g[A0][0] = c.g[S6][0];
                Addr((c.g[SP][0] as u32).wrapping_add(0x18)).sw(c, c.g[V0][0]);
                c.g[A3][0] = 0x11;
                Addr(c.g[SP][0] as u32).sw(c, 0u64);
                c.g[T2][0] = 0u64;
                Addr((c.g[SP][0] as u32).wrapping_add(0x8)).sw(c, 0u64);
                c.g[T3][0] = 0u64;
                Addr((c.g[SP][0] as u32).wrapping_add(0x10)).sw(c, c.g[V0][0]);
                if callee::HUD_DRAW_TEXT_ELEM.call(c, 0x001ed090).is_err() {
                    return;
                }
                let t = true;
                c.g[A1][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x348)).lw(c);
                if t {
                    pc = 0x001ed108;
                    continue;
                }
                pc = 0x001ed098;
                continue;
            }
            0x001ed098 => {
                c.cycles += 28;
                c.swc1(25, (c.g[SP][0] as u32).wrapping_add(0x70));
                c.g[V0][0] = 0x7f;
                c.swc1(25, (c.g[SP][0] as u32).wrapping_add(0x74));
                c.g[V1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x80));
                c.g[T4][0] = 0x4d0000;
                c.g[A2][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x324)).lw(c);
                c.g[A1][0] = Addr((c.g[S6][0] as u32).wrapping_add(0x42c)).lw(c);
                c.g[T0][0] = c.g[S2][0];
                Addr(c.g[SP][0] as u32).sw(c, c.g[V1][0]);
                c.g[A0][0] = c.g[S6][0];
                Addr((c.g[SP][0] as u32).wrapping_add(0x18)).sw(c, c.g[V0][0]);
                c.g[A3][0] = 0x11;
                Addr((c.g[SP][0] as u32).wrapping_add(0x8)).sw(c, 0u64);
                c.g[T2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x70));
                Addr((c.g[SP][0] as u32).wrapping_add(0x10)).sw(c, c.g[V0][0]);
                c.g[T1][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x334)).lw(c);
                c.g[V1][0] = sx((c.g[T4][0] as u32).wrapping_sub(0x7ad8));
                c.ldl(13, (c.g[V1][0] as u32).wrapping_add(0x7));
                c.ldr(13, c.g[V1][0] as u32);
                c.ldl(14, (c.g[V1][0] as u32).wrapping_add(0xf));
                c.ldr(14, (c.g[V1][0] as u32).wrapping_add(0x8));
                c.sdl(13, (c.g[SP][0] as u32).wrapping_add(0x87));
                c.sdr(13, (c.g[SP][0] as u32).wrapping_add(0x80));
                c.sdl(14, (c.g[SP][0] as u32).wrapping_add(0x8f));
                c.sdr(14, (c.g[SP][0] as u32).wrapping_add(0x88));
                c.g[T3][0] = 0u64;
                if callee::HUD_DRAW_TEXT_ELEM.call(c, 0x001ed104).is_err() {
                    return;
                }
                c.g[A1][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x348)).lw(c);
                pc = 0x001ed108;
                continue;
            }
            0x001ed108 => {
                c.cycles += 5;
                c.g[A0][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x354)).lw(c);
                c.g[V0][0] = c.g[A1][0] & 0x10;
                c.g[FP][0] = c.g[A1][0] & 0x20;
                let t = c.g[V0][0] == 0u64;
                c.g[S5][0] = sx((c.g[A0][0] as u32).wrapping_add(0x1));
                if t {
                    pc = 0x001ed4ac;
                    continue;
                }
                pc = 0x001ed11c;
                continue;
            }
            0x001ed11c => {
                c.cycles += 57;
                c.g[A2][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x324)).lw(c);
                c.g[V0][0] = 0x470000;
                c.g[A1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x80));
                c.g[T2][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x14c0));
                c.ldl(7, (c.g[T2][0] as u32).wrapping_add(0x7));
                c.ldr(7, c.g[T2][0] as u32);
                c.g[T0][0] = Addr((c.g[T2][0] as u32).wrapping_add(0x8)).lw(c);
                c.sdl(7, (c.g[SP][0] as u32).wrapping_add(0x77));
                c.sdr(7, (c.g[SP][0] as u32).wrapping_add(0x70));
                Addr((c.g[SP][0] as u32).wrapping_add(0x78)).sw(c, c.g[T0][0]);
                c.g[S0][0] = sx((c.g[A2][0] as u32).wrapping_add(0x33c));
                c.g[S4][0] = sx((c.g[S6][0] as u32).wrapping_add(0x3ec));
                c.g[A0][0] = c.g[S0][0];
                c.g[S3][0] = 0xfffffffffffffc1f;
                if callee::HUD_GET_ELEM_POS_2.call(c, 0x001ed158).is_err() {
                    return;
                }
                c.g[S1][0] = sx((c.g[S6][0] as u32).wrapping_add(0x3dc));
                c.g[A0][0] = c.g[S0][0];
                c.g[A1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x90));
                if callee::HUD_GET_ELEM_SCALE.call(c, 0x001ed168).is_err() {
                    return;
                }
                c.g[S2][0] = sx((c.g[S6][0] as u32).wrapping_add(0x438));
                c.g[V0][0] = Addr((c.g[S6][0] as u32).wrapping_add(0x42c)).lw(c);
                c.g[A0][0] = c.g[S0][0];
                c.lwc1(2, (c.g[SP][0] as u32).wrapping_add(0x94));
                c.g[A1][0] = sx((c.g[SP][0] as u32).wrapping_add(0xa0));
                c.lwc1(0, (c.g[V0][0] as u32).wrapping_add(0x14));
                c.cvt_s_w(0, 0);
                c.lwc1(1, (c.g[V0][0] as u32).wrapping_add(0x34));
                c.g[S0][0] = sx((c.g[S6][0] as u32).wrapping_add(0x3f0));
                c.mul_s(0, 0, 1);
                c.mul_s(21, 0, 2);
                if callee::HUD_GET_ELEM_COLOR_2.call(c, 0x001ed198).is_err() {
                    return;
                }
                c.g[V1][0] = Addr((c.g[S6][0] as u32).wrapping_add(0x42c)).lw(c);
                c.g[S7][0] = sx((c.g[SP][0] as u32).wrapping_add(0xc0));
                c.lwc1(3, (c.g[GP][0] as u32).wrapping_sub(0x56d0));
                c.ldl(11, (c.g[SP][0] as u32).wrapping_add(0xa7));
                c.ldr(11, (c.g[SP][0] as u32).wrapping_add(0xa0));
                c.ldl(12, (c.g[SP][0] as u32).wrapping_add(0xaf));
                c.ldr(12, (c.g[SP][0] as u32).wrapping_add(0xa8));
                c.sdl(11, (c.g[V1][0] as u32).wrapping_add(0x47));
                c.sdr(11, (c.g[V1][0] as u32).wrapping_add(0x40));
                c.sdl(12, (c.g[V1][0] as u32).wrapping_add(0x4f));
                c.sdr(12, (c.g[V1][0] as u32).wrapping_add(0x48));
                c.g[V0][0] = Addr((c.g[S6][0] as u32).wrapping_add(0x42c)).lw(c);
                c.lwc1(1, (c.g[SP][0] as u32).wrapping_add(0x90));
                c.lwc1(0, (c.g[V0][0] as u32).wrapping_add(0x30));
                c.lwc1(2, (c.g[V0][0] as u32).wrapping_add(0x34));
                c.mul_s(0, 0, 1);
                c.swc1(0, (c.g[V0][0] as u32).wrapping_add(0x38));
                c.lwc1(1, (c.g[SP][0] as u32).wrapping_add(0x94));
                c.mul_s(2, 2, 1);
                c.swc1(2, (c.g[V0][0] as u32).wrapping_add(0x3c));
                c.lwc1(0, (c.g[SP][0] as u32).wrapping_add(0x90));
                c.lwc1(1, (c.g[SP][0] as u32).wrapping_add(0x80));
                c.mul_s(0, 0, 3);
                c.lwc1(20, (c.g[SP][0] as u32).wrapping_add(0x84));
                c.add_s(22, 1, 0);
                c.g[A0][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x324)).lw(c);
                pc = 0x001ed200;
                continue;
            }
            0x001ed200 => {
                c.cycles += 21;
                c.mov_s(13, 20);
                c.g[V0][0] = Addr((c.g[GP][0] as u32).wrapping_sub(0x854)).lw(c);
                c.g[A1][0] = c.g[S1][0];
                c.g[V1][0] = Addr((c.g[A0][0] as u32).wrapping_add(0x35e)).lb(c);
                c.add_s(20, 20, 21);
                c.g[A0][0] = Addr((c.g[V0][0] as u32).wrapping_add(0xe84)).lw(c);
                c.g[S1][0] = sx((c.g[S1][0] as u32).wrapping_add(0x18));
                c.g[V1][0] = sx((c.g[V1][0] as u32) << 5);
                c.g[V0][0] = Addr((c.g[A0][0] as u32).wrapping_add(0x8)).lw(c);
                c.g[V1][0] = c.g[V1][0] & 0x3e0;
                c.g[V0][0] = c.g[V0][0] & c.g[S3][0];
                c.g[V0][0] = c.g[V0][0] | c.g[V1][0];
                Addr((c.g[A0][0] as u32).wrapping_add(0x8)).sw(c, c.g[V0][0]);
                c.lwc1(12, c.g[S0][0] as u32);
                c.g[A0][0] = Addr((c.g[S6][0] as u32).wrapping_add(0x42c)).lw(c);
                c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x18));
                c.add_s(12, 22, 12);
                if callee::FONT_DRAW_TEXT_2.call(c, 0x001ed248).is_err() {
                    return;
                }
                c.g[V0][0] = ((c.g[S0][0] as i64) < (c.g[S2][0] as i64)) as u64;
                let t = c.g[V0][0] != 0u64;
                c.g[A0][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x324)).lw(c);
                if t {
                    if back_edge_unwinds(c, 0x001ed200) {
                        return;
                    }
                    pc = 0x001ed200;
                    continue;
                }
                pc = 0x001ed254;
                continue;
            }
            0x001ed254 => {
                c.cycles += 11;
                c.g[AT][0] = 0x3f000000;
                c.mtc1(1, 2);
                c.g[S1][0] = c.g[S7][0];
                c.lwc1(1, (c.g[SP][0] as u32).wrapping_add(0x90));
                c.g[S2][0] = 0u64;
                c.lwc1(0, (c.g[SP][0] as u32).wrapping_add(0x94));
                c.g[S3][0] = 0xfffffffffffffc1f;
                c.mul_s(1, 1, 2);
                c.mul_s(0, 0, 2);
                c.swc1(1, (c.g[SP][0] as u32).wrapping_add(0xb0));
                c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0xb4));
                pc = 0x001ed280;
                continue;
            }
            0x001ed280 => {
                c.cycles += 6;
                c.g[V0][0] = 0x18;
                c.mult(0, 3, 18, 2);
                c.g[S0][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[S4][0] as u32));
                c.g[V1][0] = Addr(c.g[S0][0] as u32).lw(c);
                let t = (c.g[V1][0] as i64) >= 0;
                c.g[V0][0] = Addr((c.g[GP][0] as u32).wrapping_sub(0x854)).lw(c);
                if t {
                    pc = 0x001ed37c;
                    continue;
                }
                pc = 0x001ed298;
                continue;
            }
            0x001ed298 => {
                c.cycles += 57;
                c.g[A0][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x324)).lw(c);
                c.g[A2][0] = sx((c.g[S2][0] as u32).wrapping_add(0x31));
                c.g[A1][0] = c.g[S1][0];
                c.g[V1][0] = Addr((c.g[A0][0] as u32).wrapping_add(0x35e)).lb(c);
                c.g[A0][0] = Addr((c.g[V0][0] as u32).wrapping_add(0xe84)).lw(c);
                c.g[V1][0] = sx((c.g[V1][0] as u32) << 5);
                c.g[V0][0] = Addr((c.g[A0][0] as u32).wrapping_add(0x8)).lw(c);
                c.g[V1][0] = c.g[V1][0] & 0x3e0;
                c.g[V0][0] = c.g[V0][0] & c.g[S3][0];
                c.g[V0][0] = c.g[V0][0] | c.g[V1][0];
                Addr((c.g[A0][0] as u32).wrapping_add(0x8)).sw(c, c.g[V0][0]);
                Addr((c.g[SP][0] as u32).wrapping_add(0xc0)).sb(c, c.g[A2][0]);
                Addr((c.g[SP][0] as u32).wrapping_add(0xc1)).sb(c, 0u64);
                c.lwc1(0, (c.g[SP][0] as u32).wrapping_add(0x90));
                c.g[V0][0] = Addr((c.g[S6][0] as u32).wrapping_add(0x42c)).lw(c);
                c.lwc1(1, (c.g[V0][0] as u32).wrapping_add(0x30));
                c.lwc1(2, (c.g[V0][0] as u32).wrapping_add(0x34));
                c.mul_s(1, 1, 0);
                c.swc1(1, (c.g[V0][0] as u32).wrapping_add(0x38));
                c.lwc1(0, (c.g[SP][0] as u32).wrapping_add(0x94));
                c.mul_s(2, 2, 0);
                c.swc1(2, (c.g[V0][0] as u32).wrapping_add(0x3c));
                c.lwc1(12, (c.g[SP][0] as u32).wrapping_add(0x80));
                c.lwc1(13, (c.g[SP][0] as u32).wrapping_add(0x84));
                c.g[A0][0] = Addr((c.g[S6][0] as u32).wrapping_add(0x42c)).lw(c);
                if callee::FONT_DRAW_TEXT_2.call(c, 0x001ed300).is_err() {
                    return;
                }
                c.g[A0][0] = Addr((c.g[S6][0] as u32).wrapping_add(0x42c)).lw(c);
                c.g[A1][0] = c.g[S1][0];
                c.g[A2][0] = 0u64;
                c.g[A3][0] = 0u64;
                c.lwc1(12, (c.g[A0][0] as u32).wrapping_add(0x38));
                c.lwc1(13, (c.g[A0][0] as u32).wrapping_add(0x3c));
                if callee::FONT_MEASURE_TEXT.call(c, 0x001ed31c).is_err() {
                    return;
                }
                c.g[V1][0] = Addr((c.g[S6][0] as u32).wrapping_add(0x42c)).lw(c);
                c.g[V0][0] = sx((c.g[S2][0] as u32) << 2);
                c.lwc1(3, (c.g[SP][0] as u32).wrapping_add(0xb0));
                c.g[A0][0] = sx((c.g[SP][0] as u32).wrapping_add(c.g[V0][0] as u32));
                c.lwc1(1, (c.g[V1][0] as u32).wrapping_add(0x30));
                c.lwc1(12, (c.g[SP][0] as u32).wrapping_add(0x80));
                c.mul_s(1, 1, 3);
                c.lwc1(2, (c.g[V1][0] as u32).wrapping_add(0x34));
                c.g[AT][0] = 0x3f800000;
                c.mtc1(1, 3);
                c.lwc1(4, (c.g[GP][0] as u32).wrapping_sub(0x56cc));
                c.swc1(1, (c.g[V1][0] as u32).wrapping_add(0x38));
                c.add_s(12, 12, 3);
                c.lwc1(1, (c.g[SP][0] as u32).wrapping_add(0xb4));
                c.add_s(12, 12, 0);
                c.mul_s(2, 2, 1);
                c.swc1(2, (c.g[V1][0] as u32).wrapping_add(0x3c));
                c.lwc1(13, (c.g[SP][0] as u32).wrapping_add(0x84));
                c.g[A1][0] = Addr((c.g[A0][0] as u32).wrapping_add(0x70)).lw(c);
                c.add_s(13, 13, 4);
                c.g[A0][0] = Addr((c.g[S6][0] as u32).wrapping_add(0x42c)).lw(c);
                if callee::FONT_DRAW_TEXT_2.call(c, 0x001ed374).is_err() {
                    return;
                }
                let t = true;
                c.lwc1(0, (c.g[SP][0] as u32).wrapping_add(0x84));
                if t {
                    pc = 0x001ed498;
                    continue;
                }
                pc = 0x001ed37c;
                continue;
            }
            0x001ed37c => {
                c.cycles += 71;
                c.g[A1][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x324)).lw(c);
                c.g[A0][0] = Addr((c.g[V0][0] as u32).wrapping_add(0xe84)).lw(c);
                c.g[V1][0] = Addr((c.g[A1][0] as u32).wrapping_add(0x35e)).lb(c);
                c.g[V0][0] = Addr((c.g[A0][0] as u32).wrapping_add(0x8)).lw(c);
                c.g[V1][0] = sx((c.g[V1][0] as u32) << 5);
                c.g[V1][0] = c.g[V1][0] & 0x3e0;
                c.g[V0][0] = c.g[V0][0] & c.g[S3][0];
                c.g[V0][0] = c.g[V0][0] | c.g[V1][0];
                Addr((c.g[A0][0] as u32).wrapping_add(0x8)).sw(c, c.g[V0][0]);
                c.g[V1][0] = Addr((c.g[S6][0] as u32).wrapping_add(0x42c)).lw(c);
                c.lwc1(0, (c.g[SP][0] as u32).wrapping_add(0x90));
                c.lwc1(1, (c.g[V1][0] as u32).wrapping_add(0x30));
                c.lwc1(2, (c.g[V1][0] as u32).wrapping_add(0x34));
                c.mul_s(1, 1, 0);
                c.swc1(1, (c.g[V1][0] as u32).wrapping_add(0x38));
                c.lwc1(0, (c.g[SP][0] as u32).wrapping_add(0x94));
                c.mul_s(2, 2, 0);
                c.swc1(2, (c.g[V1][0] as u32).wrapping_add(0x3c));
                if callee::BE_LIBRARY_GET_INSTANCE.call(c, 0x001ed3c8).is_err() {
                    return;
                }
                c.g[A0][0] = c.g[V0][0];
                c.g[A1][0] = 0x2;
                if callee::BE_LIBRARY_GET_INTERFACE
                    .call(c, 0x001ed3d4)
                    .is_err()
                {
                    return;
                }
                c.g[A1][0] = Addr(c.g[S0][0] as u32).lw(c);
                c.g[A0][0] = c.g[V0][0];
                if callee::BE_GET_RIDER_DISPLAY_NAME
                    .call(c, 0x001ed3e0)
                    .is_err()
                {
                    return;
                }
                c.g[A1][0] = c.g[V0][0];
                c.g[A0][0] = c.g[S1][0];
                if callee::STRCPY.call(c, 0x001ed3ec).is_err() {
                    return;
                }
                c.g[A0][0] = Addr((c.g[S6][0] as u32).wrapping_add(0x42c)).lw(c);
                c.g[A1][0] = c.g[S1][0];
                c.lwc1(12, (c.g[SP][0] as u32).wrapping_add(0x80));
                c.lwc1(13, (c.g[SP][0] as u32).wrapping_add(0x84));
                Addr((c.g[SP][0] as u32).wrapping_add(0xc3)).sb(c, 0u64);
                if callee::FONT_DRAW_TEXT_2.call(c, 0x001ed404).is_err() {
                    return;
                }
                c.lwc1(1, (c.g[SP][0] as u32).wrapping_add(0x80));
                c.g[V0][0] = 0x4d0000;
                c.lwc1(3, (c.g[S6][0] as u32).wrapping_add(0x424));
                c.g[A0][0] = c.g[S6][0];
                c.sub_s(2, 22, 1);
                c.lwc1(0, (c.g[SP][0] as u32).wrapping_add(0x84));
                c.swc1(1, (c.g[SP][0] as u32).wrapping_add(0x100));
                c.g[A1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x100));
                c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0x104));
                c.g[A2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x110));
                c.add_s(2, 2, 3);
                c.swc1(21, (c.g[SP][0] as u32).wrapping_add(0x114));
                c.g[V1][0] = Addr((c.g[GP][0] as u32).wrapping_sub(0x854)).lw(c);
                c.g[A3][0] = sx((c.g[SP][0] as u32).wrapping_add(0x30));
                c.g[T0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x120));
                c.swc1(2, (c.g[SP][0] as u32).wrapping_add(0x110));
                c.g[T4][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x79d8));
                c.ldl(9, (c.g[T4][0] as u32).wrapping_add(0x7));
                c.ldr(9, c.g[T4][0] as u32);
                c.ldl(10, (c.g[T4][0] as u32).wrapping_add(0xf));
                c.ldr(10, (c.g[T4][0] as u32).wrapping_add(0x8));
                c.sdl(9, (c.g[SP][0] as u32).wrapping_add(0x127));
                c.sdr(9, (c.g[SP][0] as u32).wrapping_add(0x120));
                c.sdl(10, (c.g[SP][0] as u32).wrapping_add(0x12f));
                c.sdr(10, (c.g[SP][0] as u32).wrapping_add(0x128));
                c.g[T5][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x324)).lw(c);
                c.g[T1][0] = Addr((c.g[V1][0] as u32).wrapping_add(0xe84)).lw(c);
                c.g[V0][0] = Addr((c.g[T5][0] as u32).wrapping_add(0x35e)).lb(c);
                c.g[V1][0] = Addr((c.g[T1][0] as u32).wrapping_add(0x8)).lw(c);
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x1));
                c.g[V0][0] = sx((c.g[V0][0] as u32) << 5);
                c.g[V1][0] = c.g[V1][0] & c.g[S3][0];
                c.g[V0][0] = c.g[V0][0] & 0x3e0;
                c.g[V1][0] = c.g[V1][0] | c.g[V0][0];
                Addr((c.g[T1][0] as u32).wrapping_add(0x8)).sw(c, c.g[V1][0]);
                if callee::HUD_DRAW_RECT.call(c, 0x001ed494).is_err() {
                    return;
                }
                c.lwc1(0, (c.g[SP][0] as u32).wrapping_add(0x84));
                pc = 0x001ed498;
                continue;
            }
            0x001ed498 => {
                c.cycles += 5;
                c.g[S2][0] = sx((c.g[S2][0] as u32).wrapping_add(0x1));
                c.g[V0][0] = ((c.g[S2][0] as i64) < 3i64) as u64;
                c.add_s(0, 0, 21);
                let t = c.g[V0][0] != 0u64;
                c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0x84));
                if t {
                    if back_edge_unwinds(c, 0x001ed280) {
                        return;
                    }
                    pc = 0x001ed280;
                    continue;
                }
                pc = 0x001ed4ac;
                continue;
            }
            0x001ed4ac => {
                c.cycles += 2;
                let t = c.g[FP][0] == 0u64;
                c.g[A2][0] = Addr((c.g[GP][0] as u32).wrapping_sub(0x848)).lw(c);
                if t {
                    pc = 0x001ed5c8;
                    continue;
                }
                pc = 0x001ed4b4;
                continue;
            }
            0x001ed4b4 => {
                c.cycles += 15;
                c.g[V0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x70));
                c.g[A1][0] = 0x470000;
                c.g[A0][0] = c.g[V0][0];
                c.g[V1][0] = Addr((c.g[A2][0] as u32).wrapping_add(0xc0)).lw(c);
                c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x14b0));
                c.g[S1][0] = c.g[V0][0];
                c.g[A2][0] = Addr((c.g[V1][0] as u32).wrapping_add(0x7c)).lw(c);
                if callee::SPRINTF_2.call(c, 0x001ed4d4).is_err() {
                    return;
                }
                c.g[T6][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x338)).lw(c);
                c.mtc1(0, 0);
                c.lwc1(1, (c.g[T6][0] as u32).wrapping_add(0x78));
                c.c_lt_s(0, 1);
                let t = !c.fcc();
                c.g[T2][0] = 0u64;
                if t {
                    pc = 0x001ed55c;
                    continue;
                }
                pc = 0x001ed4f0;
                continue;
            }
            0x001ed4f0 => {
                c.cycles += 27;
                c.lwc1(0, (c.g[GP][0] as u32).wrapping_sub(0x56c8));
                c.g[V1][0] = 0x500000;
                c.lwc1(3, (c.g[GP][0] as u32).wrapping_sub(0x56c4));
                c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x4fb8));
                c.mul_s(0, 1, 0);
                c.g[AT][0] = 0x3f800000;
                c.mtc1(1, 2);
                c.mul_s(1, 1, 1);
                c.lwc1(4, (c.g[GP][0] as u32).wrapping_sub(0x56c0));
                c.g[T2][0] = sx((c.g[SP][0] as u32).wrapping_add(0xb0));
                c.mul_s(0, 0, 3);
                c.sub_s(1, 2, 1);
                c.cvt_w_s(3, 0);
                c.mfc1(2, 3);
                c.g[V0][0] = c.g[V0][0] & 0x1ff;
                c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[V1][0] as u32));
                c.lwc1(0, c.g[V0][0] as u32);
                c.mul_s(0, 0, 4);
                c.mul_s(0, 0, 1);
                c.add_s(0, 0, 2);
                c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0xc4));
                c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0xc0));
                c.ldl(2, (c.g[SP][0] as u32).wrapping_add(0xc7));
                c.ldr(2, (c.g[SP][0] as u32).wrapping_add(0xc0));
                c.sdl(2, (c.g[SP][0] as u32).wrapping_add(0xb7));
                c.sdr(2, (c.g[SP][0] as u32).wrapping_add(0xb0));
                pc = 0x001ed55c;
                continue;
            }
            0x001ed55c => {
                c.cycles += 27;
                c.g[V0][0] = 0x4d0000;
                c.g[V1][0] = sx((c.g[SP][0] as u32).wrapping_add(0xc0));
                c.g[T1][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x78f8));
                c.ldl(6, (c.g[T1][0] as u32).wrapping_add(0x7));
                c.ldr(6, c.g[T1][0] as u32);
                c.ldl(7, (c.g[T1][0] as u32).wrapping_add(0xf));
                c.ldr(7, (c.g[T1][0] as u32).wrapping_add(0x8));
                c.sdl(6, (c.g[SP][0] as u32).wrapping_add(0xc7));
                c.sdr(6, (c.g[SP][0] as u32).wrapping_add(0xc0));
                c.sdl(7, (c.g[SP][0] as u32).wrapping_add(0xcf));
                c.sdr(7, (c.g[SP][0] as u32).wrapping_add(0xc8));
                c.g[A0][0] = c.g[S6][0];
                c.g[A3][0] = 0x7f;
                c.g[A2][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x324)).lw(c);
                c.g[T3][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x338)).lw(c);
                c.g[T0][0] = c.g[S1][0];
                c.g[A1][0] = Addr((c.g[S6][0] as u32).wrapping_add(0x42c)).lw(c);
                c.g[V0][0] = Addr((c.g[T3][0] as u32).wrapping_add(0x74)).lw(c);
                Addr((c.g[SP][0] as u32).wrapping_add(0x18)).sw(c, c.g[A3][0]);
                c.g[T3][0] = 0u64;
                if c.g[V0][0] == 0 {
                    c.g[V1][0] = 0u64;
                }
                Addr((c.g[SP][0] as u32).wrapping_add(0x10)).sw(c, c.g[A3][0]);
                c.g[T1][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x334)).lw(c);
                c.g[A3][0] = 0x17;
                Addr((c.g[SP][0] as u32).wrapping_add(0x8)).sw(c, 0u64);
                Addr(c.g[SP][0] as u32).sw(c, c.g[V1][0]);
                if callee::HUD_DRAW_TEXT_ELEM.call(c, 0x001ed5c8).is_err() {
                    return;
                }
                pc = 0x001ed5c8;
                continue;
            }
            0x001ed5c8 => {
                c.cycles += 6;
                c.g[V0][0] = 0x8000000;
                c.g[T4][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x348)).lw(c);
                c.g[V0][0] = c.g[V0][0] | 0x1;
                c.g[V1][0] = c.g[T4][0] & c.g[V0][0];
                let t = c.g[V1][0] != c.g[V0][0];
                c.g[A3][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x344)).lw(c);
                if t {
                    pc = 0x001efac4;
                    continue;
                }
                pc = 0x001ed5e0;
                continue;
            }
            0x001ed5e0 => {
                c.cycles += 7;
                c.g[V0][0] = Addr((c.g[GP][0] as u32).wrapping_sub(0x848)).lw(c);
                c.g[V1][0] = Addr((c.g[V0][0] as u32).wrapping_add(0x84)).lw(c);
                c.g[A0][0] = Addr((c.g[V1][0] as u32).wrapping_add(0xc)).lw(c);
                c.g[V0][0] = Addr((c.g[A0][0] as u32).wrapping_add(0x7c)).lw(c);
                c.g[V0][0] = ((c.g[V0][0] as i64) < 2i64) as u64;

                if c.g[V0][0] != 0u64 {
                    c.g[V0][0] = Addr((c.g[A0][0] as u32).wrapping_add(0x48)).lw(c);
                    pc = 0x001ed620;
                    continue;
                }
                pc = 0x001ed5fc;
                continue;
            }
            0x001ed5fc => {
                c.cycles += 9;
                c.g[T5][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x338)).lw(c);
                c.g[V0][0] = 0x1;
                c.g[A1][0] = 0u64;
                c.g[V1][0] = Addr((c.g[T5][0] as u32).wrapping_add(0x4)).lw(c);
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(c.g[V1][0] as u32));
                c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
                c.g[V0][0] = sx((c.g[A0][0] as u32).wrapping_add(c.g[V0][0] as u32));
                let t = true;
                c.g[V0][0] = Addr((c.g[V0][0] as u32).wrapping_add(0x40)).lw(c);
                if t {
                    pc = 0x001ed624;
                    continue;
                }
                pc = 0x001ed620;
                continue;
            }
            0x001ed620 => {
                c.cycles += 1;
                c.g[A1][0] = 0u64;
                pc = 0x001ed624;
                continue;
            }
            0x001ed624 => {
                c.cycles += 2;

                if c.g[V0][0] != 0u64 {
                    c.g[A1][0] = Addr((c.g[V0][0] as u32).wrapping_add(0x18)).lw(c);
                    pc = 0x001ed62c;
                    continue;
                }
                pc = 0x001ed62c;
                continue;
            }
            0x001ed62c => {
                c.cycles += 19;
                c.g[T6][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x340)).lw(c);
                c.g[A2][0] = 0x4d0000;
                c.g[A0][0] = Addr((c.g[A1][0] as u32).wrapping_add(0x790)).lw(c);
                c.g[V0][0] = Addr((c.g[T6][0] as u32).wrapping_add(0x790)).lw(c);
                c.g[A1][0] = Addr((c.g[A0][0] as u32).wrapping_add(0x198)).lw(c);
                c.g[V1][0] = Addr((c.g[V0][0] as u32).wrapping_add(0x198)).lw(c);
                c.g[T0][0] = sx((c.g[A2][0] as u32).wrapping_sub(0x7738));
                c.ldl(2, (c.g[T0][0] as u32).wrapping_add(0x7));
                c.ldr(2, c.g[T0][0] as u32);
                c.ldl(4, (c.g[T0][0] as u32).wrapping_add(0xf));
                c.ldr(4, (c.g[T0][0] as u32).wrapping_add(0x8));
                c.sdl(2, (c.g[SP][0] as u32).wrapping_add(0x77));
                c.sdr(2, (c.g[SP][0] as u32).wrapping_add(0x70));
                c.sdl(4, (c.g[SP][0] as u32).wrapping_add(0x7f));
                c.sdr(4, (c.g[SP][0] as u32).wrapping_add(0x78));
                c.g[S2][0] = sx((c.g[A1][0] as u32).wrapping_sub(c.g[V1][0] as u32));
                c.g[V0][0] = ((c.g[S2][0] as i64) < -5000i64) as u64;
                let t = c.g[V0][0] == 0u64;
                c.g[V0][0] = 0x4d0000;
                if t {
                    pc = 0x001ed6a4;
                    continue;
                }
                pc = 0x001ed678;
                continue;
            }
            0x001ed678 => {
                c.cycles += 11;
                c.g[T4][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x7778));
                c.ldl(9, (c.g[T4][0] as u32).wrapping_add(0x7));
                c.ldr(9, c.g[T4][0] as u32);
                c.ldl(10, (c.g[T4][0] as u32).wrapping_add(0xf));
                c.ldr(10, (c.g[T4][0] as u32).wrapping_add(0x8));
                c.sdl(9, (c.g[SP][0] as u32).wrapping_add(0x77));
                c.sdr(9, (c.g[SP][0] as u32).wrapping_add(0x70));
                c.sdl(10, (c.g[SP][0] as u32).wrapping_add(0x7f));
                c.sdr(10, (c.g[SP][0] as u32).wrapping_add(0x78));
                let t = true;
                c.g[A1][0] = Addr((c.g[S6][0] as u32).wrapping_add(0x42c)).lw(c);
                if t {
                    pc = 0x001ed6d8;
                    continue;
                }
                pc = 0x001ed6a4;
                continue;
            }
            0x001ed6a4 => {
                c.cycles += 2;

                if (c.g[S2][0] as i64) > 0 {
                    c.g[A1][0] = Addr((c.g[S6][0] as u32).wrapping_add(0x42c)).lw(c);
                    pc = 0x001ed6d8;
                    continue;
                }
                pc = 0x001ed6ac;
                continue;
            }
            0x001ed6ac => {
                c.cycles += 11;
                c.g[V0][0] = 0x4d0000;
                c.g[A0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x7758));
                c.ldl(13, (c.g[A0][0] as u32).wrapping_add(0x7));
                c.ldr(13, c.g[A0][0] as u32);
                c.ldl(14, (c.g[A0][0] as u32).wrapping_add(0xf));
                c.ldr(14, (c.g[A0][0] as u32).wrapping_add(0x8));
                c.sdl(13, (c.g[SP][0] as u32).wrapping_add(0x77));
                c.sdr(13, (c.g[SP][0] as u32).wrapping_add(0x70));
                c.sdl(14, (c.g[SP][0] as u32).wrapping_add(0x7f));
                c.sdr(14, (c.g[SP][0] as u32).wrapping_add(0x78));
                c.g[A1][0] = Addr((c.g[S6][0] as u32).wrapping_add(0x42c)).lw(c);
                pc = 0x001ed6d8;
                continue;
            }
            0x001ed6d8 => {
                c.cycles += 18;
                c.g[V1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x70));
                c.g[V0][0] = 0x7f;
                c.g[T0][0] = 0x470000;
                c.g[A2][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x324)).lw(c);
                c.g[T0][0] = sx((c.g[T0][0] as u32).wrapping_sub(0x14a0));
                c.g[T1][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x334)).lw(c);
                c.g[A0][0] = c.g[S6][0];
                Addr((c.g[SP][0] as u32).wrapping_add(0x18)).sw(c, c.g[V0][0]);
                c.g[A3][0] = 0x4a;
                Addr(c.g[SP][0] as u32).sw(c, c.g[V1][0]);
                c.g[T2][0] = 0u64;
                Addr((c.g[SP][0] as u32).wrapping_add(0x8)).sw(c, 0u64);
                c.g[T3][0] = 0u64;
                Addr((c.g[SP][0] as u32).wrapping_add(0x10)).sw(c, c.g[V0][0]);
                c.g[S1][0] = c.g[V1][0];
                if callee::HUD_DRAW_TEXT_ELEM.call(c, 0x001ed718).is_err() {
                    return;
                }
                let t = (c.g[S2][0] as i64) < 0;
                c.g[V0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x80));
                if t {
                    pc = 0x001ed740;
                    continue;
                }
                pc = 0x001ed720;
                continue;
            }
            0x001ed720 => {
                c.cycles += 8;
                c.g[A1][0] = 0x4a0000;
                c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x2298));
                c.g[A2][0] = c.g[S2][0];
                c.g[A0][0] = c.g[V0][0];
                Addr((c.g[SP][0] as u32).wrapping_add(0x368)).sw(c, c.g[V0][0]);
                if callee::SPRINTF_2.call(c, 0x001ed738).is_err() {
                    return;
                }
                let t = true;
                c.g[A1][0] = Addr((c.g[S6][0] as u32).wrapping_add(0x42c)).lw(c);
                if t {
                    pc = 0x001ed760;
                    continue;
                }
                pc = 0x001ed740;
                continue;
            }
            0x001ed740 => {
                c.cycles += 8;
                c.g[A2][0] = 0x4a0000;
                c.g[S0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x80));
                c.g[A1][0] = sx((c.g[A2][0] as u32).wrapping_add(0x2138));
                c.g[A0][0] = c.g[S0][0];
                c.g[A2][0] = c.g[S2][0];
                if callee::SPRINTF_2.call(c, 0x001ed758).is_err() {
                    return;
                }
                Addr((c.g[SP][0] as u32).wrapping_add(0x368)).sw(c, c.g[S0][0]);
                c.g[A1][0] = Addr((c.g[S6][0] as u32).wrapping_add(0x42c)).lw(c);
                pc = 0x001ed760;
                continue;
            }
            0x001ed760 => {
                c.cycles += 12;
                c.g[V0][0] = 0x7f;
                c.g[T0][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x368)).lw(c);
                c.g[A0][0] = c.g[S6][0];
                c.g[A2][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x324)).lw(c);
                c.g[A3][0] = 0x4b;
                c.g[T1][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x334)).lw(c);
                c.g[T2][0] = 0u64;
                Addr(c.g[SP][0] as u32).sw(c, c.g[S1][0]);
                c.g[T3][0] = 0u64;
                Addr((c.g[SP][0] as u32).wrapping_add(0x18)).sw(c, c.g[V0][0]);
                let t = true;
                Addr((c.g[SP][0] as u32).wrapping_add(0x8)).sw(c, 0u64);
                if t {
                    pc = 0x001ef59c;
                    continue;
                }
                pc = 0x001ed790;
                continue;
            }
            0x001ed790 => {
                c.cycles += 6;
                c.g[A3][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x354)).lw(c);
                c.g[V0][0] = 0x200000;
                c.g[T0][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x348)).lw(c);
                c.g[V0][0] = c.g[T0][0] & c.g[V0][0];
                let t = c.g[V0][0] == 0u64;
                c.g[S5][0] = sx((c.g[A3][0] as u32).wrapping_add(0x1));
                if t {
                    pc = 0x001efac0;
                    continue;
                }
                pc = 0x001ed7a8;
                continue;
            }
            0x001ed7a8 => {
                c.cycles += 3;
                c.g[T1][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x35c)).lw(c);

                if c.g[T1][0] == 0u64 {
                    c.g[A3][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x344)).lw(c);
                    pc = 0x001efac4;
                    continue;
                }
                pc = 0x001ed7b4;
                continue;
            }
            0x001ed7b4 => {
                c.cycles += 10;
                c.g[V0][0] = Addr((c.g[S6][0] as u32).wrapping_add(0x42c)).lw(c);
                Addr((c.g[SP][0] as u32).wrapping_add(0x50)).sw(c, 0u64);
                Addr((c.g[SP][0] as u32).wrapping_add(0x54)).sw(c, 0u64);
                c.mtc1(0, 20);
                c.ldl(10, (c.g[SP][0] as u32).wrapping_add(0x57));
                c.ldr(10, (c.g[SP][0] as u32).wrapping_add(0x50));
                c.sdl(10, (c.g[V0][0] as u32).wrapping_add(0x2f));
                c.sdr(10, (c.g[V0][0] as u32).wrapping_add(0x28));
                let t = (c.g[T1][0] as i64) <= 0;
                c.g[A0][0] = 0u64;
                if t {
                    pc = 0x001ed8d0;
                    continue;
                }
                pc = 0x001ed7dc;
                continue;
            }
            0x001ed7dc => {
                c.cycles += 9;
                c.mov_s(0, 20);
                c.ldl(14, (c.g[SP][0] as u32).wrapping_add(0x37));
                c.ldr(14, (c.g[SP][0] as u32).wrapping_add(0x30));
                c.sdl(14, (c.g[SP][0] as u32).wrapping_add(0x57));
                c.sdr(14, (c.g[SP][0] as u32).wrapping_add(0x50));
                c.c_lt_s(22, 0);
                c.lwc1(20, (c.g[GP][0] as u32).wrapping_sub(0x56bc));
                let t = c.fcc();
                c.mov_s(23, 20);
                if t {
                    pc = 0x001ed8d0;
                    continue;
                }
                pc = 0x001ed800;
                continue;
            }
            0x001ed800 => {
                c.cycles += 4;
                c.lwc1(24, (c.g[GP][0] as u32).wrapping_sub(0x56b8));
                c.g[AT][0] = 0x3f800000;
                c.mtc1(1, 21);
                pc = 0x001ed810;
                continue;
            }
            0x001ed810 => {
                c.cycles += 4;
                c.c_lt_s(22, 20);
                let t = !c.fcc();
                c.g[V0][0] = 0u64;
                if t {
                    pc = 0x001ed854;
                    continue;
                }
                pc = 0x001ed820;
                continue;
            }
            0x001ed820 => {
                c.cycles += 4;
                c.c_le_s(0, 22);
                let t = !c.fcc();
                c.lwc1(2, (c.g[SP][0] as u32).wrapping_add(0x50));
                if t {
                    pc = 0x001ed854;
                    continue;
                }
                pc = 0x001ed830;
                continue;
            }
            0x001ed830 => {
                c.cycles += 9;
                c.sub_s(0, 20, 22);
                c.lwc1(1, (c.g[SP][0] as u32).wrapping_add(0x54));
                c.g[V0][0] = 0x2;
                c.mul_s(0, 0, 24);
                c.add_s(0, 0, 21);
                c.mul_s(1, 1, 0);
                c.mul_s(2, 2, 0);
                c.swc1(1, (c.g[SP][0] as u32).wrapping_add(0x54));
                c.swc1(2, (c.g[SP][0] as u32).wrapping_add(0x50));
                pc = 0x001ed854;
                continue;
            }
            0x001ed854 => {
                c.cycles += 23;
                c.g[T0][0] = c.g[A0][0];
                Addr(c.g[SP][0] as u32).sw(c, c.g[V0][0]);
                c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x1));
                c.g[A1][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x324)).lw(c);
                Addr((c.g[SP][0] as u32).wrapping_add(0x33c)).sw(c, c.g[A0][0]);
                c.g[T1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x60));
                c.g[A2][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x338)).lw(c);
                c.g[A0][0] = c.g[S6][0];
                c.g[A3][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x334)).lw(c);
                c.g[T2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x50));
                c.ldl(12, (c.g[SP][0] as u32).wrapping_add(0x57));
                c.ldr(12, (c.g[SP][0] as u32).wrapping_add(0x50));
                c.sdl(12, (c.g[SP][0] as u32).wrapping_add(0x67));
                c.sdr(12, (c.g[SP][0] as u32).wrapping_add(0x60));
                c.g[T3][0] = 0x2;
                if callee::HUD_DRAW_POSITION_PANEL.call(c, 0x001ed894).is_err() {
                    return;
                }
                c.g[V1][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x33c)).lw(c);
                c.g[A1][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x35c)).lw(c);
                c.g[V0][0] = sx((c.g[V1][0] as u32) << 24);
                c.g[A0][0] = sx(((c.g[V0][0] as u32) as i32 >> 24) as u32);
                c.g[V1][0] = ((c.g[A0][0] as i64) < (c.g[A1][0] as i64)) as u64;
                let t = c.g[V1][0] == 0u64;
                c.mov_s(0, 20);
                if t {
                    pc = 0x001ed8d0;
                    continue;
                }
                pc = 0x001ed8b0;
                continue;
            }
            0x001ed8b0 => {
                c.cycles += 8;
                c.ldl(6, (c.g[SP][0] as u32).wrapping_add(0x37));
                c.ldr(6, (c.g[SP][0] as u32).wrapping_add(0x30));
                c.sdl(6, (c.g[SP][0] as u32).wrapping_add(0x57));
                c.sdr(6, (c.g[SP][0] as u32).wrapping_add(0x50));
                c.c_lt_s(22, 0);
                let t = !c.fcc();
                c.add_s(20, 0, 23);
                if t {
                    if back_edge_unwinds(c, 0x001ed810) {
                        return;
                    }
                    pc = 0x001ed810;
                    continue;
                }
                pc = 0x001ed8d0;
                continue;
            }
            0x001ed8d0 => {
                c.cycles += 11;
                c.g[AT][0] = 0x40000000;
                c.mtc1(1, 0);
                c.g[V0][0] = Addr((c.g[S6][0] as u32).wrapping_add(0x42c)).lw(c);
                c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0x54));
                c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0x50));
                c.ldl(10, (c.g[SP][0] as u32).wrapping_add(0x57));
                c.ldr(10, (c.g[SP][0] as u32).wrapping_add(0x50));
                c.sdl(10, (c.g[V0][0] as u32).wrapping_add(0x2f));
                c.sdr(10, (c.g[V0][0] as u32).wrapping_add(0x28));
                let t = true;
                c.g[A3][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x344)).lw(c);
                if t {
                    pc = 0x001efac4;
                    continue;
                }
                pc = 0x001ed8fc;
                continue;
            }
            0x001ed8fc => {
                c.cycles += 5;
                c.g[T6][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x354)).lw(c);
                c.g[V1][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x348)).lw(c);
                c.g[V0][0] = c.g[V1][0] & 0x4000;
                let t = c.g[V0][0] == 0u64;
                c.g[S5][0] = sx((c.g[T6][0] as u32).wrapping_add(0x1));
                if t {
                    pc = 0x001efac0;
                    continue;
                }
                pc = 0x001ed910;
                continue;
            }
            0x001ed910 => {
                c.cycles += 10;
                c.g[A1][0] = Addr((c.g[S6][0] as u32).wrapping_add(0x428)).lw(c);
                c.g[A0][0] = c.g[S6][0];
                c.g[T0][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x358)).lw(c);
                c.g[A3][0] = 0x1d;
                c.g[A2][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x324)).lw(c);
                c.g[T2][0] = 0u64;
                c.g[T1][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x334)).lw(c);
                if callee::HUD_DRAW_WRAPPED_TEXT.call(c, 0x001ed930).is_err() {
                    return;
                }
                let t = true;
                c.g[A3][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x344)).lw(c);
                if t {
                    pc = 0x001efac4;
                    continue;
                }
                pc = 0x001ed938;
                continue;
            }
            0x001ed938 => {
                c.cycles += 5;
                c.g[A0][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x354)).lw(c);
                c.g[V0][0] = 0x1;
                c.g[A1][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x320)).lw(c);
                let t = c.g[A1][0] != c.g[V0][0];
                c.g[S5][0] = sx((c.g[A0][0] as u32).wrapping_add(0x1));
                if t {
                    pc = 0x001efac0;
                    continue;
                }
                pc = 0x001ed94c;
                continue;
            }
            0x001ed94c => {
                c.cycles += 5;
                c.g[A2][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x348)).lw(c);
                c.g[V0][0] = 0x4000000;
                c.g[V0][0] = c.g[A2][0] & c.g[V0][0];
                let t = c.g[V0][0] == 0u64;
                c.g[V0][0] = 0x7f;
                if t {
                    pc = 0x001efac0;
                    continue;
                }
                pc = 0x001ed960;
                continue;
            }
            0x001ed960 => {
                c.cycles += 12;
                c.g[A1][0] = Addr((c.g[S6][0] as u32).wrapping_add(0x428)).lw(c);
                c.g[T0][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x358)).lw(c);
                c.g[A0][0] = c.g[S6][0];
                c.g[A2][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x324)).lw(c);
                c.g[A3][0] = 0x46;
                c.g[T1][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x334)).lw(c);
                c.g[T2][0] = 0u64;
                Addr((c.g[SP][0] as u32).wrapping_add(0x18)).sw(c, c.g[V0][0]);
                c.g[T3][0] = 0u64;
                Addr(c.g[SP][0] as u32).sw(c, 0u64);
                let t = true;
                Addr((c.g[SP][0] as u32).wrapping_add(0x8)).sw(c, 0u64);
                if t {
                    pc = 0x001ef59c;
                    continue;
                }
                pc = 0x001ed990;
                continue;
            }
            0x001ed990 => {
                c.cycles += 5;
                c.g[A3][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x348)).lw(c);
                c.g[T0][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x354)).lw(c);
                c.g[V0][0] = c.g[A3][0] & 0x4;
                let t = c.g[V0][0] == 0u64;
                c.g[S5][0] = sx((c.g[T0][0] as u32).wrapping_add(0x1));
                if t {
                    pc = 0x001efac0;
                    continue;
                }
                pc = 0x001ed9a4;
                continue;
            }
            0x001ed9a4 => {
                c.cycles += 4;
                c.g[V1][0] = Addr((c.g[S6][0] as u32).wrapping_add(0x3c4)).lw(c);
                c.g[V0][0] = 0x50;
                let t = c.g[V1][0] != c.g[V0][0];
                c.g[A3][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x344)).lw(c);
                if t {
                    pc = 0x001efac4;
                    continue;
                }
                pc = 0x001ed9b4;
                continue;
            }
            0x001ed9b4 => {
                c.cycles += 8;
                c.g[AT][0] = 0x3f000000;
                c.mtc1(1, 0);
                c.g[AT][0] = 0x3f800000;
                c.mtc1(1, 20);
                c.c_lt_s(22, 0);
                let t = !c.fcc();
                c.g[V1][0] = 0x500000;
                if t {
                    pc = 0x001eda1c;
                    continue;
                }
                pc = 0x001ed9d4;
                continue;
            }
            0x001ed9d4 => {
                c.cycles += 18;
                c.add_s(1, 22, 22);
                c.lwc1(0, (c.g[GP][0] as u32).wrapping_sub(0x56b4));
                c.lwc1(2, (c.g[GP][0] as u32).wrapping_sub(0x56b0));
                c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x4fb8));
                c.lwc1(3, (c.g[GP][0] as u32).wrapping_sub(0x56ac));
                c.mul_s(0, 1, 0);
                c.mul_s(1, 1, 1);
                c.mul_s(0, 0, 2);
                c.sub_s(1, 20, 1);
                c.cvt_w_s(2, 0);
                c.mfc1(2, 2);
                c.g[V0][0] = c.g[V0][0] & 0x1ff;
                c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[V1][0] as u32));
                c.lwc1(0, c.g[V0][0] as u32);
                c.mul_s(0, 0, 3);
                c.mul_s(0, 0, 1);
                c.add_s(20, 0, 20);
                pc = 0x001eda1c;
                continue;
            }
            0x001eda1c => {
                c.cycles += 16;
                c.g[V0][0] = 0x4d0000;
                c.g[A0][0] = 0x41;
                c.g[A3][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x7818));
                c.ldl(3, (c.g[A3][0] as u32).wrapping_add(0x7));
                c.ldr(3, c.g[A3][0] as u32);
                c.ldl(5, (c.g[A3][0] as u32).wrapping_add(0xf));
                c.ldr(5, (c.g[A3][0] as u32).wrapping_add(0x8));
                c.sdl(3, (c.g[SP][0] as u32).wrapping_add(0x57));
                c.sdr(3, (c.g[SP][0] as u32).wrapping_add(0x50));
                c.sdl(5, (c.g[SP][0] as u32).wrapping_add(0x5f));
                c.sdr(5, (c.g[SP][0] as u32).wrapping_add(0x58));
                c.g[V1][0] = 0x2a;
                c.g[V0][0] = Addr(c.g[S4][0] as u32).lw(c);
                c.g[S5][0] = Addr((c.g[S6][0] as u32).wrapping_add(0x4b0)).lw(c);
                let t = c.g[V0][0] != c.g[V1][0];
                c.g[S4][0] = Addr((c.g[S4][0] as u32).wrapping_add(0x14)).lw(c);
                if t {
                    pc = 0x001edab8;
                    continue;
                }
                pc = 0x001eda5c;
                continue;
            }
            0x001eda5c => {
                c.cycles += 13;
                c.g[V0][0] = 0x4d0000;
                c.g[S5][0] = Addr((c.g[S6][0] as u32).wrapping_add(0x4ac)).lw(c);
                c.g[T3][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x7738));
                c.ldl(8, (c.g[T3][0] as u32).wrapping_add(0x7));
                c.ldr(8, c.g[T3][0] as u32);
                c.ldl(9, (c.g[T3][0] as u32).wrapping_add(0xf));
                c.ldr(9, (c.g[T3][0] as u32).wrapping_add(0x8));
                c.sdl(8, (c.g[SP][0] as u32).wrapping_add(0x57));
                c.sdr(8, (c.g[SP][0] as u32).wrapping_add(0x50));
                c.sdl(9, (c.g[SP][0] as u32).wrapping_add(0x5f));
                c.sdr(9, (c.g[SP][0] as u32).wrapping_add(0x58));
                let t = (c.g[S4][0] as i64) >= 0;
                c.g[A0][0] = 0x40;
                if t {
                    pc = 0x001edab8;
                    continue;
                }
                pc = 0x001eda90;
                continue;
            }
            0x001eda90 => {
                c.cycles += 10;
                c.g[V0][0] = 0x4d0000;
                c.g[V1][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x7778));
                c.ldl(12, (c.g[V1][0] as u32).wrapping_add(0x7));
                c.ldr(12, c.g[V1][0] as u32);
                c.ldl(13, (c.g[V1][0] as u32).wrapping_add(0xf));
                c.ldr(13, (c.g[V1][0] as u32).wrapping_add(0x8));
                c.sdl(12, (c.g[SP][0] as u32).wrapping_add(0x57));
                c.sdr(12, (c.g[SP][0] as u32).wrapping_add(0x50));
                c.sdl(13, (c.g[SP][0] as u32).wrapping_add(0x5f));
                c.sdr(13, (c.g[SP][0] as u32).wrapping_add(0x58));
                pc = 0x001edab8;
                continue;
            }
            0x001edab8 => {
                c.cycles += 62;
                c.g[V0][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x324)).lw(c);
                c.g[S0][0] = 0x24;
                c.g[S1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x70));
                c.lo[0] = c.g[V0][0];
                c.g[A1][0] = c.g[S1][0];
                c.madd(0, 16, 4, 16);
                c.g[A0][0] = c.g[S0][0];
                if callee::HUD_GET_ELEM_POS_2.call(c, 0x001edad8).is_err() {
                    return;
                }
                c.g[S3][0] = sx((c.g[SP][0] as u32).wrapping_add(0x80));
                c.g[A2][0] = c.g[S5][0];
                c.g[A0][0] = c.g[S0][0];
                c.g[A1][0] = c.g[S3][0];
                if callee::HUD_GET_ELEM_SIZE_2.call(c, 0x001edaec).is_err() {
                    return;
                }
                c.g[A1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x90));
                c.g[A0][0] = c.g[S0][0];
                if callee::HUD_GET_ELEM_SCALE.call(c, 0x001edaf8).is_err() {
                    return;
                }
                c.lwc1(0, (c.g[SP][0] as u32).wrapping_add(0x90));
                c.g[S2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x60));
                c.lwc1(1, (c.g[SP][0] as u32).wrapping_add(0x94));
                c.g[T0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x30));
                c.mul_s(0, 0, 20);
                c.lwc1(2, (c.g[SP][0] as u32).wrapping_add(0x80));
                c.mul_s(1, 1, 20);
                c.lwc1(3, (c.g[SP][0] as u32).wrapping_add(0x84));
                c.g[T3][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x334)).lw(c);
                c.g[A2][0] = c.g[S1][0];
                c.mul_s(2, 2, 0);
                c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0x90));
                c.mul_s(3, 3, 1);
                c.swc1(1, (c.g[SP][0] as u32).wrapping_add(0x94));
                c.g[A3][0] = c.g[S3][0];
                c.g[A0][0] = c.g[S6][0];
                c.swc1(2, (c.g[SP][0] as u32).wrapping_add(0x80));
                c.g[A1][0] = c.g[S2][0];
                c.swc1(3, (c.g[SP][0] as u32).wrapping_add(0x84));
                c.g[S7][0] = c.g[S2][0];
                c.g[T2][0] = Addr((c.g[S0][0] as u32).wrapping_add(0x21)).lb(c);
                c.g[T1][0] = Addr((c.g[S0][0] as u32).wrapping_add(0x20)).lb(c);
                if callee::HUD_ALIGN_ELEM_POS_2.call(c, 0x001edb54).is_err() {
                    return;
                }
                c.g[S1][0] = sx((c.g[SP][0] as u32).wrapping_add(0xa0));
                c.g[A0][0] = c.g[S0][0];
                c.g[A1][0] = c.g[S1][0];
                if callee::HUD_GET_ELEM_COLOR_2.call(c, 0x001edb64).is_err() {
                    return;
                }
                c.g[V0][0] = Addr((c.g[GP][0] as u32).wrapping_sub(0x854)).lw(c);
                c.g[T0][0] = 0xfffffffffffffc1f;
                c.g[V1][0] = Addr((c.g[S0][0] as u32).wrapping_add(0x22)).lb(c);
                c.g[T1][0] = c.g[S1][0];
                c.g[T2][0] = Addr((c.g[V0][0] as u32).wrapping_add(0xe84)).lw(c);
                c.g[A1][0] = c.g[S5][0];
                c.g[V1][0] = sx((c.g[V1][0] as u32) << 5);
                c.g[A3][0] = c.g[S3][0];
                c.g[V0][0] = Addr((c.g[T2][0] as u32).wrapping_add(0x8)).lw(c);
                c.g[V1][0] = c.g[V1][0] & 0x3e0;
                c.g[A0][0] = c.g[S6][0];
                c.g[A2][0] = c.g[S2][0];
                c.g[V0][0] = c.g[V0][0] & c.g[T0][0];
                c.g[V0][0] = c.g[V0][0] | c.g[V1][0];
                c.g[T0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x30));
                Addr((c.g[T2][0] as u32).wrapping_add(0x8)).sw(c, c.g[V0][0]);
                if callee::HUD_DRAW_SPRITE_2.call(c, 0x001edba8).is_err() {
                    return;
                }
                let t = (c.g[S4][0] as i64) >= 0;
                c.g[T1][0] = 0x4;
                if t {
                    pc = 0x001edbb8;
                    continue;
                }
                pc = 0x001edbb0;
                continue;
            }
            0x001edbb0 => {
                c.cycles += 2;
                c.g[S4][0] = sx(0u32.wrapping_sub(c.g[S4][0] as u32));
                c.g[T1][0] = 0x2;
                pc = 0x001edbb8;
                continue;
            }
            0x001edbb8 => {
                c.cycles += 5;
                c.g[V0][0] = 0xe10;
                c.g[A2][0] = 0x3c;
                c.div(0, 20, 2);

                if c.g[V0][0] == 0u64 {
                    pc = 0x001edbcc;
                    continue;
                }
                pc = 0x001edbcc;
                continue;
            }
            0x001edbcc => {
                c.cycles += 40;
                c.g[V1][0] = 0xe10;
                c.g[V0][0] = 0x3c;
                c.g[AT][0] = 0x3f000000;
                c.mtc1(1, 0);
                c.lwc1(6, (c.g[GP][0] as u32).wrapping_sub(0x56a8));
                c.g[V1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x50));
                c.lwc1(1, (c.g[SP][0] as u32).wrapping_add(0x80));
                c.g[V0][0] = 0xffffffffffffffff;
                c.lwc1(3, (c.g[SP][0] as u32).wrapping_add(0x60));
                c.g[T2][0] = c.g[S7][0];
                c.mul_s(1, 1, 0);
                c.lwc1(4, (c.g[SP][0] as u32).wrapping_add(0x64));
                c.lwc1(5, (c.g[SP][0] as u32).wrapping_add(0x90));
                c.g[A0][0] = c.g[S6][0];
                c.lwc1(0, (c.g[SP][0] as u32).wrapping_add(0x94));
                c.g[T0][0] = 0u64;
                c.lwc1(2, (c.g[SP][0] as u32).wrapping_add(0x84));
                c.add_s(3, 3, 1);
                c.mul_s(0, 0, 6);
                Addr((c.g[SP][0] as u32).wrapping_add(0x10)).sw(c, c.g[V0][0]);
                c.add_s(4, 4, 2);
                c.g[V0][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x354)).lw(c);
                c.mul_s(5, 5, 6);
                Addr(c.g[SP][0] as u32).sw(c, c.g[V1][0]);
                c.swc1(3, (c.g[SP][0] as u32).wrapping_add(0x60));
                c.g[T3][0] = sx((c.g[SP][0] as u32).wrapping_add(0x90));
                c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0x94));
                c.g[S5][0] = sx((c.g[V0][0] as u32).wrapping_add(0x1));
                c.swc1(4, (c.g[SP][0] as u32).wrapping_add(0x64));
                c.swc1(5, (c.g[SP][0] as u32).wrapping_add(0x90));
                Addr((c.g[SP][0] as u32).wrapping_add(0x8)).sw(c, 0u64);
                c.g[A1][0] = c.lo[0];
                c.g[T4][0] = c.hi[0];
                c.div(0, 12, 6);
                c.g[A2][0] = c.lo[0];
                c.g[A3][0] = c.hi[0];
                Addr((c.g[SP][0] as u32).wrapping_add(0x18)).sw(c, 0u64);
                if callee::HUD_DRAW_TIME.call(c, 0x001edc64).is_err() {
                    return;
                }
                let t = true;
                c.g[A3][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x344)).lw(c);
                if t {
                    pc = 0x001efac4;
                    continue;
                }
                pc = 0x001edc6c;
                continue;
            }
            0x001edc6c => {
                c.cycles += 5;
                c.g[V1][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x348)).lw(c);
                c.g[A0][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x354)).lw(c);
                c.g[V0][0] = c.g[V1][0] & 0x2;
                let t = c.g[V0][0] == 0u64;
                c.g[S5][0] = sx((c.g[A0][0] as u32).wrapping_add(0x1));
                if t {
                    pc = 0x001efac0;
                    continue;
                }
                pc = 0x001edc80;
                continue;
            }
            0x001edc80 => {
                c.cycles += 4;
                c.g[V1][0] = Addr((c.g[S6][0] as u32).wrapping_add(0x3c4)).lw(c);
                c.g[V0][0] = 0x50;
                let t = c.g[V1][0] != c.g[V0][0];
                c.g[A3][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x344)).lw(c);
                if t {
                    pc = 0x001efac4;
                    continue;
                }
                pc = 0x001edc90;
                continue;
            }
            0x001edc90 => {
                c.cycles += 8;
                c.g[AT][0] = 0x3f000000;
                c.mtc1(1, 21);
                c.g[AT][0] = 0x3f800000;
                c.mtc1(1, 20);
                c.c_lt_s(22, 21);
                let t = !c.fcc();
                c.g[V1][0] = 0x500000;
                if t {
                    pc = 0x001edcf8;
                    continue;
                }
                pc = 0x001edcb0;
                continue;
            }
            0x001edcb0 => {
                c.cycles += 18;
                c.add_s(1, 22, 22);
                c.lwc1(0, (c.g[GP][0] as u32).wrapping_sub(0x56a4));
                c.lwc1(2, (c.g[GP][0] as u32).wrapping_sub(0x56a0));
                c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x4fb8));
                c.lwc1(3, (c.g[GP][0] as u32).wrapping_sub(0x569c));
                c.mul_s(0, 1, 0);
                c.mul_s(1, 1, 1);
                c.mul_s(0, 0, 2);
                c.sub_s(1, 20, 1);
                c.cvt_w_s(2, 0);
                c.mfc1(2, 2);
                c.g[V0][0] = c.g[V0][0] & 0x1ff;
                c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[V1][0] as u32));
                c.lwc1(0, c.g[V0][0] as u32);
                c.mul_s(0, 0, 3);
                c.mul_s(0, 0, 1);
                c.add_s(20, 0, 20);
                pc = 0x001edcf8;
                continue;
            }
            0x001edcf8 => {
                c.cycles += 87;
                c.g[V0][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x324)).lw(c);
                c.g[S0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x60));
                c.g[A1][0] = c.g[S0][0];
                c.g[S1][0] = sx((c.g[V0][0] as u32).wrapping_add(0x900));
                c.g[A0][0] = c.g[S1][0];
                if callee::HUD_GET_ELEM_POS_2.call(c, 0x001edd10).is_err() {
                    return;
                }
                c.g[S3][0] = sx((c.g[SP][0] as u32).wrapping_add(0x70));
                c.g[A2][0] = Addr((c.g[S6][0] as u32).wrapping_add(0x4ac)).lw(c);
                c.g[A0][0] = c.g[S1][0];
                c.g[A1][0] = c.g[S3][0];
                if callee::HUD_GET_ELEM_SIZE_2.call(c, 0x001edd24).is_err() {
                    return;
                }
                c.g[A1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x80));
                c.g[A0][0] = c.g[S1][0];
                if callee::HUD_GET_ELEM_SCALE.call(c, 0x001edd30).is_err() {
                    return;
                }
                c.lwc1(0, (c.g[SP][0] as u32).wrapping_add(0x80));
                c.g[S2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x50));
                c.lwc1(1, (c.g[SP][0] as u32).wrapping_add(0x84));
                c.g[T0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x30));
                c.mul_s(0, 0, 20);
                c.lwc1(2, (c.g[SP][0] as u32).wrapping_add(0x70));
                c.mul_s(1, 1, 20);
                c.lwc1(3, (c.g[SP][0] as u32).wrapping_add(0x74));
                c.g[V1][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x324)).lw(c);
                c.g[A2][0] = c.g[S0][0];
                c.mul_s(2, 2, 0);
                c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0x80));
                c.mul_s(3, 3, 1);
                c.swc1(1, (c.g[SP][0] as u32).wrapping_add(0x84));
                c.g[T3][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x334)).lw(c);
                c.g[A3][0] = c.g[S3][0];
                c.swc1(2, (c.g[SP][0] as u32).wrapping_add(0x70));
                c.g[A0][0] = c.g[S6][0];
                c.swc1(3, (c.g[SP][0] as u32).wrapping_add(0x74));
                c.g[A1][0] = c.g[S2][0];
                c.g[T2][0] = Addr((c.g[V1][0] as u32).wrapping_add(0x921)).lb(c);
                c.g[T1][0] = Addr((c.g[V1][0] as u32).wrapping_add(0x920)).lb(c);
                if callee::HUD_ALIGN_ELEM_POS_2.call(c, 0x001edd8c).is_err() {
                    return;
                }
                c.g[A1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x90));
                c.g[A0][0] = c.g[S1][0];
                if callee::HUD_GET_ELEM_COLOR_2.call(c, 0x001edd98).is_err() {
                    return;
                }
                c.g[V0][0] = Addr((c.g[GP][0] as u32).wrapping_sub(0x854)).lw(c);
                c.g[T2][0] = 0xfffffffffffffc1f;
                c.g[A0][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x324)).lw(c);
                c.g[A2][0] = c.g[S2][0];
                c.g[A1][0] = Addr((c.g[V0][0] as u32).wrapping_add(0xe84)).lw(c);
                c.g[A3][0] = c.g[S3][0];
                c.g[V1][0] = Addr((c.g[A0][0] as u32).wrapping_add(0x922)).lb(c);
                c.g[T0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x30));
                c.g[V0][0] = Addr((c.g[A1][0] as u32).wrapping_add(0x8)).lw(c);
                c.g[T1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x90));
                c.g[V1][0] = sx((c.g[V1][0] as u32) << 5);
                c.g[A0][0] = c.g[S6][0];
                c.g[V1][0] = c.g[V1][0] & 0x3e0;
                c.g[V0][0] = c.g[V0][0] & c.g[T2][0];
                c.g[V0][0] = c.g[V0][0] | c.g[V1][0];
                Addr((c.g[A1][0] as u32).wrapping_add(0x8)).sw(c, c.g[V0][0]);
                c.g[A1][0] = Addr((c.g[S6][0] as u32).wrapping_add(0x4ac)).lw(c);
                if callee::HUD_DRAW_SPRITE_2.call(c, 0x001edde0).is_err() {
                    return;
                }
                c.lwc1(1, (c.g[SP][0] as u32).wrapping_add(0x70));
                c.g[V0][0] = 0x4d0000;
                c.lwc1(4, (c.g[SP][0] as u32).wrapping_add(0x50));
                c.mul_s(1, 1, 21);
                c.lwc1(5, (c.g[SP][0] as u32).wrapping_add(0x54));
                c.lwc1(6, (c.g[SP][0] as u32).wrapping_add(0x80));
                c.lwc1(2, (c.g[SP][0] as u32).wrapping_add(0x84));
                c.lwc1(3, (c.g[SP][0] as u32).wrapping_add(0x74));
                c.add_s(4, 4, 1);
                c.lwc1(0, (c.g[GP][0] as u32).wrapping_sub(0x5698));
                c.add_s(5, 5, 3);
                c.mul_s(2, 2, 0);
                c.swc1(4, (c.g[SP][0] as u32).wrapping_add(0x50));
                c.mul_s(6, 6, 0);
                c.swc1(5, (c.g[SP][0] as u32).wrapping_add(0x54));
                c.swc1(2, (c.g[SP][0] as u32).wrapping_add(0x84));
                c.swc1(6, (c.g[SP][0] as u32).wrapping_add(0x80));
                c.g[A2][0] = Addr((c.g[S4][0] as u32).wrapping_add(0x14)).lw(c);
                c.g[T1][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x7738));
                c.ldl(5, (c.g[T1][0] as u32).wrapping_add(0x7));
                c.ldr(5, c.g[T1][0] as u32);
                c.ldl(7, (c.g[T1][0] as u32).wrapping_add(0xf));
                c.ldr(7, (c.g[T1][0] as u32).wrapping_add(0x8));
                c.sdl(5, (c.g[SP][0] as u32).wrapping_add(0xc7));
                c.sdr(5, (c.g[SP][0] as u32).wrapping_add(0xc0));
                c.sdl(7, (c.g[SP][0] as u32).wrapping_add(0xcf));
                c.sdr(7, (c.g[SP][0] as u32).wrapping_add(0xc8));
                let t = (c.g[A2][0] as i64) < 0;
                c.g[S0][0] = sx((c.g[SP][0] as u32).wrapping_add(0xa0));
                if t {
                    pc = 0x001ede94;
                    continue;
                }
                pc = 0x001ede54;
                continue;
            }
            0x001ede54 => {
                c.cycles += 16;
                c.g[V0][0] = 0x4d0000;
                c.g[A1][0] = 0x4a0000;
                c.g[A0][0] = c.g[S0][0];
                c.g[T5][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x7778));
                c.ldl(10, (c.g[T5][0] as u32).wrapping_add(0x7));
                c.ldr(10, c.g[T5][0] as u32);
                c.ldl(11, (c.g[T5][0] as u32).wrapping_add(0xf));
                c.ldr(11, (c.g[T5][0] as u32).wrapping_add(0x8));
                c.sdl(10, (c.g[SP][0] as u32).wrapping_add(0xc7));
                c.sdr(10, (c.g[SP][0] as u32).wrapping_add(0xc0));
                c.sdl(11, (c.g[SP][0] as u32).wrapping_add(0xcf));
                c.sdr(11, (c.g[SP][0] as u32).wrapping_add(0xc8));
                c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x2298));
                if callee::SPRINTF_2.call(c, 0x001ede8c).is_err() {
                    return;
                }
                let t = true;
                c.g[A1][0] = c.g[S0][0];
                if t {
                    pc = 0x001edea8;
                    continue;
                }
                pc = 0x001ede94;
                continue;
            }
            0x001ede94 => {
                c.cycles += 5;
                c.g[A1][0] = 0x4a0000;
                c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x2138));
                c.g[A0][0] = c.g[S0][0];
                if callee::SPRINTF_2.call(c, 0x001edea4).is_err() {
                    return;
                }
                c.g[A1][0] = c.g[S0][0];
                pc = 0x001edea8;
                continue;
            }
            0x001edea8 => {
                c.cycles += 34;
                c.g[V1][0] = Addr((c.g[S6][0] as u32).wrapping_add(0x42c)).lw(c);
                c.lwc1(1, (c.g[SP][0] as u32).wrapping_add(0x80));
                c.lwc1(0, (c.g[V1][0] as u32).wrapping_add(0x30));
                c.g[T6][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x354)).lw(c);
                c.mul_s(0, 0, 1);
                c.lwc1(2, (c.g[V1][0] as u32).wrapping_add(0x34));
                c.g[S5][0] = sx((c.g[T6][0] as u32).wrapping_add(0x1));
                c.swc1(0, (c.g[V1][0] as u32).wrapping_add(0x38));
                c.lwc1(1, (c.g[SP][0] as u32).wrapping_add(0x84));
                c.mul_s(2, 2, 1);
                c.swc1(2, (c.g[V1][0] as u32).wrapping_add(0x3c));
                c.g[V0][0] = Addr((c.g[S6][0] as u32).wrapping_add(0x42c)).lw(c);
                c.ldl(3, (c.g[SP][0] as u32).wrapping_add(0xc7));
                c.ldr(3, (c.g[SP][0] as u32).wrapping_add(0xc0));
                c.ldl(4, (c.g[SP][0] as u32).wrapping_add(0xcf));
                c.ldr(4, (c.g[SP][0] as u32).wrapping_add(0xc8));
                c.sdl(3, (c.g[V0][0] as u32).wrapping_add(0x47));
                c.sdr(3, (c.g[V0][0] as u32).wrapping_add(0x40));
                c.sdl(4, (c.g[V0][0] as u32).wrapping_add(0x4f));
                c.sdr(4, (c.g[V0][0] as u32).wrapping_add(0x48));
                c.g[A0][0] = Addr((c.g[S6][0] as u32).wrapping_add(0x42c)).lw(c);
                c.lwc1(12, (c.g[SP][0] as u32).wrapping_add(0x50));
                c.lwc1(13, (c.g[SP][0] as u32).wrapping_add(0x54));
                if callee::FONT_DRAW_TEXT_CENTERED.call(c, 0x001edf08).is_err() {
                    return;
                }
                c.g[V0][0] = Addr((c.g[S6][0] as u32).wrapping_add(0x42c)).lw(c);
                c.lwc1(1, (c.g[SP][0] as u32).wrapping_add(0x30));
                c.lwc1(0, (c.g[V0][0] as u32).wrapping_add(0x30));
                c.lwc1(2, (c.g[V0][0] as u32).wrapping_add(0x34));
                c.mul_s(0, 0, 1);
                c.swc1(0, (c.g[V0][0] as u32).wrapping_add(0x38));
                c.lwc1(1, (c.g[SP][0] as u32).wrapping_add(0x34));
                c.mul_s(2, 2, 1);
                let t = true;
                c.swc1(2, (c.g[V0][0] as u32).wrapping_add(0x3c));
                if t {
                    pc = 0x001efac0;
                    continue;
                }
                pc = 0x001edf30;
                continue;
            }
            0x001edf30 => {
                c.cycles += 6;
                c.g[T0][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x354)).lw(c);
                c.g[V0][0] = 0x100000;
                c.g[T1][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x348)).lw(c);
                c.g[V0][0] = c.g[T1][0] & c.g[V0][0];
                let t = c.g[V0][0] == 0u64;
                c.g[S5][0] = sx((c.g[T0][0] as u32).wrapping_add(0x1));
                if t {
                    pc = 0x001efac0;
                    continue;
                }
                pc = 0x001edf48;
                continue;
            }
            0x001edf48 => {
                c.cycles += 5;
                c.g[T2][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x338)).lw(c);
                c.g[V0][0] = 0x6;
                c.g[V1][0] = Addr((c.g[T2][0] as u32).wrapping_add(0x88)).lw(c);
                let t = c.g[V1][0] != c.g[V0][0];
                c.g[A3][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x344)).lw(c);
                if t {
                    pc = 0x001efac4;
                    continue;
                }
                pc = 0x001edf5c;
                continue;
            }
            0x001edf5c => {
                c.cycles += 49;
                c.g[T3][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x324)).lw(c);
                c.g[S2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x50));
                c.g[A1][0] = c.g[S2][0];
                c.g[S0][0] = sx((c.g[T3][0] as u32).wrapping_add(0x1b0));
                c.g[A0][0] = c.g[S0][0];
                if callee::HUD_GET_ELEM_POS_2.call(c, 0x001edf74).is_err() {
                    return;
                }
                c.g[S4][0] = sx((c.g[SP][0] as u32).wrapping_add(0x70));
                c.g[A2][0] = Addr((c.g[S6][0] as u32).wrapping_add(0x498)).lw(c);
                c.g[A0][0] = c.g[S0][0];
                c.g[A1][0] = c.g[S4][0];
                if callee::HUD_GET_ELEM_SIZE_2.call(c, 0x001edf88).is_err() {
                    return;
                }
                c.g[S3][0] = sx((c.g[SP][0] as u32).wrapping_add(0x80));
                c.g[A0][0] = c.g[S0][0];
                c.g[A1][0] = c.g[S3][0];
                if callee::HUD_GET_ELEM_SCALE.call(c, 0x001edf98).is_err() {
                    return;
                }
                c.g[T4][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x324)).lw(c);
                c.g[S1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x60));
                c.g[T3][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x334)).lw(c);
                c.g[A2][0] = c.g[S2][0];
                c.g[T1][0] = Addr((c.g[T4][0] as u32).wrapping_add(0x1d0)).lb(c);
                c.g[A3][0] = c.g[S4][0];
                c.g[T2][0] = Addr((c.g[T4][0] as u32).wrapping_add(0x1d1)).lb(c);
                c.g[T0][0] = c.g[S3][0];
                c.g[A0][0] = c.g[S6][0];
                c.g[A1][0] = c.g[S1][0];
                if callee::HUD_ALIGN_ELEM_POS_2.call(c, 0x001edfc4).is_err() {
                    return;
                }
                c.g[A1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x90));
                c.g[A0][0] = c.g[S0][0];
                if callee::HUD_GET_ELEM_COLOR_2.call(c, 0x001edfd0).is_err() {
                    return;
                }
                c.g[V0][0] = Addr((c.g[GP][0] as u32).wrapping_sub(0x854)).lw(c);
                c.g[T2][0] = 0xfffffffffffffc1f;
                c.g[T5][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x324)).lw(c);
                c.g[A2][0] = c.g[S1][0];
                c.g[A1][0] = Addr((c.g[V0][0] as u32).wrapping_add(0xe84)).lw(c);
                c.g[A3][0] = c.g[S4][0];
                c.g[V1][0] = Addr((c.g[T5][0] as u32).wrapping_add(0x1d2)).lb(c);
                c.g[T0][0] = c.g[S3][0];
                c.g[V0][0] = Addr((c.g[A1][0] as u32).wrapping_add(0x8)).lw(c);
                c.g[A0][0] = c.g[S6][0];
                c.g[V1][0] = sx((c.g[V1][0] as u32) << 5);
                c.g[T1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x90));
                c.g[V1][0] = c.g[V1][0] & 0x3e0;
                c.g[V0][0] = c.g[V0][0] & c.g[T2][0];
                c.g[V0][0] = c.g[V0][0] | c.g[V1][0];
                Addr((c.g[A1][0] as u32).wrapping_add(0x8)).sw(c, c.g[V0][0]);
                c.g[A1][0] = Addr((c.g[S6][0] as u32).wrapping_add(0x498)).lw(c);
                if callee::HUD_DRAW_SPRITE_2.call(c, 0x001ee018).is_err() {
                    return;
                }
                let t = true;
                c.g[A3][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x344)).lw(c);
                if t {
                    pc = 0x001efac4;
                    continue;
                }
                pc = 0x001ee020;
                continue;
            }
            0x001ee020 => {
                c.cycles += 6;
                c.g[T6][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x354)).lw(c);
                c.g[V0][0] = 0x100000;
                c.g[V1][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x348)).lw(c);
                c.g[V0][0] = c.g[V1][0] & c.g[V0][0];
                let t = c.g[V0][0] == 0u64;
                c.g[S5][0] = sx((c.g[T6][0] as u32).wrapping_add(0x1));
                if t {
                    pc = 0x001efac0;
                    continue;
                }
                pc = 0x001ee038;
                continue;
            }
            0x001ee038 => {
                c.cycles += 5;
                c.g[A0][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x338)).lw(c);
                c.g[V0][0] = 0x4;
                c.g[V1][0] = Addr((c.g[A0][0] as u32).wrapping_add(0x88)).lw(c);
                let t = c.g[V1][0] != c.g[V0][0];
                c.g[A3][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x344)).lw(c);
                if t {
                    pc = 0x001efac4;
                    continue;
                }
                pc = 0x001ee04c;
                continue;
            }
            0x001ee04c => {
                c.cycles += 49;
                c.g[A1][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x324)).lw(c);
                c.g[S2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x50));
                c.g[S0][0] = sx((c.g[A1][0] as u32).wrapping_add(0xaf8));
                c.g[A0][0] = c.g[S0][0];
                c.g[A1][0] = c.g[S2][0];
                if callee::HUD_GET_ELEM_POS_2.call(c, 0x001ee064).is_err() {
                    return;
                }
                c.g[S4][0] = sx((c.g[SP][0] as u32).wrapping_add(0x70));
                c.g[A2][0] = Addr((c.g[S6][0] as u32).wrapping_add(0x4f8)).lw(c);
                c.g[A0][0] = c.g[S0][0];
                c.g[A1][0] = c.g[S4][0];
                if callee::HUD_GET_ELEM_SIZE_2.call(c, 0x001ee078).is_err() {
                    return;
                }
                c.g[S3][0] = sx((c.g[SP][0] as u32).wrapping_add(0x80));
                c.g[A0][0] = c.g[S0][0];
                c.g[A1][0] = c.g[S3][0];
                if callee::HUD_GET_ELEM_SCALE.call(c, 0x001ee088).is_err() {
                    return;
                }
                c.g[A2][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x324)).lw(c);
                c.g[S1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x60));
                c.g[T3][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x334)).lw(c);
                c.g[A3][0] = c.g[S4][0];
                c.g[T1][0] = Addr((c.g[A2][0] as u32).wrapping_add(0xb18)).lb(c);
                c.g[T0][0] = c.g[S3][0];
                c.g[T2][0] = Addr((c.g[A2][0] as u32).wrapping_add(0xb19)).lb(c);
                c.g[A0][0] = c.g[S6][0];
                c.g[A2][0] = c.g[S2][0];
                c.g[A1][0] = c.g[S1][0];
                if callee::HUD_ALIGN_ELEM_POS_2.call(c, 0x001ee0b4).is_err() {
                    return;
                }
                c.g[A1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x90));
                c.g[A0][0] = c.g[S0][0];
                if callee::HUD_GET_ELEM_COLOR_2.call(c, 0x001ee0c0).is_err() {
                    return;
                }
                c.g[V0][0] = Addr((c.g[GP][0] as u32).wrapping_sub(0x854)).lw(c);
                c.g[T2][0] = 0xfffffffffffffc1f;
                c.g[A3][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x324)).lw(c);
                c.g[A2][0] = c.g[S1][0];
                c.g[A1][0] = Addr((c.g[V0][0] as u32).wrapping_add(0xe84)).lw(c);
                c.g[T0][0] = c.g[S3][0];
                c.g[V1][0] = Addr((c.g[A3][0] as u32).wrapping_add(0xb1a)).lb(c);
                c.g[A0][0] = c.g[S6][0];
                c.g[V0][0] = Addr((c.g[A1][0] as u32).wrapping_add(0x8)).lw(c);
                c.g[A3][0] = c.g[S4][0];
                c.g[V1][0] = sx((c.g[V1][0] as u32) << 5);
                c.g[T1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x90));
                c.g[V1][0] = c.g[V1][0] & 0x3e0;
                c.g[V0][0] = c.g[V0][0] & c.g[T2][0];
                c.g[V0][0] = c.g[V0][0] | c.g[V1][0];
                Addr((c.g[A1][0] as u32).wrapping_add(0x8)).sw(c, c.g[V0][0]);
                c.g[A1][0] = Addr((c.g[S6][0] as u32).wrapping_add(0x4f8)).lw(c);
                if callee::HUD_DRAW_SPRITE_2.call(c, 0x001ee108).is_err() {
                    return;
                }
                let t = true;
                c.g[A3][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x344)).lw(c);
                if t {
                    pc = 0x001efac4;
                    continue;
                }
                pc = 0x001ee110;
                continue;
            }
            0x001ee110 => {
                c.cycles += 6;
                c.g[T0][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x354)).lw(c);
                c.g[V0][0] = 0x100000;
                c.g[T1][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x348)).lw(c);
                c.g[V0][0] = c.g[T1][0] & c.g[V0][0];
                let t = c.g[V0][0] == 0u64;
                c.g[S5][0] = sx((c.g[T0][0] as u32).wrapping_add(0x1));
                if t {
                    pc = 0x001efac0;
                    continue;
                }
                pc = 0x001ee128;
                continue;
            }
            0x001ee128 => {
                c.cycles += 5;
                c.g[T2][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x338)).lw(c);
                c.g[V0][0] = 0x5;
                c.g[V1][0] = Addr((c.g[T2][0] as u32).wrapping_add(0x88)).lw(c);
                let t = c.g[V1][0] != c.g[V0][0];
                c.g[A3][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x344)).lw(c);
                if t {
                    pc = 0x001efac4;
                    continue;
                }
                pc = 0x001ee13c;
                continue;
            }
            0x001ee13c => {
                c.cycles += 49;
                c.g[T3][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x324)).lw(c);
                c.g[S2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x50));
                c.g[A1][0] = c.g[S2][0];
                c.g[S0][0] = sx((c.g[T3][0] as u32).wrapping_add(0xab0));
                c.g[A0][0] = c.g[S0][0];
                if callee::HUD_GET_ELEM_POS_2.call(c, 0x001ee154).is_err() {
                    return;
                }
                c.g[S4][0] = sx((c.g[SP][0] as u32).wrapping_add(0x70));
                c.g[A2][0] = Addr((c.g[S6][0] as u32).wrapping_add(0x4f4)).lw(c);
                c.g[A0][0] = c.g[S0][0];
                c.g[A1][0] = c.g[S4][0];
                if callee::HUD_GET_ELEM_SIZE_2.call(c, 0x001ee168).is_err() {
                    return;
                }
                c.g[S3][0] = sx((c.g[SP][0] as u32).wrapping_add(0x80));
                c.g[A0][0] = c.g[S0][0];
                c.g[A1][0] = c.g[S3][0];
                if callee::HUD_GET_ELEM_SCALE.call(c, 0x001ee178).is_err() {
                    return;
                }
                c.g[T4][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x324)).lw(c);
                c.g[S1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x60));
                c.g[T3][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x334)).lw(c);
                c.g[A2][0] = c.g[S2][0];
                c.g[T1][0] = Addr((c.g[T4][0] as u32).wrapping_add(0xad0)).lb(c);
                c.g[A3][0] = c.g[S4][0];
                c.g[T2][0] = Addr((c.g[T4][0] as u32).wrapping_add(0xad1)).lb(c);
                c.g[T0][0] = c.g[S3][0];
                c.g[A0][0] = c.g[S6][0];
                c.g[A1][0] = c.g[S1][0];
                if callee::HUD_ALIGN_ELEM_POS_2.call(c, 0x001ee1a4).is_err() {
                    return;
                }
                c.g[A1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x90));
                c.g[A0][0] = c.g[S0][0];
                if callee::HUD_GET_ELEM_COLOR_2.call(c, 0x001ee1b0).is_err() {
                    return;
                }
                c.g[V0][0] = Addr((c.g[GP][0] as u32).wrapping_sub(0x854)).lw(c);
                c.g[T2][0] = 0xfffffffffffffc1f;
                c.g[T5][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x324)).lw(c);
                c.g[A2][0] = c.g[S1][0];
                c.g[A1][0] = Addr((c.g[V0][0] as u32).wrapping_add(0xe84)).lw(c);
                c.g[A3][0] = c.g[S4][0];
                c.g[V1][0] = Addr((c.g[T5][0] as u32).wrapping_add(0xad2)).lb(c);
                c.g[T0][0] = c.g[S3][0];
                c.g[V0][0] = Addr((c.g[A1][0] as u32).wrapping_add(0x8)).lw(c);
                c.g[A0][0] = c.g[S6][0];
                c.g[V1][0] = sx((c.g[V1][0] as u32) << 5);
                c.g[T1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x90));
                c.g[V1][0] = c.g[V1][0] & 0x3e0;
                c.g[V0][0] = c.g[V0][0] & c.g[T2][0];
                c.g[V0][0] = c.g[V0][0] | c.g[V1][0];
                Addr((c.g[A1][0] as u32).wrapping_add(0x8)).sw(c, c.g[V0][0]);
                c.g[A1][0] = Addr((c.g[S6][0] as u32).wrapping_add(0x4f4)).lw(c);
                if callee::HUD_DRAW_SPRITE_2.call(c, 0x001ee1f8).is_err() {
                    return;
                }
                let t = true;
                c.g[A3][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x344)).lw(c);
                if t {
                    pc = 0x001efac4;
                    continue;
                }
                pc = 0x001ee200;
                continue;
            }
            0x001ee200 => {
                c.cycles += 6;
                c.g[T6][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x354)).lw(c);
                c.g[V0][0] = 0x4000000;
                c.g[V1][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x348)).lw(c);
                c.g[V0][0] = c.g[V1][0] & c.g[V0][0];
                let t = c.g[V0][0] == 0u64;
                c.g[S5][0] = sx((c.g[T6][0] as u32).wrapping_add(0x1));
                if t {
                    pc = 0x001efac0;
                    continue;
                }
                pc = 0x001ee218;
                continue;
            }
            0x001ee218 => {
                c.cycles += 3;
                c.g[V0][0] = c.g[V1][0] & 0x200;
                let t = c.g[V0][0] != 0u64;
                c.g[A3][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x344)).lw(c);
                if t {
                    pc = 0x001efac4;
                    continue;
                }
                pc = 0x001ee224;
                continue;
            }
            0x001ee224 => {
                c.cycles += 18;
                c.g[V0][0] = Addr(c.g[S4][0] as u32).lw(c);
                c.g[A3][0] = 0x15;
                c.lwc1(0, (c.g[GP][0] as u32).wrapping_sub(0x5694));
                c.g[V1][0] = 0x16;
                c.g[A0][0] = Addr((c.g[S6][0] as u32).wrapping_add(0x42c)).lw(c);
                c.g[V0][0] = c.g[V0][0] ^ 0x24;
                c.c_le_s(0, 22);
                c.g[A1][0] = (c.g[V0][0] < 0x1u64) as u64;
                Addr((c.g[SP][0] as u32).wrapping_add(0x50)).sw(c, 0u64);
                Addr((c.g[SP][0] as u32).wrapping_add(0x54)).sw(c, 0u64);
                c.g[AT][0] = 0x3f800000;
                c.mtc1(1, 20);
                c.ldl(6, (c.g[SP][0] as u32).wrapping_add(0x57));
                c.ldr(6, (c.g[SP][0] as u32).wrapping_add(0x50));
                c.sdl(6, (c.g[A0][0] as u32).wrapping_add(0x2f));
                c.sdr(6, (c.g[A0][0] as u32).wrapping_add(0x28));
                let t = !c.fcc();
                if c.g[A1][0] != 0 {
                    c.g[A3][0] = c.g[V1][0];
                }
                if t {
                    pc = 0x001ee2b8;
                    continue;
                }
                pc = 0x001ee26c;
                continue;
            }
            0x001ee26c => {
                c.cycles += 19;
                c.g[A1][0] = Addr((c.g[S6][0] as u32).wrapping_add(0x42c)).lw(c);
                c.g[V1][0] = 0x7f;
                c.g[V0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x50));
                c.g[T1][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x358)).lw(c);
                c.g[A2][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x324)).lw(c);
                c.g[A0][0] = c.g[S6][0];
                c.g[T2][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x334)).lw(c);
                c.g[T0][0] = 0x11;
                Addr((c.g[SP][0] as u32).wrapping_add(0x10)).sw(c, c.g[V0][0]);
                c.mov_s(12, 22);
                Addr((c.g[SP][0] as u32).wrapping_add(0x20)).sw(c, c.g[V1][0]);
                c.g[T3][0] = 0u64;
                Addr(c.g[SP][0] as u32).sw(c, 0u64);
                Addr((c.g[SP][0] as u32).wrapping_add(0x8)).sw(c, 0u64);
                Addr((c.g[SP][0] as u32).wrapping_add(0x18)).sw(c, c.g[V1][0]);
                if callee::HUD_DRAW_TEXT_LERP.call(c, 0x001ee2ac).is_err() {
                    return;
                }
                c.g[S7][0] = sx((c.g[SP][0] as u32).wrapping_add(0x60));
                let t = true;
                c.g[S1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x70));
                if t {
                    pc = 0x001ee3b0;
                    continue;
                }
                pc = 0x001ee2b8;
                continue;
            }
            0x001ee2b8 => {
                c.cycles += 32;
                c.lwc1(1, (c.g[GP][0] as u32).wrapping_sub(0x5690));
                c.g[V0][0] = 0x4d0000;
                c.lwc1(0, (c.g[GP][0] as u32).wrapping_sub(0x568c));
                c.g[V1][0] = 0x500000;
                c.mul_s(1, 22, 1);
                c.lwc1(2, (c.g[GP][0] as u32).wrapping_sub(0x5688));
                c.g[T6][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x7ad8));
                c.ldl(11, (c.g[T6][0] as u32).wrapping_add(0x7));
                c.ldr(11, c.g[T6][0] as u32);
                c.ldl(12, (c.g[T6][0] as u32).wrapping_add(0xf));
                c.ldr(12, (c.g[T6][0] as u32).wrapping_add(0x8));
                c.sdl(11, (c.g[SP][0] as u32).wrapping_add(0x67));
                c.sdr(11, (c.g[SP][0] as u32).wrapping_add(0x60));
                c.sdl(12, (c.g[SP][0] as u32).wrapping_add(0x6f));
                c.sdr(12, (c.g[SP][0] as u32).wrapping_add(0x68));
                c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x4fb8));
                c.lwc1(3, (c.g[GP][0] as u32).wrapping_sub(0x5684));
                c.g[S7][0] = sx((c.g[SP][0] as u32).wrapping_add(0x60));
                c.mul_s(0, 1, 0);
                c.mul_s(1, 1, 1);
                c.mul_s(0, 0, 2);
                c.sub_s(1, 20, 1);
                c.cvt_w_s(2, 0);
                c.mfc1(2, 2);
                c.g[V0][0] = c.g[V0][0] & 0x1ff;
                c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[V1][0] as u32));
                c.lwc1(0, c.g[V0][0] as u32);
                c.mul_s(0, 0, 3);
                c.mul_s(0, 0, 1);
                let t = c.g[A1][0] == 0u64;
                c.add_s(20, 0, 20);
                if t {
                    pc = 0x001ee360;
                    continue;
                }
                pc = 0x001ee338;
                continue;
            }
            0x001ee338 => {
                c.cycles += 10;
                c.g[V0][0] = 0x4d0000;
                c.g[A2][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x7ab8));
                c.ldl(3, (c.g[A2][0] as u32).wrapping_add(0x7));
                c.ldr(3, c.g[A2][0] as u32);
                c.ldl(4, (c.g[A2][0] as u32).wrapping_add(0xf));
                c.ldr(4, (c.g[A2][0] as u32).wrapping_add(0x8));
                c.sdl(3, (c.g[SP][0] as u32).wrapping_add(0x67));
                c.sdr(3, (c.g[SP][0] as u32).wrapping_add(0x60));
                c.sdl(4, (c.g[SP][0] as u32).wrapping_add(0x6f));
                c.sdr(4, (c.g[SP][0] as u32).wrapping_add(0x68));
                pc = 0x001ee360;
                continue;
            }
            0x001ee360 => {
                c.cycles += 20;
                c.g[A1][0] = Addr((c.g[S6][0] as u32).wrapping_add(0x42c)).lw(c);
                c.g[S0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x70));
                c.g[V1][0] = 0x7f;
                c.g[V0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x50));
                c.g[T1][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x358)).lw(c);
                c.g[A0][0] = c.g[S6][0];
                c.g[A2][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x324)).lw(c);
                c.g[T0][0] = 0x11;
                c.g[T2][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x334)).lw(c);
                c.mov_s(12, 22);
                Addr((c.g[SP][0] as u32).wrapping_add(0x10)).sw(c, c.g[V0][0]);
                c.g[T3][0] = c.g[S0][0];
                Addr((c.g[SP][0] as u32).wrapping_add(0x20)).sw(c, c.g[V1][0]);
                c.swc1(20, (c.g[SP][0] as u32).wrapping_add(0x70));
                c.g[S1][0] = c.g[S0][0];
                c.swc1(20, (c.g[SP][0] as u32).wrapping_add(0x74));
                Addr(c.g[SP][0] as u32).sw(c, 0u64);
                Addr((c.g[SP][0] as u32).wrapping_add(0x8)).sw(c, c.g[S7][0]);
                Addr((c.g[SP][0] as u32).wrapping_add(0x18)).sw(c, c.g[V1][0]);
                if callee::HUD_DRAW_TEXT_LERP.call(c, 0x001ee3b0).is_err() {
                    return;
                }
                pc = 0x001ee3b0;
                continue;
            }
            0x001ee3b0 => {
                c.cycles += 7;
                c.g[AT][0] = 0x3f800000;
                c.mtc1(1, 12);
                c.swc1(20, (c.g[SP][0] as u32).wrapping_add(0x64));
                c.c_lt_s(12, 22);
                let t = !c.fcc();
                c.swc1(20, (c.g[SP][0] as u32).wrapping_add(0x60));
                if t {
                    pc = 0x001ee3d8;
                    continue;
                }
                pc = 0x001ee3cc;
                continue;
            }
            0x001ee3cc => {
                c.cycles += 3;
                c.mtc1(0, 12);
                let t = true;

                if t {
                    pc = 0x001ee3ec;
                    continue;
                }
                pc = 0x001ee3d8;
                continue;
            }
            0x001ee3d8 => {
                c.cycles += 5;
                c.mtc1(0, 0);
                c.c_lt_s(0, 22);

                if c.fcc() {
                    c.sub_s(12, 12, 22);
                    pc = 0x001ee3ec;
                    continue;
                }
                pc = 0x001ee3ec;
                continue;
            }
            0x001ee3ec => {
                c.cycles += 32;
                c.g[AT][0] = 0x3f000000;
                c.mtc1(1, 0);
                c.g[T0][0] = c.g[S1][0];
                c.lwc1(4, (c.g[SP][0] as u32).wrapping_add(0x58));
                c.g[T1][0] = c.g[S7][0];
                c.lwc1(2, (c.g[SP][0] as u32).wrapping_add(0x5c));
                c.g[A0][0] = c.g[S6][0];
                c.mul_s(4, 4, 0);
                c.lwc1(3, (c.g[SP][0] as u32).wrapping_add(0x50));
                c.mul_s(2, 2, 0);
                c.lwc1(1, (c.g[SP][0] as u32).wrapping_add(0x54));
                c.g[T2][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x354)).lw(c);
                c.add_s(3, 3, 4);
                c.g[A2][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x35c)).lw(c);
                c.add_s(1, 1, 2);
                c.g[A1][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x324)).lw(c);
                c.g[A3][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x334)).lw(c);
                c.g[S5][0] = sx((c.g[T2][0] as u32).wrapping_add(0x1));
                c.swc1(3, (c.g[SP][0] as u32).wrapping_add(0x70));
                c.swc1(1, (c.g[SP][0] as u32).wrapping_add(0x74));
                if callee::HUD_DRAW_PIP_METER.call(c, 0x001ee440).is_err() {
                    return;
                }
                c.g[AT][0] = 0x40000000;
                c.mtc1(1, 0);
                c.g[V0][0] = Addr((c.g[S6][0] as u32).wrapping_add(0x42c)).lw(c);
                c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0x84));
                c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0x80));
                c.ldl(11, (c.g[SP][0] as u32).wrapping_add(0x87));
                c.ldr(11, (c.g[SP][0] as u32).wrapping_add(0x80));
                c.sdl(11, (c.g[V0][0] as u32).wrapping_add(0x2f));
                c.sdr(11, (c.g[V0][0] as u32).wrapping_add(0x28));
                let t = true;
                c.g[A3][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x344)).lw(c);
                if t {
                    pc = 0x001efac4;
                    continue;
                }
                pc = 0x001ee46c;
                continue;
            }
            0x001ee46c => {
                c.cycles += 6;
                c.g[V1][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x354)).lw(c);
                c.g[V0][0] = 0x4000000;
                c.g[A0][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x348)).lw(c);
                c.g[V0][0] = c.g[A0][0] & c.g[V0][0];
                let t = c.g[V0][0] == 0u64;
                c.g[S5][0] = sx((c.g[V1][0] as u32).wrapping_add(0x1));
                if t {
                    pc = 0x001efac0;
                    continue;
                }
                pc = 0x001ee484;
                continue;
            }
            0x001ee484 => {
                c.cycles += 3;
                c.g[V0][0] = c.g[A0][0] & 0x200;
                let t = c.g[V0][0] != 0u64;
                c.g[A3][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x344)).lw(c);
                if t {
                    pc = 0x001efac4;
                    continue;
                }
                pc = 0x001ee490;
                continue;
            }
            0x001ee490 => {
                c.cycles += 20;
                c.g[A1][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x324)).lw(c);
                c.g[V0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x50));
                c.g[V1][0] = Addr((c.g[S6][0] as u32).wrapping_add(0x42c)).lw(c);
                c.g[S2][0] = c.g[V0][0];
                Addr((c.g[SP][0] as u32).wrapping_add(0x50)).sw(c, 0u64);
                c.g[A0][0] = sx((c.g[A1][0] as u32).wrapping_add(0x48));
                Addr((c.g[SP][0] as u32).wrapping_add(0x54)).sw(c, 0u64);
                c.lwc1(21, (c.g[GP][0] as u32).wrapping_sub(0x5680));
                c.ldl(6, (c.g[SP][0] as u32).wrapping_add(0x57));
                c.ldr(6, (c.g[SP][0] as u32).wrapping_add(0x50));
                c.sdl(6, (c.g[V1][0] as u32).wrapping_add(0x2f));
                c.sdr(6, (c.g[V1][0] as u32).wrapping_add(0x28));
                c.g[A1][0] = c.g[V0][0];
                if callee::HUD_GET_ELEM_COLOR_2.call(c, 0x001ee4c8).is_err() {
                    return;
                }
                c.g[AT][0] = 0x3f800000;
                c.mtc1(1, 20);
                c.c_lt_s(22, 21);
                let t = !c.fcc();
                c.g[V0][0] = 0x4d0000;
                if t {
                    pc = 0x001ee554;
                    continue;
                }
                pc = 0x001ee4e0;
                continue;
            }
            0x001ee4e0 => {
                c.cycles += 29;
                c.lwc1(1, (c.g[GP][0] as u32).wrapping_sub(0x567c));
                c.lwc1(0, (c.g[GP][0] as u32).wrapping_sub(0x5678));
                c.g[V1][0] = 0x500000;
                c.mul_s(1, 22, 1);
                c.lwc1(2, (c.g[GP][0] as u32).wrapping_sub(0x5674));
                c.g[T5][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x7898));
                c.ldl(10, (c.g[T5][0] as u32).wrapping_add(0x7));
                c.ldr(10, c.g[T5][0] as u32);
                c.ldl(11, (c.g[T5][0] as u32).wrapping_add(0xf));
                c.ldr(11, (c.g[T5][0] as u32).wrapping_add(0x8));
                c.sdl(10, (c.g[SP][0] as u32).wrapping_add(0x57));
                c.sdr(10, (c.g[SP][0] as u32).wrapping_add(0x50));
                c.sdl(11, (c.g[SP][0] as u32).wrapping_add(0x5f));
                c.sdr(11, (c.g[SP][0] as u32).wrapping_add(0x58));
                c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x4fb8));
                c.lwc1(3, (c.g[GP][0] as u32).wrapping_sub(0x5670));
                c.mul_s(0, 1, 0);
                c.mul_s(1, 1, 1);
                c.mul_s(0, 0, 2);
                c.sub_s(1, 20, 1);
                c.cvt_w_s(2, 0);
                c.mfc1(2, 2);
                c.g[V0][0] = c.g[V0][0] & 0x1ff;
                c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[V1][0] as u32));
                c.lwc1(0, c.g[V0][0] as u32);
                c.mul_s(0, 0, 3);
                c.mul_s(0, 0, 1);
                c.add_s(20, 0, 20);
                pc = 0x001ee554;
                continue;
            }
            0x001ee554 => {
                c.cycles += 32;
                c.g[S0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x70));
                c.g[A2][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x358)).lw(c);
                c.g[A1][0] = 0x4a0000;
                c.swc1(20, (c.g[SP][0] as u32).wrapping_add(0x64));
                c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x22a0));
                c.swc1(20, (c.g[SP][0] as u32).wrapping_add(0x60));
                c.g[A0][0] = c.g[S0][0];
                c.g[S3][0] = 0x7f;
                if callee::SPRINTF_2.call(c, 0x001ee578).is_err() {
                    return;
                }
                c.g[S1][0] = c.g[S0][0];
                c.g[A1][0] = Addr((c.g[S6][0] as u32).wrapping_add(0x42c)).lw(c);
                c.g[V0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x60));
                c.g[V1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x90));
                c.g[A2][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x324)).lw(c);
                c.g[T2][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x334)).lw(c);
                c.g[A0][0] = c.g[S6][0];
                Addr(c.g[SP][0] as u32).sw(c, 0u64);
                c.g[A3][0] = 0x2;
                Addr((c.g[SP][0] as u32).wrapping_add(0x8)).sw(c, c.g[S2][0]);
                c.g[T0][0] = 0x11;
                Addr((c.g[SP][0] as u32).wrapping_add(0x10)).sw(c, c.g[V1][0]);
                c.mov_s(12, 22);
                Addr((c.g[SP][0] as u32).wrapping_add(0x18)).sw(c, c.g[S3][0]);
                c.g[T1][0] = c.g[S0][0];
                Addr((c.g[SP][0] as u32).wrapping_add(0x20)).sw(c, c.g[S3][0]);
                c.g[T3][0] = c.g[V0][0];
                c.g[S7][0] = c.g[V0][0];
                if callee::HUD_DRAW_TEXT_LERP.call(c, 0x001ee5c4).is_err() {
                    return;
                }
                c.lwc1(0, (c.g[GP][0] as u32).wrapping_sub(0x566c));
                c.c_lt_s(22, 0);
                let t = !c.fcc();

                if t {
                    pc = 0x001ee660;
                    continue;
                }
                pc = 0x001ee5d4;
                continue;
            }
            0x001ee5d4 => {
                c.cycles += 4;
                c.c_lt_s(21, 22);
                let t = !c.fcc();
                c.lwc1(1, (c.g[SP][0] as u32).wrapping_add(0x50));
                if t {
                    pc = 0x001ee604;
                    continue;
                }
                pc = 0x001ee5e4;
                continue;
            }
            0x001ee5e4 => {
                c.cycles += 8;
                c.sub_s(2, 22, 21);
                c.lwc1(3, (c.g[GP][0] as u32).wrapping_sub(0x5668));
                c.g[AT][0] = 0x3f800000;
                c.mtc1(1, 0);
                c.mul_s(2, 2, 3);
                c.sub_s(0, 0, 2);
                c.mul_s(1, 1, 0);
                c.swc1(1, (c.g[SP][0] as u32).wrapping_add(0x50));
                pc = 0x001ee604;
                continue;
            }
            0x001ee604 => {
                c.cycles += 23;
                c.lwc1(0, (c.g[SP][0] as u32).wrapping_add(0x9c));
                c.g[A1][0] = 0x470000;
                c.g[A2][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x35c)).lw(c);
                c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x1490));
                c.neg_s(0, 0);
                c.g[A0][0] = c.g[S1][0];
                Addr((c.g[SP][0] as u32).wrapping_add(0xa0)).sw(c, 0u64);
                c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0xa4));
                if callee::SPRINTF_2.call(c, 0x001ee628).is_err() {
                    return;
                }
                c.g[A1][0] = Addr((c.g[S6][0] as u32).wrapping_add(0x42c)).lw(c);
                c.g[A2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x90));
                Addr((c.g[SP][0] as u32).wrapping_add(0x8)).sw(c, c.g[A2][0]);
                c.g[T0][0] = c.g[S1][0];
                c.g[A2][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x324)).lw(c);
                c.g[T2][0] = c.g[S7][0];
                c.g[T1][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x334)).lw(c);
                c.g[A0][0] = c.g[S6][0];
                Addr(c.g[SP][0] as u32).sw(c, c.g[S2][0]);
                c.g[A3][0] = 0x2;
                Addr((c.g[SP][0] as u32).wrapping_add(0x18)).sw(c, c.g[S3][0]);
                c.g[T3][0] = sx((c.g[SP][0] as u32).wrapping_add(0xa0));
                Addr((c.g[SP][0] as u32).wrapping_add(0x10)).sw(c, c.g[S3][0]);
                if callee::HUD_DRAW_TEXT_ELEM.call(c, 0x001ee660).is_err() {
                    return;
                }
                pc = 0x001ee660;
                continue;
            }
            0x001ee660 => {
                c.cycles += 12;
                c.g[AT][0] = 0x40000000;
                c.mtc1(1, 0);
                c.g[V0][0] = Addr((c.g[S6][0] as u32).wrapping_add(0x42c)).lw(c);
                c.g[A3][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x354)).lw(c);
                c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0xa4));
                c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0xa0));
                c.ldl(8, (c.g[SP][0] as u32).wrapping_add(0xa7));
                c.ldr(8, (c.g[SP][0] as u32).wrapping_add(0xa0));
                c.sdl(8, (c.g[V0][0] as u32).wrapping_add(0x2f));
                c.sdr(8, (c.g[V0][0] as u32).wrapping_add(0x28));
                let t = true;
                c.g[S5][0] = sx((c.g[A3][0] as u32).wrapping_add(0x1));
                if t {
                    pc = 0x001efac0;
                    continue;
                }
                pc = 0x001ee690;
                continue;
            }
            0x001ee690 => {
                c.cycles += 6;
                c.g[T4][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x354)).lw(c);
                c.g[V0][0] = 0x4000000;
                c.g[T5][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x348)).lw(c);
                c.g[V0][0] = c.g[T5][0] & c.g[V0][0];
                let t = c.g[V0][0] == 0u64;
                c.g[S5][0] = sx((c.g[T4][0] as u32).wrapping_add(0x1));
                if t {
                    pc = 0x001efac0;
                    continue;
                }
                pc = 0x001ee6a8;
                continue;
            }
            0x001ee6a8 => {
                c.cycles += 3;
                c.g[V0][0] = c.g[T5][0] & 0x200;
                let t = c.g[V0][0] == 0u64;
                c.g[V0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x50));
                if t {
                    pc = 0x001efac0;
                    continue;
                }
                pc = 0x001ee6b4;
                continue;
            }
            0x001ee6b4 => {
                c.cycles += 19;
                c.g[V1][0] = Addr((c.g[S6][0] as u32).wrapping_add(0x42c)).lw(c);
                c.g[T6][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x324)).lw(c);
                c.g[A1][0] = c.g[V0][0];
                Addr((c.g[SP][0] as u32).wrapping_add(0x50)).sw(c, 0u64);
                c.g[S2][0] = c.g[V0][0];
                Addr((c.g[SP][0] as u32).wrapping_add(0x54)).sw(c, 0u64);
                c.lwc1(21, (c.g[GP][0] as u32).wrapping_sub(0x5664));
                c.ldl(2, (c.g[SP][0] as u32).wrapping_add(0x57));
                c.ldr(2, (c.g[SP][0] as u32).wrapping_add(0x50));
                c.sdl(2, (c.g[V1][0] as u32).wrapping_add(0x2f));
                c.sdr(2, (c.g[V1][0] as u32).wrapping_add(0x28));
                c.g[A0][0] = sx((c.g[T6][0] as u32).wrapping_add(0x48));
                if callee::HUD_GET_ELEM_COLOR_2.call(c, 0x001ee6e8).is_err() {
                    return;
                }
                c.g[AT][0] = 0x3f800000;
                c.mtc1(1, 20);
                c.c_lt_s(22, 21);
                let t = !c.fcc();
                c.g[V0][0] = 0x4d0000;
                if t {
                    pc = 0x001ee774;
                    continue;
                }
                pc = 0x001ee700;
                continue;
            }
            0x001ee700 => {
                c.cycles += 29;
                c.lwc1(1, (c.g[GP][0] as u32).wrapping_sub(0x5660));
                c.lwc1(0, (c.g[GP][0] as u32).wrapping_sub(0x565c));
                c.g[V1][0] = 0x500000;
                c.mul_s(1, 22, 1);
                c.lwc1(2, (c.g[GP][0] as u32).wrapping_sub(0x5658));
                c.g[T4][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x7898));
                c.ldl(9, (c.g[T4][0] as u32).wrapping_add(0x7));
                c.ldr(9, c.g[T4][0] as u32);
                c.ldl(10, (c.g[T4][0] as u32).wrapping_add(0xf));
                c.ldr(10, (c.g[T4][0] as u32).wrapping_add(0x8));
                c.sdl(9, (c.g[SP][0] as u32).wrapping_add(0x57));
                c.sdr(9, (c.g[SP][0] as u32).wrapping_add(0x50));
                c.sdl(10, (c.g[SP][0] as u32).wrapping_add(0x5f));
                c.sdr(10, (c.g[SP][0] as u32).wrapping_add(0x58));
                c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x4fb8));
                c.lwc1(3, (c.g[GP][0] as u32).wrapping_sub(0x5654));
                c.mul_s(0, 1, 0);
                c.mul_s(1, 1, 1);
                c.mul_s(0, 0, 2);
                c.sub_s(1, 20, 1);
                c.cvt_w_s(2, 0);
                c.mfc1(2, 2);
                c.g[V0][0] = c.g[V0][0] & 0x1ff;
                c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[V1][0] as u32));
                c.lwc1(0, c.g[V0][0] as u32);
                c.mul_s(0, 0, 3);
                c.mul_s(0, 0, 1);
                c.add_s(20, 0, 20);
                pc = 0x001ee774;
                continue;
            }
            0x001ee774 => {
                c.cycles += 27;
                c.swc1(20, (c.g[SP][0] as u32).wrapping_add(0x64));
                c.g[S1][0] = 0x7f;
                c.swc1(20, (c.g[SP][0] as u32).wrapping_add(0x60));
                c.g[A0][0] = Addr((c.g[S4][0] as u32).wrapping_add(0x14)).lw(c);
                if callee::FE_FORMAT_MONEY.call(c, 0x001ee788).is_err() {
                    return;
                }
                c.g[T1][0] = c.g[V0][0];
                c.g[A1][0] = Addr((c.g[S6][0] as u32).wrapping_add(0x42c)).lw(c);
                c.g[V1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x60));
                c.g[V0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x90));
                c.g[A2][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x324)).lw(c);
                c.g[A0][0] = c.g[S6][0];
                c.g[T2][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x334)).lw(c);
                c.g[A3][0] = 0x2;
                Addr(c.g[SP][0] as u32).sw(c, 0u64);
                c.g[T0][0] = 0x11;
                Addr((c.g[SP][0] as u32).wrapping_add(0x8)).sw(c, c.g[S2][0]);
                c.mov_s(12, 22);
                Addr((c.g[SP][0] as u32).wrapping_add(0x10)).sw(c, c.g[V0][0]);
                c.g[T3][0] = c.g[V1][0];
                Addr((c.g[SP][0] as u32).wrapping_add(0x18)).sw(c, c.g[S1][0]);
                c.g[S7][0] = c.g[V1][0];
                Addr((c.g[SP][0] as u32).wrapping_add(0x20)).sw(c, c.g[S1][0]);
                if callee::HUD_DRAW_TEXT_LERP.call(c, 0x001ee7d0).is_err() {
                    return;
                }
                c.lwc1(0, (c.g[GP][0] as u32).wrapping_sub(0x5650));
                c.c_lt_s(22, 0);
                let t = !c.fcc();

                if t {
                    pc = 0x001ee870;
                    continue;
                }
                pc = 0x001ee7e0;
                continue;
            }
            0x001ee7e0 => {
                c.cycles += 4;
                c.c_lt_s(21, 22);
                let t = !c.fcc();
                c.lwc1(1, (c.g[SP][0] as u32).wrapping_add(0x50));
                if t {
                    pc = 0x001ee810;
                    continue;
                }
                pc = 0x001ee7f0;
                continue;
            }
            0x001ee7f0 => {
                c.cycles += 8;
                c.sub_s(2, 22, 21);
                c.lwc1(3, (c.g[GP][0] as u32).wrapping_sub(0x564c));
                c.g[AT][0] = 0x3f800000;
                c.mtc1(1, 0);
                c.mul_s(2, 2, 3);
                c.sub_s(0, 0, 2);
                c.mul_s(1, 1, 0);
                c.swc1(1, (c.g[SP][0] as u32).wrapping_add(0x50));
                pc = 0x001ee810;
                continue;
            }
            0x001ee810 => {
                c.cycles += 24;
                c.lwc1(0, (c.g[SP][0] as u32).wrapping_add(0x9c));
                c.g[S0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x70));
                c.g[A2][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x35c)).lw(c);
                c.g[A1][0] = 0x470000;
                c.neg_s(0, 0);
                c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x1490));
                c.g[A0][0] = c.g[S0][0];
                Addr((c.g[SP][0] as u32).wrapping_add(0xa0)).sw(c, 0u64);
                c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0xa4));
                if callee::SPRINTF_2.call(c, 0x001ee838).is_err() {
                    return;
                }
                c.g[A1][0] = Addr((c.g[S6][0] as u32).wrapping_add(0x42c)).lw(c);
                c.g[V1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x90));
                c.g[A2][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x324)).lw(c);
                c.g[T0][0] = c.g[S0][0];
                c.g[T1][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x334)).lw(c);
                c.g[T2][0] = c.g[S7][0];
                Addr(c.g[SP][0] as u32).sw(c, c.g[S2][0]);
                c.g[A0][0] = c.g[S6][0];
                Addr((c.g[SP][0] as u32).wrapping_add(0x18)).sw(c, c.g[S1][0]);
                c.g[A3][0] = 0x2;
                Addr((c.g[SP][0] as u32).wrapping_add(0x8)).sw(c, c.g[V1][0]);
                c.g[T3][0] = sx((c.g[SP][0] as u32).wrapping_add(0xa0));
                Addr((c.g[SP][0] as u32).wrapping_add(0x10)).sw(c, c.g[S1][0]);
                if callee::HUD_DRAW_TEXT_ELEM.call(c, 0x001ee870).is_err() {
                    return;
                }
                pc = 0x001ee870;
                continue;
            }
            0x001ee870 => {
                c.cycles += 12;
                c.g[AT][0] = 0x40000000;
                c.mtc1(1, 0);
                c.g[V0][0] = Addr((c.g[S6][0] as u32).wrapping_add(0x42c)).lw(c);
                c.g[A0][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x354)).lw(c);
                c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0xa4));
                c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0xa0));
                c.ldl(5, (c.g[SP][0] as u32).wrapping_add(0xa7));
                c.ldr(5, (c.g[SP][0] as u32).wrapping_add(0xa0));
                c.sdl(5, (c.g[V0][0] as u32).wrapping_add(0x2f));
                c.sdr(5, (c.g[V0][0] as u32).wrapping_add(0x28));
                let t = true;
                c.g[S5][0] = sx((c.g[A0][0] as u32).wrapping_add(0x1));
                if t {
                    pc = 0x001efac0;
                    continue;
                }
                pc = 0x001ee8a0;
                continue;
            }
            0x001ee8a0 => {
                c.cycles += 6;
                c.g[T1][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x354)).lw(c);
                c.g[V0][0] = 0x4000000;
                c.g[T2][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x348)).lw(c);
                c.g[V0][0] = c.g[T2][0] & c.g[V0][0];
                let t = c.g[V0][0] == 0u64;
                c.g[S5][0] = sx((c.g[T1][0] as u32).wrapping_add(0x1));
                if t {
                    pc = 0x001efac0;
                    continue;
                }
                pc = 0x001ee8b8;
                continue;
            }
            0x001ee8b8 => {
                c.cycles += 21;
                c.g[V0][0] = 0x4d0000;
                c.g[AT][0] = 0x3f800000;
                c.mtc1(1, 2);
                c.g[T6][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x78d8));
                c.ldl(11, (c.g[T6][0] as u32).wrapping_add(0x7));
                c.ldr(11, c.g[T6][0] as u32);
                c.ldl(12, (c.g[T6][0] as u32).wrapping_add(0xf));
                c.ldr(12, (c.g[T6][0] as u32).wrapping_add(0x8));
                c.sdl(11, (c.g[SP][0] as u32).wrapping_add(0x57));
                c.sdr(11, (c.g[SP][0] as u32).wrapping_add(0x50));
                c.sdl(12, (c.g[SP][0] as u32).wrapping_add(0x5f));
                c.sdr(12, (c.g[SP][0] as u32).wrapping_add(0x58));
                Addr((c.g[SP][0] as u32).wrapping_add(0x364)).sw(c, 0u64);
                c.mov_s(20, 2);
                c.lwc1(1, (c.g[S4][0] as u32).wrapping_add(0x4));
                c.lwc1(0, (c.g[S4][0] as u32).wrapping_add(0x8));
                c.div_s(1, 0, 1);
                c.c_lt_s(1, 20);
                let t = !c.fcc();
                c.g[S2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x50));
                if t {
                    pc = 0x001ee958;
                    continue;
                }
                pc = 0x001ee90c;
                continue;
            }
            0x001ee90c => {
                c.cycles += 19;
                c.lwc1(0, (c.g[GP][0] as u32).wrapping_sub(0x5648));
                c.g[V1][0] = 0x500000;
                c.lwc1(2, (c.g[GP][0] as u32).wrapping_sub(0x5644));
                c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x4fb8));
                c.mul_s(0, 1, 0);
                Addr((c.g[SP][0] as u32).wrapping_add(0x364)).sw(c, c.g[S2][0]);
                c.mul_s(1, 1, 1);
                c.lwc1(3, (c.g[GP][0] as u32).wrapping_sub(0x5640));
                c.mul_s(0, 0, 2);
                c.sub_s(1, 20, 1);
                c.cvt_w_s(2, 0);
                c.mfc1(2, 2);
                c.g[V0][0] = c.g[V0][0] & 0x1ff;
                c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[V1][0] as u32));
                c.lwc1(0, c.g[V0][0] as u32);
                c.mul_s(0, 0, 3);
                c.mul_s(0, 0, 1);
                c.add_s(2, 0, 20);
                pc = 0x001ee958;
                continue;
            }
            0x001ee958 => {
                c.cycles += 11;
                c.lwc1(0, (c.g[GP][0] as u32).wrapping_sub(0xe4c));
                c.lwc1(1, (c.g[GP][0] as u32).wrapping_sub(0xe48));
                c.mul_s(0, 2, 0);
                c.g[V1][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x35c)).lw(c);
                c.mul_s(1, 2, 1);
                c.swc1(2, (c.g[SP][0] as u32).wrapping_add(0x60));
                c.g[V0][0] = ((c.g[V1][0] as i64) < 2i64) as u64;
                c.swc1(2, (c.g[SP][0] as u32).wrapping_add(0x64));
                c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0x70));
                let t = c.g[V0][0] != 0u64;
                c.swc1(1, (c.g[SP][0] as u32).wrapping_add(0x74));
                if t {
                    pc = 0x001eeba0;
                    continue;
                }
                pc = 0x001ee984;
                continue;
            }
            0x001ee984 => {
                c.cycles += 58;
                c.g[A1][0] = 0x4a0000;
                c.g[A0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x90));
                c.g[A2][0] = c.g[V1][0];
                c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x22b0));
                if callee::SPRINTF_2.call(c, 0x001ee998).is_err() {
                    return;
                }
                c.g[A0][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x334)).lw(c);
                c.g[T2][0] = 0x1;
                c.g[A2][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x324)).lw(c);
                c.g[S2][0] = sx((c.g[SP][0] as u32).wrapping_add(0xb0));
                c.g[T0][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x364)).lw(c);
                c.g[S1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x80));
                c.g[A1][0] = Addr((c.g[S6][0] as u32).wrapping_add(0x42c)).lw(c);
                c.g[T4][0] = c.g[A2][0];
                c.lwc1(1, (c.g[GP][0] as u32).wrapping_sub(0xe38));
                c.g[S3][0] = c.g[A0][0] | 0x2;
                c.lwc1(0, (c.g[GP][0] as u32).wrapping_sub(0xe3c));
                c.g[S0][0] = sx((c.g[T4][0] as u32).wrapping_add(0x1d4));
                Addr(c.g[SP][0] as u32).sw(c, c.g[T0][0]);
                c.g[T3][0] = c.g[S2][0];
                Addr((c.g[SP][0] as u32).wrapping_add(0x10)).sw(c, c.g[T2][0]);
                c.g[A3][0] = 0xd;
                c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0xb0));
                c.g[T0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x90));
                c.swc1(1, (c.g[SP][0] as u32).wrapping_add(0xb4));
                c.g[T1][0] = c.g[S3][0];
                Addr((c.g[SP][0] as u32).wrapping_add(0x8)).sw(c, c.g[S1][0]);
                c.g[T2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x70));
                Addr((c.g[SP][0] as u32).wrapping_add(0x18)).sw(c, 0u64);
                c.g[A0][0] = c.g[S6][0];
                if callee::HUD_DRAW_TEXT_ELEM.call(c, 0x001ee9fc).is_err() {
                    return;
                }
                c.lwc1(0, (c.g[SP][0] as u32).wrapping_add(0x8c));
                c.g[FP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x100));
                Addr((c.g[SP][0] as u32).wrapping_add(0x368)).sw(c, c.g[S1][0]);
                c.g[A0][0] = c.g[S0][0];
                c.g[S1][0] = sx((c.g[SP][0] as u32).wrapping_add(0xd0));
                c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0xf4));
                c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0xf0));
                c.g[A1][0] = c.g[S1][0];
                Addr((c.g[SP][0] as u32).wrapping_add(0x36c)).sw(c, c.g[S2][0]);
                c.swc1(20, (c.g[SP][0] as u32).wrapping_add(0x104));
                c.g[S2][0] = 0xffffffffffffffff;
                c.swc1(20, (c.g[SP][0] as u32).wrapping_add(0x100));
                if callee::HUD_GET_ELEM_POS_2.call(c, 0x001eea30).is_err() {
                    return;
                }
                c.g[V0][0] = sx((c.g[SP][0] as u32).wrapping_add(0xc0));
                c.g[A0][0] = c.g[S0][0];
                c.g[A1][0] = c.g[V0][0];
                c.g[S7][0] = c.g[V0][0];
                if callee::HUD_GET_ELEM_COLOR_2.call(c, 0x001eea44).is_err() {
                    return;
                }
                c.lwc1(0, (c.g[GP][0] as u32).wrapping_sub(0xe34));
                c.g[A2][0] = c.g[S1][0];
                c.lwc1(1, (c.g[SP][0] as u32).wrapping_add(0x88));
                c.lwc1(2, (c.g[SP][0] as u32).wrapping_add(0xb0));
                c.sub_s(0, 0, 1);
                c.g[T5][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x334)).lw(c);
                Addr((c.g[SP][0] as u32).wrapping_add(0xb4)).sw(c, 0u64);
                c.add_s(2, 2, 0);
                let t = c.g[T5][0] == 0u64;
                c.swc1(2, (c.g[SP][0] as u32).wrapping_add(0xb0));
                if t {
                    pc = 0x001eea80;
                    continue;
                }
                pc = 0x001eea6c;
                continue;
            }
            0x001eea6c => {
                c.cycles += 5;
                c.lwc1(1, (c.g[SP][0] as u32).wrapping_add(0xd0));
                c.g[AT][0] = 0x44200000;
                c.mtc1(1, 0);
                c.sub_s(0, 0, 1);
                c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0xd0));
                pc = 0x001eea80;
                continue;
            }
            0x001eea80 => {
                c.cycles += 46;
                c.lwc1(0, (c.g[SP][0] as u32).wrapping_add(0xd0));
                c.g[S4][0] = sx((c.g[SP][0] as u32).wrapping_add(0xe0));
                c.g[S5][0] = sx((c.g[SP][0] as u32).wrapping_add(0xf0));
                c.g[A1][0] = c.g[S4][0];
                c.add_s(0, 0, 2);
                c.g[A0][0] = c.g[S6][0];
                c.g[A3][0] = c.g[S5][0];
                c.g[T0][0] = c.g[FP][0];
                c.g[T1][0] = 0x1;
                c.g[T2][0] = 0u64;
                c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0xd0));
                c.g[T3][0] = 0u64;
                if callee::HUD_ALIGN_ELEM_POS_2.call(c, 0x001eeab4).is_err() {
                    return;
                }
                c.g[S0][0] = 0xfffffffffffffc1f;
                c.g[V0][0] = Addr((c.g[GP][0] as u32).wrapping_sub(0x854)).lw(c);
                c.g[A0][0] = c.g[S6][0];
                c.g[T6][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x324)).lw(c);
                c.g[A2][0] = c.g[S4][0];
                c.g[A1][0] = Addr((c.g[V0][0] as u32).wrapping_add(0xe84)).lw(c);
                c.g[A3][0] = c.g[S5][0];
                c.g[V1][0] = Addr((c.g[T6][0] as u32).wrapping_add(0x1f6)).lb(c);
                c.g[T0][0] = c.g[FP][0];
                c.g[V0][0] = Addr((c.g[A1][0] as u32).wrapping_add(0x8)).lw(c);
                c.g[T1][0] = c.g[S7][0];
                c.g[V1][0] = sx((c.g[V1][0] as u32) << 5);
                c.g[V1][0] = c.g[V1][0] & 0x3e0;
                c.g[V0][0] = c.g[V0][0] & c.g[S0][0];
                c.g[V0][0] = c.g[V0][0] | c.g[V1][0];
                Addr((c.g[A1][0] as u32).wrapping_add(0x8)).sw(c, c.g[V0][0]);
                c.g[A1][0] = Addr((c.g[S6][0] as u32).wrapping_add(0x4b8)).lw(c);
                if callee::HUD_DRAW_SPRITE_2.call(c, 0x001eeafc).is_err() {
                    return;
                }
                c.g[A0][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x324)).lw(c);
                c.g[A2][0] = 0x1;
                c.g[V0][0] = Addr((c.g[GP][0] as u32).wrapping_sub(0x854)).lw(c);
                c.g[V1][0] = Addr((c.g[A0][0] as u32).wrapping_add(0x1f6)).lb(c);
                c.g[A0][0] = Addr((c.g[V0][0] as u32).wrapping_add(0xe84)).lw(c);
                c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x1));
                c.g[V0][0] = Addr((c.g[A0][0] as u32).wrapping_add(0x8)).lw(c);
                c.g[V1][0] = sx((c.g[V1][0] as u32) << 5);
                c.g[V1][0] = c.g[V1][0] & 0x3e0;
                c.g[V0][0] = c.g[V0][0] & c.g[S0][0];
                c.g[V0][0] = c.g[V0][0] | c.g[V1][0];
                Addr((c.g[A0][0] as u32).wrapping_add(0x8)).sw(c, c.g[V0][0]);
                c.g[A1][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x360)).lw(c);
                let t = c.g[A1][0] == c.g[A2][0];
                c.g[V0][0] = ((c.g[A1][0] as i64) < 2i64) as u64;
                if t {
                    pc = 0x001eeb74;
                    continue;
                }
                pc = 0x001eeb38;
                continue;
            }
            0x001eeb38 => {
                c.cycles += 2;
                let t = c.g[V0][0] == 0u64;
                c.g[A3][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x360)).lw(c);
                if t {
                    pc = 0x001eeb50;
                    continue;
                }
                pc = 0x001eeb40;
                continue;
            }
            0x001eeb40 => {
                c.cycles += 2;
                let t = c.g[A1][0] == 0u64;
                c.g[A2][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x358)).lw(c);
                if t {
                    pc = 0x001eeb7c;
                    continue;
                }
                pc = 0x001eeb48;
                continue;
            }
            0x001eeb48 => {
                c.cycles += 2;
                let t = true;
                c.g[A1][0] = 0x4a0000;
                if t {
                    pc = 0x001eebc4;
                    continue;
                }
                pc = 0x001eeb50;
                continue;
            }
            0x001eeb50 => {
                c.cycles += 3;
                c.g[V0][0] = 0x2;
                let t = c.g[A3][0] == c.g[V0][0];
                c.g[V0][0] = 0x3;
                if t {
                    pc = 0x001eeb6c;
                    continue;
                }
                pc = 0x001eeb5c;
                continue;
            }
            0x001eeb5c => {
                c.cycles += 2;
                let t = c.g[A3][0] != c.g[V0][0];
                c.g[A2][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x358)).lw(c);
                if t {
                    pc = 0x001eebc0;
                    continue;
                }
                pc = 0x001eeb64;
                continue;
            }
            0x001eeb64 => {
                c.cycles += 2;
                let t = true;
                c.g[A1][0] = Addr((c.g[S6][0] as u32).wrapping_add(0x4bc)).lw(c);
                if t {
                    pc = 0x001eeb80;
                    continue;
                }
                pc = 0x001eeb6c;
                continue;
            }
            0x001eeb6c => {
                c.cycles += 2;
                let t = true;
                c.g[A1][0] = Addr((c.g[S6][0] as u32).wrapping_add(0x4c0)).lw(c);
                if t {
                    pc = 0x001eeb80;
                    continue;
                }
                pc = 0x001eeb74;
                continue;
            }
            0x001eeb74 => {
                c.cycles += 2;
                let t = true;
                c.g[A1][0] = Addr((c.g[S6][0] as u32).wrapping_add(0x4c4)).lw(c);
                if t {
                    pc = 0x001eeb80;
                    continue;
                }
                pc = 0x001eeb7c;
                continue;
            }
            0x001eeb7c => {
                c.cycles += 1;
                c.g[A1][0] = Addr((c.g[S6][0] as u32).wrapping_add(0x4c8)).lw(c);
                pc = 0x001eeb80;
                continue;
            }
            0x001eeb80 => {
                c.cycles += 8;
                c.g[A2][0] = c.g[S4][0];
                c.g[A3][0] = c.g[S5][0];
                c.g[T0][0] = c.g[FP][0];
                c.g[T1][0] = c.g[S7][0];
                c.g[A0][0] = c.g[S6][0];
                if callee::HUD_DRAW_SPRITE_2.call(c, 0x001eeb98).is_err() {
                    return;
                }
                let t = true;
                c.g[A2][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x358)).lw(c);
                if t {
                    pc = 0x001eebc0;
                    continue;
                }
                pc = 0x001eeba0;
                continue;
            }
            0x001eeba0 => {
                c.cycles += 8;
                c.g[T0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x80));
                c.g[T1][0] = sx((c.g[SP][0] as u32).wrapping_add(0xb0));
                c.g[T2][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x334)).lw(c);
                c.g[S2][0] = 0u64;
                Addr((c.g[SP][0] as u32).wrapping_add(0x368)).sw(c, c.g[T0][0]);
                Addr((c.g[SP][0] as u32).wrapping_add(0x36c)).sw(c, c.g[T1][0]);
                c.g[S3][0] = c.g[T2][0] | 0x2;
                c.g[A2][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x358)).lw(c);
                pc = 0x001eebc0;
                continue;
            }
            0x001eebc0 => {
                c.cycles += 1;
                c.g[A1][0] = 0x4a0000;
                pc = 0x001eebc4;
                continue;
            }
            0x001eebc4 => {
                c.cycles += 49;
                c.g[A0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x90));
                c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x22c0));
                if callee::SPRINTF_2.call(c, 0x001eebd0).is_err() {
                    return;
                }
                c.g[T3][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x354)).lw(c);
                c.g[S0][0] = sx((c.g[S3][0] as u32) << 24);
                c.g[T4][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x364)).lw(c);
                c.g[S1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x60));
                c.g[T5][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x368)).lw(c);
                c.g[S0][0] = sx(((c.g[S0][0] as u32) as i32 >> 24) as u32);
                c.g[A1][0] = Addr((c.g[S6][0] as u32).wrapping_add(0x42c)).lw(c);
                c.g[T6][0] = 0xffffffffffffffff;
                c.g[A2][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x324)).lw(c);
                c.g[S5][0] = sx((c.g[T3][0] as u32).wrapping_add(0x1));
                c.g[T0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x90));
                c.g[A0][0] = c.g[S6][0];
                Addr(c.g[SP][0] as u32).sw(c, c.g[T4][0]);
                c.g[A3][0] = 0xd;
                Addr((c.g[SP][0] as u32).wrapping_add(0x8)).sw(c, c.g[T5][0]);
                c.g[T1][0] = c.g[S0][0];
                Addr((c.g[SP][0] as u32).wrapping_add(0x10)).sw(c, c.g[S2][0]);
                c.g[T2][0] = c.g[S1][0];
                Addr((c.g[SP][0] as u32).wrapping_add(0x18)).sw(c, c.g[T6][0]);
                c.g[T3][0] = 0u64;
                if callee::HUD_DRAW_TEXT_ELEM.call(c, 0x001eec24).is_err() {
                    return;
                }
                c.lwc1(0, (c.g[SP][0] as u32).wrapping_add(0x8c));
                c.g[A0][0] = 0xffffffffffffffff;
                c.g[A1][0] = Addr((c.g[S6][0] as u32).wrapping_add(0x42c)).lw(c);
                c.g[T0][0] = 0x4a0000;
                c.neg_s(0, 0);
                c.g[V0][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x364)).lw(c);
                c.g[V1][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x368)).lw(c);
                c.g[T0][0] = sx((c.g[T0][0] as u32).wrapping_add(0x22c8));
                Addr((c.g[SP][0] as u32).wrapping_add(0x18)).sw(c, c.g[A0][0]);
                c.g[T1][0] = c.g[S0][0];
                c.g[T3][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x36c)).lw(c);
                c.g[T2][0] = c.g[S1][0];
                c.g[A2][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x324)).lw(c);
                c.g[A0][0] = c.g[S6][0];
                Addr(c.g[SP][0] as u32).sw(c, c.g[V0][0]);
                c.g[A3][0] = 0xd;
                Addr((c.g[SP][0] as u32).wrapping_add(0x8)).sw(c, c.g[V1][0]);
                Addr((c.g[SP][0] as u32).wrapping_add(0x10)).sw(c, c.g[S2][0]);
                c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0xb4));
                Addr((c.g[SP][0] as u32).wrapping_add(0xb0)).sw(c, 0u64);
                if callee::HUD_DRAW_TEXT_ELEM.call(c, 0x001eec78).is_err() {
                    return;
                }
                c.g[A1][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x35c)).lw(c);
                c.g[V0][0] = 0x1;
                let t = c.g[A1][0] != c.g[V0][0];
                c.g[A3][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x344)).lw(c);
                if t {
                    pc = 0x001efac4;
                    continue;
                }
                pc = 0x001eec88;
                continue;
            }
            0x001eec88 => {
                c.cycles += 34;
                c.lwc1(2, (c.g[GP][0] as u32).wrapping_sub(0x563c));
                c.g[S1][0] = sx((c.g[SP][0] as u32).wrapping_add(0xd0));
                c.lwc1(1, (c.g[SP][0] as u32).wrapping_add(0x8c));
                c.g[S4][0] = sx((c.g[SP][0] as u32).wrapping_add(0x100));
                c.g[A2][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x324)).lw(c);
                c.g[A1][0] = c.g[S1][0];
                c.mul_s(1, 1, 2);
                c.g[AT][0] = 0x3f800000;
                c.mtc1(1, 0);
                c.g[S0][0] = sx((c.g[A2][0] as u32).wrapping_add(0x1d4));
                c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0x104));
                c.g[A0][0] = c.g[S0][0];
                c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0x100));
                c.swc1(1, (c.g[SP][0] as u32).wrapping_add(0xf4));
                c.swc1(1, (c.g[SP][0] as u32).wrapping_add(0xf0));
                if callee::HUD_GET_ELEM_POS_2.call(c, 0x001eecc8).is_err() {
                    return;
                }
                c.g[V0][0] = sx((c.g[SP][0] as u32).wrapping_add(0xc0));
                c.g[A0][0] = c.g[S0][0];
                c.g[A1][0] = c.g[V0][0];
                c.g[S7][0] = c.g[V0][0];
                if callee::HUD_GET_ELEM_COLOR_2.call(c, 0x001eecdc).is_err() {
                    return;
                }
                c.lwc1(2, (c.g[SP][0] as u32).wrapping_add(0x88));
                c.g[A2][0] = c.g[S1][0];
                c.g[AT][0] = 0x3f000000;
                c.mtc1(1, 1);
                c.lwc1(0, (c.g[GP][0] as u32).wrapping_sub(0xe20));
                c.mul_s(2, 2, 1);
                c.lwc1(3, (c.g[SP][0] as u32).wrapping_add(0xb0));
                c.g[A3][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x334)).lw(c);
                Addr((c.g[SP][0] as u32).wrapping_add(0xb4)).sw(c, 0u64);
                c.sub_s(0, 0, 2);
                c.add_s(3, 3, 0);
                let t = c.g[A3][0] == 0u64;
                c.swc1(3, (c.g[SP][0] as u32).wrapping_add(0xb0));
                if t {
                    pc = 0x001eed24;
                    continue;
                }
                pc = 0x001eed10;
                continue;
            }
            0x001eed10 => {
                c.cycles += 5;
                c.lwc1(1, (c.g[SP][0] as u32).wrapping_add(0xd0));
                c.g[AT][0] = 0x44200000;
                c.mtc1(1, 0);
                c.sub_s(0, 0, 1);
                c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0xd0));
                pc = 0x001eed24;
                continue;
            }
            0x001eed24 => {
                c.cycles += 46;
                c.lwc1(0, (c.g[SP][0] as u32).wrapping_add(0xd0));
                c.g[S2][0] = sx((c.g[SP][0] as u32).wrapping_add(0xe0));
                c.g[S3][0] = sx((c.g[SP][0] as u32).wrapping_add(0xf0));
                c.g[A1][0] = c.g[S2][0];
                c.add_s(0, 0, 3);
                c.g[T0][0] = c.g[S4][0];
                c.g[T2][0] = 0u64;
                c.g[T3][0] = 0u64;
                c.g[A0][0] = c.g[S6][0];
                c.g[A3][0] = c.g[S3][0];
                c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0xd0));
                c.g[T1][0] = 0x1;
                if callee::HUD_ALIGN_ELEM_POS_2.call(c, 0x001eed58).is_err() {
                    return;
                }
                c.g[S0][0] = 0xfffffffffffffc1f;
                c.g[V0][0] = Addr((c.g[GP][0] as u32).wrapping_sub(0x854)).lw(c);
                c.g[A0][0] = c.g[S6][0];
                c.g[T0][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x324)).lw(c);
                c.g[T1][0] = c.g[S7][0];
                c.g[A1][0] = Addr((c.g[V0][0] as u32).wrapping_add(0xe84)).lw(c);
                c.g[A2][0] = c.g[S2][0];
                c.g[V1][0] = Addr((c.g[T0][0] as u32).wrapping_add(0x1f6)).lb(c);
                c.g[A3][0] = c.g[S3][0];
                c.g[V0][0] = Addr((c.g[A1][0] as u32).wrapping_add(0x8)).lw(c);
                c.g[T0][0] = c.g[S4][0];
                c.g[V1][0] = sx((c.g[V1][0] as u32) << 5);
                c.g[V1][0] = c.g[V1][0] & 0x3e0;
                c.g[V0][0] = c.g[V0][0] & c.g[S0][0];
                c.g[V0][0] = c.g[V0][0] | c.g[V1][0];
                Addr((c.g[A1][0] as u32).wrapping_add(0x8)).sw(c, c.g[V0][0]);
                c.g[A1][0] = Addr((c.g[S6][0] as u32).wrapping_add(0x4b8)).lw(c);
                if callee::HUD_DRAW_SPRITE_2.call(c, 0x001eeda0).is_err() {
                    return;
                }
                c.g[V0][0] = Addr((c.g[GP][0] as u32).wrapping_sub(0x854)).lw(c);
                c.g[T1][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x324)).lw(c);
                c.g[A0][0] = Addr((c.g[V0][0] as u32).wrapping_add(0xe84)).lw(c);
                c.g[V1][0] = Addr((c.g[T1][0] as u32).wrapping_add(0x1f6)).lb(c);
                c.g[V0][0] = Addr((c.g[A0][0] as u32).wrapping_add(0x8)).lw(c);
                c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x1));
                c.g[V1][0] = sx((c.g[V1][0] as u32) << 5);
                c.g[V0][0] = c.g[V0][0] & c.g[S0][0];
                c.g[V1][0] = c.g[V1][0] & 0x3e0;
                c.g[V0][0] = c.g[V0][0] | c.g[V1][0];
                Addr((c.g[A0][0] as u32).wrapping_add(0x8)).sw(c, c.g[V0][0]);
                c.g[T2][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x360)).lw(c);
                c.g[T3][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x35c)).lw(c);
                let t = c.g[T2][0] == c.g[T3][0];
                c.g[V0][0] = ((c.g[T2][0] as i64) < 2i64) as u64;
                if t {
                    pc = 0x001eee18;
                    continue;
                }
                pc = 0x001eeddc;
                continue;
            }
            0x001eeddc => {
                c.cycles += 2;
                let t = c.g[V0][0] == 0u64;
                c.g[T4][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x360)).lw(c);
                if t {
                    pc = 0x001eedf4;
                    continue;
                }
                pc = 0x001eede4;
                continue;
            }
            0x001eede4 => {
                c.cycles += 2;
                let t = c.g[T2][0] == 0u64;
                c.g[A3][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x344)).lw(c);
                if t {
                    pc = 0x001eee20;
                    continue;
                }
                pc = 0x001eedec;
                continue;
            }
            0x001eedec => {
                c.cycles += 2;
                let t = true;
                c.g[V0][0] = Addr((c.g[A3][0] as u32).wrapping_add(0x1b4)).lw(c);
                if t {
                    pc = 0x001efac8;
                    continue;
                }
                pc = 0x001eedf4;
                continue;
            }
            0x001eedf4 => {
                c.cycles += 3;
                c.g[V0][0] = 0x2;
                let t = c.g[T4][0] == c.g[V0][0];
                c.g[V0][0] = 0x3;
                if t {
                    pc = 0x001eee10;
                    continue;
                }
                pc = 0x001eee00;
                continue;
            }
            0x001eee00 => {
                c.cycles += 2;
                let t = c.g[T4][0] != c.g[V0][0];
                c.g[A3][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x344)).lw(c);
                if t {
                    pc = 0x001efac4;
                    continue;
                }
                pc = 0x001eee08;
                continue;
            }
            0x001eee08 => {
                c.cycles += 2;
                let t = true;
                c.g[A1][0] = Addr((c.g[S6][0] as u32).wrapping_add(0x4bc)).lw(c);
                if t {
                    pc = 0x001eee24;
                    continue;
                }
                pc = 0x001eee10;
                continue;
            }
            0x001eee10 => {
                c.cycles += 2;
                let t = true;
                c.g[A1][0] = Addr((c.g[S6][0] as u32).wrapping_add(0x4c0)).lw(c);
                if t {
                    pc = 0x001eee24;
                    continue;
                }
                pc = 0x001eee18;
                continue;
            }
            0x001eee18 => {
                c.cycles += 2;
                let t = true;
                c.g[A1][0] = Addr((c.g[S6][0] as u32).wrapping_add(0x4c4)).lw(c);
                if t {
                    pc = 0x001eee24;
                    continue;
                }
                pc = 0x001eee20;
                continue;
            }
            0x001eee20 => {
                c.cycles += 1;
                c.g[A1][0] = Addr((c.g[S6][0] as u32).wrapping_add(0x4c8)).lw(c);
                pc = 0x001eee24;
                continue;
            }
            0x001eee24 => {
                c.cycles += 8;
                c.g[A2][0] = c.g[S2][0];
                c.g[A3][0] = c.g[S3][0];
                c.g[T0][0] = c.g[S4][0];
                c.g[T1][0] = c.g[S7][0];
                c.g[A0][0] = c.g[S6][0];
                if callee::HUD_DRAW_SPRITE_2.call(c, 0x001eee3c).is_err() {
                    return;
                }
                let t = true;
                c.g[A3][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x344)).lw(c);
                if t {
                    pc = 0x001efac4;
                    continue;
                }
                pc = 0x001eee44;
                continue;
            }
            0x001eee44 => {
                c.cycles += 6;
                c.g[T5][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x354)).lw(c);
                c.g[V0][0] = 0x4000000;
                c.g[T6][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x348)).lw(c);
                c.g[V0][0] = c.g[T6][0] & c.g[V0][0];
                let t = c.g[V0][0] == 0u64;
                c.g[S5][0] = sx((c.g[T5][0] as u32).wrapping_add(0x1));
                if t {
                    pc = 0x001efac0;
                    continue;
                }
                pc = 0x001eee5c;
                continue;
            }
            0x001eee5c => {
                c.cycles += 20;
                c.g[V0][0] = 0x4d0000;
                c.g[AT][0] = 0x3f800000;
                c.mtc1(1, 20);
                c.g[A2][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x78b8));
                c.ldl(3, (c.g[A2][0] as u32).wrapping_add(0x7));
                c.ldr(3, c.g[A2][0] as u32);
                c.ldl(4, (c.g[A2][0] as u32).wrapping_add(0xf));
                c.ldr(4, (c.g[A2][0] as u32).wrapping_add(0x8));
                c.sdl(3, (c.g[SP][0] as u32).wrapping_add(0x57));
                c.sdr(3, (c.g[SP][0] as u32).wrapping_add(0x50));
                c.sdl(4, (c.g[SP][0] as u32).wrapping_add(0x5f));
                c.sdr(4, (c.g[SP][0] as u32).wrapping_add(0x58));
                c.g[S5][0] = 0u64;
                c.lwc1(1, (c.g[S4][0] as u32).wrapping_add(0x4));
                c.lwc1(0, (c.g[S4][0] as u32).wrapping_add(0x8));
                c.div_s(1, 0, 1);
                c.c_lt_s(1, 20);
                let t = !c.fcc();
                c.g[S2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x50));
                if t {
                    pc = 0x001eeef8;
                    continue;
                }
                pc = 0x001eeeac;
                continue;
            }
            0x001eeeac => {
                c.cycles += 19;
                c.lwc1(0, (c.g[GP][0] as u32).wrapping_sub(0x5638));
                c.g[V1][0] = 0x500000;
                c.lwc1(2, (c.g[GP][0] as u32).wrapping_sub(0x5634));
                c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x4fb8));
                c.mul_s(0, 1, 0);
                c.lwc1(3, (c.g[GP][0] as u32).wrapping_sub(0x5630));
                c.mul_s(1, 1, 1);
                c.g[S5][0] = c.g[S2][0];
                c.mul_s(0, 0, 2);
                c.sub_s(1, 20, 1);
                c.cvt_w_s(2, 0);
                c.mfc1(2, 2);
                c.g[V0][0] = c.g[V0][0] & 0x1ff;
                c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[V1][0] as u32));
                c.lwc1(0, c.g[V0][0] as u32);
                c.mul_s(0, 0, 3);
                c.mul_s(0, 0, 1);
                c.add_s(20, 0, 20);
                pc = 0x001eeef8;
                continue;
            }
            0x001eeef8 => {
                c.cycles += 62;
                c.g[V0][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x324)).lw(c);
                c.g[S0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x70));
                c.g[A2][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x358)).lw(c);
                c.g[A1][0] = 0x4a0000;
                c.swc1(20, (c.g[SP][0] as u32).wrapping_add(0x60));
                c.g[S3][0] = sx((c.g[V0][0] as u32).wrapping_add(0x21c));
                c.swc1(20, (c.g[SP][0] as u32).wrapping_add(0x64));
                c.g[A0][0] = c.g[S0][0];
                c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x22c0));
                if callee::SPRINTF_2.call(c, 0x001eef20).is_err() {
                    return;
                }
                c.g[V1][0] = 0x7f;
                c.g[A1][0] = Addr((c.g[S6][0] as u32).wrapping_add(0x42c)).lw(c);
                c.g[T1][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x334)).lw(c);
                c.g[T0][0] = c.g[S0][0];
                c.g[A2][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x324)).lw(c);
                c.g[T2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x60));
                Addr((c.g[SP][0] as u32).wrapping_add(0x18)).sw(c, c.g[V1][0]);
                c.g[A3][0] = 0xe;
                Addr((c.g[SP][0] as u32).wrapping_add(0x10)).sw(c, c.g[V1][0]);
                c.g[T3][0] = 0u64;
                Addr(c.g[SP][0] as u32).sw(c, c.g[S5][0]);
                c.g[A0][0] = c.g[S6][0];
                Addr((c.g[SP][0] as u32).wrapping_add(0x8)).sw(c, 0u64);
                if callee::HUD_DRAW_TEXT_ELEM.call(c, 0x001eef58).is_err() {
                    return;
                }
                c.g[S1][0] = sx((c.g[SP][0] as u32).wrapping_add(0xa0));
                c.g[S4][0] = Addr((c.g[S6][0] as u32).wrapping_add(0x4f0)).lw(c);
                c.g[A0][0] = c.g[S3][0];
                c.g[A1][0] = c.g[S1][0];
                if callee::HUD_GET_ELEM_POS_2.call(c, 0x001eef6c).is_err() {
                    return;
                }
                c.g[S0][0] = sx((c.g[SP][0] as u32).wrapping_add(0xb0));
                c.g[A2][0] = c.g[S4][0];
                c.g[A0][0] = c.g[S3][0];
                c.g[A1][0] = c.g[S0][0];
                if callee::HUD_GET_ELEM_SIZE_2.call(c, 0x001eef80).is_err() {
                    return;
                }
                c.g[A1][0] = sx((c.g[SP][0] as u32).wrapping_add(0xc0));
                c.g[A0][0] = c.g[S3][0];
                Addr((c.g[SP][0] as u32).wrapping_add(0x36c)).sw(c, c.g[S0][0]);
                if callee::HUD_GET_ELEM_SCALE.call(c, 0x001eef90).is_err() {
                    return;
                }
                c.lwc1(0, (c.g[SP][0] as u32).wrapping_add(0xc0));
                c.g[A2][0] = c.g[S1][0];
                c.lwc1(1, (c.g[SP][0] as u32).wrapping_add(0xc4));
                c.g[A0][0] = c.g[S6][0];
                c.mul_s(0, 0, 20);
                c.lwc1(3, (c.g[SP][0] as u32).wrapping_add(0xb0));
                c.mul_s(1, 1, 20);
                c.lwc1(2, (c.g[SP][0] as u32).wrapping_add(0xb4));
                c.g[V1][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x324)).lw(c);
                c.g[A1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x90));
                c.mul_s(3, 3, 0);
                c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0xc0));
                c.mul_s(2, 2, 1);
                c.swc1(1, (c.g[SP][0] as u32).wrapping_add(0xc4));
                c.g[T3][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x334)).lw(c);
                c.g[A3][0] = c.g[S0][0];
                c.swc1(3, (c.g[SP][0] as u32).wrapping_add(0xb0));
                c.g[T0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x30));
                c.swc1(2, (c.g[SP][0] as u32).wrapping_add(0xb4));
                c.g[T1][0] = Addr((c.g[V1][0] as u32).wrapping_add(0x23c)).lb(c);
                c.g[T2][0] = Addr((c.g[V1][0] as u32).wrapping_add(0x23d)).lb(c);
                if callee::HUD_ALIGN_ELEM_POS_2.call(c, 0x001eefe8).is_err() {
                    return;
                }
                let t = c.g[S5][0] == 0u64;
                c.g[A2][0] = sx((c.g[SP][0] as u32).wrapping_add(0xd0));
                if t {
                    pc = 0x001ef018;
                    continue;
                }
                pc = 0x001eeff0;
                continue;
            }
            0x001eeff0 => {
                c.cycles += 10;
                c.ldl(4, (c.g[S5][0] as u32).wrapping_add(0x7));
                c.ldr(4, c.g[S5][0] as u32);
                c.ldl(5, (c.g[S5][0] as u32).wrapping_add(0xf));
                c.ldr(5, (c.g[S5][0] as u32).wrapping_add(0x8));
                c.sdl(4, (c.g[SP][0] as u32).wrapping_add(0xd7));
                c.sdr(4, (c.g[SP][0] as u32).wrapping_add(0xd0));
                c.sdl(5, (c.g[SP][0] as u32).wrapping_add(0xdf));
                c.sdr(5, (c.g[SP][0] as u32).wrapping_add(0xd8));
                let t = true;
                c.g[V0][0] = Addr((c.g[GP][0] as u32).wrapping_sub(0x854)).lw(c);
                if t {
                    pc = 0x001ef030;
                    continue;
                }
                pc = 0x001ef018;
                continue;
            }
            0x001ef018 => {
                c.cycles += 6;
                c.g[S0][0] = sx((c.g[SP][0] as u32).wrapping_add(0xd0));
                c.g[A0][0] = c.g[S3][0];
                c.g[A1][0] = c.g[S0][0];
                if callee::HUD_GET_ELEM_COLOR_2.call(c, 0x001ef028).is_err() {
                    return;
                }
                c.g[A2][0] = c.g[S0][0];
                c.g[V0][0] = Addr((c.g[GP][0] as u32).wrapping_sub(0x854)).lw(c);
                pc = 0x001ef030;
                continue;
            }
            0x001ef030 => {
                c.cycles += 21;
                c.g[T0][0] = 0xfffffffffffffc1f;
                c.g[T1][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x324)).lw(c);
                c.g[A1][0] = c.g[S4][0];
                c.g[T2][0] = Addr((c.g[V0][0] as u32).wrapping_add(0xe84)).lw(c);
                c.g[A0][0] = c.g[S6][0];
                c.g[V1][0] = Addr((c.g[T1][0] as u32).wrapping_add(0x23e)).lb(c);
                c.g[V0][0] = Addr((c.g[T2][0] as u32).wrapping_add(0x8)).lw(c);
                c.g[T1][0] = c.g[A2][0];
                c.g[V1][0] = sx((c.g[V1][0] as u32) << 5);
                c.g[T3][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x354)).lw(c);
                c.g[V0][0] = c.g[V0][0] & c.g[T0][0];
                c.g[V1][0] = c.g[V1][0] & 0x3e0;
                c.g[A3][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x36c)).lw(c);
                c.g[V0][0] = c.g[V0][0] | c.g[V1][0];
                c.g[A2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x90));
                c.g[T0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x30));
                c.g[S5][0] = sx((c.g[T3][0] as u32).wrapping_add(0x1));
                Addr((c.g[T2][0] as u32).wrapping_add(0x8)).sw(c, c.g[V0][0]);
                if callee::HUD_DRAW_SPRITE_2.call(c, 0x001ef07c).is_err() {
                    return;
                }
                let t = true;
                c.g[A3][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x344)).lw(c);
                if t {
                    pc = 0x001efac4;
                    continue;
                }
                pc = 0x001ef084;
                continue;
            }
            0x001ef084 => {
                c.cycles += 6;
                c.g[T4][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x354)).lw(c);
                c.g[V0][0] = 0x4000000;
                c.g[T5][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x348)).lw(c);
                c.g[V0][0] = c.g[T5][0] & c.g[V0][0];
                let t = c.g[V0][0] == 0u64;
                c.g[S5][0] = sx((c.g[T4][0] as u32).wrapping_add(0x1));
                if t {
                    pc = 0x001efac0;
                    continue;
                }
                pc = 0x001ef09c;
                continue;
            }
            0x001ef09c => {
                c.cycles += 4;
                c.g[V1][0] = Addr(c.g[S4][0] as u32).lw(c);
                c.g[V0][0] = 0x27;
                let t = c.g[V1][0] != c.g[V0][0];
                c.g[A0][0] = 0x13;
                if t {
                    pc = 0x001ef0b4;
                    continue;
                }
                pc = 0x001ef0ac;
                continue;
            }
            0x001ef0ac => {
                c.cycles += 2;
                let t = true;
                c.g[A0][0] = 0xd;
                if t {
                    pc = 0x001ef0c0;
                    continue;
                }
                pc = 0x001ef0b4;
                continue;
            }
            0x001ef0b4 => {
                c.cycles += 3;
                c.g[V1][0] = c.g[V1][0] ^ 0x28;
                c.g[V0][0] = 0xe;
                if c.g[V1][0] == 0 {
                    c.g[A0][0] = c.g[V0][0];
                }
                pc = 0x001ef0c0;
                continue;
            }
            0x001ef0c0 => {
                c.cycles += 173;
                c.g[V1][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x324)).lw(c);
                c.g[S2][0] = 0x24;
                c.g[V0][0] = Addr((c.g[S6][0] as u32).wrapping_add(0x42c)).lw(c);
                c.g[S0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x50));
                c.lo[0] = c.g[V1][0];
                Addr((c.g[SP][0] as u32).wrapping_add(0x50)).sw(c, 0u64);
                Addr((c.g[SP][0] as u32).wrapping_add(0x54)).sw(c, 0u64);
                c.madd(0, 18, 4, 18);
                c.ldl(6, (c.g[SP][0] as u32).wrapping_add(0x57));
                c.ldr(6, (c.g[SP][0] as u32).wrapping_add(0x50));
                c.sdl(6, (c.g[V0][0] as u32).wrapping_add(0x2f));
                c.sdr(6, (c.g[V0][0] as u32).wrapping_add(0x28));
                c.g[A0][0] = c.g[V1][0];
                c.g[S3][0] = sx((c.g[A0][0] as u32).wrapping_add(0x2d0));
                c.g[A1][0] = c.g[S0][0];
                c.g[T2][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x354)).lw(c);
                c.mul_s(21, 22, 22);
                c.g[A0][0] = c.g[S2][0];
                c.g[S5][0] = sx((c.g[T2][0] as u32).wrapping_add(0x1));
                if callee::HUD_GET_ELEM_POS_2.call(c, 0x001ef110).is_err() {
                    return;
                }
                c.g[S1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x60));
                c.g[A0][0] = c.g[S3][0];
                c.g[A1][0] = c.g[S1][0];
                if callee::HUD_GET_ELEM_POS_2.call(c, 0x001ef120).is_err() {
                    return;
                }
                c.g[A0][0] = Addr((c.g[S6][0] as u32).wrapping_add(0x42c)).lw(c);
                c.g[A2][0] = 0u64;
                c.g[A1][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x358)).lw(c);
                c.g[A3][0] = 0u64;
                c.lwc1(12, (c.g[A0][0] as u32).wrapping_add(0x38));
                c.lwc1(13, (c.g[A0][0] as u32).wrapping_add(0x3c));
                if callee::FONT_MEASURE_TEXT.call(c, 0x001ef13c).is_err() {
                    return;
                }
                c.mov_s(20, 0);
                Addr((c.g[SP][0] as u32).wrapping_add(0x94)).sw(c, 0u64);
                c.swc1(20, (c.g[SP][0] as u32).wrapping_add(0x90));
                c.g[A1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x70));
                c.g[T3][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x334)).lw(c);
                c.g[T0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x30));
                c.g[T1][0] = Addr((c.g[S2][0] as u32).wrapping_add(0x20)).lb(c);
                c.g[A3][0] = sx((c.g[SP][0] as u32).wrapping_add(0x90));
                c.g[T2][0] = Addr((c.g[S2][0] as u32).wrapping_add(0x21)).lb(c);
                c.g[A2][0] = c.g[S0][0];
                c.g[A0][0] = c.g[S6][0];
                if callee::HUD_ALIGN_ELEM_POS_2.call(c, 0x001ef16c).is_err() {
                    return;
                }
                c.swc1(20, (c.g[SP][0] as u32).wrapping_add(0x90));
                c.g[A2][0] = c.g[S1][0];
                Addr((c.g[SP][0] as u32).wrapping_add(0x94)).sw(c, 0u64);
                c.g[A1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x80));
                c.g[T3][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x324)).lw(c);
                c.g[A3][0] = sx((c.g[SP][0] as u32).wrapping_add(0x90));
                c.g[T4][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x324)).lw(c);
                c.g[T0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x30));
                c.g[T1][0] = Addr((c.g[T3][0] as u32).wrapping_add(0x2f0)).lb(c);
                c.g[A0][0] = c.g[S6][0];
                c.g[T2][0] = Addr((c.g[T4][0] as u32).wrapping_add(0x2f1)).lb(c);
                c.g[T3][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x334)).lw(c);
                if callee::HUD_ALIGN_ELEM_POS_2.call(c, 0x001ef1a0).is_err() {
                    return;
                }
                c.lwc1(4, (c.g[SP][0] as u32).wrapping_add(0x70));
                c.g[A1][0] = sx((c.g[SP][0] as u32).wrapping_add(0xa0));
                c.lwc1(0, (c.g[SP][0] as u32).wrapping_add(0x80));
                c.g[A0][0] = c.g[S2][0];
                c.lwc1(3, (c.g[SP][0] as u32).wrapping_add(0x74));
                c.lwc1(1, (c.g[SP][0] as u32).wrapping_add(0x84));
                c.sub_s(0, 0, 4);
                c.sub_s(1, 1, 3);
                c.mul_s(2, 0, 21);
                c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0xb0));
                c.mul_s(21, 1, 21);
                c.swc1(1, (c.g[SP][0] as u32).wrapping_add(0xb4));
                c.add_s(4, 2, 4);
                c.swc1(2, (c.g[SP][0] as u32).wrapping_add(0xa0));
                c.add_s(3, 21, 3);
                c.swc1(21, (c.g[SP][0] as u32).wrapping_add(0xa4));
                c.swc1(4, (c.g[SP][0] as u32).wrapping_add(0x90));
                c.swc1(3, (c.g[SP][0] as u32).wrapping_add(0x94));
                if callee::HUD_GET_ELEM_COLOR_ROTATED
                    .call(c, 0x001ef1ec)
                    .is_err()
                {
                    return;
                }
                c.g[A1][0] = sx((c.g[SP][0] as u32).wrapping_add(0xb0));
                c.g[A0][0] = c.g[S3][0];
                if callee::HUD_GET_ELEM_COLOR_ROTATED
                    .call(c, 0x001ef1f8)
                    .is_err()
                {
                    return;
                }
                c.lqc2(3, (c.g[SP][0] as u32).wrapping_add(0xb0));
                c.lqc2(4, (c.g[SP][0] as u32).wrapping_add(0xa0));
                c.vu0().sub(0b1111, 5, 3, Src::Vec(4));
                c.sqc2(5, (c.g[SP][0] as u32).wrapping_add(0xf0));
                c.g[A1][0] = sx((c.g[SP][0] as u32).wrapping_add(0xd0));
                c.lq(2, (c.g[SP][0] as u32).wrapping_add(0xf0));
                c.g[A0][0] = c.g[S2][0];
                c.sq(2, (c.g[SP][0] as u32).wrapping_add(0xe0));
                c.mfc1(3, 22);
                c.lqc2(4, (c.g[SP][0] as u32).wrapping_add(0xe0));
                c.qmtc2(3, 3);
                c.vu0().mul(0b1111, 5, 4, Src::Bc(3, X));
                c.sqc2(5, (c.g[SP][0] as u32).wrapping_add(0xf0));
                c.lq(2, (c.g[SP][0] as u32).wrapping_add(0xf0));
                c.sq(2, (c.g[SP][0] as u32).wrapping_add(0xd0));
                c.lqc2(3, (c.g[SP][0] as u32).wrapping_add(0xd0));
                c.lqc2(4, (c.g[SP][0] as u32).wrapping_add(0xa0));
                c.vu0().add(0b1111, 5, 3, Src::Vec(4));
                c.sqc2(5, (c.g[SP][0] as u32).wrapping_add(0xf0));
                c.lq(2, (c.g[SP][0] as u32).wrapping_add(0xf0));
                c.g[V1][0] = Addr((c.g[S6][0] as u32).wrapping_add(0x42c)).lw(c);
                c.sq(2, (c.g[SP][0] as u32).wrapping_add(0xc0));
                c.lwc1(0, (c.g[SP][0] as u32).wrapping_add(0xcc));
                c.lwc1(1, (c.g[SP][0] as u32).wrapping_add(0xc0));
                c.lwc1(2, (c.g[SP][0] as u32).wrapping_add(0xc4));
                c.lwc1(3, (c.g[SP][0] as u32).wrapping_add(0xc8));
                c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0xd0));
                c.swc1(1, (c.g[SP][0] as u32).wrapping_add(0xd4));
                c.swc1(2, (c.g[SP][0] as u32).wrapping_add(0xd8));
                c.swc1(3, (c.g[SP][0] as u32).wrapping_add(0xdc));
                c.ldl(13, (c.g[SP][0] as u32).wrapping_add(0xd7));
                c.ldr(13, (c.g[SP][0] as u32).wrapping_add(0xd0));
                c.ldl(14, (c.g[SP][0] as u32).wrapping_add(0xdf));
                c.ldr(14, (c.g[SP][0] as u32).wrapping_add(0xd8));
                c.sdl(13, (c.g[V1][0] as u32).wrapping_add(0x47));
                c.sdr(13, (c.g[V1][0] as u32).wrapping_add(0x40));
                c.sdl(14, (c.g[V1][0] as u32).wrapping_add(0x4f));
                c.sdr(14, (c.g[V1][0] as u32).wrapping_add(0x48));
                if callee::HUD_GET_ELEM_SCALE.call(c, 0x001ef298).is_err() {
                    return;
                }
                c.g[A1][0] = sx((c.g[SP][0] as u32).wrapping_add(0xe0));
                c.g[A0][0] = c.g[S3][0];
                if callee::HUD_GET_ELEM_SCALE.call(c, 0x001ef2a4).is_err() {
                    return;
                }
                c.lwc1(4, (c.g[SP][0] as u32).wrapping_add(0xd0));
                c.g[A3][0] = 0xfffffffffffffc1f;
                c.lwc1(5, (c.g[SP][0] as u32).wrapping_add(0xd4));
                c.mov_s(12, 22);
                c.lwc1(0, (c.g[SP][0] as u32).wrapping_add(0xe0));
                c.g[A0][0] = c.g[S6][0];
                c.lwc1(1, (c.g[SP][0] as u32).wrapping_add(0xe4));
                c.sub_s(0, 0, 4);
                c.g[V1][0] = Addr((c.g[S6][0] as u32).wrapping_add(0x42c)).lw(c);
                c.sub_s(1, 1, 5);
                c.g[A1][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x358)).lw(c);
                c.mul_s(2, 0, 22);
                c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0x110));
                c.mul_s(3, 1, 22);
                c.swc1(1, (c.g[SP][0] as u32).wrapping_add(0x114));
                c.add_s(4, 2, 4);
                c.swc1(2, (c.g[SP][0] as u32).wrapping_add(0x100));
                c.add_s(5, 3, 5);
                c.swc1(3, (c.g[SP][0] as u32).wrapping_add(0x104));
                c.swc1(4, (c.g[SP][0] as u32).wrapping_add(0xf0));
                c.swc1(5, (c.g[SP][0] as u32).wrapping_add(0xf4));
                c.lwc1(0, (c.g[V1][0] as u32).wrapping_add(0x30));
                c.lwc1(2, (c.g[V1][0] as u32).wrapping_add(0x34));
                c.mul_s(0, 0, 4);
                c.swc1(0, (c.g[V1][0] as u32).wrapping_add(0x38));
                c.lwc1(1, (c.g[SP][0] as u32).wrapping_add(0xf4));
                c.mul_s(2, 2, 1);
                c.swc1(2, (c.g[V1][0] as u32).wrapping_add(0x3c));
                c.g[V0][0] = Addr((c.g[GP][0] as u32).wrapping_sub(0x854)).lw(c);
                c.g[V1][0] = Addr((c.g[S2][0] as u32).wrapping_add(0x22)).lb(c);
                c.g[A2][0] = Addr((c.g[V0][0] as u32).wrapping_add(0xe84)).lw(c);
                c.g[V1][0] = sx((c.g[V1][0] as u32) << 5);
                c.g[V0][0] = Addr((c.g[A2][0] as u32).wrapping_add(0x8)).lw(c);
                c.g[V1][0] = c.g[V1][0] & 0x3e0;
                c.g[V0][0] = c.g[V0][0] & c.g[A3][0];
                c.g[V0][0] = c.g[V0][0] | c.g[V1][0];
                Addr((c.g[A2][0] as u32).wrapping_add(0x8)).sw(c, c.g[V0][0]);
                c.g[A2][0] = Addr((c.g[S6][0] as u32).wrapping_add(0x42c)).lw(c);
                c.lwc1(13, (c.g[SP][0] as u32).wrapping_add(0x90));
                c.lwc1(14, (c.g[SP][0] as u32).wrapping_add(0x94));
                if callee::HUD_DRAW_WOBBLE_TEXT.call(c, 0x001ef348).is_err() {
                    return;
                }
                c.g[AT][0] = 0x40000000;
                c.mtc1(1, 0);
                c.g[V0][0] = Addr((c.g[S6][0] as u32).wrapping_add(0x42c)).lw(c);
                c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0x104));
                c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0x100));
                c.ldl(7, (c.g[SP][0] as u32).wrapping_add(0x107));
                c.ldr(7, (c.g[SP][0] as u32).wrapping_add(0x100));
                c.sdl(7, (c.g[V0][0] as u32).wrapping_add(0x2f));
                c.sdr(7, (c.g[V0][0] as u32).wrapping_add(0x28));
                let t = true;
                c.g[A3][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x344)).lw(c);
                if t {
                    pc = 0x001efac4;
                    continue;
                }
                pc = 0x001ef374;
                continue;
            }
            0x001ef374 => {
                c.cycles += 6;
                c.g[T3][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x354)).lw(c);
                c.g[V0][0] = 0x4000000;
                c.g[T4][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x348)).lw(c);
                c.g[V0][0] = c.g[T4][0] & c.g[V0][0];
                let t = c.g[V0][0] == 0u64;
                c.g[S5][0] = sx((c.g[T3][0] as u32).wrapping_add(0x1));
                if t {
                    pc = 0x001efac0;
                    continue;
                }
                pc = 0x001ef38c;
                continue;
            }
            0x001ef38c => {
                c.cycles += 11;
                c.g[AT][0] = 0x3f800000;
                c.mtc1(1, 20);
                c.g[T5][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x338)).lw(c);
                c.swc1(20, (c.g[SP][0] as u32).wrapping_add(0x50));
                c.swc1(20, (c.g[SP][0] as u32).wrapping_add(0x54));
                c.mtc1(0, 0);
                c.lwc1(1, (c.g[T5][0] as u32).wrapping_add(0x70));
                c.c_le_s(0, 1);
                let t = !c.fcc();
                c.g[S2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x50));
                if t {
                    pc = 0x001ef408;
                    continue;
                }
                pc = 0x001ef3b8;
                continue;
            }
            0x001ef3b8 => {
                c.cycles += 20;
                c.lwc1(0, (c.g[GP][0] as u32).wrapping_sub(0x562c));
                c.g[V1][0] = 0x500000;
                c.lwc1(2, (c.g[GP][0] as u32).wrapping_sub(0x5628));
                c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x4fb8));
                c.mul_s(0, 1, 0);
                c.lwc1(3, (c.g[GP][0] as u32).wrapping_sub(0x5624));
                c.mul_s(1, 1, 1);
                c.mul_s(0, 0, 2);
                c.sub_s(1, 20, 1);
                c.cvt_w_s(2, 0);
                c.mfc1(2, 2);
                c.g[V0][0] = c.g[V0][0] & 0x1ff;
                c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[V1][0] as u32));
                c.lwc1(0, c.g[V0][0] as u32);
                c.mul_s(0, 0, 3);
                c.mul_s(0, 0, 1);
                c.add_s(0, 0, 20);
                c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0x54));
                c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0x50));
                pc = 0x001ef408;
                continue;
            }
            0x001ef408 => {
                c.cycles += 24;
                c.g[A1][0] = Addr((c.g[S6][0] as u32).wrapping_add(0x42c)).lw(c);
                c.g[V0][0] = 0x7f;
                c.g[T0][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x358)).lw(c);
                c.g[A0][0] = c.g[S6][0];
                c.g[A2][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x324)).lw(c);
                c.g[A3][0] = 0x12;
                c.g[T1][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x334)).lw(c);
                c.g[T2][0] = 0u64;
                Addr((c.g[SP][0] as u32).wrapping_add(0x18)).sw(c, c.g[V0][0]);
                c.g[T3][0] = 0u64;
                Addr(c.g[SP][0] as u32).sw(c, 0u64);
                Addr((c.g[SP][0] as u32).wrapping_add(0x8)).sw(c, 0u64);
                Addr((c.g[SP][0] as u32).wrapping_add(0x10)).sw(c, c.g[V0][0]);
                if callee::HUD_DRAW_TEXT_ELEM.call(c, 0x001ef440).is_err() {
                    return;
                }
                c.g[A2][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x35c)).lw(c);
                c.g[T1][0] = c.g[S2][0];
                c.g[A1][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x324)).lw(c);
                c.mov_s(12, 20);
                c.g[A3][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x334)).lw(c);
                c.g[A0][0] = c.g[S6][0];
                c.g[T0][0] = 0u64;
                if callee::HUD_DRAW_PIP_METER.call(c, 0x001ef460).is_err() {
                    return;
                }
                let t = true;
                c.g[A3][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x344)).lw(c);
                if t {
                    pc = 0x001efac4;
                    continue;
                }
                pc = 0x001ef468;
                continue;
            }
            0x001ef468 => {
                c.cycles += 6;
                c.g[V1][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x354)).lw(c);
                c.g[V0][0] = 0x4000000;
                c.g[A0][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x348)).lw(c);
                c.g[V0][0] = c.g[A0][0] & c.g[V0][0];
                let t = c.g[V0][0] == 0u64;
                c.g[S5][0] = sx((c.g[V1][0] as u32).wrapping_add(0x1));
                if t {
                    pc = 0x001efac0;
                    continue;
                }
                pc = 0x001ef480;
                continue;
            }
            0x001ef480 => {
                c.cycles += 13;
                c.g[V0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x50));
                c.g[A1][0] = 0x4a0000;
                c.g[A2][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x358)).lw(c);
                c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x22d8));
                c.g[A0][0] = c.g[V0][0];
                c.g[S2][0] = c.g[V0][0];
                if callee::SPRINTF_2.call(c, 0x001ef49c).is_err() {
                    return;
                }
                c.g[AT][0] = 0x3f800000;
                c.mtc1(1, 12);
                c.c_lt_s(22, 12);
                let t = !c.fcc();
                c.g[A0][0] = 0x4d0000;
                if t {
                    pc = 0x001ef56c;
                    continue;
                }
                pc = 0x001ef4b4;
                continue;
            }
            0x001ef4b4 => {
                c.cycles += 46;
                c.lwc1(0, (c.g[GP][0] as u32).wrapping_sub(0x5620));
                c.lwc1(1, (c.g[GP][0] as u32).wrapping_sub(0x561c));
                c.g[V0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x60));
                c.mul_s(0, 22, 0);
                c.g[A1][0] = Addr((c.g[S6][0] as u32).wrapping_add(0x42c)).lw(c);
                c.g[T1][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x79f8));
                c.ldl(6, (c.g[T1][0] as u32).wrapping_add(0x7));
                c.ldr(6, c.g[T1][0] as u32);
                c.ldl(7, (c.g[T1][0] as u32).wrapping_add(0xf));
                c.ldr(7, (c.g[T1][0] as u32).wrapping_add(0x8));
                c.sdl(6, (c.g[SP][0] as u32).wrapping_add(0x67));
                c.sdr(6, (c.g[SP][0] as u32).wrapping_add(0x60));
                c.sdl(7, (c.g[SP][0] as u32).wrapping_add(0x6f));
                c.sdr(7, (c.g[SP][0] as u32).wrapping_add(0x68));
                c.g[V1][0] = 0x7f;
                Addr(c.g[SP][0] as u32).sw(c, c.g[V0][0]);
                c.g[T2][0] = 0x500000;
                c.mul_s(0, 0, 1);
                c.g[T2][0] = sx((c.g[T2][0] as u32).wrapping_add(0x4fb8));
                Addr((c.g[SP][0] as u32).wrapping_add(0x18)).sw(c, c.g[V1][0]);
                c.mul_s(2, 22, 22);
                Addr((c.g[SP][0] as u32).wrapping_add(0x8)).sw(c, 0u64);
                c.g[T0][0] = c.g[S2][0];
                c.cvt_w_s(1, 0);
                c.mfc1(2, 1);
                Addr((c.g[SP][0] as u32).wrapping_add(0x10)).sw(c, c.g[V1][0]);
                c.lwc1(3, (c.g[GP][0] as u32).wrapping_sub(0x5618));
                c.sub_s(2, 12, 2);
                c.g[A2][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x324)).lw(c);
                c.g[A0][0] = c.g[S6][0];
                c.g[V0][0] = c.g[V0][0] & 0x1ff;
                c.g[T1][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x334)).lw(c);
                c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
                c.g[A3][0] = 0x1c;
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[T2][0] as u32));
                c.g[T3][0] = 0u64;
                c.lwc1(0, c.g[V0][0] as u32);
                c.g[T2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x70));
                c.mul_s(0, 0, 3);
                c.mul_s(0, 0, 2);
                c.add_s(0, 0, 12);
                c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0x74));
                c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0x70));
                if callee::HUD_DRAW_TEXT_ELEM.call(c, 0x001ef564).is_err() {
                    return;
                }
                let t = true;
                c.g[A3][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x344)).lw(c);
                if t {
                    pc = 0x001efac4;
                    continue;
                }
                pc = 0x001ef56c;
                continue;
            }
            0x001ef56c => {
                c.cycles += 12;
                c.g[A1][0] = Addr((c.g[S6][0] as u32).wrapping_add(0x42c)).lw(c);
                c.g[V0][0] = 0x7f;
                c.g[A2][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x324)).lw(c);
                c.g[T0][0] = c.g[S2][0];
                c.g[T1][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x334)).lw(c);
                c.g[A0][0] = c.g[S6][0];
                Addr((c.g[SP][0] as u32).wrapping_add(0x18)).sw(c, c.g[V0][0]);
                c.g[A3][0] = 0x1c;
                Addr(c.g[SP][0] as u32).sw(c, 0u64);
                c.g[T2][0] = 0u64;
                Addr((c.g[SP][0] as u32).wrapping_add(0x8)).sw(c, 0u64);
                c.g[T3][0] = 0u64;
                pc = 0x001ef59c;
                continue;
            }
            0x001ef59c => {
                c.cycles += 4;
                Addr((c.g[SP][0] as u32).wrapping_add(0x10)).sw(c, c.g[V0][0]);
                if callee::HUD_DRAW_TEXT_ELEM.call(c, 0x001ef5a4).is_err() {
                    return;
                }
                let t = true;
                c.g[A3][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x344)).lw(c);
                if t {
                    pc = 0x001efac4;
                    continue;
                }
                pc = 0x001ef5ac;
                continue;
            }
            0x001ef5ac => {
                c.cycles += 6;
                c.g[V0][0] = 0x4a0000;
                c.g[V1][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x354)).lw(c);
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x22e0));
                c.g[S5][0] = sx((c.g[V1][0] as u32).wrapping_add(0x1));
                let t = true;
                Addr((c.g[SP][0] as u32).wrapping_add(0x350)).sw(c, c.g[V0][0]);
                if t {
                    pc = 0x001efac0;
                    continue;
                }
                pc = 0x001ef5c4;
                continue;
            }
            0x001ef5c4 => {
                c.cycles += 6;
                c.g[V0][0] = 0x470000;
                c.g[A0][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x354)).lw(c);
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x1480));
                c.g[S5][0] = sx((c.g[A0][0] as u32).wrapping_add(0x1));
                let t = true;
                Addr((c.g[SP][0] as u32).wrapping_add(0x350)).sw(c, c.g[V0][0]);
                if t {
                    pc = 0x001efac0;
                    continue;
                }
                pc = 0x001ef5dc;
                continue;
            }
            0x001ef5dc => {
                c.cycles += 6;
                c.g[V0][0] = 0x470000;
                c.g[A1][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x354)).lw(c);
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x1470));
                c.g[S5][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1));
                let t = true;
                Addr((c.g[SP][0] as u32).wrapping_add(0x350)).sw(c, c.g[V0][0]);
                if t {
                    pc = 0x001efac0;
                    continue;
                }
                pc = 0x001ef5f4;
                continue;
            }
            0x001ef5f4 => {
                c.cycles += 6;
                c.g[V0][0] = 0x470000;
                c.g[A2][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x354)).lw(c);
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x1460));
                c.g[S5][0] = sx((c.g[A2][0] as u32).wrapping_add(0x1));
                let t = true;
                Addr((c.g[SP][0] as u32).wrapping_add(0x350)).sw(c, c.g[V0][0]);
                if t {
                    pc = 0x001efac0;
                    continue;
                }
                pc = 0x001ef60c;
                continue;
            }
            0x001ef60c => {
                c.cycles += 6;
                c.g[V0][0] = 0x470000;
                c.g[A3][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x354)).lw(c);
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x1450));
                c.g[S5][0] = sx((c.g[A3][0] as u32).wrapping_add(0x1));
                let t = true;
                Addr((c.g[SP][0] as u32).wrapping_add(0x350)).sw(c, c.g[V0][0]);
                if t {
                    pc = 0x001efac0;
                    continue;
                }
                pc = 0x001ef624;
                continue;
            }
            0x001ef624 => {
                c.cycles += 7;
                c.g[T0][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x348)).lw(c);
                c.g[V0][0] = 0x100000;
                c.g[T1][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x354)).lw(c);
                c.mov_s(29, 22);
                c.g[V0][0] = c.g[T0][0] & c.g[V0][0];
                let t = c.g[V0][0] == 0u64;
                c.g[S5][0] = sx((c.g[T1][0] as u32).wrapping_add(0x1));
                if t {
                    pc = 0x001efac0;
                    continue;
                }
                pc = 0x001ef640;
                continue;
            }
            0x001ef640 => {
                c.cycles += 5;
                c.g[T2][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x338)).lw(c);
                c.g[V0][0] = 0x3;
                c.g[V1][0] = Addr((c.g[T2][0] as u32).wrapping_add(0x88)).lw(c);
                let t = c.g[V1][0] != c.g[V0][0];
                c.g[A3][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x344)).lw(c);
                if t {
                    pc = 0x001efac4;
                    continue;
                }
                pc = 0x001ef654;
                continue;
            }
            0x001ef654 => {
                c.cycles += 20;
                c.g[A0][0] = Addr((c.g[S4][0] as u32).wrapping_add(0x14)).lw(c);
                c.g[S0][0] = 0x470000;
                c.g[S1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x50));
                c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_sub(0x1440));
                if callee::FE_FORMAT_MONEY.call(c, 0x001ef668).is_err() {
                    return;
                }
                c.g[A1][0] = c.g[S0][0];
                c.g[A2][0] = c.g[V0][0];
                c.g[A0][0] = c.g[S1][0];
                if callee::SPRINTF_2.call(c, 0x001ef678).is_err() {
                    return;
                }
                c.g[A1][0] = Addr((c.g[S6][0] as u32).wrapping_add(0x42c)).lw(c);
                c.g[V1][0] = 0x7f;
                c.g[A2][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x324)).lw(c);
                c.g[T0][0] = c.g[S1][0];
                c.g[T1][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x334)).lw(c);
                c.g[A0][0] = c.g[S6][0];
                Addr((c.g[SP][0] as u32).wrapping_add(0x18)).sw(c, c.g[V1][0]);
                c.g[A3][0] = 0x1;
                Addr(c.g[SP][0] as u32).sw(c, 0u64);
                let t = true;
                c.g[T2][0] = 0u64;
                if t {
                    pc = 0x001ef90c;
                    continue;
                }
                pc = 0x001ef6a4;
                continue;
            }
            0x001ef6a4 => {
                c.cycles += 6;
                c.g[T3][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x354)).lw(c);
                c.g[V0][0] = 0x200000;
                c.g[T4][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x348)).lw(c);
                c.g[V0][0] = c.g[T4][0] & c.g[V0][0];
                let t = c.g[V0][0] == 0u64;
                c.g[S5][0] = sx((c.g[T3][0] as u32).wrapping_add(0x1));
                if t {
                    pc = 0x001efac0;
                    continue;
                }
                pc = 0x001ef6bc;
                continue;
            }
            0x001ef6bc => {
                c.cycles += 7;
                c.g[T5][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x338)).lw(c);
                c.mtc1(0, 1);
                c.lwc1(0, (c.g[T5][0] as u32).wrapping_add(0x68));
                c.c_lt_s(0, 1);
                let t = c.fcc();
                c.g[A3][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x344)).lw(c);
                if t {
                    pc = 0x001efac4;
                    continue;
                }
                pc = 0x001ef6d8;
                continue;
            }
            0x001ef6d8 => {
                c.cycles += 27;
                c.g[V1][0] = Addr((c.g[S6][0] as u32).wrapping_add(0x42c)).lw(c);
                c.g[T6][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x33c)).lw(c);
                c.swc1(1, (c.g[SP][0] as u32).wrapping_add(0x50));
                c.swc1(1, (c.g[SP][0] as u32).wrapping_add(0x54));
                c.g[V0][0] = sx((c.g[T6][0] as u32) << 24);
                c.g[A0][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x35c)).lw(c);
                c.g[T0][0] = sx(((c.g[V0][0] as u32) as i32 >> 24) as u32);
                c.ldl(5, (c.g[SP][0] as u32).wrapping_add(0x57));
                c.ldr(5, (c.g[SP][0] as u32).wrapping_add(0x50));
                c.sdl(5, (c.g[V1][0] as u32).wrapping_add(0x2f));
                c.sdr(5, (c.g[V1][0] as u32).wrapping_add(0x28));
                c.ldl(10, (c.g[SP][0] as u32).wrapping_add(0x37));
                c.ldr(10, (c.g[SP][0] as u32).wrapping_add(0x30));
                c.sdl(10, (c.g[SP][0] as u32).wrapping_add(0x57));
                c.sdr(10, (c.g[SP][0] as u32).wrapping_add(0x50));
                c.g[S1][0] = sx((c.g[T6][0] as u32).wrapping_add(c.g[A0][0] as u32));
                c.g[AT][0] = 0x3f000000;
                c.mtc1(1, 2);
                c.g[V0][0] = ((c.g[T0][0] as i64) < (c.g[S1][0] as i64)) as u64;
                c.g[T6][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x338)).lw(c);
                c.lwc1(1, (c.g[SP][0] as u32).wrapping_add(0x50));
                c.lwc1(0, (c.g[T6][0] as u32).wrapping_add(0x68));
                c.sub_s(0, 0, 2);
                c.add_s(0, 0, 0);
                c.mul_s(1, 1, 0);
                let t = c.g[V0][0] == 0u64;
                c.swc1(1, (c.g[SP][0] as u32).wrapping_add(0x50));
                if t {
                    pc = 0x001ef7a0;
                    continue;
                }
                pc = 0x001ef744;
                continue;
            }
            0x001ef744 => {
                c.cycles += 5;
                c.g[V1][0] = sx((c.g[T0][0] as u32) << 24);
                c.g[V0][0] = 0x1000000;
                c.g[S0][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                c.g[S2][0] = 0x1000000;
                pc = 0x001ef758;
                continue;
            }
            0x001ef758 => {
                c.cycles += 18;
                Addr(c.g[SP][0] as u32).sw(c, 0u64);
                c.g[A0][0] = c.g[S6][0];
                c.g[A1][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x324)).lw(c);
                c.g[T1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x60));
                c.g[A2][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x338)).lw(c);
                c.g[T2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x50));
                c.g[A3][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x334)).lw(c);
                c.ldl(2, (c.g[SP][0] as u32).wrapping_add(0x37));
                c.ldr(2, (c.g[SP][0] as u32).wrapping_add(0x30));
                c.sdl(2, (c.g[SP][0] as u32).wrapping_add(0x67));
                c.sdr(2, (c.g[SP][0] as u32).wrapping_add(0x60));
                c.g[T3][0] = 0x1;
                if callee::HUD_DRAW_POSITION_PANEL.call(c, 0x001ef78c).is_err() {
                    return;
                }
                c.g[V0][0] = c.g[S0][0];
                c.g[T0][0] = sx(((c.g[V0][0] as u32) as i32 >> 24) as u32);
                c.g[V0][0] = ((c.g[T0][0] as i64) < (c.g[S1][0] as i64)) as u64;
                let t = c.g[V0][0] != 0u64;
                c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[S2][0] as u32));
                if t {
                    if back_edge_unwinds(c, 0x001ef758) {
                        return;
                    }
                    pc = 0x001ef758;
                    continue;
                }
                pc = 0x001ef7a0;
                continue;
            }
            0x001ef7a0 => {
                c.cycles += 7;
                Addr((c.g[SP][0] as u32).wrapping_add(0x33c)).sw(c, c.g[S1][0]);
                c.g[AT][0] = 0x40000000;
                c.mtc1(1, 0);
                c.g[V0][0] = Addr((c.g[S6][0] as u32).wrapping_add(0x42c)).lw(c);
                c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0x64));
                c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0x60));
                c.ldl(14, (c.g[SP][0] as u32).wrapping_add(0x67));
                pc = 0x001ef7bc;
                continue;
            }
            0x001ef7bc => {
                c.cycles += 5;
                c.ldr(14, (c.g[SP][0] as u32).wrapping_add(0x60));
                c.sdl(14, (c.g[V0][0] as u32).wrapping_add(0x2f));
                c.sdr(14, (c.g[V0][0] as u32).wrapping_add(0x28));
                let t = true;
                c.g[A3][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x344)).lw(c);
                if t {
                    pc = 0x001efac4;
                    continue;
                }
                pc = 0x001ef7d0;
                continue;
            }
            0x001ef7d0 => {
                c.cycles += 23;
                c.g[A1][0] = Addr((c.g[S6][0] as u32).wrapping_add(0x428)).lw(c);
                c.g[V0][0] = 0x7f;
                c.g[A2][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x324)).lw(c);
                c.g[T0][0] = 0x470000;
                c.g[T1][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x334)).lw(c);
                c.g[A3][0] = 0x35;
                c.g[T0][0] = sx((c.g[T0][0] as u32).wrapping_sub(0x1430));
                Addr((c.g[SP][0] as u32).wrapping_add(0x18)).sw(c, c.g[V0][0]);
                c.g[A0][0] = c.g[S6][0];
                Addr(c.g[SP][0] as u32).sw(c, 0u64);
                Addr((c.g[SP][0] as u32).wrapping_add(0x8)).sw(c, 0u64);
                c.g[T2][0] = 0u64;
                Addr((c.g[SP][0] as u32).wrapping_add(0x10)).sw(c, c.g[V0][0]);
                c.g[T3][0] = 0u64;
                if callee::HUD_DRAW_TEXT_ELEM.call(c, 0x001ef80c).is_err() {
                    return;
                }
                c.mov_s(26, 22);
                c.g[A2][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x354)).lw(c);
                c.g[A3][0] = 0x1;
                Addr((c.g[SP][0] as u32).wrapping_add(0x34c)).sw(c, c.g[A3][0]);
                c.g[AT][0] = 0x3f800000;
                c.mtc1(1, 28);
                let t = true;
                c.g[S5][0] = sx((c.g[A2][0] as u32).wrapping_add(0x1));
                if t {
                    pc = 0x001efac0;
                    continue;
                }
                pc = 0x001ef82c;
                continue;
            }
            0x001ef82c => {
                c.cycles += 6;
                c.mtc1(0, 0);
                c.g[T0][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x354)).lw(c);
                c.c_lt_s(26, 0);
                let t = !c.fcc();
                c.g[S5][0] = sx((c.g[T0][0] as u32).wrapping_add(0x1));
                if t {
                    pc = 0x001efac0;
                    continue;
                }
                pc = 0x001ef844;
                continue;
            }
            0x001ef844 => {
                c.cycles += 3;
                c.mov_s(28, 22);
                let t = true;
                c.mov_s(26, 0);
                if t {
                    pc = 0x001efac0;
                    continue;
                }
                pc = 0x001ef850;
                continue;
            }
            0x001ef850 => {
                c.cycles += 5;
                c.g[T1][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x354)).lw(c);
                c.g[T2][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x348)).lw(c);
                c.g[V0][0] = c.g[T2][0] & 0x100;
                let t = c.g[V0][0] == 0u64;
                c.g[S5][0] = sx((c.g[T1][0] as u32).wrapping_add(0x1));
                if t {
                    pc = 0x001efac0;
                    continue;
                }
                pc = 0x001ef864;
                continue;
            }
            0x001ef864 => {
                c.cycles += 5;
                c.mtc1(0, 0);
                c.c_lt_s(27, 0);

                if !c.fcc() {
                    c.swc1(25, (c.g[SP][0] as u32).wrapping_add(0x50));
                    pc = 0x001ef8ac;
                    continue;
                }
                pc = 0x001ef878;
                continue;
            }
            0x001ef878 => {
                c.cycles += 13;
                c.g[A0][0] = Addr((c.g[S4][0] as u32).wrapping_add(0x14)).lw(c);
                if callee::FE_FORMAT_MONEY.call(c, 0x001ef880).is_err() {
                    return;
                }
                c.g[A1][0] = Addr((c.g[S6][0] as u32).wrapping_add(0x42c)).lw(c);
                c.g[V1][0] = 0x7f;
                c.g[A2][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x324)).lw(c);
                c.g[T0][0] = c.g[V0][0];
                c.g[T1][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x334)).lw(c);
                c.g[A0][0] = c.g[S6][0];
                Addr((c.g[SP][0] as u32).wrapping_add(0x18)).sw(c, c.g[V1][0]);
                c.g[A3][0] = 0x38;
                Addr(c.g[SP][0] as u32).sw(c, 0u64);
                let t = true;
                c.g[T2][0] = 0u64;
                if t {
                    pc = 0x001ef90c;
                    continue;
                }
                pc = 0x001ef8ac;
                continue;
            }
            0x001ef8ac => {
                c.cycles += 24;
                c.g[V0][0] = 0x4d0000;
                c.swc1(25, (c.g[SP][0] as u32).wrapping_add(0x54));
                c.g[S0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x60));
                c.g[T6][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x7ad8));
                c.ldl(11, (c.g[T6][0] as u32).wrapping_add(0x7));
                c.ldr(11, c.g[T6][0] as u32);
                c.ldl(12, (c.g[T6][0] as u32).wrapping_add(0xf));
                c.ldr(12, (c.g[T6][0] as u32).wrapping_add(0x8));
                c.sdl(11, (c.g[SP][0] as u32).wrapping_add(0x67));
                c.sdr(11, (c.g[SP][0] as u32).wrapping_add(0x60));
                c.sdl(12, (c.g[SP][0] as u32).wrapping_add(0x6f));
                c.sdr(12, (c.g[SP][0] as u32).wrapping_add(0x68));
                c.g[A0][0] = Addr((c.g[S4][0] as u32).wrapping_add(0x14)).lw(c);
                if callee::FE_FORMAT_MONEY.call(c, 0x001ef8e4).is_err() {
                    return;
                }
                c.g[A1][0] = Addr((c.g[S6][0] as u32).wrapping_add(0x42c)).lw(c);
                c.g[V1][0] = 0x7f;
                c.g[A2][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x324)).lw(c);
                c.g[T0][0] = c.g[V0][0];
                c.g[T1][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x334)).lw(c);
                c.g[A0][0] = c.g[S6][0];
                Addr(c.g[SP][0] as u32).sw(c, c.g[S0][0]);
                c.g[A3][0] = 0x38;
                Addr((c.g[SP][0] as u32).wrapping_add(0x18)).sw(c, c.g[V1][0]);
                c.g[T2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x50));
                pc = 0x001ef90c;
                continue;
            }
            0x001ef90c => {
                c.cycles += 6;
                Addr((c.g[SP][0] as u32).wrapping_add(0x8)).sw(c, 0u64);
                c.g[T3][0] = 0u64;
                Addr((c.g[SP][0] as u32).wrapping_add(0x10)).sw(c, c.g[V1][0]);
                if callee::HUD_DRAW_TEXT_ELEM.call(c, 0x001ef91c).is_err() {
                    return;
                }
                let t = true;
                c.g[A3][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x344)).lw(c);
                if t {
                    pc = 0x001efac4;
                    continue;
                }
                pc = 0x001ef924;
                continue;
            }
            0x001ef924 => {
                c.cycles += 6;
                c.g[V1][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x354)).lw(c);
                c.g[V0][0] = 0x4000000;
                c.g[A0][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x348)).lw(c);
                c.g[V0][0] = c.g[A0][0] & c.g[V0][0];
                let t = c.g[V0][0] == 0u64;
                c.g[S5][0] = sx((c.g[V1][0] as u32).wrapping_add(0x1));
                if t {
                    pc = 0x001efac0;
                    continue;
                }
                pc = 0x001ef93c;
                continue;
            }
            0x001ef93c => {
                c.cycles += 3;
                c.g[V0][0] = c.g[A0][0] & 0x200;
                let t = c.g[V0][0] == 0u64;
                c.g[A3][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x344)).lw(c);
                if t {
                    pc = 0x001efac4;
                    continue;
                }
                pc = 0x001ef948;
                continue;
            }
            0x001ef948 => {
                c.cycles += 11;
                c.lwc1(0, (c.g[GP][0] as u32).wrapping_sub(0x5614));
                c.g[V0][0] = Addr((c.g[S6][0] as u32).wrapping_add(0x42c)).lw(c);
                c.c_le_s(0, 22);
                Addr((c.g[SP][0] as u32).wrapping_add(0x50)).sw(c, 0u64);
                Addr((c.g[SP][0] as u32).wrapping_add(0x54)).sw(c, 0u64);
                c.ldl(5, (c.g[SP][0] as u32).wrapping_add(0x57));
                c.ldr(5, (c.g[SP][0] as u32).wrapping_add(0x50));
                c.sdl(5, (c.g[V0][0] as u32).wrapping_add(0x2f));
                c.sdr(5, (c.g[V0][0] as u32).wrapping_add(0x28));
                let t = !c.fcc();
                c.g[V0][0] = 0x4d0000;
                if t {
                    pc = 0x001ef9c4;
                    continue;
                }
                pc = 0x001ef974;
                continue;
            }
            0x001ef974 => {
                c.cycles += 20;
                c.g[A0][0] = Addr((c.g[S4][0] as u32).wrapping_add(0x14)).lw(c);
                if callee::FE_FORMAT_MONEY.call(c, 0x001ef97c).is_err() {
                    return;
                }
                c.g[A1][0] = Addr((c.g[S6][0] as u32).wrapping_add(0x42c)).lw(c);
                c.g[V1][0] = 0x7f;
                c.g[A2][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x324)).lw(c);
                c.mov_s(12, 22);
                c.g[T2][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x334)).lw(c);
                c.g[T1][0] = c.g[V0][0];
                Addr((c.g[SP][0] as u32).wrapping_add(0x20)).sw(c, c.g[V1][0]);
                c.g[A0][0] = c.g[S6][0];
                Addr(c.g[SP][0] as u32).sw(c, 0u64);
                c.g[A3][0] = 0x12;
                Addr((c.g[SP][0] as u32).wrapping_add(0x8)).sw(c, 0u64);
                c.g[T0][0] = 0x38;
                Addr((c.g[SP][0] as u32).wrapping_add(0x10)).sw(c, 0u64);
                c.g[T3][0] = 0u64;
                Addr((c.g[SP][0] as u32).wrapping_add(0x18)).sw(c, c.g[V1][0]);
                if callee::HUD_DRAW_TEXT_LERP.call(c, 0x001ef9bc).is_err() {
                    return;
                }
                let t = true;
                c.g[V0][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x354)).lw(c);
                if t {
                    pc = 0x001efa98;
                    continue;
                }
                pc = 0x001ef9c4;
                continue;
            }
            0x001ef9c4 => {
                c.cycles += 53;
                c.lwc1(1, (c.g[GP][0] as u32).wrapping_sub(0x5610));
                c.lwc1(0, (c.g[GP][0] as u32).wrapping_sub(0x560c));
                c.g[V1][0] = 0x500000;
                c.mul_s(1, 22, 1);
                c.lwc1(3, (c.g[GP][0] as u32).wrapping_sub(0x5608));
                c.g[T4][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x7ad8));
                c.ldl(9, (c.g[T4][0] as u32).wrapping_add(0x7));
                c.ldr(9, c.g[T4][0] as u32);
                c.ldl(10, (c.g[T4][0] as u32).wrapping_add(0xf));
                c.ldr(10, (c.g[T4][0] as u32).wrapping_add(0x8));
                c.sdl(9, (c.g[SP][0] as u32).wrapping_add(0x57));
                c.sdr(9, (c.g[SP][0] as u32).wrapping_add(0x50));
                c.sdl(10, (c.g[SP][0] as u32).wrapping_add(0x5f));
                c.sdr(10, (c.g[SP][0] as u32).wrapping_add(0x58));
                c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x4fb8));
                c.g[AT][0] = 0x3f800000;
                c.mtc1(1, 2);
                c.g[S0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x50));
                c.mul_s(0, 1, 0);
                c.lwc1(4, (c.g[GP][0] as u32).wrapping_sub(0x5604));
                c.mul_s(1, 1, 1);
                c.mul_s(0, 0, 3);
                c.sub_s(1, 2, 1);
                c.cvt_w_s(3, 0);
                c.mfc1(2, 3);
                c.g[V0][0] = c.g[V0][0] & 0x1ff;
                c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[V1][0] as u32));
                c.lwc1(0, c.g[V0][0] as u32);
                c.mul_s(0, 0, 4);
                c.mul_s(0, 0, 1);
                c.add_s(0, 0, 2);
                c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0x64));
                c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0x60));
                c.g[A0][0] = Addr((c.g[S4][0] as u32).wrapping_add(0x14)).lw(c);
                if callee::FE_FORMAT_MONEY.call(c, 0x001efa54).is_err() {
                    return;
                }
                c.g[A1][0] = Addr((c.g[S6][0] as u32).wrapping_add(0x42c)).lw(c);
                c.g[V1][0] = 0x7f;
                c.g[A2][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x324)).lw(c);
                c.mov_s(12, 22);
                c.g[T2][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x334)).lw(c);
                c.g[T1][0] = c.g[V0][0];
                Addr((c.g[SP][0] as u32).wrapping_add(0x8)).sw(c, c.g[S0][0]);
                c.g[A0][0] = c.g[S6][0];
                Addr((c.g[SP][0] as u32).wrapping_add(0x20)).sw(c, c.g[V1][0]);
                c.g[A3][0] = 0x12;
                Addr(c.g[SP][0] as u32).sw(c, 0u64);
                c.g[T0][0] = 0x38;
                Addr((c.g[SP][0] as u32).wrapping_add(0x10)).sw(c, 0u64);
                c.g[T3][0] = sx((c.g[SP][0] as u32).wrapping_add(0x60));
                Addr((c.g[SP][0] as u32).wrapping_add(0x18)).sw(c, c.g[V1][0]);
                if callee::HUD_DRAW_TEXT_LERP.call(c, 0x001efa94).is_err() {
                    return;
                }
                c.g[V0][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x354)).lw(c);
                pc = 0x001efa98;
                continue;
            }
            0x001efa98 => {
                c.cycles += 10;
                c.g[AT][0] = 0x40000000;
                c.mtc1(1, 0);
                c.g[S5][0] = sx((c.g[V0][0] as u32).wrapping_add(0x1));
                c.g[V0][0] = Addr((c.g[S6][0] as u32).wrapping_add(0x42c)).lw(c);
                c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0x54));
                c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0x50));
                c.ldl(3, (c.g[SP][0] as u32).wrapping_add(0x57));
                c.ldr(3, (c.g[SP][0] as u32).wrapping_add(0x50));
                c.sdl(3, (c.g[V0][0] as u32).wrapping_add(0x2f));
                c.sdr(3, (c.g[V0][0] as u32).wrapping_add(0x28));
                pc = 0x001efac0;
                continue;
            }
            0x001efac0 => {
                c.cycles += 1;
                c.g[A3][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x344)).lw(c);
                pc = 0x001efac4;
                continue;
            }
            0x001efac4 => {
                c.cycles += 1;
                c.g[V0][0] = Addr((c.g[A3][0] as u32).wrapping_add(0x1b4)).lw(c);
                pc = 0x001efac8;
                continue;
            }
            0x001efac8 => {
                c.cycles += 3;
                c.g[V0][0] = ((c.g[S5][0] as i64) < (c.g[V0][0] as i64)) as u64;
                let t = c.g[V0][0] != 0u64;
                Addr((c.g[SP][0] as u32).wrapping_add(0x354)).sw(c, c.g[S5][0]);
                if t {
                    if back_edge_unwinds(c, 0x001ecc40) {
                        return;
                    }
                    pc = 0x001ecc40;
                    continue;
                }
                pc = 0x001efad4;
                continue;
            }
            0x001efad4 => {
                c.cycles += 3;
                c.g[T0][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x330)).lw(c);
                let t = c.g[T0][0] != 0u64;
                c.g[T4][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x370)).lw(c);
                if t {
                    pc = 0x001f07b4;
                    continue;
                }
                pc = 0x001efae0;
                continue;
            }
            0x001efae0 => {
                c.cycles += 3;
                c.g[T1][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x350)).lw(c);
                let t = c.g[T1][0] == 0u64;
                c.g[T2][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x320)).lw(c);
                if t {
                    pc = 0x001efb3c;
                    continue;
                }
                pc = 0x001efaec;
                continue;
            }
            0x001efaec => {
                c.cycles += 3;
                c.g[V0][0] = 0x1;
                let t = c.g[T2][0] != c.g[V0][0];
                c.g[T3][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x348)).lw(c);
                if t {
                    pc = 0x001efb3c;
                    continue;
                }
                pc = 0x001efaf8;
                continue;
            }
            0x001efaf8 => {
                c.cycles += 4;
                c.g[V0][0] = 0x4000000;
                c.g[V0][0] = c.g[T3][0] & c.g[V0][0];
                let t = c.g[V0][0] == 0u64;
                c.g[T0][0] = c.g[T1][0];
                if t {
                    pc = 0x001efb3c;
                    continue;
                }
                pc = 0x001efb08;
                continue;
            }
            0x001efb08 => {
                c.cycles += 13;
                c.g[A1][0] = Addr((c.g[S6][0] as u32).wrapping_add(0x428)).lw(c);
                c.g[V0][0] = 0x7f;
                c.g[A2][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x324)).lw(c);
                c.g[T1][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x334)).lw(c);
                c.g[A0][0] = c.g[S6][0];
                Addr((c.g[SP][0] as u32).wrapping_add(0x18)).sw(c, c.g[V0][0]);
                c.g[A3][0] = 0u64;
                Addr(c.g[SP][0] as u32).sw(c, 0u64);
                c.g[T2][0] = 0u64;
                Addr((c.g[SP][0] as u32).wrapping_add(0x8)).sw(c, 0u64);
                c.g[T3][0] = 0u64;
                Addr((c.g[SP][0] as u32).wrapping_add(0x10)).sw(c, c.g[V0][0]);
                if callee::HUD_DRAW_TEXT_ELEM.call(c, 0x001efb3c).is_err() {
                    return;
                }
                pc = 0x001efb3c;
                continue;
            }
            0x001efb3c => {
                c.cycles += 5;
                c.mtc1(0, 5);
                c.c_le_s(5, 26);
                let t = !c.fcc();
                c.g[A0][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x348)).lw(c);
                if t {
                    pc = 0x001efc40;
                    continue;
                }
                pc = 0x001efb50;
                continue;
            }
            0x001efb50 => {
                c.cycles += 7;
                c.lwc1(0, (c.g[GP][0] as u32).wrapping_sub(0x5600));
                c.g[AT][0] = 0x3f800000;
                c.mtc1(1, 4);
                c.c_lt_s(26, 0);
                let t = !c.fcc();
                c.g[V1][0] = 0x500000;
                if t {
                    pc = 0x001efbb8;
                    continue;
                }
                pc = 0x001efb6c;
                continue;
            }
            0x001efb6c => {
                c.cycles += 19;
                c.lwc1(1, (c.g[GP][0] as u32).wrapping_sub(0x55fc));
                c.lwc1(0, (c.g[GP][0] as u32).wrapping_sub(0x55f8));
                c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x4fb8));
                c.mul_s(1, 26, 1);
                c.lwc1(2, (c.g[GP][0] as u32).wrapping_sub(0x55f4));
                c.lwc1(3, (c.g[GP][0] as u32).wrapping_sub(0x55f0));
                c.mul_s(0, 1, 0);
                c.mul_s(1, 1, 1);
                c.mul_s(0, 0, 2);
                c.sub_s(1, 4, 1);
                c.cvt_w_s(2, 0);
                c.mfc1(2, 2);
                c.g[V0][0] = c.g[V0][0] & 0x1ff;
                c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[V1][0] as u32));
                c.lwc1(0, c.g[V0][0] as u32);
                c.mul_s(0, 0, 3);
                c.mul_s(0, 0, 1);
                c.add_s(4, 0, 4);
                pc = 0x001efbb8;
                continue;
            }
            0x001efbb8 => {
                c.cycles += 6;
                c.lwc1(0, (c.g[GP][0] as u32).wrapping_sub(0x55ec));
                c.g[AT][0] = 0x3f800000;
                c.mtc1(1, 13);
                c.c_lt_s(0, 26);
                let t = !c.fcc();

                if t {
                    pc = 0x001efbd8;
                    continue;
                }
                pc = 0x001efbd0;
                continue;
            }
            0x001efbd0 => {
                c.cycles += 2;
                let t = true;
                c.mov_s(13, 5);
                if t {
                    pc = 0x001efbfc;
                    continue;
                }
                pc = 0x001efbd8;
                continue;
            }
            0x001efbd8 => {
                c.cycles += 5;
                c.lwc1(0, (c.g[GP][0] as u32).wrapping_sub(0x55e8));
                c.c_lt_s(0, 26);
                let t = !c.fcc();
                c.g[V0][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x34c)).lw(c);
                if t {
                    pc = 0x001efc00;
                    continue;
                }
                pc = 0x001efbec;
                continue;
            }
            0x001efbec => {
                c.cycles += 4;
                c.sub_s(0, 26, 0);
                c.lwc1(1, (c.g[GP][0] as u32).wrapping_sub(0x55e4));
                c.mul_s(0, 0, 1);
                c.sub_s(13, 13, 0);
                pc = 0x001efbfc;
                continue;
            }
            0x001efbfc => {
                c.cycles += 1;
                c.g[V0][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x34c)).lw(c);
                pc = 0x001efc00;
                continue;
            }
            0x001efc00 => {
                c.cycles += 4;
                c.g[T0][0] = 0u64;
                c.swc1(4, (c.g[SP][0] as u32).wrapping_add(0x54));
                let t = c.g[V0][0] != 0u64;
                c.swc1(4, (c.g[SP][0] as u32).wrapping_add(0x50));
                if t {
                    pc = 0x001efc20;
                    continue;
                }
                pc = 0x001efc10;
                continue;
            }
            0x001efc10 => {
                c.cycles += 4;
                c.g[V1][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x348)).lw(c);
                c.g[V0][0] = 0x1000000;
                c.g[V0][0] = c.g[V1][0] & c.g[V0][0];
                c.g[T0][0] = (0u64 < c.g[V0][0]) as u64;
                pc = 0x001efc20;
                continue;
            }
            0x001efc20 => {
                c.cycles += 8;
                c.g[A1][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x324)).lw(c);
                c.mov_s(12, 28);
                c.g[A2][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x32c)).lw(c);
                c.g[A0][0] = c.g[S6][0];
                c.g[A3][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x334)).lw(c);
                c.g[T1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x50));
                if callee::HUD_DRAW_CONTROL_HINT.call(c, 0x001efc3c).is_err() {
                    return;
                }
                c.g[A0][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x348)).lw(c);
                pc = 0x001efc40;
                continue;
            }
            0x001efc40 => {
                c.cycles += 6;
                c.g[V0][0] = 0x200000;
                c.g[S4][0] = c.g[A0][0] & 0x1;
                c.g[V0][0] = c.g[A0][0] & c.g[V0][0];
                c.g[S5][0] = c.g[A0][0] & 0x8000;
                let t = c.g[V0][0] == 0u64;
                c.g[FP][0] = c.g[A0][0] & 0x80;
                if t {
                    pc = 0x001f0240;
                    continue;
                }
                pc = 0x001efc58;
                continue;
            }
            0x001efc58 => {
                c.cycles += 9;
                c.g[A1][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x338)).lw(c);
                c.g[S5][0] = 0x1;
                c.mtc1(0, 1);
                c.lwc1(0, (c.g[A1][0] as u32).wrapping_add(0x64));
                c.g[A2][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x324)).lw(c);
                c.c_le_s(1, 0);
                c.g[V0][0] = Addr((c.g[A2][0] as u32).wrapping_add(0xd6)).lb(c);
                let t = c.fcc();
                c.g[S3][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x1));
                if t {
                    pc = 0x001efc80;
                    continue;
                }
                pc = 0x001efc7c;
                continue;
            }
            0x001efc7c => {
                c.cycles += 1;
                c.g[S5][0] = 0u64;
                pc = 0x001efc80;
                continue;
            }
            0x001efc80 => {
                c.cycles += 14;
                c.g[A3][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x324)).lw(c);
                c.g[S0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x60));
                c.g[A1][0] = c.g[S0][0];
                c.g[S7][0] = c.g[S0][0];
                c.g[S2][0] = sx((c.g[A3][0] as u32).wrapping_add(0x6c));
                c.g[A0][0] = c.g[S2][0];
                if callee::HUD_GET_ELEM_POS_2.call(c, 0x001efc9c).is_err() {
                    return;
                }
                c.g[S1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x70));
                c.g[A2][0] = Addr((c.g[S6][0] as u32).wrapping_add(0x538)).lw(c);
                c.g[A0][0] = c.g[S2][0];
                c.g[A1][0] = c.g[S1][0];
                if callee::HUD_GET_ELEM_SIZE_2.call(c, 0x001efcb0).is_err() {
                    return;
                }
                let t = c.g[S5][0] == 0u64;
                c.g[T0][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x338)).lw(c);
                if t {
                    pc = 0x001efd28;
                    continue;
                }
                pc = 0x001efcb8;
                continue;
            }
            0x001efcb8 => {
                c.cycles += 15;
                c.g[AT][0] = 0x3f800000;
                c.mtc1(1, 0);
                c.ldl(9, (c.g[T0][0] as u32).wrapping_add(0x5b));
                c.ldr(9, (c.g[T0][0] as u32).wrapping_add(0x54));
                c.ldl(10, (c.g[T0][0] as u32).wrapping_add(0x63));
                c.ldr(10, (c.g[T0][0] as u32).wrapping_add(0x5c));
                c.sdl(9, (c.g[SP][0] as u32).wrapping_add(0x87));
                c.sdr(9, (c.g[SP][0] as u32).wrapping_add(0x80));
                c.sdl(10, (c.g[SP][0] as u32).wrapping_add(0x8f));
                c.sdr(10, (c.g[SP][0] as u32).wrapping_add(0x88));
                c.lwc1(2, (c.g[T0][0] as u32).wrapping_add(0x64));
                c.c_lt_s(2, 0);
                let t = !c.fcc();
                c.lwc1(0, (c.g[SP][0] as u32).wrapping_add(0x70));
                if t {
                    pc = 0x001efd08;
                    continue;
                }
                pc = 0x001efcf4;
                continue;
            }
            0x001efcf4 => {
                c.cycles += 5;
                c.g[T5][0] = sx((c.g[SP][0] as u32).wrapping_add(0x80));
                Addr((c.g[SP][0] as u32).wrapping_add(0x368)).sw(c, c.g[T5][0]);
                c.mul_s(0, 0, 2);
                let t = true;
                c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0x70));
                if t {
                    pc = 0x001efd3c;
                    continue;
                }
                pc = 0x001efd08;
                continue;
            }
            0x001efd08 => {
                c.cycles += 8;
                c.g[AT][0] = 0x40000000;
                c.mtc1(1, 1);
                c.g[T6][0] = sx((c.g[SP][0] as u32).wrapping_add(0x80));
                c.sub_s(1, 1, 2);
                Addr((c.g[SP][0] as u32).wrapping_add(0x368)).sw(c, c.g[T6][0]);
                c.mul_s(0, 0, 1);
                let t = true;
                c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0x70));
                if t {
                    pc = 0x001efd3c;
                    continue;
                }
                pc = 0x001efd28;
                continue;
            }
            0x001efd28 => {
                c.cycles += 5;
                c.g[S0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x80));
                c.g[A0][0] = c.g[S2][0];
                c.g[A1][0] = c.g[S0][0];
                if callee::HUD_GET_ELEM_COLOR_2.call(c, 0x001efd38).is_err() {
                    return;
                }
                Addr((c.g[SP][0] as u32).wrapping_add(0x368)).sw(c, c.g[S0][0]);
                pc = 0x001efd3c;
                continue;
            }
            0x001efd3c => {
                c.cycles += 51;
                c.g[V0][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x324)).lw(c);
                c.g[S0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x50));
                c.g[T3][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x334)).lw(c);
                c.g[T0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x30));
                c.g[T1][0] = Addr((c.g[V0][0] as u32).wrapping_add(0x8c)).lb(c);
                c.g[A1][0] = c.g[S0][0];
                c.g[T2][0] = Addr((c.g[V0][0] as u32).wrapping_add(0x8d)).lb(c);
                c.g[A0][0] = c.g[S6][0];
                c.g[A2][0] = c.g[S7][0];
                c.g[A3][0] = c.g[S1][0];
                if callee::HUD_ALIGN_ELEM_POS_2.call(c, 0x001efd68).is_err() {
                    return;
                }
                c.g[S4][0] = 0xfffffffffffffc1f;
                c.g[A1][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x324)).lw(c);
                c.g[A2][0] = c.g[S0][0];
                c.g[V0][0] = Addr((c.g[GP][0] as u32).wrapping_sub(0x854)).lw(c);
                c.g[A0][0] = c.g[S6][0];
                c.g[V1][0] = Addr((c.g[A1][0] as u32).wrapping_add(0x8e)).lb(c);
                c.g[A3][0] = c.g[S1][0];
                c.g[A1][0] = Addr((c.g[V0][0] as u32).wrapping_add(0xe84)).lw(c);
                c.g[T0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x30));
                c.g[V1][0] = sx((c.g[V1][0] as u32) << 5);
                c.g[T1][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x368)).lw(c);
                c.g[V0][0] = Addr((c.g[A1][0] as u32).wrapping_add(0x8)).lw(c);
                c.g[V1][0] = c.g[V1][0] & 0x3e0;
                c.g[S2][0] = c.g[S0][0];
                c.g[V0][0] = c.g[V0][0] & c.g[S4][0];
                c.g[V0][0] = c.g[V0][0] | c.g[V1][0];
                Addr((c.g[A1][0] as u32).wrapping_add(0x8)).sw(c, c.g[V0][0]);
                c.g[A1][0] = Addr((c.g[S6][0] as u32).wrapping_add(0x538)).lw(c);
                if callee::HUD_DRAW_SPRITE_2.call(c, 0x001efdb4).is_err() {
                    return;
                }
                c.lwc1(3, (c.g[GP][0] as u32).wrapping_sub(0x55e0));
                c.lwc1(0, (c.g[SP][0] as u32).wrapping_add(0x50));
                c.lwc1(2, (c.g[SP][0] as u32).wrapping_add(0x54));
                c.lwc1(4, (c.g[SP][0] as u32).wrapping_add(0x70));
                c.sub_s(0, 0, 3);
                c.lwc1(5, (c.g[GP][0] as u32).wrapping_sub(0x55dc));
                c.sub_s(2, 2, 3);
                c.lwc1(1, (c.g[SP][0] as u32).wrapping_add(0x74));
                c.add_s(4, 4, 5);
                c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0x50));
                c.add_s(1, 1, 5);
                c.swc1(2, (c.g[SP][0] as u32).wrapping_add(0x54));
                c.g[A2][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x338)).lw(c);
                c.swc1(4, (c.g[SP][0] as u32).wrapping_add(0x70));
                c.swc1(1, (c.g[SP][0] as u32).wrapping_add(0x74));
                c.mtc1(0, 3);
                c.lwc1(0, (c.g[A2][0] as u32).wrapping_add(0x64));
                c.c_le_s(3, 0);
                let t = !c.fcc();
                c.g[V0][0] = Addr((c.g[GP][0] as u32).wrapping_sub(0x854)).lw(c);
                if t {
                    pc = 0x001efe94;
                    continue;
                }
                pc = 0x001efe08;
                continue;
            }
            0x001efe08 => {
                c.cycles += 35;
                c.g[V1][0] = sx((c.g[S3][0] as u32) << 5);
                c.g[V1][0] = c.g[V1][0] & 0x3e0;
                c.g[AT][0] = 0x3f800000;
                c.mtc1(1, 13);
                c.g[T0][0] = Addr((c.g[V0][0] as u32).wrapping_add(0xe84)).lw(c);
                c.g[A0][0] = c.g[S6][0];
                c.lwc1(15, (c.g[GP][0] as u32).wrapping_sub(0x55d8));
                c.g[A1][0] = sx((c.g[SP][0] as u32).wrapping_add(0xb0));
                c.g[V0][0] = Addr((c.g[T0][0] as u32).wrapping_add(0x8)).lw(c);
                c.g[A2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x90));
                c.lwc1(16, (c.g[GP][0] as u32).wrapping_sub(0x55d4));
                c.g[A3][0] = sx((c.g[SP][0] as u32).wrapping_add(0xa0));
                c.g[V0][0] = c.g[V0][0] & c.g[S4][0];
                c.mov_s(14, 13);
                c.g[V0][0] = c.g[V0][0] | c.g[V1][0];
                Addr((c.g[T0][0] as u32).wrapping_add(0x8)).sw(c, c.g[V0][0]);
                c.ldl(8, (c.g[SP][0] as u32).wrapping_add(0x57));
                c.ldr(8, (c.g[SP][0] as u32).wrapping_add(0x50));
                c.sdl(8, (c.g[SP][0] as u32).wrapping_add(0x97));
                c.sdr(8, (c.g[SP][0] as u32).wrapping_add(0x90));
                c.ldl(12, (c.g[SP][0] as u32).wrapping_add(0x77));
                c.ldr(12, (c.g[SP][0] as u32).wrapping_add(0x70));
                c.sdl(12, (c.g[SP][0] as u32).wrapping_add(0xa7));
                c.sdr(12, (c.g[SP][0] as u32).wrapping_add(0xa0));
                c.g[V1][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x338)).lw(c);
                c.ldl(8, (c.g[V1][0] as u32).wrapping_add(0x5b));
                c.ldr(8, (c.g[V1][0] as u32).wrapping_add(0x54));
                c.ldl(9, (c.g[V1][0] as u32).wrapping_add(0x63));
                c.ldr(9, (c.g[V1][0] as u32).wrapping_add(0x5c));
                c.sdl(8, (c.g[SP][0] as u32).wrapping_add(0xb7));
                c.sdr(8, (c.g[SP][0] as u32).wrapping_add(0xb0));
                c.sdl(9, (c.g[SP][0] as u32).wrapping_add(0xbf));
                c.sdr(9, (c.g[SP][0] as u32).wrapping_add(0xb8));
                c.lwc1(12, (c.g[V1][0] as u32).wrapping_add(0x64));
                if callee::HUD_DRAW_STRETCHED_PANEL
                    .call(c, 0x001efe94)
                    .is_err()
                {
                    return;
                }
                pc = 0x001efe94;
                continue;
            }
            0x001efe94 => {
                c.cycles += 2;
                let t = c.g[S5][0] == 0u64;
                c.g[T4][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x338)).lw(c);
                if t {
                    pc = 0x001efec4;
                    continue;
                }
                pc = 0x001efe9c;
                continue;
            }
            0x001efe9c => {
                c.cycles += 10;
                c.ldl(13, (c.g[T4][0] as u32).wrapping_add(0x5b));
                c.ldr(13, (c.g[T4][0] as u32).wrapping_add(0x54));
                c.ldl(14, (c.g[T4][0] as u32).wrapping_add(0x63));
                c.ldr(14, (c.g[T4][0] as u32).wrapping_add(0x5c));
                c.sdl(13, (c.g[SP][0] as u32).wrapping_add(0x57));
                c.sdr(13, (c.g[SP][0] as u32).wrapping_add(0x50));
                c.sdl(14, (c.g[SP][0] as u32).wrapping_add(0x5f));
                c.sdr(14, (c.g[SP][0] as u32).wrapping_add(0x58));
                let t = true;

                if t {
                    pc = 0x001efed4;
                    continue;
                }
                pc = 0x001efec4;
                continue;
            }
            0x001efec4 => {
                c.cycles += 4;
                c.g[A1][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x324)).lw(c);
                c.g[A0][0] = sx((c.g[A1][0] as u32).wrapping_add(0x90));
                c.g[A1][0] = c.g[S2][0];
                if callee::HUD_GET_ELEM_COLOR_2.call(c, 0x001efed4).is_err() {
                    return;
                }
                pc = 0x001efed4;
                continue;
            }
            0x001efed4 => {
                c.cycles += 20;
                c.g[AT][0] = 0x3f800000;
                c.mtc1(1, 12);
                c.g[A2][0] = 0x4;
                c.g[A1][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x324)).lw(c);
                c.g[A0][0] = c.g[S6][0];
                c.g[T0][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x328)).lw(c);
                c.g[A3][0] = 0u64;
                c.g[T2][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x334)).lw(c);
                c.g[T1][0] = c.g[S2][0];
                c.mov_s(13, 25);
                c.mov_s(14, 12);
                c.g[T3][0] = c.g[S7][0];
                if callee::HUD_DRAW_METER_BAR.call(c, 0x001eff08).is_err() {
                    return;
                }
                c.g[A2][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x338)).lw(c);
                c.mtc1(0, 0);
                c.lwc1(1, (c.g[A2][0] as u32).wrapping_add(0x64));
                c.c_le_s(0, 1);
                let t = !c.fcc();
                c.lwc1(0, (c.g[SP][0] as u32).wrapping_add(0x60));
                if t {
                    pc = 0x001effd0;
                    continue;
                }
                pc = 0x001eff24;
                continue;
            }
            0x001eff24 => {
                c.cycles += 43;
                c.g[T1][0] = 0xfffffffffffffc1f;
                c.lwc1(1, (c.g[SP][0] as u32).wrapping_add(0x64));
                c.g[T0][0] = sx((c.g[S3][0] as u32) << 5);
                c.lwc1(2, (c.g[SP][0] as u32).wrapping_add(0x68));
                c.g[T0][0] = c.g[T0][0] & 0x3e0;
                c.lwc1(3, (c.g[SP][0] as u32).wrapping_add(0x6c));
                c.g[A0][0] = c.g[S6][0];
                c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0x70));
                c.g[A1][0] = sx((c.g[SP][0] as u32).wrapping_add(0xb0));
                c.swc1(1, (c.g[SP][0] as u32).wrapping_add(0x74));
                c.g[A2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x90));
                c.swc1(2, (c.g[SP][0] as u32).wrapping_add(0x80));
                c.g[A3][0] = sx((c.g[SP][0] as u32).wrapping_add(0xa0));
                c.swc1(3, (c.g[SP][0] as u32).wrapping_add(0x84));
                c.g[V0][0] = Addr((c.g[GP][0] as u32).wrapping_sub(0x854)).lw(c);
                c.lwc1(13, (c.g[GP][0] as u32).wrapping_sub(0x55d0));
                c.g[V1][0] = Addr((c.g[V0][0] as u32).wrapping_add(0xe84)).lw(c);
                c.lwc1(14, (c.g[GP][0] as u32).wrapping_sub(0x55cc));
                c.g[V0][0] = Addr((c.g[V1][0] as u32).wrapping_add(0x8)).lw(c);
                c.lwc1(15, (c.g[GP][0] as u32).wrapping_sub(0x55c8));
                c.g[V0][0] = c.g[V0][0] & c.g[T1][0];
                c.lwc1(16, (c.g[GP][0] as u32).wrapping_sub(0x55c4));
                c.g[V0][0] = c.g[V0][0] | c.g[T0][0];
                Addr((c.g[V1][0] as u32).wrapping_add(0x8)).sw(c, c.g[V0][0]);
                c.ldl(8, (c.g[SP][0] as u32).wrapping_add(0x77));
                c.ldr(8, (c.g[SP][0] as u32).wrapping_add(0x70));
                c.sdl(8, (c.g[SP][0] as u32).wrapping_add(0x97));
                c.sdr(8, (c.g[SP][0] as u32).wrapping_add(0x90));
                c.ldl(12, (c.g[SP][0] as u32).wrapping_add(0x87));
                c.ldr(12, (c.g[SP][0] as u32).wrapping_add(0x80));
                c.sdl(12, (c.g[SP][0] as u32).wrapping_add(0xa7));
                c.sdr(12, (c.g[SP][0] as u32).wrapping_add(0xa0));
                c.g[V1][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x338)).lw(c);
                c.ldl(8, (c.g[V1][0] as u32).wrapping_add(0x5b));
                c.ldr(8, (c.g[V1][0] as u32).wrapping_add(0x54));
                c.ldl(9, (c.g[V1][0] as u32).wrapping_add(0x63));
                c.ldr(9, (c.g[V1][0] as u32).wrapping_add(0x5c));
                c.sdl(8, (c.g[SP][0] as u32).wrapping_add(0xb7));
                c.sdr(8, (c.g[SP][0] as u32).wrapping_add(0xb0));
                c.sdl(9, (c.g[SP][0] as u32).wrapping_add(0xbf));
                c.sdr(9, (c.g[SP][0] as u32).wrapping_add(0xb8));
                c.lwc1(12, (c.g[V1][0] as u32).wrapping_add(0x64));
                if callee::HUD_DRAW_STRETCHED_PANEL
                    .call(c, 0x001effd0)
                    .is_err()
                {
                    return;
                }
                pc = 0x001effd0;
                continue;
            }
            0x001effd0 => {
                c.cycles += 2;
                let t = c.g[S5][0] == 0u64;
                c.g[T4][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x338)).lw(c);
                if t {
                    pc = 0x001f0000;
                    continue;
                }
                pc = 0x001effd8;
                continue;
            }
            0x001effd8 => {
                c.cycles += 10;
                c.ldl(13, (c.g[T4][0] as u32).wrapping_add(0x5b));
                c.ldr(13, (c.g[T4][0] as u32).wrapping_add(0x54));
                c.ldl(14, (c.g[T4][0] as u32).wrapping_add(0x63));
                c.ldr(14, (c.g[T4][0] as u32).wrapping_add(0x5c));
                c.sdl(13, (c.g[SP][0] as u32).wrapping_add(0x57));
                c.sdr(13, (c.g[SP][0] as u32).wrapping_add(0x50));
                c.sdl(14, (c.g[SP][0] as u32).wrapping_add(0x5f));
                c.sdr(14, (c.g[SP][0] as u32).wrapping_add(0x58));
                let t = true;
                c.g[A3][0] = 0x3;
                if t {
                    pc = 0x001f0014;
                    continue;
                }
                pc = 0x001f0000;
                continue;
            }
            0x001f0000 => {
                c.cycles += 5;
                c.g[A1][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x324)).lw(c);
                c.g[A0][0] = sx((c.g[A1][0] as u32).wrapping_add(0xb4));
                c.g[A1][0] = c.g[S2][0];
                if callee::HUD_GET_ELEM_COLOR_2.call(c, 0x001f0010).is_err() {
                    return;
                }
                c.g[A3][0] = 0x1;
                pc = 0x001f0014;
                continue;
            }
            0x001f0014 => {
                c.cycles += 19;
                c.g[AT][0] = 0x3f800000;
                c.mtc1(1, 12);
                c.g[A2][0] = 0x5;
                c.g[A1][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x324)).lw(c);
                c.mov_s(13, 25);
                c.g[T0][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x328)).lw(c);
                c.g[A0][0] = c.g[S6][0];
                c.g[T2][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x334)).lw(c);
                c.g[T1][0] = c.g[S2][0];
                c.mov_s(14, 12);
                c.g[T3][0] = c.g[S7][0];
                if callee::HUD_DRAW_METER_BAR.call(c, 0x001f0044).is_err() {
                    return;
                }
                c.mtc1(0, 20);
                c.g[A2][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x338)).lw(c);
                c.lwc1(0, (c.g[A2][0] as u32).wrapping_add(0x64));
                c.c_le_s(20, 0);
                let t = !c.fcc();
                c.lwc1(0, (c.g[SP][0] as u32).wrapping_add(0x60));
                if t {
                    pc = 0x001f010c;
                    continue;
                }
                pc = 0x001f0060;
                continue;
            }
            0x001f0060 => {
                c.cycles += 43;
                c.g[T1][0] = 0xfffffffffffffc1f;
                c.lwc1(1, (c.g[SP][0] as u32).wrapping_add(0x64));
                c.g[T0][0] = sx((c.g[S3][0] as u32) << 5);
                c.lwc1(2, (c.g[SP][0] as u32).wrapping_add(0x68));
                c.g[T0][0] = c.g[T0][0] & 0x3e0;
                c.lwc1(3, (c.g[SP][0] as u32).wrapping_add(0x6c));
                c.g[A0][0] = c.g[S6][0];
                c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0x70));
                c.g[A1][0] = sx((c.g[SP][0] as u32).wrapping_add(0xb0));
                c.swc1(1, (c.g[SP][0] as u32).wrapping_add(0x74));
                c.g[A2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x90));
                c.swc1(2, (c.g[SP][0] as u32).wrapping_add(0x80));
                c.g[A3][0] = sx((c.g[SP][0] as u32).wrapping_add(0xa0));
                c.swc1(3, (c.g[SP][0] as u32).wrapping_add(0x84));
                c.g[V0][0] = Addr((c.g[GP][0] as u32).wrapping_sub(0x854)).lw(c);
                c.lwc1(13, (c.g[GP][0] as u32).wrapping_sub(0x55c0));
                c.g[V1][0] = Addr((c.g[V0][0] as u32).wrapping_add(0xe84)).lw(c);
                c.lwc1(14, (c.g[GP][0] as u32).wrapping_sub(0x55bc));
                c.g[V0][0] = Addr((c.g[V1][0] as u32).wrapping_add(0x8)).lw(c);
                c.lwc1(15, (c.g[GP][0] as u32).wrapping_sub(0x55b8));
                c.g[V0][0] = c.g[V0][0] & c.g[T1][0];
                c.lwc1(16, (c.g[GP][0] as u32).wrapping_sub(0x55b4));
                c.g[V0][0] = c.g[V0][0] | c.g[T0][0];
                Addr((c.g[V1][0] as u32).wrapping_add(0x8)).sw(c, c.g[V0][0]);
                c.ldl(8, (c.g[SP][0] as u32).wrapping_add(0x77));
                c.ldr(8, (c.g[SP][0] as u32).wrapping_add(0x70));
                c.sdl(8, (c.g[SP][0] as u32).wrapping_add(0x97));
                c.sdr(8, (c.g[SP][0] as u32).wrapping_add(0x90));
                c.ldl(12, (c.g[SP][0] as u32).wrapping_add(0x87));
                c.ldr(12, (c.g[SP][0] as u32).wrapping_add(0x80));
                c.sdl(12, (c.g[SP][0] as u32).wrapping_add(0xa7));
                c.sdr(12, (c.g[SP][0] as u32).wrapping_add(0xa0));
                c.g[V1][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x338)).lw(c);
                c.ldl(8, (c.g[V1][0] as u32).wrapping_add(0x5b));
                c.ldr(8, (c.g[V1][0] as u32).wrapping_add(0x54));
                c.ldl(9, (c.g[V1][0] as u32).wrapping_add(0x63));
                c.ldr(9, (c.g[V1][0] as u32).wrapping_add(0x5c));
                c.sdl(8, (c.g[SP][0] as u32).wrapping_add(0xb7));
                c.sdr(8, (c.g[SP][0] as u32).wrapping_add(0xb0));
                c.sdl(9, (c.g[SP][0] as u32).wrapping_add(0xbf));
                c.sdr(9, (c.g[SP][0] as u32).wrapping_add(0xb8));
                c.lwc1(12, (c.g[V1][0] as u32).wrapping_add(0x64));
                if callee::HUD_DRAW_STRETCHED_PANEL
                    .call(c, 0x001f010c)
                    .is_err()
                {
                    return;
                }
                pc = 0x001f010c;
                continue;
            }
            0x001f010c => {
                c.cycles += 7;
                c.g[T5][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x348)).lw(c);
                c.g[T4][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x33c)).lw(c);
                c.g[S4][0] = c.g[T5][0] & 0x1;
                c.g[S5][0] = c.g[T5][0] & 0x8000;
                c.g[V0][0] = ((c.g[T4][0] as i64) < 9i64) as u64;
                let t = c.g[V0][0] == 0u64;
                c.g[FP][0] = c.g[T5][0] & 0x80;
                if t {
                    pc = 0x001f01d4;
                    continue;
                }
                pc = 0x001f0128;
                continue;
            }
            0x001f0128 => {
                c.cycles += 12;
                c.g[V1][0] = Addr((c.g[S6][0] as u32).wrapping_add(0x42c)).lw(c);
                c.g[V0][0] = sx((c.g[T4][0] as u32) << 24);
                c.swc1(20, (c.g[SP][0] as u32).wrapping_add(0x54));
                c.g[T0][0] = sx(((c.g[V0][0] as u32) as i32 >> 24) as u32);
                c.swc1(20, (c.g[SP][0] as u32).wrapping_add(0x50));
                c.g[V0][0] = ((c.g[T0][0] as i64) < 9i64) as u64;
                c.ldl(14, (c.g[SP][0] as u32).wrapping_add(0x57));
                c.ldr(14, (c.g[SP][0] as u32).wrapping_add(0x50));
                c.sdl(14, (c.g[V1][0] as u32).wrapping_add(0x2f));
                c.sdr(14, (c.g[V1][0] as u32).wrapping_add(0x28));
                let t = c.g[V0][0] == 0u64;
                c.g[V1][0] = sx((c.g[T0][0] as u32) << 24);
                if t {
                    pc = 0x001f01b0;
                    continue;
                }
                pc = 0x001f0158;
                continue;
            }
            0x001f0158 => {
                c.cycles += 4;
                c.g[V0][0] = 0x1000000;
                c.g[S0][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                c.g[S3][0] = 0x1000000;
                pc = 0x001f0168;
                continue;
            }
            0x001f0168 => {
                c.cycles += 18;
                Addr(c.g[SP][0] as u32).sw(c, 0u64);
                c.g[A0][0] = c.g[S6][0];
                c.g[A1][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x324)).lw(c);
                c.g[T1][0] = c.g[S2][0];
                c.g[A2][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x338)).lw(c);
                c.g[T2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x30));
                c.g[A3][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x334)).lw(c);
                c.ldl(12, (c.g[SP][0] as u32).wrapping_add(0x37));
                c.ldr(12, (c.g[SP][0] as u32).wrapping_add(0x30));
                c.sdl(12, (c.g[SP][0] as u32).wrapping_add(0x57));
                c.sdr(12, (c.g[SP][0] as u32).wrapping_add(0x50));
                c.g[T3][0] = 0u64;
                if callee::HUD_DRAW_POSITION_PANEL.call(c, 0x001f019c).is_err() {
                    return;
                }
                c.g[V0][0] = c.g[S0][0];
                c.g[T0][0] = sx(((c.g[V0][0] as u32) as i32 >> 24) as u32);
                c.g[V0][0] = ((c.g[T0][0] as i64) < 9i64) as u64;
                let t = c.g[V0][0] != 0u64;
                c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[S3][0] as u32));
                if t {
                    if back_edge_unwinds(c, 0x001f0168) {
                        return;
                    }
                    pc = 0x001f0168;
                    continue;
                }
                pc = 0x001f01b0;
                continue;
            }
            0x001f01b0 => {
                c.cycles += 9;
                c.g[AT][0] = 0x40000000;
                c.mtc1(1, 0);
                c.g[V0][0] = Addr((c.g[S6][0] as u32).wrapping_add(0x42c)).lw(c);
                c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0x54));
                c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0x50));
                c.ldl(3, (c.g[SP][0] as u32).wrapping_add(0x57));
                c.ldr(3, (c.g[SP][0] as u32).wrapping_add(0x50));
                c.sdl(3, (c.g[V0][0] as u32).wrapping_add(0x2f));
                c.sdr(3, (c.g[V0][0] as u32).wrapping_add(0x28));
                pc = 0x001f01d4;
                continue;
            }
            0x001f01d4 => {
                c.cycles += 5;
                c.g[A3][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x348)).lw(c);
                c.g[V1][0] = 0x3000000;
                c.g[V0][0] = c.g[A3][0] & c.g[V1][0];
                let t = c.g[V0][0] != c.g[V1][0];
                c.g[T0][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x324)).lw(c);
                if t {
                    pc = 0x001f0240;
                    continue;
                }
                pc = 0x001f01e8;
                continue;
            }
            0x001f01e8 => {
                c.cycles += 22;
                c.g[A1][0] = c.g[S2][0];
                c.g[S0][0] = sx((c.g[T0][0] as u32).wrapping_add(0xa44));
                c.g[A0][0] = c.g[S0][0];
                if callee::HUD_GET_ELEM_POS_2.call(c, 0x001f01f8).is_err() {
                    return;
                }
                c.g[A0][0] = c.g[S0][0];
                c.g[A1][0] = c.g[S7][0];
                if callee::HUD_GET_ELEM_SCALE.call(c, 0x001f0204).is_err() {
                    return;
                }
                c.g[A0][0] = c.g[S0][0];
                c.g[A1][0] = c.g[S1][0];
                if callee::HUD_GET_ELEM_COLOR_2.call(c, 0x001f0210).is_err() {
                    return;
                }
                c.ldl(9, (c.g[SP][0] as u32).wrapping_add(0x57));
                c.ldr(9, (c.g[SP][0] as u32).wrapping_add(0x50));
                c.sdl(9, (c.g[SP][0] as u32).wrapping_add(0x87));
                c.sdr(9, (c.g[SP][0] as u32).wrapping_add(0x80));
                c.g[A2][0] = c.g[S7][0];
                c.g[A3][0] = c.g[S1][0];
                c.g[A0][0] = sx((c.g[S6][0] as u32).wrapping_add(0x560));
                c.g[T5][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x324)).lw(c);
                c.g[A1][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x368)).lw(c);
                c.g[T0][0] = Addr((c.g[T5][0] as u32).wrapping_add(0xa64)).lb(c);
                c.g[T1][0] = Addr((c.g[T5][0] as u32).wrapping_add(0xa65)).lb(c);
                if callee::HUD_DRAW_ICON_TEXT.call(c, 0x001f0240).is_err() {
                    return;
                }
                pc = 0x001f0240;
                continue;
            }
            0x001f0240 => {
                c.cycles += 2;
                let t = c.g[S4][0] == 0u64;
                c.g[T6][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x338)).lw(c);
                if t {
                    pc = 0x001f0264;
                    continue;
                }
                pc = 0x001f0248;
                continue;
            }
            0x001f0248 => {
                c.cycles += 3;
                c.g[V0][0] = Addr((c.g[T6][0] as u32).wrapping_add(0x44)).lw(c);
                let t = (c.g[V0][0] as i64) < 0;
                c.g[A1][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x324)).lw(c);
                if t {
                    pc = 0x001f0264;
                    continue;
                }
                pc = 0x001f0254;
                continue;
            }
            0x001f0254 => {
                c.cycles += 4;
                c.g[A0][0] = c.g[S6][0];
                c.g[A3][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x334)).lw(c);
                c.g[A2][0] = c.g[T6][0];
                if callee::HUD_DRAW_RIDER_INDICATOR
                    .call(c, 0x001f0264)
                    .is_err()
                {
                    return;
                }
                pc = 0x001f0264;
                continue;
            }
            0x001f0264 => {
                c.cycles += 2;
                let t = c.g[S5][0] == 0u64;
                c.g[A1][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x324)).lw(c);
                if t {
                    pc = 0x001f027c;
                    continue;
                }
                pc = 0x001f026c;
                continue;
            }
            0x001f026c => {
                c.cycles += 4;
                c.g[A0][0] = c.g[S6][0];
                c.g[A2][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x340)).lw(c);
                c.g[A3][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x334)).lw(c);
                if callee::HUD_DRAW_SPEEDOMETER.call(c, 0x001f027c).is_err() {
                    return;
                }
                pc = 0x001f027c;
                continue;
            }
            0x001f027c => {
                c.cycles += 5;
                c.g[V1][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x348)).lw(c);
                c.g[V0][0] = 0x10000000;
                c.g[V0][0] = c.g[V1][0] & c.g[V0][0];
                let t = c.g[V0][0] == 0u64;
                c.g[S1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x50));
                if t {
                    pc = 0x001f036c;
                    continue;
                }
                pc = 0x001f0290;
                continue;
            }
            0x001f0290 => {
                c.cycles += 33;
                c.g[A0][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x324)).lw(c);
                c.g[A1][0] = c.g[S1][0];
                c.g[S0][0] = sx((c.g[A0][0] as u32).wrapping_add(0xb1c));
                c.g[A0][0] = c.g[S0][0];
                if callee::HUD_GET_ELEM_POS_2.call(c, 0x001f02a4).is_err() {
                    return;
                }
                c.g[S3][0] = sx((c.g[SP][0] as u32).wrapping_add(0x70));
                c.g[A2][0] = Addr((c.g[S6][0] as u32).wrapping_add(0x470)).lw(c);
                c.g[A0][0] = c.g[S0][0];
                c.g[A1][0] = c.g[S3][0];
                if callee::HUD_GET_ELEM_SIZE_2.call(c, 0x001f02b8).is_err() {
                    return;
                }
                c.g[S2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x80));
                c.g[A0][0] = c.g[S0][0];
                c.g[A1][0] = c.g[S2][0];
                if callee::HUD_GET_ELEM_SCALE.call(c, 0x001f02c8).is_err() {
                    return;
                }
                c.g[A1][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x324)).lw(c);
                c.g[S4][0] = sx((c.g[SP][0] as u32).wrapping_add(0x60));
                c.g[T3][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x334)).lw(c);
                c.g[A2][0] = c.g[S1][0];
                c.g[T1][0] = Addr((c.g[A1][0] as u32).wrapping_add(0xb3c)).lb(c);
                c.g[A0][0] = c.g[S6][0];
                c.g[T2][0] = Addr((c.g[A1][0] as u32).wrapping_add(0xb3d)).lb(c);
                c.g[A3][0] = c.g[S3][0];
                c.g[A1][0] = c.g[S4][0];
                c.g[T0][0] = c.g[S2][0];
                if callee::HUD_ALIGN_ELEM_POS_2.call(c, 0x001f02f4).is_err() {
                    return;
                }
                c.g[A0][0] = c.g[S0][0];
                c.g[A1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x90));
                if callee::HUD_GET_ELEM_COLOR_2.call(c, 0x001f0300).is_err() {
                    return;
                }
                c.g[A2][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x340)).lw(c);
                c.g[V1][0] = Addr((c.g[A2][0] as u32).wrapping_add(0x320)).lw(c);
                c.g[V0][0] = Addr((c.g[A2][0] as u32).wrapping_add(0x324)).lw(c);
                let t = c.g[V1][0] != c.g[V0][0];
                c.g[V0][0] = Addr((c.g[GP][0] as u32).wrapping_sub(0x854)).lw(c);
                if t {
                    pc = 0x001f0328;
                    continue;
                }
                pc = 0x001f0314;
                continue;
            }
            0x001f0314 => {
                c.cycles += 5;
                c.lwc1(0, (c.g[SP][0] as u32).wrapping_add(0x90));
                c.lwc1(1, (c.g[GP][0] as u32).wrapping_sub(0x55b0));
                c.mul_s(0, 0, 1);
                c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0x90));
                c.g[V0][0] = Addr((c.g[GP][0] as u32).wrapping_sub(0x854)).lw(c);
                pc = 0x001f0328;
                continue;
            }
            0x001f0328 => {
                c.cycles += 17;
                c.g[T2][0] = 0xfffffffffffffc1f;
                c.g[A3][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x324)).lw(c);
                c.g[A2][0] = c.g[S4][0];
                c.g[A1][0] = Addr((c.g[V0][0] as u32).wrapping_add(0xe84)).lw(c);
                c.g[T0][0] = c.g[S2][0];
                c.g[V1][0] = Addr((c.g[A3][0] as u32).wrapping_add(0xb3e)).lb(c);
                c.g[A0][0] = c.g[S6][0];
                c.g[V0][0] = Addr((c.g[A1][0] as u32).wrapping_add(0x8)).lw(c);
                c.g[A3][0] = c.g[S3][0];
                c.g[V1][0] = sx((c.g[V1][0] as u32) << 5);
                c.g[T1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x90));
                c.g[V1][0] = c.g[V1][0] & 0x3e0;
                c.g[V0][0] = c.g[V0][0] & c.g[T2][0];
                c.g[V0][0] = c.g[V0][0] | c.g[V1][0];
                Addr((c.g[A1][0] as u32).wrapping_add(0x8)).sw(c, c.g[V0][0]);
                c.g[A1][0] = Addr((c.g[S6][0] as u32).wrapping_add(0x470)).lw(c);
                if callee::HUD_DRAW_SPRITE_2.call(c, 0x001f036c).is_err() {
                    return;
                }
                pc = 0x001f036c;
                continue;
            }
            0x001f036c => {
                c.cycles += 9;
                if callee::BE_LIBRARY_GET_INSTANCE.call(c, 0x001f0374).is_err() {
                    return;
                }
                c.g[A0][0] = c.g[V0][0];
                c.g[A1][0] = 0x7;
                if callee::BE_LIBRARY_GET_INTERFACE
                    .call(c, 0x001f0380)
                    .is_err()
                {
                    return;
                }
                c.g[T0][0] = 0x530000;
                c.g[V1][0] = Addr((c.g[T0][0] as u32).wrapping_add(0x4b30)).lw(c);
                let t = c.g[V1][0] == 0u64;
                c.g[A0][0] = 0x1;
                if t {
                    pc = 0x001f03a8;
                    continue;
                }
                pc = 0x001f0390;
                continue;
            }
            0x001f0390 => {
                c.cycles += 4;
                c.g[T1][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x340)).lw(c);
                c.g[V0][0] = Addr((c.g[T1][0] as u32).wrapping_add(0x87c)).lw(c);
                let t = c.g[V0][0] == 0u64;
                c.g[T2][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x348)).lw(c);
                if t {
                    pc = 0x001f03a8;
                    continue;
                }
                pc = 0x001f03a0;
                continue;
            }
            0x001f03a0 => {
                c.cycles += 2;
                c.g[A0][0] = sx(((c.g[T2][0] as u32) as i32 >> 6) as u32);
                c.g[A0][0] = c.g[A0][0] & 0x1;
                pc = 0x001f03a8;
                continue;
            }
            0x001f03a8 => {
                c.cycles += 2;
                let t = c.g[A0][0] == 0u64;
                c.g[T3][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x320)).lw(c);
                if t {
                    pc = 0x001f03e8;
                    continue;
                }
                pc = 0x001f03b0;
                continue;
            }
            0x001f03b0 => {
                c.cycles += 3;
                c.g[V0][0] = ((c.g[T3][0] as i64) < 2i64) as u64;
                let t = c.g[V0][0] == 0u64;
                c.g[T4][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x338)).lw(c);
                if t {
                    pc = 0x001f03d0;
                    continue;
                }
                pc = 0x001f03bc;
                continue;
            }
            0x001f03bc => {
                c.cycles += 5;
                c.g[A1][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x340)).lw(c);
                c.g[A0][0] = sx((c.g[T4][0] as u32).wrapping_add(0x8));
                if callee::C_OV_STATE_HUD1_P_DRAW_PROGRESS_METER
                    .call(c, 0x001f03c8)
                    .is_err()
                {
                    return;
                }
                let t = true;

                if t {
                    pc = 0x001f03e8;
                    continue;
                }
                pc = 0x001f03d0;
                continue;
            }
            0x001f03d0 => {
                c.cycles += 6;
                c.g[T5][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x338)).lw(c);
                c.g[T6][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x334)).lw(c);
                c.g[A1][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x340)).lw(c);
                c.g[A0][0] = sx((c.g[T5][0] as u32).wrapping_add(0x8));
                c.g[A2][0] = (0u64 < c.g[T6][0]) as u64;
                if callee::C_OV_STATE_HUD1_P_DRAW_PROGRESS_METER_MP
                    .call(c, 0x001f03e8)
                    .is_err()
                {
                    return;
                }
                pc = 0x001f03e8;
                continue;
            }
            0x001f03e8 => {
                c.cycles += 2;
                let t = c.g[FP][0] == 0u64;
                c.g[A2][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x340)).lw(c);
                if t {
                    pc = 0x001f0404;
                    continue;
                }
                pc = 0x001f03f0;
                continue;
            }
            0x001f03f0 => {
                c.cycles += 5;
                c.mov_s(12, 29);
                c.g[A3][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x334)).lw(c);
                c.g[A0][0] = c.g[S6][0];
                c.g[A1][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x324)).lw(c);
                if callee::C_OV_STATE_HUD1_P_DRAW_COLLECTED_COUNT
                    .call(c, 0x001f0404)
                    .is_err()
                {
                    return;
                }
                pc = 0x001f0404;
                continue;
            }
            0x001f0404 => {
                c.cycles += 6;
                c.g[V0][0] = 0x400000;
                c.g[V1][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x348)).lw(c);
                c.g[V0][0] = c.g[V0][0] | 0x3c00;
                c.g[V0][0] = c.g[V1][0] & c.g[V0][0];
                let t = c.g[V0][0] == 0u64;
                c.g[V0][0] = 0x400000;
                if t {
                    pc = 0x001f07b0;
                    continue;
                }
                pc = 0x001f041c;
                continue;
            }
            0x001f041c => {
                c.cycles += 3;
                c.g[V0][0] = c.g[V1][0] & c.g[V0][0];
                let t = c.g[V0][0] == 0u64;
                c.g[A1][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x324)).lw(c);
                if t {
                    pc = 0x001f0430;
                    continue;
                }
                pc = 0x001f0428;
                continue;
            }
            0x001f0428 => {
                c.cycles += 2;
                c.g[A0][0] = c.g[S6][0];
                if callee::C_OV_STATE_HUD1_P_DRAW_MISSION_STATUS
                    .call(c, 0x001f0430)
                    .is_err()
                {
                    return;
                }
                pc = 0x001f0430;
                continue;
            }
            0x001f0430 => {
                c.cycles += 5;
                c.g[A0][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x348)).lw(c);
                c.g[S1][0] = 0x30;
                c.g[V0][0] = c.g[A0][0] & 0x400;
                let t = c.g[V0][0] == 0u64;
                c.g[S2][0] = Addr((c.g[GP][0] as u32).wrapping_add(0xce8)).lw(c);
                if t {
                    pc = 0x001f049c;
                    continue;
                }
                pc = 0x001f0444;
                continue;
            }
            0x001f0444 => {
                c.cycles += 3;
                c.g[A2][0] = Addr((c.g[S2][0] as u32).wrapping_add(0xc)).lw(c);
                let t = (c.g[A2][0] as i64) < 0;
                c.g[S0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x50));
                if t {
                    pc = 0x001f049c;
                    continue;
                }
                pc = 0x001f0450;
                continue;
            }
            0x001f0450 => {
                c.cycles += 19;
                c.g[A1][0] = 0x470000;
                c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x1420));
                c.g[A0][0] = c.g[S0][0];
                if callee::SPRINTF_2.call(c, 0x001f0460).is_err() {
                    return;
                }
                c.g[S1][0] = 0x31;
                c.g[A1][0] = Addr((c.g[S6][0] as u32).wrapping_add(0x42c)).lw(c);
                c.g[V1][0] = 0x7f;
                c.g[A2][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x324)).lw(c);
                c.g[T0][0] = c.g[S0][0];
                Addr((c.g[SP][0] as u32).wrapping_add(0x18)).sw(c, c.g[V1][0]);
                c.g[A0][0] = c.g[S6][0];
                Addr(c.g[SP][0] as u32).sw(c, 0u64);
                c.g[A3][0] = 0x30;
                Addr((c.g[SP][0] as u32).wrapping_add(0x8)).sw(c, 0u64);
                c.g[T1][0] = 0u64;
                Addr((c.g[SP][0] as u32).wrapping_add(0x10)).sw(c, c.g[V1][0]);
                c.g[T2][0] = 0u64;
                c.g[T3][0] = 0u64;
                if callee::HUD_DRAW_TEXT_ELEM.call(c, 0x001f049c).is_err() {
                    return;
                }
                pc = 0x001f049c;
                continue;
            }
            0x001f049c => {
                c.cycles += 4;
                c.g[A1][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x348)).lw(c);
                c.g[V0][0] = c.g[A1][0] & 0x800;
                let t = c.g[V0][0] == 0u64;
                c.g[S0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x50));
                if t {
                    pc = 0x001f0500;
                    continue;
                }
                pc = 0x001f04ac;
                continue;
            }
            0x001f04ac => {
                c.cycles += 21;
                c.g[A2][0] = Addr((c.g[S2][0] as u32).wrapping_add(0x14)).lw(c);
                c.g[A3][0] = Addr((c.g[S2][0] as u32).wrapping_add(0x18)).lw(c);
                c.g[A1][0] = 0x470000;
                c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x1410));
                c.g[A0][0] = c.g[S0][0];
                if callee::SPRINTF_2.call(c, 0x001f04c4).is_err() {
                    return;
                }
                c.g[A1][0] = Addr((c.g[S6][0] as u32).wrapping_add(0x42c)).lw(c);
                c.g[V1][0] = 0x7f;
                c.g[A3][0] = c.g[S1][0];
                c.g[A2][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x324)).lw(c);
                Addr((c.g[SP][0] as u32).wrapping_add(0x18)).sw(c, c.g[V1][0]);
                c.g[T0][0] = c.g[S0][0];
                Addr(c.g[SP][0] as u32).sw(c, 0u64);
                c.g[A0][0] = c.g[S6][0];
                Addr((c.g[SP][0] as u32).wrapping_add(0x8)).sw(c, 0u64);
                c.g[T1][0] = 0u64;
                Addr((c.g[SP][0] as u32).wrapping_add(0x10)).sw(c, c.g[V1][0]);
                c.g[T2][0] = 0u64;
                c.g[T3][0] = 0u64;
                c.g[S1][0] = sx((c.g[S1][0] as u32).wrapping_add(0x1));
                if callee::HUD_DRAW_TEXT_ELEM.call(c, 0x001f0500).is_err() {
                    return;
                }
                pc = 0x001f0500;
                continue;
            }
            0x001f0500 => {
                c.cycles += 4;
                c.g[A2][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x348)).lw(c);
                c.g[V0][0] = c.g[A2][0] & 0x1000;
                let t = c.g[V0][0] == 0u64;
                c.g[V1][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x348)).lw(c);
                if t {
                    pc = 0x001f05a4;
                    continue;
                }
                pc = 0x001f0510;
                continue;
            }
            0x001f0510 => {
                c.cycles += 37;
                c.g[A0][0] = c.g[S2][0];
                if callee::W_SCRIPT_MAN_GET_HUD_TARGET_HEIGHT
                    .call(c, 0x001f0518)
                    .is_err()
                {
                    return;
                }
                c.lwc1(1, (c.g[GP][0] as u32).wrapping_sub(0x55ac));
                c.g[S0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x50));
                c.g[AT][0] = 0x42c80000;
                c.mtc1(1, 3);
                c.g[A1][0] = 0x470000;
                c.mul_s(0, 0, 1);
                c.g[AT][0] = 0x3f000000;
                c.mtc1(1, 2);
                c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x1400));
                c.cvt_w_s(1, 0);
                c.mfc1(6, 1);
                c.mtc1(6, 1);
                c.cvt_s_w(1, 1);
                c.sub_s(0, 0, 1);
                c.mul_s(0, 0, 3);
                c.add_s(0, 0, 2);
                c.cvt_w_s(1, 0);
                c.mfc1(7, 1);
                c.g[A0][0] = c.g[S0][0];
                if callee::SPRINTF_2.call(c, 0x001f0568).is_err() {
                    return;
                }
                c.g[A1][0] = Addr((c.g[S6][0] as u32).wrapping_add(0x42c)).lw(c);
                c.g[V1][0] = 0x7f;
                c.g[A2][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x324)).lw(c);
                c.g[A3][0] = c.g[S1][0];
                Addr((c.g[SP][0] as u32).wrapping_add(0x18)).sw(c, c.g[V1][0]);
                c.g[T0][0] = c.g[S0][0];
                Addr(c.g[SP][0] as u32).sw(c, 0u64);
                c.g[A0][0] = c.g[S6][0];
                Addr((c.g[SP][0] as u32).wrapping_add(0x8)).sw(c, 0u64);
                c.g[T1][0] = 0u64;
                Addr((c.g[SP][0] as u32).wrapping_add(0x10)).sw(c, c.g[V1][0]);
                c.g[T2][0] = 0u64;
                c.g[T3][0] = 0u64;
                if callee::HUD_DRAW_TEXT_ELEM.call(c, 0x001f05a0).is_err() {
                    return;
                }
                c.g[V1][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x348)).lw(c);
                pc = 0x001f05a4;
                continue;
            }
            0x001f05a4 => {
                c.cycles += 3;
                c.g[V0][0] = c.g[V1][0] & 0x2000;
                let t = c.g[V0][0] == 0u64;
                c.g[A1][0] = sx((c.g[S2][0] as u32).wrapping_add(0x38));
                if t {
                    pc = 0x001f07b0;
                    continue;
                }
                pc = 0x001f05b0;
                continue;
            }
            0x001f05b0 => {
                c.cycles += 32;
                c.g[S1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x50));
                c.g[A0][0] = c.g[S1][0];
                c.g[A2][0] = 0x80;
                if callee::TRICK_BUILD_NAME.call(c, 0x001f05c0).is_err() {
                    return;
                }
                c.g[S2][0] = 0x1000000;
                c.g[A0][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x324)).lw(c);
                c.g[A1][0] = sx((c.g[SP][0] as u32).wrapping_add(0xd0));
                c.g[A2][0] = 0u64;
                c.g[S7][0] = 0x1000000;
                c.g[S0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x72c));
                c.g[A0][0] = c.g[S0][0];
                c.g[S5][0] = c.g[S0][0];
                if callee::HUD_GET_ELEM_SIZE_2.call(c, 0x001f05e4).is_err() {
                    return;
                }
                c.g[A1][0] = sx((c.g[SP][0] as u32).wrapping_add(0xe0));
                c.g[A0][0] = c.g[S0][0];
                if callee::HUD_GET_ELEM_POS_2.call(c, 0x001f05f0).is_err() {
                    return;
                }
                c.g[A0][0] = c.g[S0][0];
                c.g[A1][0] = sx((c.g[SP][0] as u32).wrapping_add(0xf0));
                if callee::HUD_GET_ELEM_SCALE.call(c, 0x001f05fc).is_err() {
                    return;
                }
                c.g[V0][0] = Addr((c.g[S6][0] as u32).wrapping_add(0x42c)).lw(c);
                c.g[FP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x30));
                c.lwc1(1, (c.g[SP][0] as u32).wrapping_add(0xf0));
                c.g[S4][0] = sx((c.g[SP][0] as u32).wrapping_add(0x200));
                c.lwc1(0, (c.g[V0][0] as u32).wrapping_add(0x30));
                c.g[A1][0] = c.g[S1][0];
                c.lwc1(2, (c.g[V0][0] as u32).wrapping_add(0x34));
                c.g[S0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x100));
                c.mul_s(0, 0, 1);
                c.swc1(0, (c.g[V0][0] as u32).wrapping_add(0x38));
                c.lwc1(1, (c.g[SP][0] as u32).wrapping_add(0xf4));
                c.mul_s(2, 2, 1);
                c.swc1(2, (c.g[V0][0] as u32).wrapping_add(0x3c));
                pc = 0x001f0630;
                continue;
            }
            0x001f0630 => {
                c.cycles += 12;
                c.g[A0][0] = Addr((c.g[S6][0] as u32).wrapping_add(0x42c)).lw(c);
                c.g[A2][0] = c.g[S0][0];
                c.lwc1(13, (c.g[SP][0] as u32).wrapping_add(0xd0));
                c.g[A3][0] = 0x32;
                c.lwc1(12, (c.g[A0][0] as u32).wrapping_add(0x38));
                c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x32));
                if callee::FONT_FIND_LINE_BREAK.call(c, 0x001f064c).is_err() {
                    return;
                }
                c.g[V1][0] = c.g[S2][0];
                c.g[A1][0] = c.g[V0][0];
                c.g[S3][0] = sx(((c.g[V1][0] as u32) as i32 >> 24) as u32);
                let t = c.g[A1][0] != 0u64;
                c.g[S2][0] = sx((c.g[S2][0] as u32).wrapping_add(c.g[S7][0] as u32));
                if t {
                    if back_edge_unwinds(c, 0x001f0630) {
                        return;
                    }
                    pc = 0x001f0630;
                    continue;
                }
                pc = 0x001f0660;
                continue;
            }
            0x001f0660 => {
                c.cycles += 41;
                c.g[A1][0] = c.g[S4][0];
                c.g[A0][0] = c.g[S5][0];
                if callee::HUD_GET_ELEM_COLOR_2.call(c, 0x001f066c).is_err() {
                    return;
                }
                c.g[V0][0] = Addr((c.g[S6][0] as u32).wrapping_add(0x42c)).lw(c);
                c.g[A2][0] = 0xfffffffffffffc1f;
                c.mtc1(19, 13);
                c.cvt_s_w(13, 13);
                c.g[AT][0] = 0x3f800000;
                c.mtc1(1, 14);
                c.ldl(5, (c.g[SP][0] as u32).wrapping_add(0x207));
                c.ldr(5, (c.g[SP][0] as u32).wrapping_add(0x200));
                c.ldl(7, (c.g[SP][0] as u32).wrapping_add(0x20f));
                c.ldr(7, (c.g[SP][0] as u32).wrapping_add(0x208));
                c.sdl(5, (c.g[V0][0] as u32).wrapping_add(0x47));
                c.sdr(5, (c.g[V0][0] as u32).wrapping_add(0x40));
                c.sdl(7, (c.g[V0][0] as u32).wrapping_add(0x4f));
                c.sdr(7, (c.g[V0][0] as u32).wrapping_add(0x48));
                c.g[A0][0] = c.g[S6][0];
                c.g[V0][0] = Addr((c.g[GP][0] as u32).wrapping_sub(0x854)).lw(c);
                c.g[T2][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x324)).lw(c);
                c.g[A1][0] = Addr((c.g[V0][0] as u32).wrapping_add(0xe84)).lw(c);
                c.g[V1][0] = Addr((c.g[T2][0] as u32).wrapping_add(0x74e)).lb(c);
                c.g[V0][0] = Addr((c.g[A1][0] as u32).wrapping_add(0x8)).lw(c);
                c.g[V1][0] = sx((c.g[V1][0] as u32) << 5);
                c.g[V1][0] = c.g[V1][0] & 0x3e0;
                c.g[V0][0] = c.g[V0][0] & c.g[A2][0];
                c.g[V0][0] = c.g[V0][0] | c.g[V1][0];
                Addr((c.g[A1][0] as u32).wrapping_add(0x8)).sw(c, c.g[V0][0]);
                c.g[V1][0] = Addr((c.g[S6][0] as u32).wrapping_add(0x42c)).lw(c);
                c.lwc1(2, (c.g[SP][0] as u32).wrapping_add(0xf4));
                c.lwc1(0, (c.g[V1][0] as u32).wrapping_add(0x14));
                c.cvt_s_w(0, 0);
                c.lwc1(1, (c.g[V1][0] as u32).wrapping_add(0x34));
                c.lwc1(12, (c.g[SP][0] as u32).wrapping_add(0xe4));
                c.g[A1][0] = Addr((c.g[T2][0] as u32).wrapping_add(0x74d)).lb(c);
                c.mul_s(0, 0, 1);
                c.mul_s(21, 0, 2);
                c.mul_s(13, 21, 13);
                if callee::HUD_ALIGN_Y.call(c, 0x001f06fc).is_err() {
                    return;
                }
                let t = (c.g[S3][0] as i64) <= 0;
                c.mov_s(20, 0);
                if t {
                    pc = 0x001f078c;
                    continue;
                }
                pc = 0x001f0704;
                continue;
            }
            0x001f0704 => {
                c.cycles += 5;
                c.g[S1][0] = sx((c.g[FP][0] as u32).wrapping_add(0xd0));
                c.g[S2][0] = 0x1000000;
                c.g[S0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x100));
                c.g[S4][0] = 0x1000000;
                pc = 0x001f0718;
                continue;
            }
            0x001f0718 => {
                c.cycles += 29;
                c.g[A0][0] = Addr((c.g[S6][0] as u32).wrapping_add(0x42c)).lw(c);
                c.g[A1][0] = c.g[S1][0];
                c.g[A3][0] = 0u64;
                c.g[A2][0] = 0u64;
                c.lwc1(12, (c.g[A0][0] as u32).wrapping_add(0x38));
                c.g[S1][0] = sx((c.g[S1][0] as u32).wrapping_add(0x32));
                c.lwc1(13, (c.g[A0][0] as u32).wrapping_add(0x3c));
                if callee::FONT_MEASURE_TEXT.call(c, 0x001f0738).is_err() {
                    return;
                }
                c.g[T3][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x324)).lw(c);
                c.mov_s(13, 0);
                c.lwc1(12, (c.g[SP][0] as u32).wrapping_add(0xe0));
                c.g[A0][0] = c.g[S6][0];
                c.g[A1][0] = Addr((c.g[T3][0] as u32).wrapping_add(0x74c)).lb(c);
                c.g[AT][0] = 0x3f800000;
                c.mtc1(1, 14);
                c.g[A2][0] = 0u64;
                if callee::HUD_ALIGN_X.call(c, 0x001f075c).is_err() {
                    return;
                }
                c.g[A0][0] = Addr((c.g[S6][0] as u32).wrapping_add(0x42c)).lw(c);
                c.mov_s(13, 20);
                c.g[A1][0] = c.g[S0][0];
                c.mov_s(12, 0);
                if callee::FONT_DRAW_TEXT_2.call(c, 0x001f0770).is_err() {
                    return;
                }
                c.add_s(20, 20, 21);
                c.g[V0][0] = c.g[S2][0];
                c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x32));
                c.g[V0][0] = sx(((c.g[V0][0] as u32) as i32 >> 24) as u32);
                c.g[V0][0] = ((c.g[V0][0] as i64) < (c.g[S3][0] as i64)) as u64;
                let t = c.g[V0][0] != 0u64;
                c.g[S2][0] = sx((c.g[S2][0] as u32).wrapping_add(c.g[S4][0] as u32));
                if t {
                    if back_edge_unwinds(c, 0x001f0718) {
                        return;
                    }
                    pc = 0x001f0718;
                    continue;
                }
                pc = 0x001f078c;
                continue;
            }
            0x001f078c => {
                c.cycles += 9;
                c.g[V0][0] = Addr((c.g[S6][0] as u32).wrapping_add(0x42c)).lw(c);
                c.lwc1(1, (c.g[SP][0] as u32).wrapping_add(0x30));
                c.lwc1(0, (c.g[V0][0] as u32).wrapping_add(0x30));
                c.lwc1(2, (c.g[V0][0] as u32).wrapping_add(0x34));
                c.mul_s(0, 0, 1);
                c.swc1(0, (c.g[V0][0] as u32).wrapping_add(0x38));
                c.lwc1(1, (c.g[SP][0] as u32).wrapping_add(0x34));
                c.mul_s(2, 2, 1);
                c.swc1(2, (c.g[V0][0] as u32).wrapping_add(0x3c));
                pc = 0x001f07b0;
                continue;
            }
            0x001f07b0 => {
                c.cycles += 1;
                c.g[T4][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x370)).lw(c);
                pc = 0x001f07b4;
                continue;
            }
            0x001f07b4 => {
                c.cycles += 5;
                c.g[V0][0] = sx((c.g[T4][0] as u32) << 24);
                c.g[V0][0] = sx(((c.g[V0][0] as u32) as i32 >> 24) as u32);
                c.g[V1][0] = ((c.g[V0][0] as i64) < 2i64) as u64;
                let t = c.g[V1][0] == 0u64;
                Addr((c.g[SP][0] as u32).wrapping_add(0x334)).sw(c, c.g[V0][0]);
                if t {
                    pc = 0x001f07ec;
                    continue;
                }
                pc = 0x001f07c8;
                continue;
            }
            0x001f07c8 => {
                c.cycles += 9;
                c.g[T5][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x334)).lw(c);
                c.g[V0][0] = 0x8c;
                c.mult(0, 2, 13, 2);
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x48));
                c.g[V0][0] = sx((c.g[S6][0] as u32).wrapping_add(c.g[V0][0] as u32));
                Addr((c.g[SP][0] as u32).wrapping_add(0x338)).sw(c, c.g[V0][0]);
                c.g[V1][0] = Addr(c.g[V0][0] as u32).lw(c);

                if (c.g[V1][0] as i64) >= 0 {
                    Addr((c.g[SP][0] as u32).wrapping_add(0x33c)).sw(c, 0u64);
                    if back_edge_unwinds(c, 0x001ecab8) {
                        return;
                    }
                    pc = 0x001ecab8;
                    continue;
                }
                pc = 0x001f07ec;
                continue;
            }
            0x001f07ec => {
                c.cycles += 1;
                c.g[V1][0] = Addr((c.g[S6][0] as u32).wrapping_add(0x3c4)).lw(c);
                pc = 0x001f07f0;
                continue;
            }
            0x001f07f0 => {
                c.cycles += 3;
                c.g[V0][0] = 0x50;
                let t = c.g[V1][0] == c.g[V0][0];
                c.g[V0][0] = 0x8;
                if t {
                    pc = 0x001f0a38;
                    continue;
                }
                pc = 0x001f07fc;
                continue;
            }
            0x001f07fc => {
                c.cycles += 2;
                let t = c.g[V1][0] == c.g[V0][0];
                c.g[V0][0] = 0x3a;
                if t {
                    pc = 0x001f0814;
                    continue;
                }
                pc = 0x001f0804;
                continue;
            }
            0x001f0804 => {
                c.cycles += 2;
                let t = c.g[V1][0] == c.g[V0][0];
                c.g[V1][0] = Addr((c.g[GP][0] as u32).wrapping_sub(0x204)).lw(c);
                if t {
                    pc = 0x001f0928;
                    continue;
                }
                pc = 0x001f080c;
                continue;
            }
            0x001f080c => {
                c.cycles += 2;
                let t = true;

                if t {
                    pc = 0x001f0bc8;
                    continue;
                }
                pc = 0x001f0814;
                continue;
            }
            0x001f0814 => {
                c.cycles += 69;
                c.g[T6][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x324)).lw(c);
                c.g[S3][0] = sx((c.g[SP][0] as u32).wrapping_add(0x50));
                c.g[S5][0] = Addr((c.g[S6][0] as u32).wrapping_add(0x434)).lw(c);
                c.g[A1][0] = c.g[S3][0];
                c.g[S0][0] = sx((c.g[T6][0] as u32).wrapping_add(0x120));
                c.lwc1(20, (c.g[GP][0] as u32).wrapping_sub(0x55a8));
                c.g[A0][0] = c.g[S0][0];
                if callee::HUD_GET_ELEM_POS_2.call(c, 0x001f0834).is_err() {
                    return;
                }
                c.g[S2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x70));
                c.g[A2][0] = c.g[S5][0];
                c.g[A0][0] = c.g[S0][0];
                c.g[A1][0] = c.g[S2][0];
                if callee::HUD_GET_ELEM_SIZE_2.call(c, 0x001f0848).is_err() {
                    return;
                }
                c.g[S1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x80));
                c.g[A0][0] = c.g[S0][0];
                c.g[A1][0] = c.g[S1][0];
                if callee::HUD_GET_ELEM_SCALE.call(c, 0x001f0858).is_err() {
                    return;
                }
                c.lwc1(0, (c.g[S6][0] as u32).wrapping_add(0x3c0));
                c.g[S4][0] = sx((c.g[SP][0] as u32).wrapping_add(0x60));
                c.lwc1(3, (c.g[GP][0] as u32).wrapping_sub(0x55a4));
                c.g[A2][0] = c.g[S3][0];
                c.mul_s(0, 0, 20);
                c.lwc1(2, (c.g[SP][0] as u32).wrapping_add(0x70));
                c.lwc1(1, (c.g[SP][0] as u32).wrapping_add(0x74));
                c.g[A3][0] = c.g[S2][0];
                c.g[V0][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x324)).lw(c);
                c.g[T0][0] = c.g[S1][0];
                c.add_s(0, 0, 3);
                c.g[T3][0] = 0u64;
                c.g[A0][0] = c.g[S6][0];
                c.g[A1][0] = c.g[S4][0];
                c.mul_s(1, 1, 0);
                c.mul_s(2, 2, 0);
                c.swc1(1, (c.g[SP][0] as u32).wrapping_add(0x74));
                c.swc1(2, (c.g[SP][0] as u32).wrapping_add(0x70));
                c.g[T1][0] = Addr((c.g[V0][0] as u32).wrapping_add(0x140)).lb(c);
                c.g[T2][0] = Addr((c.g[V0][0] as u32).wrapping_add(0x141)).lb(c);
                if callee::HUD_ALIGN_ELEM_POS_2.call(c, 0x001f08ac).is_err() {
                    return;
                }
                c.g[A0][0] = c.g[S0][0];
                c.g[A1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x90));
                if callee::HUD_GET_ELEM_COLOR_2.call(c, 0x001f08b8).is_err() {
                    return;
                }
                c.lwc1(0, (c.g[S6][0] as u32).wrapping_add(0x3c0));
                c.g[T3][0] = 0xfffffffffffffc1f;
                c.lwc1(2, (c.g[GP][0] as u32).wrapping_sub(0x55a0));
                c.g[A1][0] = c.g[S5][0];
                c.sub_s(0, 0, 20);
                c.g[AT][0] = 0x3f800000;
                c.mtc1(1, 1);
                c.g[V1][0] = Addr((c.g[GP][0] as u32).wrapping_sub(0x854)).lw(c);
                c.g[A2][0] = c.g[S4][0];
                c.g[A3][0] = c.g[S2][0];
                c.g[T0][0] = c.g[S1][0];
                c.mul_s(0, 0, 2);
                c.g[A0][0] = c.g[S6][0];
                c.g[T1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x90));
                c.sub_s(1, 1, 0);
                c.swc1(1, (c.g[SP][0] as u32).wrapping_add(0x90));
                c.g[T2][0] = Addr((c.g[V1][0] as u32).wrapping_add(0xe84)).lw(c);
                c.g[V1][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x324)).lw(c);
                c.g[V0][0] = Addr((c.g[V1][0] as u32).wrapping_add(0x142)).lb(c);
                c.g[V1][0] = Addr((c.g[T2][0] as u32).wrapping_add(0x8)).lw(c);
                c.g[V0][0] = sx((c.g[V0][0] as u32) << 5);
                c.g[V1][0] = c.g[V1][0] & c.g[T3][0];
                c.g[V0][0] = c.g[V0][0] & 0x3e0;
                c.g[V1][0] = c.g[V1][0] | c.g[V0][0];
                Addr((c.g[T2][0] as u32).wrapping_add(0x8)).sw(c, c.g[V1][0]);
                if callee::HUD_DRAW_SPRITE_2.call(c, 0x001f0920).is_err() {
                    return;
                }
                let t = true;
                c.g[V1][0] = Addr((c.g[GP][0] as u32).wrapping_sub(0x204)).lw(c);
                if t {
                    pc = 0x001f0bc8;
                    continue;
                }
                pc = 0x001f0928;
                continue;
            }
            0x001f0928 => {
                c.cycles += 8;
                c.lwc1(2, (c.g[S6][0] as u32).wrapping_add(0x3c0));
                c.lwc1(3, (c.g[GP][0] as u32).wrapping_sub(0x559c));
                c.g[AT][0] = 0x3f800000;
                c.mtc1(1, 20);
                c.c_lt_s(3, 2);

                if !c.fcc() {
                    c.mul_s(0, 2, 3);
                    pc = 0x001f095c;
                    continue;
                }
                pc = 0x001f0948;
                continue;
            }
            0x001f0948 => {
                c.cycles += 5;
                c.sub_s(0, 2, 3);
                c.lwc1(1, (c.g[GP][0] as u32).wrapping_sub(0x5598));
                c.mul_s(0, 0, 1);
                c.sub_s(20, 20, 0);
                c.mul_s(0, 2, 3);
                pc = 0x001f095c;
                continue;
            }
            0x001f095c => {
                c.cycles += 32;
                c.lwc1(1, (c.g[GP][0] as u32).wrapping_sub(0x5594));
                c.g[A1][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x324)).lw(c);
                c.g[S1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x50));
                c.g[S0][0] = 0x470000;
                c.g[S2][0] = 0x7f;
                c.add_s(0, 0, 1);
                c.g[A0][0] = sx((c.g[A1][0] as u32).wrapping_add(0x828));
                c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_sub(0x13e8));
                c.g[A1][0] = c.g[S1][0];
                c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0x64));
                c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0x60));
                if callee::HUD_GET_ELEM_COLOR_2.call(c, 0x001f098c).is_err() {
                    return;
                }
                c.lwc1(0, (c.g[SP][0] as u32).wrapping_add(0x50));
                c.g[S3][0] = sx((c.g[SP][0] as u32).wrapping_add(0x60));
                c.g[A1][0] = Addr((c.g[S6][0] as u32).wrapping_add(0x42c)).lw(c);
                c.g[T0][0] = c.g[S0][0];
                c.mul_s(0, 0, 20);
                c.g[A2][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x324)).lw(c);
                Addr(c.g[SP][0] as u32).sw(c, c.g[S1][0]);
                c.g[A0][0] = c.g[S6][0];
                Addr((c.g[SP][0] as u32).wrapping_add(0x8)).sw(c, 0u64);
                c.g[A3][0] = 0x3a;
                Addr((c.g[SP][0] as u32).wrapping_add(0x10)).sw(c, c.g[S2][0]);
                c.g[T1][0] = 0u64;
                c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0x50));
                c.g[T2][0] = c.g[S3][0];
                Addr((c.g[SP][0] as u32).wrapping_add(0x18)).sw(c, c.g[S2][0]);
                c.g[T3][0] = 0u64;
                if callee::HUD_DRAW_TEXT_ELEM.call(c, 0x001f09d0).is_err() {
                    return;
                }
                c.g[V0][0] = Addr((c.g[S6][0] as u32).wrapping_add(0x3c8)).lw(c);
                let t = (c.g[V0][0] as i64) <= 0;
                c.g[A2][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x324)).lw(c);
                if t {
                    pc = 0x001f0bc4;
                    continue;
                }
                pc = 0x001f09dc;
                continue;
            }
            0x001f09dc => {
                c.cycles += 23;
                c.g[A1][0] = c.g[S1][0];
                c.g[A0][0] = sx((c.g[A2][0] as u32).wrapping_add(0x84c));
                if callee::HUD_GET_ELEM_COLOR_2.call(c, 0x001f09e8).is_err() {
                    return;
                }
                c.lwc1(0, (c.g[SP][0] as u32).wrapping_add(0x50));
                c.g[A0][0] = Addr((c.g[S6][0] as u32).wrapping_add(0x3c8)).lw(c);
                c.mul_s(0, 0, 20);
                c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0x50));
                if callee::FE_FORMAT_MONEY.call(c, 0x001f09fc).is_err() {
                    return;
                }
                c.g[A1][0] = Addr((c.g[S6][0] as u32).wrapping_add(0x42c)).lw(c);
                c.g[T0][0] = c.g[V0][0];
                c.g[A2][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x324)).lw(c);
                c.g[T2][0] = c.g[S3][0];
                Addr(c.g[SP][0] as u32).sw(c, c.g[S1][0]);
                c.g[A0][0] = c.g[S6][0];
                Addr((c.g[SP][0] as u32).wrapping_add(0x18)).sw(c, c.g[S2][0]);
                c.g[A3][0] = 0x3b;
                Addr((c.g[SP][0] as u32).wrapping_add(0x8)).sw(c, 0u64);
                c.g[T1][0] = 0u64;
                Addr((c.g[SP][0] as u32).wrapping_add(0x10)).sw(c, c.g[S2][0]);
                c.g[T3][0] = 0u64;
                if callee::HUD_DRAW_TEXT_ELEM.call(c, 0x001f0a30).is_err() {
                    return;
                }
                let t = true;
                c.g[V1][0] = Addr((c.g[GP][0] as u32).wrapping_sub(0x204)).lw(c);
                if t {
                    pc = 0x001f0bc8;
                    continue;
                }
                pc = 0x001f0a38;
                continue;
            }
            0x001f0a38 => {
                c.cycles += 6;
                c.g[V0][0] = Addr((c.g[GP][0] as u32).wrapping_sub(0x848)).lw(c);
                c.g[V1][0] = Addr((c.g[V0][0] as u32).wrapping_add(0x84)).lw(c);
                c.g[A0][0] = Addr((c.g[V1][0] as u32).wrapping_add(0xc)).lw(c);
                c.g[A0][0] = Addr((c.g[A0][0] as u32).wrapping_add(0x1c)).lw(c);
                let t = (c.g[A0][0] as i64) <= 0;
                c.g[V0][0] = 0x3c;
                if t {
                    pc = 0x001f0bc4;
                    continue;
                }
                pc = 0x001f0a50;
                continue;
            }
            0x001f0a50 => {
                c.cycles += 5;
                c.lwc1(1, (c.g[GP][0] as u32).wrapping_sub(0x5590));
                c.div(0, 4, 2);
                c.lwc1(2, (c.g[GP][0] as u32).wrapping_sub(0x558c));

                if c.g[V0][0] == 0u64 {
                    pc = 0x001f0a64;
                    continue;
                }
                pc = 0x001f0a64;
                continue;
            }
            0x001f0a64 => {
                c.cycles += 17;
                c.g[V1][0] = 0x3c;
                c.g[AT][0] = 0x3f800000;
                c.mtc1(1, 21);
                c.g[A0][0] = c.hi[0];
                c.g[A1][0] = c.lo[0];
                c.mtc1(4, 0);
                c.cvt_s_w(0, 0);
                c.g[A0][0] = (0u64 < c.g[A0][0]) as u64;
                c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(c.g[A1][0] as u32));
                c.mul_s(20, 0, 1);
                c.g[V0][0] = sx((c.g[A0][0] as u32) << 2);
                c.g[V0][0] = sx((c.g[S6][0] as u32).wrapping_add(c.g[V0][0] as u32));
                c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x8));
                c.c_lt_s(20, 2);
                let t = !c.fcc();
                c.g[S5][0] = Addr((c.g[V0][0] as u32).wrapping_add(0x434)).lw(c);
                if t {
                    pc = 0x001f0ab8;
                    continue;
                }
                pc = 0x001f0aa8;
                continue;
            }
            0x001f0aa8 => {
                c.cycles += 4;
                c.g[AT][0] = 0x41200000;
                c.mtc1(1, 0);
                let t = true;
                c.mul_s(21, 20, 0);
                if t {
                    pc = 0x001f0adc;
                    continue;
                }
                pc = 0x001f0ab8;
                continue;
            }
            0x001f0ab8 => {
                c.cycles += 5;
                c.lwc1(0, (c.g[GP][0] as u32).wrapping_sub(0x5588));
                c.c_lt_s(0, 20);
                let t = !c.fcc();
                c.g[V0][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x324)).lw(c);
                if t {
                    pc = 0x001f0ae0;
                    continue;
                }
                pc = 0x001f0acc;
                continue;
            }
            0x001f0acc => {
                c.cycles += 4;
                c.sub_s(0, 20, 0);
                c.lwc1(1, (c.g[GP][0] as u32).wrapping_sub(0x5584));
                c.mul_s(0, 0, 1);
                c.sub_s(21, 21, 0);
                pc = 0x001f0adc;
                continue;
            }
            0x001f0adc => {
                c.cycles += 1;
                c.g[V0][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x324)).lw(c);
                pc = 0x001f0ae0;
                continue;
            }
            0x001f0ae0 => {
                c.cycles += 57;
                c.g[S0][0] = 0x24;
                c.g[S3][0] = sx((c.g[SP][0] as u32).wrapping_add(0x50));
                c.lo[0] = c.g[V0][0];
                c.g[A1][0] = c.g[S3][0];
                c.madd(0, 16, 4, 16);
                c.g[A0][0] = c.g[S0][0];
                if callee::HUD_GET_ELEM_POS_2.call(c, 0x001f0afc).is_err() {
                    return;
                }
                c.g[S2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x70));
                c.g[A2][0] = c.g[S5][0];
                c.g[A0][0] = c.g[S0][0];
                c.g[A1][0] = c.g[S2][0];
                if callee::HUD_GET_ELEM_SIZE_2.call(c, 0x001f0b10).is_err() {
                    return;
                }
                c.g[S1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x80));
                c.g[A0][0] = c.g[S0][0];
                c.g[A1][0] = c.g[S1][0];
                if callee::HUD_GET_ELEM_SCALE.call(c, 0x001f0b20).is_err() {
                    return;
                }
                c.lwc1(0, (c.g[GP][0] as u32).wrapping_sub(0x5580));
                c.g[S4][0] = sx((c.g[SP][0] as u32).wrapping_add(0x60));
                c.lwc1(3, (c.g[GP][0] as u32).wrapping_sub(0x557c));
                c.g[A2][0] = c.g[S3][0];
                c.mul_s(0, 20, 0);
                c.lwc1(2, (c.g[SP][0] as u32).wrapping_add(0x70));
                c.lwc1(1, (c.g[SP][0] as u32).wrapping_add(0x74));
                c.g[A3][0] = c.g[S2][0];
                c.g[T0][0] = c.g[S1][0];
                c.g[T3][0] = 0u64;
                c.add_s(0, 0, 3);
                c.g[A0][0] = c.g[S6][0];
                c.g[A1][0] = c.g[S4][0];
                c.mul_s(1, 1, 0);
                c.mul_s(2, 2, 0);
                c.swc1(1, (c.g[SP][0] as u32).wrapping_add(0x74));
                c.swc1(2, (c.g[SP][0] as u32).wrapping_add(0x70));
                c.g[T1][0] = Addr((c.g[S0][0] as u32).wrapping_add(0x20)).lb(c);
                c.g[T2][0] = Addr((c.g[S0][0] as u32).wrapping_add(0x21)).lb(c);
                if callee::HUD_ALIGN_ELEM_POS_2.call(c, 0x001f0b70).is_err() {
                    return;
                }
                c.g[A0][0] = c.g[S0][0];
                c.g[A1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x90));
                if callee::HUD_GET_ELEM_COLOR_2.call(c, 0x001f0b7c).is_err() {
                    return;
                }
                c.swc1(21, (c.g[SP][0] as u32).wrapping_add(0x90));
                c.g[T3][0] = 0xfffffffffffffc1f;
                c.g[V0][0] = Addr((c.g[GP][0] as u32).wrapping_sub(0x854)).lw(c);
                c.g[A1][0] = c.g[S5][0];
                c.g[V1][0] = Addr((c.g[S0][0] as u32).wrapping_add(0x22)).lb(c);
                c.g[A2][0] = c.g[S4][0];
                c.g[T2][0] = Addr((c.g[V0][0] as u32).wrapping_add(0xe84)).lw(c);
                c.g[A3][0] = c.g[S2][0];
                c.g[V1][0] = sx((c.g[V1][0] as u32) << 5);
                c.g[T0][0] = c.g[S1][0];
                c.g[V0][0] = Addr((c.g[T2][0] as u32).wrapping_add(0x8)).lw(c);
                c.g[V1][0] = c.g[V1][0] & 0x3e0;
                c.g[A0][0] = c.g[S6][0];
                c.g[T1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x90));
                c.g[V0][0] = c.g[V0][0] & c.g[T3][0];
                c.g[V0][0] = c.g[V0][0] | c.g[V1][0];
                Addr((c.g[T2][0] as u32).wrapping_add(0x8)).sw(c, c.g[V0][0]);
                if callee::HUD_DRAW_SPRITE_2.call(c, 0x001f0bc4).is_err() {
                    return;
                }
                pc = 0x001f0bc4;
                continue;
            }
            0x001f0bc4 => {
                c.cycles += 1;
                c.g[V1][0] = Addr((c.g[GP][0] as u32).wrapping_sub(0x204)).lw(c);
                pc = 0x001f0bc8;
                continue;
            }
            0x001f0bc8 => {
                c.cycles += 2;
                let t = c.g[V1][0] == 0u64;
                c.g[V0][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x330)).lw(c);
                if t {
                    pc = 0x001f0ea8;
                    continue;
                }
                pc = 0x001f0bd0;
                continue;
            }
            0x001f0bd0 => {
                c.cycles += 3;
                c.g[A0][0] = Addr((c.g[V1][0] as u32).wrapping_add(0x3fc)).lw(c);
                let t = (c.g[A0][0] as i64) <= 0;
                c.g[V0][0] = 0x3c;
                if t {
                    pc = 0x001f0d70;
                    continue;
                }
                pc = 0x001f0bdc;
                continue;
            }
            0x001f0bdc => {
                c.cycles += 6;
                c.g[V1][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x1));
                c.div(0, 4, 2);
                c.lwc1(2, (c.g[GP][0] as u32).wrapping_sub(0x5578));
                c.lwc1(1, (c.g[GP][0] as u32).wrapping_sub(0x5574));

                if c.g[V0][0] == 0u64 {
                    pc = 0x001f0bf4;
                    continue;
                }
                pc = 0x001f0bf4;
                continue;
            }
            0x001f0bf4 => {
                c.cycles += 11;
                c.g[AT][0] = 0x3f800000;
                c.mtc1(1, 21);
                c.g[A0][0] = c.hi[0];
                c.div(0, 3, 2);
                c.mtc1(4, 0);
                c.cvt_s_w(0, 0);
                c.mul_s(20, 0, 2);
                c.c_lt_s(20, 1);
                c.g[V1][0] = c.lo[0];
                let t = !c.fcc();
                c.g[S0][0] = sx((c.g[V1][0] as u32).wrapping_add(0x1));
                if t {
                    pc = 0x001f0c60;
                    continue;
                }
                pc = 0x001f0c20;
                continue;
            }
            0x001f0c20 => {
                c.cycles += 4;
                c.g[AT][0] = 0x41200000;
                c.mtc1(1, 0);
                let t = true;
                c.mul_s(21, 20, 0);
                if t {
                    pc = 0x001f0c84;
                    continue;
                }
                pc = 0x001f0c30;
                continue;
            }
            0x001f0c30 => {
                c.cycles += 12;
                c.g[A0][0] = 0x470000;
                c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x13a8));
                c.g[S1][0] = Addr((c.g[S0][0] as u32).wrapping_add(0x4)).lw(c);
                c.g[V0][0] = Addr((c.g[S1][0] as u32).wrapping_add(0x20)).lh(c);
                c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[V0][0] as u32));
                if callee::STR_HASH.call(c, 0x001f0c48).is_err() {
                    return;
                }
                c.g[V1][0] = Addr((c.g[S1][0] as u32).wrapping_add(0x24)).lw(c);
                c.g[A0][0] = c.g[S0][0];
                let t = c.g[V1][0] as u32;
                c.g[A1][0] = c.g[V0][0];
                if call_ptr(c, t, 0x001f0c58).is_err() {
                    return;
                }
                let t = true;
                c.g[T0][0] = c.g[V0][0];
                if t {
                    pc = 0x001f0e3c;
                    continue;
                }
                pc = 0x001f0c60;
                continue;
            }
            0x001f0c60 => {
                c.cycles += 5;
                c.lwc1(0, (c.g[GP][0] as u32).wrapping_sub(0x5570));
                c.c_lt_s(0, 20);
                let t = !c.fcc();
                c.g[V0][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x324)).lw(c);
                if t {
                    pc = 0x001f0c88;
                    continue;
                }
                pc = 0x001f0c74;
                continue;
            }
            0x001f0c74 => {
                c.cycles += 4;
                c.sub_s(0, 20, 0);
                c.lwc1(1, (c.g[GP][0] as u32).wrapping_sub(0x556c));
                c.mul_s(0, 0, 1);
                c.sub_s(21, 21, 0);
                pc = 0x001f0c84;
                continue;
            }
            0x001f0c84 => {
                c.cycles += 1;
                c.g[V0][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x324)).lw(c);
                pc = 0x001f0c88;
                continue;
            }
            0x001f0c88 => {
                c.cycles += 58;
                c.g[S4][0] = sx((c.g[SP][0] as u32).wrapping_add(0x50));
                c.g[A1][0] = c.g[S4][0];
                c.g[S2][0] = 0x7f;
                c.g[A0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x990));
                if callee::HUD_GET_ELEM_COLOR_2.call(c, 0x001f0c9c).is_err() {
                    return;
                }
                c.lwc1(0, (c.g[GP][0] as u32).wrapping_sub(0x5568));
                c.g[S3][0] = sx((c.g[SP][0] as u32).wrapping_add(0x70));
                c.lwc1(1, (c.g[SP][0] as u32).wrapping_add(0x50));
                c.g[A1][0] = 0x4a0000;
                c.mul_s(0, 20, 0);
                c.lwc1(2, (c.g[GP][0] as u32).wrapping_sub(0x5564));
                c.mul_s(1, 1, 21);
                c.g[A2][0] = c.g[S0][0];
                c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x2138));
                c.g[A0][0] = c.g[S3][0];
                c.add_s(0, 0, 2);
                c.swc1(1, (c.g[SP][0] as u32).wrapping_add(0x50));
                c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0x64));
                c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0x60));
                if callee::SPRINTF_2.call(c, 0x001f0cd8).is_err() {
                    return;
                }
                c.g[V1][0] = Addr((c.g[GP][0] as u32).wrapping_sub(0x848)).lw(c);
                c.g[A0][0] = 0x470000;
                c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x13d8));
                c.g[S0][0] = Addr((c.g[V1][0] as u32).wrapping_add(0x8c)).lw(c);
                c.g[S1][0] = Addr((c.g[S0][0] as u32).wrapping_add(0x4)).lw(c);
                c.g[V0][0] = Addr((c.g[S1][0] as u32).wrapping_add(0x20)).lh(c);
                c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[V0][0] as u32));
                if callee::STR_HASH.call(c, 0x001f0cf8).is_err() {
                    return;
                }
                c.g[V1][0] = Addr((c.g[S1][0] as u32).wrapping_add(0x24)).lw(c);
                c.g[A0][0] = c.g[S0][0];
                let t = c.g[V1][0] as u32;
                c.g[A1][0] = c.g[V0][0];
                if call_ptr(c, t, 0x001f0d08).is_err() {
                    return;
                }
                c.g[A1][0] = Addr((c.g[S6][0] as u32).wrapping_add(0x428)).lw(c);
                c.g[T0][0] = c.g[V0][0];
                c.g[A2][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x324)).lw(c);
                c.g[A0][0] = c.g[S6][0];
                c.g[A3][0] = 0x43;
                c.g[T1][0] = 0u64;
                c.g[T2][0] = 0u64;
                c.g[T3][0] = 0u64;
                Addr(c.g[SP][0] as u32).sw(c, 0u64);
                Addr((c.g[SP][0] as u32).wrapping_add(0x8)).sw(c, 0u64);
                Addr((c.g[SP][0] as u32).wrapping_add(0x10)).sw(c, c.g[S2][0]);
                Addr((c.g[SP][0] as u32).wrapping_add(0x18)).sw(c, c.g[S2][0]);
                if callee::HUD_DRAW_TEXT_ELEM_W.call(c, 0x001f0d3c).is_err() {
                    return;
                }
                c.g[A1][0] = Addr((c.g[S6][0] as u32).wrapping_add(0x428)).lw(c);
                c.g[T0][0] = c.g[S3][0];
                c.g[A2][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x324)).lw(c);
                c.g[A0][0] = c.g[S6][0];
                Addr(c.g[SP][0] as u32).sw(c, c.g[S4][0]);
                c.g[A3][0] = 0x44;
                Addr((c.g[SP][0] as u32).wrapping_add(0x18)).sw(c, c.g[S2][0]);
                c.g[T1][0] = 0u64;
                Addr((c.g[SP][0] as u32).wrapping_add(0x8)).sw(c, 0u64);
                c.g[T2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x60));
                Addr((c.g[SP][0] as u32).wrapping_add(0x10)).sw(c, c.g[S2][0]);
                c.g[T3][0] = 0u64;
                if callee::HUD_DRAW_TEXT_ELEM.call(c, 0x001f0d70).is_err() {
                    return;
                }
                pc = 0x001f0d70;
                continue;
            }
            0x001f0d70 => {
                c.cycles += 6;
                c.g[A2][0] = Addr((c.g[GP][0] as u32).wrapping_sub(0x848)).lw(c);
                c.g[V0][0] = Addr((c.g[A2][0] as u32).wrapping_add(0x84)).lw(c);
                c.g[V1][0] = Addr((c.g[V0][0] as u32).wrapping_add(0xc)).lw(c);
                c.g[V0][0] = Addr((c.g[V1][0] as u32).wrapping_add(0x18)).lw(c);
                let t = (c.g[V0][0] as i64) <= 0;
                c.g[A1][0] = 0x3c;
                if t {
                    pc = 0x001f0ea4;
                    continue;
                }
                pc = 0x001f0d88;
                continue;
            }
            0x001f0d88 => {
                c.cycles += 6;
                c.mtc1(2, 0);
                c.cvt_s_w(0, 0);
                c.lwc1(1, (c.g[GP][0] as u32).wrapping_sub(0x5560));
                c.g[V0][0] = 0x3c;

                if c.g[A1][0] == 0u64 {
                    pc = 0x001f0da0;
                    continue;
                }
                pc = 0x001f0da0;
                continue;
            }
            0x001f0da0 => {
                c.cycles += 24;
                c.g[A0][0] = 0x470000;
                c.mul_s(0, 0, 1);
                c.g[S0][0] = Addr((c.g[A2][0] as u32).wrapping_add(0x8c)).lw(c);
                c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x13c0));
                c.cvt_w_s(1, 0);
                c.mfc1(2, 1);
                c.g[S1][0] = Addr((c.g[S0][0] as u32).wrapping_add(0x4)).lw(c);
                c.g[V1][0] = Addr((c.g[S1][0] as u32).wrapping_add(0x20)).lh(c);
                c.div(0, 2, 5);
                c.g[S2][0] = c.lo[0];
                c.g[S3][0] = c.hi[0];
                c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[V1][0] as u32));
                if callee::STR_HASH.call(c, 0x001f0dd4).is_err() {
                    return;
                }
                c.g[V1][0] = Addr((c.g[S1][0] as u32).wrapping_add(0x24)).lw(c);
                c.g[A1][0] = c.g[V0][0];
                let t = c.g[V1][0] as u32;
                c.g[A0][0] = c.g[S0][0];
                if call_ptr(c, t, 0x001f0de4).is_err() {
                    return;
                }
                c.g[A2][0] = Addr((c.g[GP][0] as u32).wrapping_sub(0x848)).lw(c);
                c.g[T0][0] = c.g[V0][0];
                c.mtc1(0, 1);
                c.g[A1][0] = 0u64;
                c.g[V0][0] = Addr((c.g[A2][0] as u32).wrapping_add(0x84)).lw(c);
                c.g[V1][0] = Addr((c.g[V0][0] as u32).wrapping_add(0xc)).lw(c);
                c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x28));
                pc = 0x001f0e00;
                continue;
            }
            0x001f0e00 => {
                c.cycles += 6;
                c.g[V0][0] = Addr(c.g[V1][0] as u32).lw(c);
                c.lwc1(0, (c.g[V0][0] as u32).wrapping_add(0x470));
                c.c_le_s(1, 0);
                let t = c.fcc();
                c.g[A0][0] = 0x1;
                if t {
                    pc = 0x001f0e1c;
                    continue;
                }
                pc = 0x001f0e18;
                continue;
            }
            0x001f0e18 => {
                c.cycles += 1;
                c.g[A0][0] = 0u64;
                pc = 0x001f0e1c;
                continue;
            }
            0x001f0e1c => {
                c.cycles += 2;
                let t = c.g[A0][0] == 0u64;
                c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1));
                if t {
                    pc = 0x001f0e30;
                    continue;
                }
                pc = 0x001f0e24;
                continue;
            }
            0x001f0e24 => {
                c.cycles += 3;
                c.g[V0][0] = Addr((c.g[V0][0] as u32).wrapping_add(0x87c)).lw(c);

                if c.g[V0][0] != 0u64 {
                    c.g[S0][0] = Addr((c.g[A2][0] as u32).wrapping_add(0x8c)).lw(c);
                    if back_edge_unwinds(c, 0x001f0c30) {
                        return;
                    }
                    pc = 0x001f0c30;
                    continue;
                }
                pc = 0x001f0e30;
                continue;
            }
            0x001f0e30 => {
                c.cycles += 3;
                c.g[V0][0] = ((c.g[A1][0] as i64) < 2i64) as u64;
                let t = c.g[V0][0] != 0u64;
                c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x4));
                if t {
                    if back_edge_unwinds(c, 0x001f0e00) {
                        return;
                    }
                    pc = 0x001f0e00;
                    continue;
                }
                pc = 0x001f0e3c;
                continue;
            }
            0x001f0e3c => {
                c.cycles += 26;
                c.g[A1][0] = Addr((c.g[S6][0] as u32).wrapping_add(0x428)).lw(c);
                c.g[V0][0] = 0x7f;
                c.g[A2][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x324)).lw(c);
                c.g[A0][0] = c.g[S6][0];
                c.g[A3][0] = 0x47;
                c.g[T1][0] = 0u64;
                c.g[T2][0] = 0u64;
                c.g[T3][0] = 0u64;
                Addr((c.g[SP][0] as u32).wrapping_add(0x18)).sw(c, c.g[V0][0]);
                Addr(c.g[SP][0] as u32).sw(c, 0u64);
                Addr((c.g[SP][0] as u32).wrapping_add(0x8)).sw(c, 0u64);
                Addr((c.g[SP][0] as u32).wrapping_add(0x10)).sw(c, c.g[V0][0]);
                if callee::HUD_DRAW_TEXT_ELEM_W.call(c, 0x001f0e70).is_err() {
                    return;
                }
                c.g[T2][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x324)).lw(c);
                c.g[A2][0] = c.g[S2][0];
                c.g[A3][0] = c.g[S3][0];
                Addr(c.g[SP][0] as u32).sw(c, 0u64);
                c.g[A0][0] = c.g[S6][0];
                Addr((c.g[SP][0] as u32).wrapping_add(0x8)).sw(c, 0u64);
                c.g[A1][0] = 0u64;
                Addr((c.g[SP][0] as u32).wrapping_add(0x10)).sw(c, 0u64);
                c.g[T0][0] = 0u64;
                Addr((c.g[SP][0] as u32).wrapping_add(0x18)).sw(c, 0u64);
                c.g[T1][0] = 0u64;
                c.g[T3][0] = 0x48;
                if callee::HUD_DRAW_TIME_ELEM.call(c, 0x001f0ea4).is_err() {
                    return;
                }
                pc = 0x001f0ea4;
                continue;
            }
            0x001f0ea4 => {
                c.cycles += 1;
                c.g[V0][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x330)).lw(c);
                pc = 0x001f0ea8;
                continue;
            }
            0x001f0ea8 => {
                c.cycles += 2;
                let t = c.g[V0][0] != 0u64;
                c.g[A0][0] = Addr((c.g[GP][0] as u32).wrapping_sub(0x854)).lw(c);
                if t {
                    pc = 0x001f1068;
                    continue;
                }
                pc = 0x001f0eb0;
                continue;
            }
            0x001f0eb0 => {
                c.cycles += 4;
                c.g[V1][0] = Addr((c.g[S6][0] as u32).wrapping_add(0x3cc)).lw(c);
                c.g[V0][0] = c.g[V1][0] & 0x4;
                let t = c.g[V0][0] == 0u64;
                c.g[V0][0] = sx(((c.g[V1][0] as u32) as i32 >> 3) as u32);
                if t {
                    pc = 0x001f0f3c;
                    continue;
                }
                pc = 0x001f0ec0;
                continue;
            }
            0x001f0ec0 => {
                c.cycles += 21;
                c.lwc1(1, (c.g[S6][0] as u32).wrapping_add(0x3d0));
                c.g[AT][0] = 0x3f000000;
                c.mtc1(1, 0);
                c.g[T1][0] = c.g[V0][0] & 0x1;
                c.g[V1][0] = 0x4d0000;
                Addr(c.g[SP][0] as u32).sw(c, 0u64);
                c.c_le_s(0, 1);
                Addr((c.g[SP][0] as u32).wrapping_add(0x8)).sw(c, 0u64);
                Addr((c.g[SP][0] as u32).wrapping_add(0x10)).sw(c, 0u64);
                c.g[A0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x50));
                c.g[T0][0] = sx((c.g[V1][0] as u32).wrapping_sub(0x7978));
                c.ldl(5, (c.g[T0][0] as u32).wrapping_add(0x7));
                c.ldr(5, c.g[T0][0] as u32);
                c.ldl(6, (c.g[T0][0] as u32).wrapping_add(0xf));
                c.ldr(6, (c.g[T0][0] as u32).wrapping_add(0x8));
                c.sdl(5, (c.g[SP][0] as u32).wrapping_add(0x57));
                c.sdr(5, (c.g[SP][0] as u32).wrapping_add(0x50));
                c.sdl(6, (c.g[SP][0] as u32).wrapping_add(0x5f));
                c.sdr(6, (c.g[SP][0] as u32).wrapping_add(0x58));
                let t = !c.fcc();
                c.g[V0][0] = 0u64;
                if t {
                    pc = 0x001f0f18;
                    continue;
                }
                pc = 0x001f0f14;
                continue;
            }
            0x001f0f14 => {
                c.cycles += 1;
                c.g[V0][0] = c.g[A0][0];
                pc = 0x001f0f18;
                continue;
            }
            0x001f0f18 => {
                c.cycles += 9;
                c.g[A1][0] = Addr((c.g[S6][0] as u32).wrapping_add(0x17c)).lw(c);
                c.g[A0][0] = c.g[S6][0];
                c.g[A2][0] = Addr((c.g[S6][0] as u32).wrapping_add(0x180)).lw(c);
                c.g[T3][0] = 0x1a;
                c.g[A3][0] = Addr((c.g[S6][0] as u32).wrapping_add(0x184)).lw(c);
                c.g[T0][0] = Addr((c.g[S6][0] as u32).wrapping_add(0x188)).lw(c);
                c.g[T2][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x324)).lw(c);
                Addr((c.g[SP][0] as u32).wrapping_add(0x18)).sw(c, c.g[V0][0]);
                if callee::HUD_DRAW_TIME_ELEM.call(c, 0x001f0f3c).is_err() {
                    return;
                }
                pc = 0x001f0f3c;
                continue;
            }
            0x001f0f3c => {
                c.cycles += 5;
                c.g[V0][0] = Addr((c.g[S6][0] as u32).wrapping_add(0x3cc)).lw(c);
                c.g[V1][0] = 0x80000;
                c.g[V0][0] = c.g[V0][0] & c.g[V1][0];
                let t = c.g[V0][0] == 0u64;
                c.g[V0][0] = 0x4d0000;
                if t {
                    pc = 0x001f1064;
                    continue;
                }
                pc = 0x001f0f50;
                continue;
            }
            0x001f0f50 => {
                c.cycles += 16;
                c.lwc1(0, (c.g[S6][0] as u32).wrapping_add(0x164));
                c.g[AT][0] = 0x3f000000;
                c.mtc1(1, 1);
                c.g[T4][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x7878));
                c.ldl(9, (c.g[T4][0] as u32).wrapping_add(0x7));
                c.ldr(9, c.g[T4][0] as u32);
                c.ldl(10, (c.g[T4][0] as u32).wrapping_add(0xf));
                c.ldr(10, (c.g[T4][0] as u32).wrapping_add(0x8));
                c.sdl(9, (c.g[SP][0] as u32).wrapping_add(0x57));
                c.sdr(9, (c.g[SP][0] as u32).wrapping_add(0x50));
                c.sdl(10, (c.g[SP][0] as u32).wrapping_add(0x5f));
                c.sdr(10, (c.g[SP][0] as u32).wrapping_add(0x58));
                c.c_lt_s(1, 0);
                let t = !c.fcc();
                c.g[S3][0] = sx((c.g[SP][0] as u32).wrapping_add(0x50));
                if t {
                    pc = 0x001f0fb8;
                    continue;
                }
                pc = 0x001f0f90;
                continue;
            }
            0x001f0f90 => {
                c.cycles += 10;
                c.g[V0][0] = 0x4d0000;
                c.g[A0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x7858));
                c.ldl(13, (c.g[A0][0] as u32).wrapping_add(0x7));
                c.ldr(13, c.g[A0][0] as u32);
                c.ldl(14, (c.g[A0][0] as u32).wrapping_add(0xf));
                c.ldr(14, (c.g[A0][0] as u32).wrapping_add(0x8));
                c.sdl(13, (c.g[SP][0] as u32).wrapping_add(0x57));
                c.sdr(13, (c.g[SP][0] as u32).wrapping_add(0x50));
                c.sdl(14, (c.g[SP][0] as u32).wrapping_add(0x5f));
                c.sdr(14, (c.g[SP][0] as u32).wrapping_add(0x58));
                pc = 0x001f0fb8;
                continue;
            }
            0x001f0fb8 => {
                c.cycles += 43;
                c.g[A1][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x324)).lw(c);
                c.g[S2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x60));
                c.g[S0][0] = sx((c.g[A1][0] as u32).wrapping_add(0x894));
                c.g[A0][0] = c.g[S0][0];
                c.g[A1][0] = c.g[S2][0];
                if callee::HUD_GET_ELEM_POS_2.call(c, 0x001f0fd0).is_err() {
                    return;
                }
                c.g[S1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x80));
                c.g[A2][0] = Addr((c.g[S6][0] as u32).wrapping_add(0x4a4)).lw(c);
                c.g[A0][0] = c.g[S0][0];
                c.g[A1][0] = c.g[S1][0];
                if callee::HUD_GET_ELEM_SIZE_2.call(c, 0x001f0fe4).is_err() {
                    return;
                }
                c.g[A0][0] = c.g[S0][0];
                c.g[A1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x90));
                if callee::HUD_GET_ELEM_SCALE.call(c, 0x001f0ff0).is_err() {
                    return;
                }
                c.g[A2][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x324)).lw(c);
                c.g[S0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x70));
                c.g[A1][0] = c.g[S0][0];
                c.g[A3][0] = c.g[S1][0];
                c.g[T1][0] = Addr((c.g[A2][0] as u32).wrapping_add(0x8b4)).lb(c);
                c.g[A0][0] = c.g[S6][0];
                c.g[T2][0] = Addr((c.g[A2][0] as u32).wrapping_add(0x8b5)).lb(c);
                c.g[T0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x90));
                c.g[A2][0] = c.g[S2][0];
                c.g[T3][0] = 0u64;
                if callee::HUD_ALIGN_ELEM_POS_2.call(c, 0x001f101c).is_err() {
                    return;
                }
                c.g[V0][0] = Addr((c.g[GP][0] as u32).wrapping_sub(0x854)).lw(c);
                c.g[T2][0] = 0xfffffffffffffc1f;
                c.g[A3][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x324)).lw(c);
                c.g[A0][0] = c.g[S6][0];
                c.g[A1][0] = Addr((c.g[V0][0] as u32).wrapping_add(0xe84)).lw(c);
                c.g[A2][0] = c.g[S0][0];
                c.g[V1][0] = Addr((c.g[A3][0] as u32).wrapping_add(0x8b6)).lb(c);
                c.g[T0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x90));
                c.g[V0][0] = Addr((c.g[A1][0] as u32).wrapping_add(0x8)).lw(c);
                c.g[A3][0] = c.g[S1][0];
                c.g[V1][0] = sx((c.g[V1][0] as u32) << 5);
                c.g[T1][0] = c.g[S3][0];
                c.g[V1][0] = c.g[V1][0] & 0x3e0;
                c.g[V0][0] = c.g[V0][0] & c.g[T2][0];
                c.g[V0][0] = c.g[V0][0] | c.g[V1][0];
                Addr((c.g[A1][0] as u32).wrapping_add(0x8)).sw(c, c.g[V0][0]);
                c.g[A1][0] = Addr((c.g[A0][0] as u32).wrapping_add(0x4a4)).lw(c);
                if callee::HUD_DRAW_SPRITE_2.call(c, 0x001f1064).is_err() {
                    return;
                }
                pc = 0x001f1064;
                continue;
            }
            0x001f1064 => {
                c.cycles += 1;
                c.g[A0][0] = Addr((c.g[GP][0] as u32).wrapping_sub(0x854)).lw(c);
                pc = 0x001f1068;
                continue;
            }
            0x001f1068 => {
                c.cycles += 14;
                c.g[V0][0] = Addr((c.g[A0][0] as u32).wrapping_add(0xe84)).lw(c);
                c.g[A1][0] = Addr((c.g[A0][0] as u32).wrapping_add(0x10d8)).lw(c);
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x14));
                Addr((c.g[A0][0] as u32).wrapping_add(0xe84)).sw(c, c.g[V0][0]);
                c.g[V1][0] = Addr((c.g[A1][0] as u32).wrapping_add(0xb0)).lh(c);
                c.g[V0][0] = Addr((c.g[A1][0] as u32).wrapping_add(0xb4)).lw(c);
                let t = c.g[V0][0] as u32;
                c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(c.g[V1][0] as u32));
                if call_ptr(c, t, 0x001f1088).is_err() {
                    return;
                }
                c.g[A1][0] = Addr((c.g[GP][0] as u32).wrapping_sub(0x854)).lw(c);
                c.g[V0][0] = Addr((c.g[A1][0] as u32).wrapping_add(0x10d8)).lw(c);
                c.g[A0][0] = Addr((c.g[V0][0] as u32).wrapping_add(0x100)).lh(c);
                c.g[V1][0] = Addr((c.g[V0][0] as u32).wrapping_add(0x104)).lw(c);
                let t = c.g[V1][0] as u32;
                c.g[A0][0] = sx((c.g[A1][0] as u32).wrapping_add(c.g[A0][0] as u32));
                if call_ptr(c, t, 0x001f10a0).is_err() {
                    return;
                }
                pc = 0x001f10a0;
                continue;
            }
            0x001f10a0 => {
                c.cycles += 1;
                c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x410));
                pc = 0x001f10a4;
                continue;
            }
            0x001f10a4 => {
                c.cycles += 21;
                c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x400));
                c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x3f0));
                c.lq(19, (c.g[SP][0] as u32).wrapping_add(0x3e0));
                c.lq(20, (c.g[SP][0] as u32).wrapping_add(0x3d0));
                c.lq(21, (c.g[SP][0] as u32).wrapping_add(0x3c0));
                c.lq(22, (c.g[SP][0] as u32).wrapping_add(0x3b0));
                c.lq(23, (c.g[SP][0] as u32).wrapping_add(0x3a0));
                c.lq(30, (c.g[SP][0] as u32).wrapping_add(0x390));
                c.g[RA][0] = Addr((c.g[SP][0] as u32).wrapping_add(0x380)).ld(c);
                c.lwc1(29, (c.g[SP][0] as u32).wrapping_add(0x468));
                c.lwc1(28, (c.g[SP][0] as u32).wrapping_add(0x460));
                c.lwc1(27, (c.g[SP][0] as u32).wrapping_add(0x458));
                c.lwc1(26, (c.g[SP][0] as u32).wrapping_add(0x450));
                c.lwc1(25, (c.g[SP][0] as u32).wrapping_add(0x448));
                c.lwc1(24, (c.g[SP][0] as u32).wrapping_add(0x440));
                c.lwc1(23, (c.g[SP][0] as u32).wrapping_add(0x438));
                c.lwc1(22, (c.g[SP][0] as u32).wrapping_add(0x430));
                c.lwc1(21, (c.g[SP][0] as u32).wrapping_add(0x428));
                c.lwc1(20, (c.g[SP][0] as u32).wrapping_add(0x420));
                let t = c.g[RA][0] as u32;
                c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x470));
                c.pc = t;
                return;
            }
            _ => {
                c.jump_out(pc, 0x001ec3f8, 0x001f10f8);
                return;
            }
        }
    }
}

/// `void HUD_DrawTextElemW(void* ctx, void* font, const char* str, ...)`
/// (0x1f22e8): draw one HUD text element: measure the definition's position
/// and scale, scale the font, measure and align the text, add the position
/// offset, fill the clip rect, pick the colour (definition or given), patch
/// the GS alpha field from the definition's flags, and draw the string twice
/// (once through the deferred packet, once with the final tint).
pub fn hud_draw_text_elem_w(c: &mut Cpu) {
    let frame = Frame::open(c, 0x140);
    'b_1f2398: {
        c.cycles += 37;
        c.g[V0][0] = 0x24;
        frame.save(c, S5, 0xe0);
        c.g[S5][0] = c.g[A3][0];
        frame.save(c, S4, 0xf0);
        c.mult(0, V1, S5, V0);
        c.g[AT][0] = 0x3f800000;
        c.mtc1(1, 0);
        c.g[S4][0] = c.g[A2][0];
        frame.save(c, S1, 0x120);
        frame.save(c, S2, 0x110);
        c.g[S1][0] = c.g[A1][0];
        sw_3(c, at(c, SP, 0x90), c.g[A0][0]);
        c.g[A1][0] = sx(at(c, SP, 0x10));
        c.g[S2][0] = sx(r32(c, V1).wrapping_add(r32(c, S4)));
        frame.save(c, S0, 0x130);
        frame.save(c, S3, 0x100);
        c.g[A0][0] = c.g[S2][0];
        frame.save(c, S6, 0xd0);
        c.g[S0][0] = c.g[T2][0];
        frame.save(c, S7, 0xc0);
        sq(c, 30, at(c, SP, 0xb0));
        sw_3(c, at(c, SP, 0x94), c.g[T0][0]);
        sw_3(c, at(c, SP, 0x98), c.g[T1][0]);
        c.swc1(0, at(c, SP, 0x4));
        c.g[S6][0] = lw(c, at(c, SP, 0x148));
        c.g[S7][0] = lw(c, at(c, SP, 0x150));
        c.g[FP][0] = lw(c, at(c, SP, 0x158));
        c.swc1(0, r32(c, SP));
        frame.save_ra(c, 0xa0);
        c.g[RA][0] = sx(0x001f2368);
        c.g[S3][0] = c.g[T3][0];
        if callee::C001E91F8.call(c, 0x001f2368).is_err() {
            return;
        }
        c.g[A0][0] = c.g[S2][0];
        c.g[RA][0] = sx(0x001f2374);
        c.g[A1][0] = sx(at(c, SP, 0x20));
        if callee::C001E9290.call(c, 0x001f2374).is_err() {
            return;
        }
        let t = c.g[S0][0] == 0u64;
        c.lwc1(1, at(c, SP, 0x20));
        if t {
            break 'b_1f2398;
        } else {
            c.cycles += 7;
            c.lwc1(3, at(c, S0, 0x4));
            c.lwc1(2, r32(c, S0));
            c.lwc1(0, at(c, SP, 0x24));
            c.mul_s(1, 1, 2);
            c.mul_s(0, 0, 3);
            c.swc1(1, at(c, SP, 0x20));
            c.swc1(0, at(c, SP, 0x24));
            break 'b_1f2398;
        }
    }
    'b_1f23e4: {
        c.cycles += 18;
        c.lwc1(3, at(c, SP, 0x20));
        c.g[A0][0] = c.g[S1][0];
        c.lwc1(2, at(c, SP, 0x24));
        c.g[A2][0] = sx(at(c, SP, 0x30));
        c.lwc1(1, at(c, S1, 0x30));
        c.g[A3][0] = 0u64;
        c.lwc1(0, at(c, S1, 0x34));
        c.mul_s(1, 1, 3);
        c.g[A1][0] = lw(c, at(c, SP, 0x94));
        c.mul_s(0, 0, 2);
        c.mov_s(12, 1);
        c.swc1(1, at(c, S1, 0x38));
        c.mov_s(13, 0);
        c.g[RA][0] = sx(0x001f23d4);
        c.swc1(0, at(c, S1, 0x3c));
        if call_ptr(c, 0x003921f0, 0x001f23d4).is_err() {
            return;
        }
        c.g[V0][0] = 0x7f;
        let t = c.g[S7][0] != c.g[V0][0];
        c.g[T1][0] = c.g[S7][0];
        if t {
            break 'b_1f23e4;
        } else {
            c.cycles += 1;
            c.g[T1][0] = lb(c, at(c, S2, 0x20));
            break 'b_1f23e4;
        }
    }
    'b_1f23fc: {
        c.cycles += 2;
        let t = c.g[FP][0] != c.g[V0][0];
        c.g[T2][0] = c.g[FP][0];
        if t {
            break 'b_1f23fc;
        } else {
            c.cycles += 4;
            c.g[V0][0] = 0x24;
            c.mult(0, V1, S5, V0);
            c.g[V0][0] = sx(r32(c, V1).wrapping_add(r32(c, S4)));
            c.g[T2][0] = lb(c, at(c, V0, 0x21));
            break 'b_1f23fc;
        }
    }
    'b_1f244c: {
        c.cycles += 13;
        c.lwc1(0, at(c, SP, 0x38));
        c.g[A2][0] = sx(at(c, SP, 0x10));
        c.lwc1(1, at(c, SP, 0x3c));
        c.g[A1][0] = sx(at(c, SP, 0x40));
        c.g[A0][0] = lw(c, at(c, SP, 0x90));
        c.g[A3][0] = sx(at(c, SP, 0x50));
        c.g[T3][0] = lw(c, at(c, SP, 0x98));
        c.g[T0][0] = c.g[SP][0];
        c.swc1(0, at(c, SP, 0x50));
        c.g[RA][0] = sx(0x001f2428);
        c.swc1(1, at(c, SP, 0x54));
        if callee::C001F10F8.call(c, 0x001f2428).is_err() {
            return;
        }
        let t = c.g[S3][0] == 0u64;
        c.lwc1(1, at(c, SP, 0x40));
        if t {
            break 'b_1f244c;
        } else {
            c.cycles += 7;
            c.lwc1(3, at(c, S3, 0x4));
            c.lwc1(2, r32(c, S3));
            c.lwc1(0, at(c, SP, 0x44));
            c.add_s(1, 1, 2);
            c.add_s(0, 0, 3);
            c.swc1(1, at(c, SP, 0x40));
            c.swc1(0, at(c, SP, 0x44));
            break 'b_1f244c;
        }
    }
    'b_1f2470: {
        c.cycles += 2;
        let t = c.g[S6][0] == 0u64;
        c.lwc1(1, at(c, SP, 0x40));
        if t {
            break 'b_1f2470;
        } else {
            c.cycles += 7;
            c.lwc1(2, at(c, SP, 0x44));
            c.lwc1(3, at(c, SP, 0x38));
            c.lwc1(0, at(c, SP, 0x3c));
            c.swc1(1, r32(c, S6));
            c.swc1(0, at(c, S6, 0xc));
            c.swc1(2, at(c, S6, 0x4));
            c.swc1(3, at(c, S6, 0x8));
            break 'b_1f2470;
        }
    }
    'b_1f24bc: {
        'b_1f2498: {
            c.cycles += 3;
            c.g[A0][0] = lw(c, at(c, SP, 0x140));
            let t = c.g[A0][0] != 0u64;
            c.g[V1][0] = lw(c, at(c, SP, 0x140));
            if t {
                break 'b_1f2498;
            } else {
                c.cycles += 7;
                c.g[A0][0] = 0x24;
                c.g[A1][0] = sx(at(c, SP, 0x60));
                c.mult(0, V0, S5, A0);
                c.g[RA][0] = sx(0x001f2490);
                c.g[A0][0] = sx(r32(c, V0).wrapping_add(r32(c, S4)));
                if callee::C001E91A8.call(c, 0x001f2490).is_err() {
                    return;
                }
                let t = true;
                c.g[A2][0] = 0x24;
                if t {
                    break 'b_1f24bc;
                } else {
                    break 'b_1f2498;
                }
            }
        }
        c.cycles += 9;
        ldl(c, 4, r32(c, V1));
        ldl(c, 5, at(c, V1, 0x8));
        sdl(c, 4, at(c, SP, 0x60));
        sdl(c, 5, at(c, SP, 0x68));
        c.g[A2][0] = 0x24;
        break 'b_1f24bc;
    }
    c.cycles += 72;
    c.lwc1(0, at(c, SP, 0x60));
    c.mult(0, V0, S5, A2);
    sw_3(c, at(c, SP, 0x74), 0u64);
    c.swc1(0, at(c, SP, 0x70));
    c.g[T0][0] = 0xfffffffffffffc1f;
    sw_3(c, at(c, SP, 0x78), 0u64);
    sw_3(c, at(c, SP, 0x7c), 0u64);
    c.g[A2][0] = sx(r32(c, V0).wrapping_add(r32(c, S4)));
    c.g[A1][0] = lw(c, at(c, SP, 0x94));
    c.g[V0][0] = lw(c, r32(c, GP).wrapping_sub(0x854));
    c.g[V1][0] = lb(c, at(c, A2, 0x22));
    c.g[A3][0] = lw(c, at(c, V0, 0xe84));
    c.g[V1][0] = sx(r32(c, V1) << 5);
    c.g[V0][0] = lw(c, at(c, A3, 0x8));
    c.g[V1][0] = c.g[V1][0] & 0x3e0;
    c.g[V0][0] = c.g[V0][0] & c.g[T0][0];
    c.g[V0][0] = c.g[V0][0] | c.g[V1][0];
    sw_3(c, at(c, A3, 0x8), c.g[V0][0]);
    ldl(c, 3, at(c, SP, 0x60));
    ldl(c, 6, at(c, SP, 0x68));
    sdl(c, 3, at(c, S1, 0x40));
    sdl(c, 6, at(c, S1, 0x48));
    c.lwc1(12, at(c, SP, 0x40));
    c.lwc1(13, at(c, SP, 0x44));
    ldl(c, 3, at(c, SP, 0x70));
    ldl(c, 6, at(c, SP, 0x78));
    sdl(c, 3, at(c, S1, 0x50));
    sdl(c, 6, at(c, S1, 0x58));
    c.g[RA][0] = sx(0x001f2554);
    c.g[A0][0] = c.g[S1][0];
    if call_ptr(c, 0x00391e30, 0x001f2554).is_err() {
        return;
    }
    c.g[AT][0] = 0x3f800000;
    c.mtc1(1, 0);
    sw_3(c, at(c, SP, 0x84), 0u64);
    c.swc1(0, at(c, SP, 0x80));
    sw_3(c, at(c, SP, 0x88), 0u64);
    sw_3(c, at(c, SP, 0x8c), 0u64);
    c.lwc1(3, r32(c, SP));
    ldl(c, 3, at(c, SP, 0x80));
    ldl(c, 4, at(c, SP, 0x88));
    sdl(c, 3, at(c, S1, 0x50));
    sdl(c, 4, at(c, S1, 0x58));
    frame.restore(c, S0, 0x130);
    c.lwc1(2, at(c, SP, 0x4));
    c.lwc1(0, at(c, S1, 0x30));
    c.lwc1(1, at(c, S1, 0x34));
    c.mul_s(0, 0, 3);
    frame.restore(c, S2, 0x110);
    c.mul_s(1, 1, 2);
    frame.restore(c, S3, 0x100);
    frame.restore(c, S4, 0xf0);
    c.swc1(0, at(c, S1, 0x38));
    c.swc1(1, at(c, S1, 0x3c));
    frame.restore(c, S1, 0x120);
    frame.restore(c, S5, 0xe0);
    frame.restore(c, S6, 0xd0);
    frame.restore(c, S7, 0xc0);
    lq(c, 30, at(c, SP, 0xb0));
    c.g[RA][0] = ld(c, at(c, SP, 0xa0));
    let t = c.g[RA][0] as u32;
    c.g[SP][0] = sx(at(c, SP, 0x140));
    c.pc = t;
    return;
}

pub(crate) mod hud1p_update {}

pub(crate) mod renderer {}

pub(crate) mod load_indicator {}

// ---------------------------------------------------------------------------
// Shared register-level helpers.

pub(crate) mod hud_text {

    /// Size of one element definition.
    pub const DEF_SIZE: u64 = 0x24;

    /// `+0x20` default horizontal alignment (signed byte).
    pub const DEF_ALIGN: u32 = 0x20;

    /// `+0x21` default vertical alignment (signed byte).
    pub const DEF_FLAGS: u32 = 0x21;

    /// `+0x22` render-state layer (5 bits at bit 5 of the render state).
    pub const DEF_LAYER: u32 = 0x22;

    /// "Use the definition's value" for the alignment arguments.
    pub const FROM_DEF: u64 = 0x7f;

    /// Font `+0x30/+0x34` base scale.
    pub const FONT_BASE_SCALE: u32 = 0x30;

    /// Font `+0x38/+0x3c` current scale.
    pub const FONT_SCALE: u32 = 0x38;

    /// Font `+0x40` colour (16 bytes).
    pub const FONT_COLOR: u32 = 0x40;

    /// Font `+0x50` tint (16 bytes).
    pub const FONT_TINT: u32 = 0x50;

    /// `gp-0x854`: the renderer (`D_004A289C`); its `+0xe84` render state
    /// has the layer bits at `+0x8`.
    pub const GP_RENDERER: u32 = 0x854;

    pub const RENDER_STATE: u32 = 0xe84;

    /// Layer bits of the render-state word: kept mask.
    pub const LAYER_KEEP: u64 = 0xffff_ffff_ffff_fc1f;
}

pub(crate) mod hud_time {
    use super::ee;
    use super::Callee;

    /// `HUD`: separator width, digit width, '1' narrowing, sign advance,
    /// the font, the separator string (":").
    pub const SEP_W: u32 = 0x16c;

    pub const DIGIT_W: u32 = 0x170;

    pub const SIGN_ADVANCE: u32 = 0x174;

    pub const ONE_W: u32 = 0x178;

    pub const FONT: u32 = 0x42c;

    pub const SEPARATOR: u32 = 0x430;

    /// `Font`: line count (int), base size x/y, scaled size x/y, colour.
    pub const FONT_LINES: u32 = 0x14;

    pub const FONT_BASE_W: u32 = 0x30;

    pub const FONT_BASE_H: u32 = 0x34;

    pub const FONT_SIZE_W: u32 = 0x38;

    pub const FONT_SIZE_H: u32 = 0x3c;

    pub const FONT_COLOUR: u32 = 0x40;

    /// Strings: "+", "-", "%02d", ".%02d".
    pub const STR_PLUS: u32 = 0x004a_2100;

    pub const STR_MINUS: u32 = 0x004a_2108;

    pub const FMT_TWO_DIGITS: u32 = 0x004a_22f0;

    pub const FMT_FRACTION: u32 = 0x004a_22f8;

    /// Flags (t1): bit 0 draws the ".xx" fraction, bits 1/2 a sign ('-' if
    /// bit 1).
    pub const FLAG_FRACTION: u64 = 1;

    pub const FLAG_MINUS: u64 = 2;

    pub const FLAG_SIGN: u64 = 6;

    pub const HUD_ALIGN_ELEM_POS: Callee = Callee {
        addr: 0x001f_10f8,
        f: ee::s04::HUD_AlignElemPos,
    };

    pub const FONT_DRAW_TEXT_VARARGS: Callee = Callee {
        addr: 0x001d_c990,
        f: ee::s04::Font_DrawTextVarargs,
    };

    /// `Font_DrawText(font, text, x, y)`, `sprintf` (cross-shard).
    pub const FONT_DRAW_TEXT: u32 = 0x0039_1cb0;

    pub const SPRINTF: u32 = 0x0041_7828;
}

pub(crate) const HUD_GET_ELEM_POS: Callee = Callee {
    addr: 0x001e_91f8,
    f: ee::s04::HUD_GetElemPos,
};

pub(crate) const HUD_GET_ELEM_SCALE: Callee = Callee {
    addr: 0x001e_9290,
    f: ee::s04::HUD_GetElemScale,
};

pub(crate) const HUD_GET_ELEM_COLOR: Callee = Callee {
    addr: 0x001e_91a8,
    f: ee::s04::HUD_GetElemColor,
};

pub(crate) const HUD_ALIGN_ELEM_POS: Callee = Callee {
    addr: 0x001f_10f8,
    f: ee::s04::HUD_AlignElemPos,
};

/// `Font_TextExtent(font, str, rect, 0, sx, sy)` (0x391fb0, other shard).
pub(crate) const FONT_TEXT_EXTENT: u32 = 0x0039_1fb0;

/// `Font_DrawText(font, x, y, str)` (0x391cb0, other shard).
pub(crate) const FONT_DRAW_TEXT: u32 = 0x0039_1cb0;

/// Copy 16 unaligned bytes from `src` to `dst` through GPRs `lo`/`hi` (the
/// `ldl/ldr/sdl/sdr` pairs of a struct copy).
pub(crate) fn copy16_unaligned(c: &mut Cpu, lo: usize, hi: usize, src: u32, dst: u32) {
    c.ldl(lo, src.wrapping_add(0x7));
    c.ldr(lo, src);
    c.ldl(hi, src.wrapping_add(0xf));
    c.ldr(hi, src.wrapping_add(0x8));
    c.sdl(lo, dst.wrapping_add(0x7));
    c.sdr(lo, dst);
    c.sdl(hi, dst.wrapping_add(0xf));
    c.sdr(hi, dst.wrapping_add(0x8));
}

/// `void HUD_DrawTextElem(ctx, Font* font, HudElemDef* defs, int idx,
/// const char* str, a5, float* scaleMul, float* posOff, Color* color,
/// float* rect, int align, int flags)` (0x1f1b30): draw `str` at HUD
/// element `defs[idx]`: the element's scale (times `scaleMul`) sizes the
/// font, the text extent and the alignment (`0x7f` = the element's own)
/// place it, `posOff` shifts it; the drawn rectangle goes to `rect`. The
/// colour is `color` or the element's; the element's layer goes into the
/// render state. Afterwards the font's tint and scale are reset.
pub fn hud_draw_text_elem(c: &mut Cpu) {
    use hud_text::*;
    guest(c, |c| {
        c.cycles += 37;
        let frame = Frame::open(c, 0x140);
        c.g[V0][0] = DEF_SIZE;
        frame.save(c, S5, 0xe0);
        c.g[S5][0] = c.g[A3][0];
        frame.save(c, S4, 0xf0);
        c.mult(0, V1, S5, V0);
        c.g[AT][0] = 0x3f80_0000;
        c.mtc1(AT, 0);
        c.g[S4][0] = c.g[A2][0];
        frame.save(c, S1, 0x120);
        frame.save(c, S2, 0x110);
        let font = c.g[A1][0];
        c.g[S1][0] = font;
        let s = sp(c);
        c.sw(s.wrapping_add(0x90), c.g[A0][0]);
        c.g[A1][0] = sx(s.wrapping_add(0x10));
        // The element definition: defs + idx * 0x24.
        let def = sx((c.g[V1][0] as u32).wrapping_add(c.g[S4][0] as u32));
        c.g[S2][0] = def;
        frame.save(c, S0, 0x130);
        frame.save(c, S3, 0x100);
        c.g[A0][0] = def;
        frame.save(c, S6, 0xd0);
        let scale_mul = c.g[T2][0];
        c.g[S0][0] = scale_mul;
        frame.save(c, S7, 0xc0);
        frame.save(c, FP, 0xb0);
        c.sw(s.wrapping_add(0x94), c.g[T0][0]);
        c.sw(s.wrapping_add(0x98), c.g[T1][0]);
        // Default scale (1, 1) at sp+0.
        c.swc1(0, s.wrapping_add(0x4));
        let rect = c.lw(s.wrapping_add(0x148));
        c.g[S6][0] = rect;
        let align = c.lw(s.wrapping_add(0x150));
        c.g[S7][0] = align;
        let flags = c.lw(s.wrapping_add(0x158));
        c.g[FP][0] = flags;
        c.swc1(0, s);
        frame.save_ra(c, 0xa0);
        let pos_off = c.g[T3][0];
        c.g[S3][0] = pos_off;
        HUD_GET_ELEM_POS.call(c, 0x001f_1bb0)?;
        c.g[A0][0] = def;
        c.g[A1][0] = sx(sp(c).wrapping_add(0x20));
        HUD_GET_ELEM_SCALE.call(c, 0x001f_1bbc)?;
        let s = sp(c);
        c.lwc1(1, s.wrapping_add(0x20));
        if scale_mul != 0 {
            // escale *= scaleMul.
            c.cycles += 7;
            let m = scale_mul as u32;
            c.lwc1(3, m.wrapping_add(0x4));
            c.lwc1(2, m);
            c.lwc1(0, s.wrapping_add(0x24));
            c.mul_s(1, 1, 2);
            c.mul_s(0, 0, 3);
            c.swc1(1, s.wrapping_add(0x20));
            c.swc1(0, s.wrapping_add(0x24));
        }

        // font->scale = font->baseScale * escale; measure the text.
        c.cycles += 18;
        let f = font as u32;
        c.lwc1(3, s.wrapping_add(0x20));
        c.g[A0][0] = font;
        c.lwc1(2, s.wrapping_add(0x24));
        c.g[A2][0] = sx(s.wrapping_add(0x30));
        c.lwc1(1, f.wrapping_add(FONT_BASE_SCALE));
        c.g[A3][0] = 0;
        c.lwc1(0, f.wrapping_add(FONT_BASE_SCALE + 4));
        c.mul_s(1, 1, 3);
        c.g[A1][0] = c.lw(s.wrapping_add(0x94));
        c.mul_s(0, 0, 2);
        c.mov_s(12, 1);
        c.swc1(1, f.wrapping_add(FONT_SCALE));
        c.mov_s(13, 0);
        c.swc1(0, f.wrapping_add(FONT_SCALE + 4));
        call_ptr(c, FONT_TEXT_EXTENT, 0x001f_1c1c)?;

        // Alignment: 0x7f takes the element's own.
        c.g[V0][0] = FROM_DEF;
        c.g[T1][0] = align;
        if align == FROM_DEF {
            c.cycles += 1;
            c.g[T1][0] = c.lb((def as u32).wrapping_add(DEF_ALIGN));
        }
        c.cycles += 2;
        c.g[T2][0] = flags;
        if flags == FROM_DEF {
            c.cycles += 4;
            c.g[V0][0] = DEF_SIZE;
            c.mult(0, V1, S5, V0);
            let d = (c.g[V1][0] as u32).wrapping_add(c.g[S4][0] as u32);
            c.g[V0][0] = sx(d);
            c.g[T2][0] = c.lb(d.wrapping_add(DEF_FLAGS));
        }

        // HUD_AlignElemPos(ctx, out, pos, size, scale, ax, ay, a5).
        c.cycles += 13;
        let s = sp(c);
        c.lwc1(0, s.wrapping_add(0x38));
        c.g[A2][0] = sx(s.wrapping_add(0x10));
        c.lwc1(1, s.wrapping_add(0x3c));
        c.g[A1][0] = sx(s.wrapping_add(0x40));
        c.g[A0][0] = c.lw(s.wrapping_add(0x90));
        c.g[A3][0] = sx(s.wrapping_add(0x50));
        c.g[T3][0] = c.lw(s.wrapping_add(0x98));
        c.g[T0][0] = c.g[SP][0];
        c.swc1(0, s.wrapping_add(0x50));
        c.swc1(1, s.wrapping_add(0x54));
        HUD_ALIGN_ELEM_POS.call(c, 0x001f_1c70)?;
        let s = sp(c);
        c.lwc1(1, s.wrapping_add(0x40));
        if pos_off != 0 {
            // out += posOff.
            c.cycles += 7;
            let o = pos_off as u32;
            c.lwc1(3, o.wrapping_add(0x4));
            c.lwc1(2, o);
            c.lwc1(0, s.wrapping_add(0x44));
            c.add_s(1, 1, 2);
            c.add_s(0, 0, 3);
            c.swc1(1, s.wrapping_add(0x40));
            c.swc1(0, s.wrapping_add(0x44));
        }
        c.cycles += 2;
        c.lwc1(1, s.wrapping_add(0x40));
        if rect != 0 {
            // rect = (out.x, out.y, extent.w, extent.h).
            c.cycles += 7;
            let r = rect as u32;
            c.lwc1(2, s.wrapping_add(0x44));
            c.lwc1(3, s.wrapping_add(0x38));
            c.lwc1(0, s.wrapping_add(0x3c));
            c.swc1(1, r);
            c.swc1(0, r.wrapping_add(0xc));
            c.swc1(2, r.wrapping_add(0x4));
            c.swc1(3, r.wrapping_add(0x8));
        }

        // The colour (sp+0x60): the caller's or the element's.
        c.cycles += 3;
        let color = c.lw(s.wrapping_add(0x140));
        c.g[A0][0] = color;
        c.g[V1][0] = color;
        if color == 0 {
            c.cycles += 7;
            c.g[A0][0] = DEF_SIZE;
            c.g[A1][0] = sx(s.wrapping_add(0x60));
            c.mult(0, V0, S5, A0);
            c.g[A0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[S4][0] as u32));
            HUD_GET_ELEM_COLOR.call(c, 0x001f_1cd8)?;
        } else {
            c.cycles += 9;
            copy16_unaligned(c, A0, A1, color as u32, s.wrapping_add(0x60));
        }
        c.g[A2][0] = DEF_SIZE;

        // Tint (col.r, 0, 0, 0) at sp+0x70; the element's layer into the
        // render state; colour and tint into the font; draw.
        c.cycles += 72;
        let s = sp(c);
        c.lwc1(0, s.wrapping_add(0x60));
        c.mult(0, V0, S5, A2);
        c.sw(s.wrapping_add(0x74), 0);
        c.swc1(0, s.wrapping_add(0x70));
        c.g[T0][0] = LAYER_KEEP;
        c.sw(s.wrapping_add(0x78), 0);
        c.sw(s.wrapping_add(0x7c), 0);
        let d = (c.g[V0][0] as u32).wrapping_add(c.g[S4][0] as u32);
        c.g[A2][0] = sx(d);
        c.g[A1][0] = c.lw(s.wrapping_add(0x94));
        let gp = c.g[GP][0] as u32;
        let renderer = c.lw(gp.wrapping_sub(GP_RENDERER));
        let layer = c.lb(d.wrapping_add(DEF_LAYER));
        let state = c.lw((renderer as u32).wrapping_add(RENDER_STATE));
        c.g[A3][0] = state;
        let layer = sx((layer as u32) << 5) & 0x3e0;
        c.g[V1][0] = layer;
        let word = c.lw((state as u32).wrapping_add(0x8));
        let word = (word & LAYER_KEEP) | layer;
        c.g[V0][0] = word;
        c.sw((state as u32).wrapping_add(0x8), word);
        copy16_unaligned(c, V1, A2, s.wrapping_add(0x60), f.wrapping_add(FONT_COLOR));
        c.lwc1(12, s.wrapping_add(0x40));
        c.lwc1(13, s.wrapping_add(0x44));
        copy16_unaligned(c, V1, A2, s.wrapping_add(0x70), f.wrapping_add(FONT_TINT));
        c.g[A0][0] = font;
        call_ptr(c, FONT_DRAW_TEXT, 0x001f_1d9c)?;

        // Reset the tint to (1, 0, 0, 0) and the scale to baseScale * (1, 1).
        c.g[AT][0] = 0x3f80_0000;
        c.mtc1(AT, 0);
        let s = sp(c);
        c.sw(s.wrapping_add(0x84), 0);
        c.swc1(0, s.wrapping_add(0x80));
        c.sw(s.wrapping_add(0x88), 0);
        c.sw(s.wrapping_add(0x8c), 0);
        c.lwc1(3, s);
        copy16_unaligned(c, V1, A0, s.wrapping_add(0x80), f.wrapping_add(FONT_TINT));
        frame.restore(c, S0, 0x130);
        c.lwc1(2, s.wrapping_add(0x4));
        c.lwc1(0, f.wrapping_add(FONT_BASE_SCALE));
        c.lwc1(1, f.wrapping_add(FONT_BASE_SCALE + 4));
        c.mul_s(0, 0, 3);
        frame.restore(c, S2, 0x110);
        c.mul_s(1, 1, 2);
        frame.restore(c, S3, 0x100);
        frame.restore(c, S4, 0xf0);
        c.swc1(0, f.wrapping_add(FONT_SCALE));
        c.swc1(1, f.wrapping_add(FONT_SCALE + 4));
        frame.restore(c, S1, 0x120);
        frame.restore(c, S5, 0xe0);
        frame.restore(c, S6, 0xd0);
        frame.restore(c, S7, 0xc0);
        frame.restore(c, FP, 0xb0);
        frame.restore_ra(c, 0xa0);
        frame.close(c);
        Ok(())
    })
}

/// `void HUD_DrawTime(HUD* hud, int a, int b, int c, int frac (t0), int
/// flags (t1), const float pos[2] (t2), const float scale[2] (t3), const
/// sColor* colour, int hAlign, int vAlign, int screen)` (0x1f1840): draws a
/// race time "aa:bb:cc" (each "%02d") with an optional sign in front and
/// ".frac" behind. Lays the box out (`HUD_AlignElemPos`, width from three
/// or four digit groups), scales and colours the font, then draws group by
/// group; a group starting with '1' is shifted right by the narrow-'1'
/// width per leading '1'. Frame 0xe0 (s0-s7, f20-f22; the size at +0, the
/// pen position at +0x10, the three strings at +0x20/+0x24/+0x28).
pub fn hud_draw_time(c: &mut Cpu) {
    use hud_time::*;
    guest(c, |c| {
        c.cycles += 25;
        let frame = Frame::open(c, 0xe0);
        c.g[AT][0] = 0x4040_0000; // 3.0: digit groups
        c.mtc1(AT, 5);
        for (reg, off) in [
            (S3, 0x80),
            (S5, 0x60),
            (S0, 0xb0),
            (S1, 0xa0),
            (S4, 0x70),
            (S6, 0x50),
            (S7, 0x40),
            (S2, 0x90),
        ] {
            frame.save(c, reg, off);
        }
        frame.save_ra(c, 0x30);
        c.g[S3][0] = c.g[T1][0];
        c.g[S5][0] = c.g[A2][0];
        c.g[A2][0] = c.g[T2][0];
        c.g[S1][0] = c.g[A0][0];
        c.g[S4][0] = c.g[A1][0];
        c.g[S6][0] = c.g[A3][0];
        c.g[S7][0] = c.g[T0][0];
        c.g[S0][0] = c.g[T3][0];
        for (f, off) in [(22, 0xd0), (21, 0xc8), (20, 0xc0)] {
            frame.save_fpr(c, f, off);
        }
        c.g[V0][0] = c.g[S3][0] & FLAG_FRACTION;
        if c.g[V0][0] != 0 {
            c.cycles += 2;
            c.g[AT][0] = 0x4080_0000; // 4.0
            c.mtc1(AT, 5);
        }
        let hud = r32(c, S1);
        let stk = |c: &Cpu, off: u32| sp(c).wrapping_add(off);

        // 0x1f18ac: the box size {groups * sep + (digit + 4) * (groups - 1),
        // lines * base height}, aligned into the pen position.
        c.cycles += 57;
        c.g[AT][0] = 0x4000_0000; // 2.0
        c.mtc1(AT, 20);
        c.g[A0][0] = c.g[S1][0];
        c.lwc1(0, hud.wrapping_add(SEP_W));
        c.g[A1][0] = sx(stk(c, 0x10));
        c.g[AT][0] = 0x3f80_0000; // 1.0
        c.mtc1(AT, 3);
        c.g[A3][0] = c.g[SP][0];
        c.add_s(0, 0, 20);
        c.g[V0][0] = c.lw(hud.wrapping_add(FONT));
        c.sub_s(3, 5, 3);
        c.lwc1(1, hud.wrapping_add(DIGIT_W));
        c.lwc1(2, at(c, V0, FONT_LINES));
        c.cvt_s_w(2, 2);
        c.lwc1(4, at(c, V0, FONT_BASE_H));
        c.add_s(0, 0, 20);
        c.g[T1][0] = c.lw(stk(c, 0xe8));
        c.mul_s(1, 1, 5);
        c.g[T2][0] = c.lw(stk(c, 0xf0));
        c.mul_s(2, 2, 4);
        c.g[T3][0] = c.lw(stk(c, 0xf8));
        c.mul_s(0, 0, 3);
        c.g[T0][0] = c.g[S0][0];
        c.swc1(2, stk(c, 0x4));
        c.add_s(1, 1, 0);
        c.swc1(1, stk(c, 0));
        HUD_ALIGN_ELEM_POS.call(c, 0x001f_1918)?;
        // Font size = base * scale; colour; f21/f20/f22 = scaled digit
        // advance, '1' narrowing, separator advance.
        c.g[V0][0] = c.lw(hud.wrapping_add(FONT));
        c.g[A0][0] = c.g[S3][0] & FLAG_SIGN;
        c.lwc1(1, r32(c, S0));
        c.lwc1(0, at(c, V0, FONT_BASE_W));
        c.lwc1(2, at(c, V0, FONT_BASE_H));
        c.mul_s(0, 0, 1);
        c.swc1(0, at(c, V0, FONT_SIZE_W));
        c.lwc1(1, at(c, S0, 4));
        c.mul_s(2, 2, 1);
        c.swc1(2, at(c, V0, FONT_SIZE_H));
        c.g[V0][0] = c.lw(stk(c, 0xe0));
        c.g[V1][0] = c.lw(hud.wrapping_add(FONT));
        c.ldl(A1, at(c, V0, 0x7));
        c.ldr(A1, at(c, V0, 0));
        c.ldl(A2, at(c, V0, 0xf));
        c.ldr(A2, at(c, V0, 0x8));
        c.sdl(A1, at(c, V1, FONT_COLOUR + 7));
        c.sdr(A1, at(c, V1, FONT_COLOUR));
        c.sdl(A2, at(c, V1, FONT_COLOUR + 0xf));
        c.sdr(A2, at(c, V1, FONT_COLOUR + 8));
        c.lwc1(3, hud.wrapping_add(DIGIT_W));
        c.lwc1(2, hud.wrapping_add(SEP_W));
        c.add_s(3, 3, 20);
        c.lwc1(1, r32(c, S0));
        c.add_s(2, 2, 20);
        c.lwc1(0, hud.wrapping_add(ONE_W));
        c.mul_s(21, 3, 1);
        c.mul_s(20, 0, 1);
        c.mul_s(22, 2, 1);
        if c.g[A0][0] != 0 {
            // 0x1f1994: the sign.
            c.cycles += 3;
            c.g[V0][0] = c.g[S3][0] & FLAG_MINUS;
            c.lwc1(12, stk(c, 0x10));
            let (text, ret_to) = if c.g[V0][0] != 0 {
                c.cycles += 7;
                (STR_MINUS, 0x001f_19b0)
            } else {
                c.cycles += 6;
                (STR_PLUS, 0x001f_19cc)
            };
            c.g[A1][0] = sx(text);
            c.g[A0][0] = c.lw(hud.wrapping_add(FONT));
            c.lwc1(13, stk(c, 0x14));
            call_ptr(c, FONT_DRAW_TEXT, ret_to)?;
            c.lwc1(0, stk(c, 0x10));
            c.cycles += 3;
            c.lwc1(1, hud.wrapping_add(SIGN_ADVANCE));
            c.add_s(0, 0, 1);
            c.swc1(0, stk(c, 0x10));
        }

        // 0x1f19dc: the three groups as text.
        c.cycles += 20;
        c.g[S0][0] = sx(FMT_TWO_DIGITS);
        c.g[S2][0] = sx(stk(c, 0x20));
        c.g[A2][0] = c.g[S4][0];
        c.g[A0][0] = c.g[S2][0];
        c.g[A1][0] = c.g[S0][0];
        call_ptr(c, SPRINTF, 0x001f_19f8)?;
        c.g[A0][0] = sx(stk(c, 0x24));
        c.g[A2][0] = c.g[S5][0];
        c.g[A1][0] = c.g[S0][0];
        call_ptr(c, SPRINTF, 0x001f_1a08)?;
        c.g[A1][0] = c.g[S0][0];
        c.g[A2][0] = c.g[S6][0];
        c.g[A0][0] = sx(stk(c, 0x28));
        call_ptr(c, SPRINTF, 0x001f_1a18)?;
        // f0 = '1' narrowing per leading '1' of the group (two digits).
        c.g[V0][0] = c.lb(stk(c, 0x20));
        c.g[V1][0] = b'1' as u64;
        c.mtc1(0, 0);
        if c.g[V0][0] == c.g[V1][0] {
            c.mov_s(0, 20);
        }
        c.cycles += 3;
        c.g[V0][0] = c.lb(stk(c, 0x21));
        if c.g[V0][0] == c.g[V1][0] {
            c.add_s(0, 0, 20);
        }
        c.cycles += 14;
        c.lwc1(12, stk(c, 0x10));
        c.g[A1][0] = c.g[S2][0];
        c.g[A0][0] = c.lw(hud.wrapping_add(FONT));
        c.g[S4][0] = c.g[S3][0] & FLAG_FRACTION;
        c.add_s(12, 12, 0);
        c.lwc1(13, stk(c, 0x14));
        c.g[S3][0] = b'1' as u64;
        c.g[S2][0] = 1;
        call_ptr(c, FONT_DRAW_TEXT, 0x001f_1a5c)?;
        c.lwc1(0, stk(c, 0x10));
        c.g[S0][0] = sx(stk(c, 0x24));
        c.add_s(0, 0, 21);
        c.swc1(0, stk(c, 0x10));
        // 0x1f1a70: separator, then the next group (s2 counts down 1, 0).
        loop {
            c.cycles += 12;
            c.g[A0][0] = c.lw(hud.wrapping_add(FONT));
            c.lwc1(12, stk(c, 0x10));
            c.lwc1(13, stk(c, 0x14));
            c.g[A1][0] = c.lw(hud.wrapping_add(SEPARATOR));
            call_ptr(c, FONT_DRAW_TEXT, 0x001f_1a84)?;
            c.lwc1(0, stk(c, 0x10));
            c.mtc1(0, 1);
            c.add_s(0, 0, 22);
            c.swc1(0, stk(c, 0x10));
            c.g[V0][0] = c.lb(r32(c, S0));
            if c.g[V0][0] == c.g[S3][0] {
                c.mov_s(1, 20);
            }
            c.cycles += 3;
            c.g[V0][0] = c.lb(at(c, S0, 1));
            if c.g[V0][0] == c.g[S3][0] {
                c.add_s(1, 1, 20);
            }
            c.cycles += 11;
            c.add_s(12, 0, 1);
            c.g[A0][0] = c.lw(hud.wrapping_add(FONT));
            c.lwc1(13, stk(c, 0x14));
            c.g[A1][0] = c.g[S0][0];
            c.g[S0][0] = sx(at(c, S0, 4));
            c.g[S2][0] = sx(r32(c, S2).wrapping_sub(1));
            call_ptr(c, FONT_DRAW_TEXT, 0x001f_1ac8)?;
            c.lwc1(0, stk(c, 0x10));
            c.add_s(12, 0, 21);
            let more = (c.g[S2][0] as i64) >= 0;
            c.swc1(12, stk(c, 0x10));
            if !more {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, 0x001f_1a70);
            }
        }
        c.cycles += 2;
        c.g[A1][0] = 0x4a_0000;
        if c.g[S4][0] != 0 {
            // ".%02d" with the fraction.
            c.cycles += 5;
            c.g[A0][0] = c.lw(hud.wrapping_add(FONT));
            c.lwc1(13, stk(c, 0x14));
            c.g[A1][0] = sx(FMT_FRACTION);
            c.g[A2][0] = c.g[S7][0];
            FONT_DRAW_TEXT_VARARGS.call(c, 0x001f_1af4)?;
        }
        c.cycles += 14;
        for (reg, off) in [
            (S0, 0xb0),
            (S1, 0xa0),
            (S2, 0x90),
            (S3, 0x80),
            (S4, 0x70),
            (S5, 0x60),
            (S6, 0x50),
            (S7, 0x40),
        ] {
            frame.restore(c, reg, off);
        }
        frame.restore_ra(c, 0x30);
        for (f, off) in [(22, 0xd0), (21, 0xc8), (20, 0xc0)] {
            frame.restore_fpr(c, f, off);
        }
        frame.close(c);
        Ok(())
    })
}

pub(crate) mod hud_time_elem {
    use super::ee;
    use super::Callee;

    /// `HudElemDef` (0x24 bytes): pos (2 x s16), size, scale (2 x f32) at
    /// +0x8, colour at +0x10, horizontal / vertical alignment (s8) at
    /// +0x20 / +0x21.
    pub const DEF_SIZE: u64 = 0x24;

    pub const DEF_ALIGN_H: u32 = 0x20;

    pub const DEF_ALIGN_V: u32 = 0x21;

    pub const GET_ELEM_POS: Callee = Callee {
        addr: 0x001e_91f8,
        f: ee::s04::f_001e91f8,
    };

    pub const GET_ELEM_SCALE: Callee = Callee {
        addr: 0x001e_9290,
        f: ee::s04::f_001e9290,
    };

    pub const GET_ELEM_COLOR: Callee = Callee {
        addr: 0x001e_91a8,
        f: ee::s04::f_001e91a8,
    };

    pub const DRAW_TIME: Callee = Callee {
        addr: 0x001f_1840,
        f: ee::s04::f_001f1840,
    };
}

pub(crate) mod hud_seg {

    /// The renderer (`*(gp - 0x854)`): interface vtable at +0x10d8, slot
    /// 0x238 = `DrawStrip(verts, count, flags)`.
    #[cfg(test)]
    pub const RENDERER_GP: u32 = 0x854;

    pub const RENDERER_VT: u32 = 0x10d8;

    pub const VT_DRAW_STRIP: u32 = 0x238;

    /// Strip vertex (0x30 bytes, on the stack): u, v, q at +0, colour words
    /// at +0x10..+0x1c, position vector at +0x20.
    pub const VERTEX_SIZE: u32 = 0x30;

    pub const V_Q: u32 = 0x8;

    pub const V_COLOUR: u32 = 0x10;

    /// Taller panels get 36-pixel end caps (8 vertices instead of 4).
    pub const CAP_MIN_HEIGHT: u32 = 0x4290_0000;
}

/// `void HUD_DrawTimeElem(HUD* hud, int a, int b, int c, int frac (t0),
/// int flags (t1), HudElemDef* defs (t2), int idx (t3), int screen,
/// float* scaleMul, float* posOff, sColor* color)` (0x1f16c0): draws a race
/// time at HUD element `defs[idx]`: the element's position (shifted by
/// `posOff`), its scale (times `scaleMul`), the caller's colour or the
/// element's, and the element's alignment, all handed to `HUD_DrawTime`.
/// Frame 0x100 (s0-s7, fp; pos at +0x20, scale at +0x30, colour at +0x40).
pub fn hud_draw_time_elem(c: &mut Cpu) {
    use hud_time_elem::*;
    guest(c, |c| {
        c.cycles += 33;
        let frame = Frame::open(c, 0x100);
        c.g[V0][0] = DEF_SIZE;
        frame.save(c, S4, 0xb0);
        c.g[S4][0] = c.g[T3][0];
        frame.save(c, S3, 0xc0);
        c.mult(0, V1, S4, V0);
        c.g[S3][0] = c.g[T2][0];
        frame.save(c, S1, 0xe0);
        frame.save(c, S6, 0x90);
        let s = sp(c);
        c.sw(s.wrapping_add(0x50), c.g[A0][0]);
        c.g[S6][0] = c.g[A1][0];
        // The element: defs + idx * 0x24.
        let def = sx((c.g[V1][0] as u32).wrapping_add(c.g[S3][0] as u32));
        c.g[S1][0] = def;
        frame.save(c, S0, 0xf0);
        frame.save(c, S2, 0xd0);
        c.g[A1][0] = sx(s.wrapping_add(0x20));
        frame.save(c, S5, 0xa0);
        c.g[A0][0] = def;
        frame.save(c, S7, 0x80);
        frame.save(c, FP, 0x70);
        c.g[S7][0] = c.g[A2][0];
        c.sw(s.wrapping_add(0x54), c.g[T0][0]);
        c.sw(s.wrapping_add(0x58), c.g[T1][0]);
        let scale_mul = c.lw(s.wrapping_add(0x108));
        c.g[S0][0] = scale_mul;
        let pos_off = c.lw(s.wrapping_add(0x110));
        c.g[S2][0] = pos_off;
        let color = c.lw(s.wrapping_add(0x118));
        c.g[S5][0] = color;
        frame.save_ra(c, 0x60);
        c.g[FP][0] = c.g[A3][0];
        GET_ELEM_POS.call(c, 0x001f_1730)?;
        c.g[A1][0] = sx(sp(c).wrapping_add(0x30));
        c.g[A0][0] = def;
        GET_ELEM_SCALE.call(c, 0x001f_173c)?;

        // scale *= scaleMul.
        let s = sp(c);
        c.lwc1(1, s.wrapping_add(0x30));
        if scale_mul != 0 {
            c.cycles += 7;
            let m = scale_mul as u32;
            c.lwc1(3, m.wrapping_add(0x4));
            c.lwc1(2, m);
            c.lwc1(0, s.wrapping_add(0x34));
            c.mul_s(1, 1, 2);
            c.mul_s(0, 0, 3);
            c.swc1(1, s.wrapping_add(0x30));
            c.swc1(0, s.wrapping_add(0x34));
        }

        // pos += posOff.
        c.cycles += 2;
        c.lwc1(1, s.wrapping_add(0x20));
        if pos_off != 0 {
            c.cycles += 7;
            let o = pos_off as u32;
            c.lwc1(3, o.wrapping_add(0x4));
            c.lwc1(2, o);
            c.lwc1(0, s.wrapping_add(0x24));
            c.add_s(1, 1, 2);
            c.add_s(0, 0, 3);
            c.swc1(1, s.wrapping_add(0x20));
            c.swc1(0, s.wrapping_add(0x24));
        }

        // The colour at sp+0x40: the element's or the caller's.
        c.cycles += 2;
        let col = sx(s.wrapping_add(0x40));
        c.g[S0][0] = col;
        if color == 0 {
            c.cycles += 5;
            c.g[A0][0] = def;
            c.g[A1][0] = col;
            GET_ELEM_COLOR.call(c, 0x001f_1798)?;
        } else {
            c.cycles += 9;
            crate::game::fe::ovstatehud::copy16_unaligned(
                c,
                A0,
                A1,
                color as u32,
                s.wrapping_add(0x40),
            );
        }
        c.g[V1][0] = DEF_SIZE;

        // HUD_DrawTime(hud, a, b, c, frac, flags, pos, scale, &col,
        // def.alignH, def.alignV, screen).
        c.cycles += 30;
        let s = sp(c);
        c.sw(s, col);
        c.mult(0, V0, S4, V1);
        c.g[A0][0] = c.lw(s.wrapping_add(0x50));
        c.g[T0][0] = c.lw(s.wrapping_add(0x54));
        c.g[A1][0] = c.g[S6][0];
        c.g[T1][0] = c.lw(s.wrapping_add(0x58));
        c.g[A2][0] = c.g[S7][0];
        c.g[A3][0] = c.g[FP][0];
        c.g[T3][0] = sx(s.wrapping_add(0x30));
        let d = (c.g[V0][0] as u32).wrapping_add(c.g[S3][0] as u32);
        c.g[V1][0] = sx(d);
        c.g[T2][0] = sx(s.wrapping_add(0x20));
        let align_h = c.lb(d.wrapping_add(DEF_ALIGN_H));
        c.sw(s.wrapping_add(0x8), align_h);
        let screen = c.lw(s.wrapping_add(0x100));
        c.g[V0][0] = screen;
        let align_v = c.lb(d.wrapping_add(DEF_ALIGN_V));
        c.g[T4][0] = align_v;
        c.sw(s.wrapping_add(0x18), screen);
        c.sw(s.wrapping_add(0x10), align_v);
        DRAW_TIME.call(c, 0x001f_180c)?;

        frame.restore(c, S0, 0xf0);
        frame.restore(c, S1, 0xe0);
        frame.restore(c, S2, 0xd0);
        frame.restore(c, S3, 0xc0);
        frame.restore(c, S4, 0xb0);
        frame.restore(c, S5, 0xa0);
        frame.restore(c, S6, 0x90);
        frame.restore(c, S7, 0x80);
        frame.restore(c, FP, 0x70);
        frame.restore_ra(c, 0x60);
        frame.close(c);
        Ok(())
    })
}

/// `void HUD_DrawPanelSegment(void*, const float colour[4], const float
/// pos[2], float w, float h, float u0, float v0, float u1, float v1)`
/// (0x21ea00): draw a textured HUD panel piece as one vertex strip through
/// the renderer: 4 vertices, or 8 when `h > 72` (36-pixel caps at the top
/// and bottom, the middle rows at the texture's middle v). Colour channels
/// are scaled by 128 to integers; q is 1. The vertices are built on the
/// stack as the original does (vector temporaries at sp+0x180 / sp+0xc0).
pub fn hud_draw_panel_segment(c: &mut Cpu) {
    use crate::call::VSlot;
    use hud_seg::*;
    guest(c, |c| {
        c.cycles += 8;
        c.g[AT][0] = CAP_MIN_HEIGHT as u64;
        c.mtc1(AT, 0);
        let frame = Frame::open(c, 0x1a0);
        frame.save_ra(c, 0x190);
        c.c_lt_s(0, 13);
        let capped = c.fcc();
        c.g[T1][0] = c.g[A2][0]; // pos
        let (count, ctor_head, vert_head) = if capped {
            c.cycles += 4;
            c.add_s(7, 15, 17); // v0 + v1 (halved below: the middle v)
            c.g[V0][0] = 7;
            (8u32, 0x0021_ea30, 0x0021_eaa0)
        } else {
            c.cycles += 3;
            c.g[V0][0] = 3;
            (4u32, 0x0021_ebf8, 0x0021_ec68)
        };
        c.g[V1][0] = u64::MAX;
        // The vertex array's (empty) constructor loop.
        loop {
            c.cycles += 7;
            c.g[V0][0] = sx(r32(c, V0).wrapping_sub(1));
            c.g[A0][0] = 0;
            if c.g[V0][0] == c.g[V1][0] {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, ctor_head);
            }
        }
        // Colour channels * 128 as integers: t0, a3, a1, a2 = r, g, b, a.
        c.cycles += 21;
        let colour = r32(c, A1);
        c.g[AT][0] = 0x4300_0000; // 128.0
        c.mtc1(AT, 1);
        c.lwc1(0, colour + 0x8);
        c.g[V1][0] = c.g[SP][0];
        c.lwc1(4, colour + 0xc);
        c.lwc1(2, colour);
        c.mul_s(0, 0, 1);
        c.lwc1(3, colour + 0x4);
        c.mul_s(4, 4, 1);
        c.mul_s(2, 2, 1);
        c.g[AT][0] = 0x3f80_0000; // 1.0
        c.mtc1(AT, 5);
        c.mul_s(3, 3, 1);
        c.cvt_w_s(1, 0);
        c.mfc1(A1, 1);
        c.cvt_w_s(1, 2);
        c.mfc1(T0, 1);
        c.cvt_w_s(1, 3);
        c.mfc1(A3, 1);
        c.cvt_w_s(0, 4);
        c.mfc1(A2, 0);
        // Colour, q = 1 and u (u0 for even vertices, u1 for odd ones).
        loop {
            c.cycles += 7;
            let v = r32(c, V1);
            c.sw(v + V_COLOUR + 0xc, c.g[T0][0]);
            c.g[V0][0] = c.g[A0][0] & 1;
            c.sw(v + V_COLOUR, c.g[A3][0]);
            c.sw(v + V_COLOUR + 0x4, c.g[A1][0]);
            c.sw(v + V_COLOUR + 0x8, c.g[A2][0]);
            c.swc1(5, v + V_Q);
            if c.g[V0][0] != 0 {
                c.cycles += 2;
                c.swc1(16, v);
            } else {
                c.cycles += 1;
                c.swc1(14, v);
            }
            c.cycles += 4;
            c.g[A0][0] = sx(r32(c, A0).wrapping_add(1));
            c.g[V0][0] = ((c.g[A0][0] as i64) < count as i64) as u64;
            c.g[V1][0] = sx(v.wrapping_add(VERTEX_SIZE));
            if c.g[V0][0] == 0 {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, vert_head);
            }
        }
        // v coordinates and positions (x, y, 0, 1) built through a vector
        // temporary; a1 = count, a2 = the vertices, a3 = 0.
        let s = sp(c);
        let pos = r32(c, T1);
        if capped {
            c.cycles += 69;
            c.lwc1(0, pos + 0x4);
            c.g[A1][0] = 0x8;
            c.lwc1(3, pos);
            c.g[A2][0] = c.g[SP][0];
            c.g[AT][0] = 0x3f800000;
            c.mtc1(1, 1);
            c.add_s(6, 0, 13);
            c.swc1(3, s + 0x180);
            c.add_s(5, 3, 12);
            c.sw(s + 0x188, 0u64);
            c.g[A3][0] = 0u64;
            c.swc1(0, s + 0x184);
            c.swc1(1, s + 0x18c);
            c.g[AT][0] = 0x42100000;
            c.mtc1(1, 2);
            c.lq(8, s + 0x180);
            c.swc1(5, s + 0x180);
            c.add_s(4, 0, 2);
            c.sw(s + 0x188, 0u64);
            c.sub_s(2, 6, 2);
            c.g[AT][0] = 0x3f000000;
            c.mtc1(1, 0);
            c.lq(4, s + 0x180);
            c.swc1(3, s + 0x180);
            c.mul_s(0, 7, 0);
            c.sw(s + 0x188, 0u64);
            c.swc1(4, s + 0x184);
            c.sq(8, s + 0x20);
            c.lq(2, s + 0x180);
            c.swc1(5, s + 0x180);
            c.sw(s + 0x188, 0u64);
            c.sq(4, s + 0x50);
            c.lq(3, s + 0x180);
            c.sq(2, s + 0x80);
            c.swc1(15, s + 0x34);
            c.swc1(0, s + 0xf4);
            c.swc1(17, s + 0x154);
            c.swc1(15, s + 0x4);
            c.swc1(0, s + 0x64);
            c.swc1(0, s + 0x94);
            c.swc1(0, s + 0xc4);
            c.swc1(17, s + 0x124);
            c.sq(3, s + 0xb0);
            c.sw(s + 0x188, 0u64);
            c.swc1(3, s + 0x180);
            c.swc1(2, s + 0x184);
            c.g[T0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x854));
            c.lq(2, s + 0x180);
            c.swc1(5, s + 0x180);
            c.sw(s + 0x188, 0u64);
            c.sq(2, s + 0xe0);
            c.lq(3, s + 0x180);
            c.swc1(3, s + 0x180);
            c.sw(s + 0x188, 0u64);
            c.swc1(6, s + 0x184);
            c.sq(3, s + 0x110);
            c.lq(4, s + 0x180);
            c.swc1(5, s + 0x180);
            c.sw(s + 0x188, 0u64);
            c.sq(4, s + 0x140);
            c.lq(2, s + 0x180);
            c.sq(2, s + 0x170);
            let vt = Addr(r32(c, T0).wrapping_add(RENDERER_VT)).lw(c);
            c.g[V1][0] = vt;
            let slot = VSlot::read(c, vt, VT_DRAW_STRIP);
            c.g[V0][0] = slot.func;
            c.g[A0][0] = slot.this(c.g[T0][0]);
            call_ptr(c, slot.func as u32, 0x0021_ebe4)?;
        } else {
            c.cycles += 39;
            c.lwc1(0, pos + 0x4);
            c.g[A1][0] = 0x4;
            c.lwc1(1, pos);
            c.g[A2][0] = c.g[SP][0];
            c.g[AT][0] = 0x3f800000;
            c.mtc1(1, 2);
            c.add_s(4, 0, 13);
            c.swc1(1, s + 0xc0);
            c.add_s(3, 1, 12);
            c.sw(s + 0xc8, 0u64);
            c.g[A3][0] = 0u64;
            c.swc1(0, s + 0xc4);
            c.swc1(2, s + 0xcc);
            c.swc1(15, s + 0x34);
            c.lq(2, s + 0xc0);
            c.swc1(3, s + 0xc0);
            c.sw(s + 0xc8, 0u64);
            c.sq(2, s + 0x20);
            c.lq(4, s + 0xc0);
            c.swc1(1, s + 0xc0);
            c.sw(s + 0xc8, 0u64);
            c.swc1(4, s + 0xc4);
            c.swc1(17, s + 0x94);
            c.lq(3, s + 0xc0);
            c.swc1(3, s + 0xc0);
            c.sw(s + 0xc8, 0u64);
            c.sq(4, s + 0x50);
            c.lq(2, s + 0xc0);
            c.sq(3, s + 0x80);
            c.sq(2, s + 0xb0);
            c.swc1(15, s + 0x4);
            c.swc1(17, s + 0x64);
            c.g[T0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x854));
            let vt = Addr(r32(c, T0).wrapping_add(RENDERER_VT)).lw(c);
            c.g[V0][0] = vt;
            let slot = VSlot::read(c, vt, VT_DRAW_STRIP);
            c.g[V1][0] = slot.func;
            c.g[A0][0] = slot.this(c.g[T0][0]);
            call_ptr(c, slot.func as u32, 0x0021_ed38)?;
        }
        frame.restore_ra(c, 0x190);
        c.cycles += 2;
        frame.close(c);
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// 0x1f3188 LoadIndicator_Update

pub(crate) mod fading_text {

    /// The text box's element in the element table (a1 + 0x870, 0x24 bytes;
    /// +0x20 horizontal alignment, +0x21 vertical, +0x22 draw row).
    pub const ELEM: u32 = 0x870;

    /// Fade-in progress (0..1; 1 = fully in).
    pub const FADE: u32 = 0x194;

    /// Text alpha (scales the colour's first component).
    pub const ALPHA: u32 = 0x198;

    /// The lines: a string each, 0x68 apart, with width (+0x60) and height
    /// (+0x64).
    pub const LINES: u32 = 0x19c;

    pub const LINE_WIDTH: u32 = 0x1fc;

    pub const LINE_HEIGHT: u32 = 0x200;

    pub const LINE_STRIDE: u32 = 0x68;

    pub const LINE_COUNT: u32 = 0x3a4;

    /// Lines past this index are drawn dimmed.
    pub const LIT_LINES: u32 = 0x3a8;

    /// The box size (w, h).
    pub const BOX_SIZE: u32 = 0x3ac;

    /// The text objects: B for the later lines, A for the first.
    pub const TEXT_B: u32 = 0x428;

    pub const TEXT_A: u32 = 0x42c;

    /// The sprite table; the three box pieces are at +0x50.
    pub const SPRITES: u32 = 0x494;

    /// Line colours (16 bytes each, static data).
    pub const COLOUR_FIRST: u32 = 0x004c_86a8;

    pub const COLOUR_LIT: u32 = 0x004c_86c8;

    pub const COLOUR_DIM: u32 = 0x004c_86e8;
}

/// `ldl/ldr reg, a` (an unaligned doubleword load).
#[inline(always)]
pub(crate) fn fading_text_ld(c: &mut Cpu, reg: usize, a: u32) {
    c.ldl(reg, a.wrapping_add(7));
    c.ldr(reg, a);
}

/// `sdl/sdr reg, a` (an unaligned doubleword store).
#[inline(always)]
pub(crate) fn fading_text_sd(c: &mut Cpu, reg: usize, a: u32) {
    c.sdl(reg, a.wrapping_add(7));
    c.sdr(reg, a);
}

/// Copy a line colour (16 bytes at `src`) to sp+0x10 through `ra`/`rb`,
/// then `f0` = its first component.
#[inline(always)]
pub(crate) fn fading_text_colour(c: &mut Cpu, src: u32, ra: usize, rb: usize) {
    let sp_ = sp(c);
    fading_text_ld(c, ra, src);
    fading_text_ld(c, rb, src.wrapping_add(8));
    fading_text_sd(c, ra, p(sp_, 0x10));
    fading_text_sd(c, rb, p(sp_, 0x18));
    ldf(c, 0, p(sp_, 0x10));
}

/// `void HUD_DrawFadingText(HUD* hud, HUDElem* elems, int fromSide)`
/// (0x2204a0): a text box that slides in while `hud->fade` (+0x194) rises
/// to 1 (from the bottom of the screen, or from the left when `fromSide`).
/// Lays the box out from its element (+0x870 in the element table), draws
/// the three box pieces (sprites at +0x4e4) as 4-vertex strips through the
/// renderer's vtable (+0x238), then each line (+0x19c, 0x68 apart) with
/// `Font_DrawText`, left/centre/right aligned: the first line in its own
/// colour with text object A, lit lines (up to +0x3a8) and dimmed lines in
/// theirs with text object B. Leaves both text objects' offsets at (2, 2).
pub fn hud_draw_fading_text(c: &mut Cpu) {
    guest(c, |c| {
        use fading_text::*;
        c.cycles += 63;
        let frame = Frame::open(c, 0x200);
        c.g[A3][0] = c.lw(gp(c, -0x854));
        frame.save(c, S0, 0x1d0);
        frame.save(c, S1, 0x1c0);
        frame.save(c, S2, 0x1b0);
        frame.save(c, S3, 0x1a0);
        c.g[S2][0] = c.g[A0][0];
        frame.save(c, S4, 0x190);
        c.g[S3][0] = c.g[A1][0];
        frame.save(c, S7, 0x160);
        c.g[S4][0] = c.g[A2][0];
        frame.save_fpr(c, 23, 0x1f8);
        c.g[S1][0] = add32(c.g[S3][0], ELEM as u64);
        frame.save_fpr(c, 20, 0x1e0);
        frame.save(c, S5, 0x180);
        frame.save(c, S6, 0x170);
        frame.save_ra(c, 0x150);
        frame.save_fpr(c, 22, 0x1f0);
        frame.save_fpr(c, 21, 0x1e8);
        fconst(c, 20, 0x3f80_0000);
        // The screen: (G->vtable[0x150])(G + delta), its height at +8.
        c.g[V1][0] = c.lw(at(c, A3, 0x10d8));
        c.g[A0][0] = c.lh(at(c, V1, 0x150));
        c.g[V0][0] = c.lw(at(c, V1, 0x154));
        let target = r32(c, V0);
        c.g[A0][0] = add32(c.g[A3][0], c.g[A0][0]);
        call_ptr(c, target, 0x0022_0508)?;
        let sp_ = sp(c);
        let screen = ldf(c, 0, at(c, V0, 8));
        c.g[S0][0] = sx(p(sp_, 0x20));
        c.swc1(20, sp_);
        c.g[A1][0] = c.g[S0][0];
        // f23 = 1 / screen scale
        let inv = fr(c, 20).div(screen);
        setf(c, 23, inv);
        c.swc1(20, p(sp_, 4));
        c.g[A0][0] = c.g[S1][0];
        call_ptr(c, 0x001e_91f8, 0x0022_0528)?; // HUD_GetElemPos(elem, sp+0x20)
        c.g[A1][0] = sx(p(sp_, 0x30));
        c.g[A0][0] = c.g[S1][0];
        call_ptr(c, 0x001e_9290, 0x0022_0534)?; // HUD_GetElemScale(elem, sp+0x30)
        let sy = ldf(c, 0, p(sp_, 0x34));
        c.g[A2][0] = c.g[S0][0];
        c.g[S7][0] = c.lb(at(c, S3, ELEM + 0x20));
        c.g[A0][0] = c.g[S2][0];
        let sy = sy * fr(c, 23);
        setf(c, 0, sy);
        c.g[S0][0] = c.lb(at(c, S3, ELEM + 0x22));
        c.g[T2][0] = c.lb(at(c, S3, ELEM + 0x21));
        c.g[A1][0] = sx(p(sp_, 0x50));
        c.g[A3][0] = sx(p(sp_, 0x40));
        c.g[T0][0] = c.g[SP][0];
        c.swc1(0, p(sp_, 0x34));
        c.g[T1][0] = c.g[S7][0];
        // Box size to sp+0x40, its height scaled.
        let size_at = at(c, S2, BOX_SIZE);
        fading_text_ld(c, V0, size_at);
        fading_text_sd(c, V0, p(sp_, 0x40));
        c.g[T3][0] = 0;
        let h = ldf(c, 0, p(sp_, 0x44));
        let h = h * fr(c, 23);
        setf(c, 0, h);
        c.swc1(0, p(sp_, 0x44));
        // HUD_AlignElemPos(hud, sp+0x50, pos, size, (1,1), alignX, alignY, 0)
        call_ptr(c, 0x001f_10f8, 0x0022_0588)?;
        // Slide in: (1 - fade)^2 of the way from the screen bottom (510) or
        // from left of the screen edge.
        let fade = ldf(c, 0, at(c, S2, FADE));
        let one = fr(c, 20);
        let fading = lt(c, fade, one);
        c.g[A0][0] = add32(c.g[S3][0], ELEM as u64);
        if fading {
            c.cycles += 3;
            let k = one - fade;
            setf(c, 3, k);
            let k = k * k;
            setf(c, 3, k);
            if c.g[S4][0] == 0 {
                c.cycles += 8;
                let y = ldf(c, 1, p(sp_, 0x54));
                let bottom = fconst(c, 0, 0x43ff_0000);
                let d = bottom - y;
                setf(c, 0, d);
                let d = k * d;
                setf(c, 0, d);
                setf(c, 1, y + d);
                c.swc1(1, p(sp_, 0x54));
                c.g[A0][0] = add32(c.g[S3][0], ELEM as u64);
            } else {
                c.cycles += 10;
                let x = ldf(c, 0, p(sp_, 0x50));
                let margin = fconst(c, 1, 0x41f0_0000);
                let w = ldf(c, 2, p(sp_, 0x40));
                let d = x + margin;
                setf(c, 1, d);
                let d = d + w;
                setf(c, 1, d);
                let d = k * d;
                setf(c, 1, d);
                setf(c, 0, x - d);
                c.swc1(0, p(sp_, 0x50));
            }
        }
        c.cycles += 10;
        c.g[A1][0] = sx(p(sp_, 0x10));
        call_ptr(c, 0x001e_91a8, 0x0022_05f8)?; // HUD_GetElemColor(elem, sp+0x10)
        c.g[S5][0] = add32(c.g[S0][0], 2);
        c.g[S4][0] = sx(p(sp_, 0x60));
        c.g[A1][0] = shl32(c.g[S0][0], 5);
        c.g[T0][0] = sx(p(sp_, 0x120));
        c.g[A0][0] = add32(c.g[S2][0], SPRITES as u64);
        c.g[V1][0] = u64::MAX;
        c.g[V0][0] = 3;
        // (an emptied loop: 3 down to -1)
        loop {
            c.cycles += 7;
            c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(1));
            c.g[A2][0] = 0x80;
            if c.g[V0][0] == c.g[V1][0] {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, 0x0022_0618);
            }
        }
        // Four vertices at sp+0x60 (0x30 apart): colour (0x80, 0x80, 0x80,
        // 0x80), q = 1.
        c.cycles += 5;
        fconst(c, 0, 0x3f80_0000);
        c.g[V1][0] = c.g[S4][0];
        c.g[A3][0] = add32(c.g[S4][0], 0xc0);
        let a2 = c.g[A2][0];
        c.sw(at(c, V1, 0x1c), a2);
        loop {
            c.cycles += 8;
            let v = r32(c, V1);
            c.sw(p(v, 0x10), a2);
            c.sw(p(v, 0x14), a2);
            c.sw(p(v, 0x18), a2);
            c.swc1(0, p(v, 8));
            c.g[V1][0] = add32(c.g[V1][0], 0x30);
            c.g[V0][0] = ((c.g[V1][0] as i64) < (c.g[A3][0] as i64)) as u64;
            if c.g[V0][0] == 0 {
                break;
            }
            c.sw(at(c, V1, 0x1c), a2);
            if event_due(c) {
                deliver_event_here(c, 0x0022_0648);
            }
        }
        // Piece widths (42, w - 56, 14) at sp+0x120; the box position at
        // sp+0x130; f22 = its bottom, f21 = 1.
        c.cycles += 38;
        let w = ldf(c, 0, p(sp_, 0x40));
        c.g[S0][0] = add32(c.g[A0][0], 0x50);
        let edges = fconst(c, 3, 0x4260_0000);
        c.g[S1][0] = c.g[T0][0];
        fconst(c, 1, 0x4160_0000);
        c.g[A2][0] = 0xffff_ffff_ffff_fc1f;
        setf(c, 0, w - edges);
        fconst(c, 2, 0x4228_0000);
        c.swc1(1, p(sp_, 0x138));
        c.g[A1][0] &= 0x3e0;
        c.swc1(2, p(sp_, 0x130));
        c.g[S3][0] = 2;
        c.swc1(0, p(sp_, 0x134));
        fading_text_ld(c, V0, p(sp_, 0x130));
        c.g[V1][0] = c.lw(p(sp_, 0x138));
        fading_text_sd(c, V0, p(sp_, 0x120));
        let v = c.g[V1][0];
        c.sw(p(sp_, 0x128), v);
        c.g[A0][0] = c.lw(gp(c, -0x854));
        let y = ldf(c, 1, p(sp_, 0x54));
        let h = ldf(c, 0, p(sp_, 0x44));
        fading_text_ld(c, T0, p(sp_, 0x50));
        fading_text_sd(c, T0, p(sp_, 0x130));
        setf(c, 22, y + h);
        fconst(c, 21, 0x3f80_0000);
        // Draw row: bits 5..9 of the draw state's flags = elem row.
        c.g[V1][0] = c.lw(at(c, A0, 0xe84));
        c.g[V0][0] = c.lw(at(c, V1, 8));
        c.g[V0][0] &= c.g[A2][0];
        c.g[V0][0] |= c.g[A1][0];
        let v = c.g[V0][0];
        c.sw(at(c, V1, 8), v);
        // The three box pieces, left to right.
        loop {
            c.cycles += 58;
            let off = ldf(c, 20, r32(c, S1));
            c.g[A1][0] = 4;
            let x = ldf(c, 0, p(sp_, 0x130));
            c.g[A2][0] = c.g[S4][0];
            ldf(c, 1, p(sp_, 0x134));
            c.g[A3][0] = 0;
            c.swc1(0, p(sp_, 0x140));
            setf(c, 20, x + off);
            c.sw(p(sp_, 0x148), 0);
            c.g[S1][0] = add32(c.g[S1][0], 4);
            c.swc1(1, p(sp_, 0x144));
            c.g[S3][0] = sx((c.g[S3][0] as u32).wrapping_sub(1));
            c.swc1(21, p(sp_, 0x14c));
            c.g[A0][0] = c.lw(r32(c, S0));
            // Vertex positions: (x, y), (x2, y), (x, bottom), (x2, bottom).
            c.lq(V1, p(sp_, 0x140));
            c.g[S0][0] = add32(c.g[S0][0], 4);
            c.swc1(20, p(sp_, 0x140));
            c.sw(p(sp_, 0x148), 0);
            c.sq(V1, p(sp_, 0x80));
            c.lq(V0, p(sp_, 0x140));
            c.swc1(0, p(sp_, 0x140));
            c.sw(p(sp_, 0x148), 0);
            c.swc1(22, p(sp_, 0x144));
            c.sq(V0, p(sp_, 0xb0));
            c.lq(V1, p(sp_, 0x140));
            c.swc1(20, p(sp_, 0x140));
            c.sw(p(sp_, 0x148), 0);
            c.sq(V1, p(sp_, 0xe0));
            c.lq(V0, p(sp_, 0x140));
            c.sq(V0, p(sp_, 0x110));
            // Texture coordinates from the sprite (u0 +0x10, v0 +0xc, u1
            // +0x14, v1 +0x18).
            let s = r32(c, A0);
            c.lwc1(0, p(s, 0x10));
            c.swc1(0, p(sp_, 0x60));
            c.lwc1(1, p(s, 0xc));
            c.swc1(1, p(sp_, 0x64));
            c.lwc1(0, p(s, 0x14));
            c.swc1(0, p(sp_, 0x90));
            c.lwc1(1, p(s, 0xc));
            c.g[T0][0] = c.lw(gp(c, -0x854));
            c.swc1(1, p(sp_, 0x94));
            c.lwc1(0, p(s, 0x10));
            c.swc1(0, p(sp_, 0xc0));
            c.lwc1(1, p(s, 0x18));
            c.swc1(1, p(sp_, 0xc4));
            c.lwc1(0, p(s, 0x14));
            c.swc1(0, p(sp_, 0xf0));
            c.lwc1(1, p(s, 0x18));
            c.swc1(1, p(sp_, 0xf4));
            // The texture into the draw state, then
            // (G->vtable[0x238])(G + delta, 4, verts, 0).
            c.g[V1][0] = c.lw(s);
            c.g[V0][0] = c.lw(at(c, T0, 0xe84));
            let v = c.g[V1][0];
            c.sh(at(c, V0, 0x10), v);
            c.g[T0][0] = c.lw(gp(c, -0x854));
            c.g[V0][0] = c.lw(at(c, T0, 0x10d8));
            c.g[A0][0] = c.lh(at(c, V0, 0x238));
            c.g[V1][0] = c.lw(at(c, V0, 0x23c));
            let target = r32(c, V1);
            c.g[A0][0] = add32(c.g[T0][0], c.g[A0][0]);
            call_ptr(c, target, 0x0022_07e0)?;
            let more = (c.g[S3][0] as i64) >= 0;
            c.swc1(20, p(sp_, 0x130));
            if !more {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, 0x0022_0700);
            }
        }
        // Text scales: A = size * elem scale, B = size * elem scale * k;
        // both offsets (0, 0); draw row + 2; y += gap.
        c.cycles += 52;
        c.sw(p(sp_, 0x60), 0);
        c.g[A1][0] = shl32(c.g[S5][0], 5);
        c.sw(p(sp_, 0x64), 0);
        c.g[A2][0] = 0xffff_ffff_ffff_fc1f;
        let scale_x = ldf(c, 0, p(sp_, 0x30));
        c.g[A1][0] &= 0x3e0;
        c.g[V0][0] = c.lw(at(c, S2, TEXT_A));
        c.g[S4][0] = 0;
        let k = ldf(c, 4, gp(c, -0x530c));
        let tw = ldf(c, 1, at(c, V0, 0x30));
        let th = ldf(c, 2, at(c, V0, 0x34));
        setf(c, 1, tw * scale_x);
        let gap = ldf(c, 5, gp(c, -0x5308));
        c.swc1(1, at(c, V0, 0x38));
        let scale_y = ldf(c, 0, p(sp_, 0x34));
        setf(c, 2, th * scale_y);
        c.swc1(2, at(c, V0, 0x3c));
        let scale_x = ldf(c, 3, p(sp_, 0x30));
        let scale_y = ldf(c, 1, p(sp_, 0x34));
        let kx = scale_x * k;
        setf(c, 3, kx);
        c.g[V1][0] = c.lw(at(c, S2, TEXT_B));
        setf(c, 1, scale_y * k);
        c.swc1(3, p(sp_, 0x70));
        c.swc1(1, p(sp_, 0x74));
        let tw = ldf(c, 0, at(c, V1, 0x30));
        let th = ldf(c, 2, at(c, V1, 0x34));
        setf(c, 0, tw * kx);
        c.swc1(0, at(c, V1, 0x38));
        let ky = ldf(c, 1, p(sp_, 0x74));
        setf(c, 2, th * ky);
        c.swc1(2, at(c, V1, 0x3c));
        c.g[V0][0] = c.lw(at(c, S2, TEXT_A));
        fading_text_ld(c, V1, p(sp_, 0x60));
        let dst = at(c, V0, 0x28);
        fading_text_sd(c, V1, dst);
        c.g[V1][0] = c.lw(at(c, S2, TEXT_B));
        fading_text_ld(c, T4, p(sp_, 0x60));
        let dst = at(c, V1, 0x28);
        fading_text_sd(c, T4, dst);
        c.g[A0][0] = c.lw(gp(c, -0x854));
        c.g[V1][0] = c.lw(at(c, A0, 0xe84));
        c.g[V0][0] = c.lw(at(c, V1, 8));
        c.g[V0][0] &= c.g[A2][0];
        c.g[V0][0] |= c.g[A1][0];
        let v = c.g[V0][0];
        c.sw(at(c, V1, 8), v);
        let y = ldf(c, 0, p(sp_, 0x54));
        c.g[V0][0] = c.lw(at(c, S2, LINE_COUNT));
        setf(c, 0, y + gap);
        let no_lines = (c.g[V0][0] as i64) <= 0;
        c.swc1(0, p(sp_, 0x54));
        if !no_lines {
            c.cycles += 8;
            c.g[S3][0] = add32(c.g[S2][0], LINES as u64);
            fconst(c, 20, 0x41a0_0000);
            c.g[S1][0] = c.g[S3][0];
            c.g[S0][0] = add32(c.g[S2][0], LINE_WIDTH as u64);
            c.g[S6][0] = 0;
            c.g[S5][0] = c.g[S1][0];
            loop {
                // The line's colour and text object.
                c.cycles += 4;
                c.g[V0][0] = c.lw(at(c, S2, LIT_LINES));
                c.g[V0][0] = ((c.g[V0][0] as i64) < (c.g[S4][0] as i64)) as u64;
                c.g[A0][0] = c.lw(at(c, S2, TEXT_B));
                if c.g[V0][0] != 0 {
                    c.cycles += 12;
                    c.g[V0][0] = 0x004d_0000;
                    c.g[T0][0] = sx(COLOUR_DIM);
                    fading_text_colour(c, COLOUR_DIM, A1, A2);
                } else {
                    c.cycles += 2;
                    c.g[V0][0] = 0x004d_0000;
                    if c.g[S4][0] == 0 {
                        c.cycles += 13;
                        c.g[V0][0] = 0x004d_0000;
                        c.g[A0][0] = c.lw(at(c, S2, TEXT_A));
                        c.g[A1][0] = sx(COLOUR_FIRST);
                        fading_text_colour(c, COLOUR_FIRST, T4, T5);
                    } else {
                        c.cycles += 10;
                        c.g[T4][0] = sx(COLOUR_LIT);
                        fading_text_colour(c, COLOUR_LIT, A2, A3);
                    }
                }
                // colour.r *= alpha; text->colour = colour
                c.cycles += 13;
                let alpha = ldf(c, 1, at(c, S2, ALPHA));
                let r = fr(c, 0) * alpha;
                setf(c, 0, r);
                c.swc1(0, p(sp_, 0x10));
                fading_text_ld(c, T5, p(sp_, 0x10));
                fading_text_ld(c, V0, p(sp_, 0x18));
                let dst = at(c, A0, 0x40);
                fading_text_sd(c, T5, dst);
                fading_text_sd(c, V0, p(dst, 8));
                let align = c.g[S7][0] as i64;
                let x = ldf(c, 12, p(sp_, 0x50));
                if align < 0 {
                    // Left: x + 20.
                    c.cycles += 6;
                    c.g[A1][0] = c.g[S1][0];
                    ldf(c, 13, p(sp_, 0x54));
                    let m = fr(c, 20);
                    setf(c, 12, x + m);
                    call_ptr(c, 0x0039_1cb0, 0x0022_09c0)?; // Font_DrawText
                } else {
                    c.cycles += 2;
                    c.g[A1][0] = c.g[S5][0];
                    if align > 0 {
                        // Right: x - 20 - width.
                        c.cycles += 8;
                        let x = ldf(c, 12, p(sp_, 0x50));
                        let width = ldf(c, 0, r32(c, S0));
                        let m = fr(c, 20);
                        let x = x - m;
                        setf(c, 12, x);
                        ldf(c, 13, p(sp_, 0x54));
                        setf(c, 12, x - width);
                        call_ptr(c, 0x0039_1cb0, 0x0022_09e8)?;
                    } else {
                        // Centred: x + (box w - width) * 0.5.
                        c.cycles += 12;
                        let bw = ldf(c, 12, p(sp_, 0x40));
                        c.g[A1][0] = c.g[S3][0];
                        let width = ldf(c, 0, r32(c, S0));
                        let half = fconst(c, 2, 0x3f00_0000);
                        let d = bw - width;
                        setf(c, 12, d);
                        let x = ldf(c, 1, p(sp_, 0x50));
                        ldf(c, 13, p(sp_, 0x54));
                        let d = d * half;
                        setf(c, 12, d);
                        setf(c, 12, x + d);
                        call_ptr(c, 0x0039_1cb0, 0x0022_0a1c)?;
                    }
                }
                c.g[V0][0] = add32(c.g[S2][0], c.g[S6][0]);
                // Next line: y += height / screen scale.
                c.cycles += 14;
                let y = ldf(c, 1, p(sp_, 0x54));
                let lh = ldf(c, 0, at(c, V0, LINE_HEIGHT));
                c.g[S4][0] = add32(c.g[S4][0], 1);
                c.g[V0][0] = c.lw(at(c, S2, LINE_COUNT));
                c.g[S3][0] = add32(c.g[S3][0], LINE_STRIDE as u64);
                let lh = lh * fr(c, 23);
                setf(c, 0, lh);
                c.g[S0][0] = add32(c.g[S0][0], LINE_STRIDE as u64);
                c.g[V0][0] = ((c.g[S4][0] as i64) < (c.g[V0][0] as i64)) as u64;
                c.g[S6][0] = add32(c.g[S6][0], LINE_STRIDE as u64);
                c.g[S5][0] = add32(c.g[S5][0], LINE_STRIDE as u64);
                c.g[S1][0] = add32(c.g[S1][0], LINE_STRIDE as u64);
                setf(c, 1, y + lh);
                let more = c.g[V0][0] != 0;
                c.swc1(1, p(sp_, 0x54));
                if !more {
                    break;
                }
                if event_due(c) {
                    deliver_event_here(c, 0x0022_08d8);
                }
            }
        }
        // Both text objects' offsets back to (2, 2).
        c.cycles += 29;
        fconst(c, 0, 0x4000_0000);
        c.g[V1][0] = c.lw(at(c, S2, TEXT_A));
        c.swc1(0, p(sp_, 0x74));
        c.swc1(0, p(sp_, 0x70));
        fading_text_ld(c, A2, p(sp_, 0x70));
        let dst = at(c, V1, 0x28);
        fading_text_sd(c, A2, dst);
        frame.restore(c, S0, 0x1d0);
        c.g[V0][0] = c.lw(at(c, S2, TEXT_B));
        frame.restore(c, S1, 0x1c0);
        fading_text_ld(c, T5, p(sp_, 0x70));
        let dst = at(c, V0, 0x28);
        fading_text_sd(c, T5, dst);
        frame.restore(c, S2, 0x1b0);
        frame.restore(c, S3, 0x1a0);
        frame.restore(c, S4, 0x190);
        frame.restore(c, S5, 0x180);
        frame.restore(c, S6, 0x170);
        frame.restore(c, S7, 0x160);
        frame.restore_ra(c, 0x150);
        frame.restore_fpr(c, 23, 0x1f8);
        frame.restore_fpr(c, 22, 0x1f0);
        frame.restore_fpr(c, 21, 0x1e8);
        frame.restore_fpr(c, 20, 0x1e0);
        frame.close(c);
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// HUD_DrawPipMeter (0x21f338)

/// The five pip colours (`D_004C8568`..`D_004C85E8`, 0x20 apart): the colour
/// of a meter with n pips is entry n-1.
pub(crate) const HUD_PIP_COLOURS: u32 = 0x004c_8568;

/// `ldl/ldr` 16 bytes at `src` into GPRs `ra`, `rb` and `sdl/sdr` them to
/// `dst` (the original's struct copies, with its register choice).
pub(crate) fn hud_pip_copy16(c: &mut Cpu, ra: usize, rb: usize, src: u32, dst: u32) {
    c.ldl(ra, src.wrapping_add(7));
    c.ldr(ra, src);
    c.ldl(rb, src.wrapping_add(0xf));
    c.ldr(rb, src.wrapping_add(8));
    c.sdl(ra, dst.wrapping_add(7));
    c.sdr(ra, dst);
    c.sdl(rb, dst.wrapping_add(0xf));
    c.sdr(rb, dst.wrapping_add(8));
}

/// `void HUD_DrawPipMeter(HUD* self, HUDObj* obj, int n, int x, V2* pos,
/// V2* scale, float alpha)` (0x21f338): draw `n` pips of the element at
/// `obj+0x240` in a row 2 units apart, coloured by `n` (alpha-scaled), either
/// aligned by the element's alignment bytes (`pos == 0`) or centred on `pos`.
pub fn hud_draw_pip_meter(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 21;
        let frame = Frame::open(c, 0x160);
        frame.save(c, S1, 0x130);
        frame.save(c, S2, 0x120);
        c.g[S1][0] = c.g[A2][0]; // n
        frame.save(c, S3, 0x110);
        c.g[S2][0] = c.g[T1][0]; // scale
        frame.save(c, S4, 0x100);
        c.g[S3][0] = c.g[A0][0]; // self
        frame.save(c, S6, 0xe0);
        c.g[S4][0] = c.g[A1][0]; // obj
        frame.save(c, FP, 0xc0);
        c.g[S6][0] = c.g[T0][0]; // pos
        frame.save_fpr(c, 21, 0x158);
        c.g[FP][0] = c.g[A3][0]; // x
        frame.save(c, S0, 0x140);
        c.mov_s(21, 12); // alpha
        frame.save(c, S5, 0xf0);
        frame.save(c, S7, 0xd0);
        frame.save_ra(c, 0xb0);
        frame.save_fpr(c, 20, 0x150);
        if (c.g[S1][0] as i64) > 0 {
            hud_draw_pip_meter_body(c)?;
        }
        c.cycles += 14;
        frame.restore(c, S0, 0x140);
        frame.restore(c, S1, 0x130);
        frame.restore(c, S2, 0x120);
        frame.restore(c, S3, 0x110);
        frame.restore(c, S4, 0x100);
        frame.restore(c, S5, 0xf0);
        frame.restore(c, S6, 0xe0);
        frame.restore(c, S7, 0xd0);
        frame.restore(c, FP, 0xc0);
        frame.restore_ra(c, 0xb0);
        frame.restore_fpr(c, 21, 0x158);
        frame.restore_fpr(c, 20, 0x150);
        frame.close(c);
        Ok(())
    })
}

/// [`hud_draw_pip_meter`] for `n > 0`.
pub(crate) fn hud_draw_pip_meter_body(c: &mut Cpu) -> crate::call::Flow {
    let sp0 = sp(c);
    // The colour table onto the stack (sp+0..0x50).
    c.cycles += 65;
    c.g[V0][0] = 0x004d_0000;
    c.g[V1][0] = 0x004d_0000;
    c.g[A3][0] = sx(HUD_PIP_COLOURS);
    hud_pip_copy16(c, A0, A1, HUD_PIP_COLOURS, sp0);
    c.g[S5][0] = sx(sp0 + 0x50);
    c.g[A2][0] = sx(HUD_PIP_COLOURS + 0x20);
    hud_pip_copy16(c, T0, V0, HUD_PIP_COLOURS + 0x20, sp0 + 0x10);
    c.g[A0][0] = 0x004d_0000;
    c.g[V1][0] = sx(HUD_PIP_COLOURS + 0x40);
    hud_pip_copy16(c, A3, T0, HUD_PIP_COLOURS + 0x40, sp0 + 0x20);
    c.g[A1][0] = 0x004d_0000;
    c.g[T0][0] = sx(HUD_PIP_COLOURS + 0x60);
    hud_pip_copy16(c, A0, A2, HUD_PIP_COLOURS + 0x60, sp0 + 0x30);
    c.g[S0][0] = sx(r32(c, S4).wrapping_add(0x240)); // the element
    c.g[V0][0] = 0x004d_0000;
    c.g[A0][0] = c.g[S0][0];
    c.g[T0][0] = sx(HUD_PIP_COLOURS + 0x80);
    hud_pip_copy16(c, V1, A2, HUD_PIP_COLOURS + 0x80, sp0 + 0x40);
    c.g[A1][0] = c.g[S5][0];
    call_ptr(c, 0x001e_91f8, 0x0021_f468)?; // HUD_GetElemPos(elem, &a)
    c.g[A2][0] = Addr(oc391_at(c, S3, 0x4a0)).lw(c);
    c.g[A1][0] = sx(sp0 + 0x70);
    c.g[A0][0] = c.g[S0][0];
    call_ptr(c, 0x001e_9220, 0x0021_f478)?; // HUD_GetElemSize(elem, &size, tex)
    c.g[A1][0] = sx(sp0 + 0x80);
    c.g[A0][0] = c.g[S0][0];
    c.g[S7][0] = c.g[A1][0];
    call_ptr(c, 0x001e_9290, 0x0021_f488)?; // HUD_GetElemScale(elem, &sc)
    c.lwc1(1, sp0 + 0x80);
    if c.g[S2][0] != 0 {
        c.cycles += 7;
        c.lwc1(3, oc391_at(c, S2, 4));
        c.lwc1(2, r32(c, S2));
        c.lwc1(0, sp0 + 0x84);
        c.mul_s(1, 1, 2);
        c.mul_s(0, 0, 3);
        c.swc1(1, sp0 + 0x80);
        c.swc1(0, sp0 + 0x84);
    }
    c.cycles += 2;
    c.g[V0][0] = sx(r32(c, S1).wrapping_sub(1));
    if c.g[S6][0] == 0 {
        // dim = (size.x*n + (n-1)*2, size.y), aligned by the element.
        c.cycles += 22;
        c.mtc1(S1, 2);
        c.cvt_s_w(2, 2);
        c.mtc1(V0, 1);
        c.cvt_s_w(1, 1);
        c.lwc1(0, sp0 + 0x70);
        c.lwc1(3, sp0 + 0x74);
        c.g[A2][0] = c.g[S5][0];
        c.mul_s(0, 0, 2);
        c.g[T1][0] = Addr(oc391_at(c, S4, 0x260)).lb(c);
        c.add_s(1, 1, 1);
        c.g[T2][0] = Addr(oc391_at(c, S4, 0x261)).lb(c);
        c.swc1(3, sp0 + 0x94);
        c.g[T3][0] = c.g[FP][0];
        c.g[A0][0] = c.g[S3][0];
        c.g[A1][0] = sx(sp0 + 0x60);
        c.add_s(0, 0, 1);
        c.g[A3][0] = sx(sp0 + 0x90);
        c.g[T0][0] = c.g[S7][0];
        c.swc1(0, sp0 + 0x90);
        call_ptr(c, 0x001f_10f8, 0x0021_f504)?; // HUD_AlignElemPos
    } else {
        // p = *pos - (dim * sc) / 2.
        c.cycles += 28;
        c.ldl(3, oc391_at(c, S6, 7));
        c.ldr(3, r32(c, S6));
        c.sdl(3, sp0 + 0x67);
        c.sdr(3, sp0 + 0x60);
        c.mtc1(S1, 2);
        c.cvt_s_w(2, 2);
        c.g[AT][0] = 0x3f00_0000; // 0.5f
        c.mtc1(AT, 6);
        c.mtc1(V0, 4);
        c.cvt_s_w(4, 4);
        c.lwc1(0, sp0 + 0x70);
        c.lwc1(7, sp0 + 0x80);
        c.mul_s(0, 0, 2);
        c.lwc1(1, sp0 + 0x74);
        c.add_s(4, 4, 4);
        c.lwc1(3, sp0 + 0x84);
        c.lwc1(5, sp0 + 0x60);
        c.mul_s(1, 1, 3);
        c.lwc1(2, sp0 + 0x64);
        c.add_s(0, 0, 4);
        c.mul_s(1, 1, 6);
        c.mul_s(0, 0, 7);
        c.sub_s(2, 2, 1);
        c.mul_s(0, 0, 6);
        c.swc1(2, sp0 + 0x64);
        c.sub_s(5, 5, 0);
        c.swc1(5, sp0 + 0x60);
    }
    c.g[V0][0] = Addr(oc391_at(c, GP, 0u32.wrapping_sub(0x854))).lw(c);
    // The draw state's layer (obj+0x262), step, colour.
    c.cycles += 29;
    c.g[A2][0] = 0xffff_ffff_ffff_fc1f;
    c.g[V1][0] = Addr(oc391_at(c, S4, 0x262)).lb(c);
    c.g[A0][0] = sx(r32(c, S1) << 4);
    c.g[A1][0] = Addr(oc391_at(c, V0, 0xe84)).lw(c);
    c.g[A0][0] = sx(r32(c, A0).wrapping_add(sp0));
    c.g[V1][0] = sx(r32(c, V1) << 5);
    c.g[AT][0] = 0x4000_0000; // 2.0f
    c.mtc1(AT, 3);
    c.g[V0][0] = Addr(oc391_at(c, A1, 8)).lw(c);
    c.g[V1][0] &= 0x3e0;
    c.g[V0][0] &= c.g[A2][0];
    c.g[V0][0] |= c.g[V1][0];
    Addr(oc391_at(c, A1, 8)).sw(c, c.g[V0][0]);
    c.lwc1(1, sp0 + 0x70);
    c.lwc1(2, sp0 + 0x80);
    let colour = r32(c, A0).wrapping_sub(0x10);
    hud_pip_copy16(c, A3, T0, colour, sp0 + 0xa0);
    c.add_s(1, 1, 3);
    c.lwc1(0, sp0 + 0xa0);
    c.mul_s(20, 1, 2); // step = (size.x + 2) * sc.x
    c.mul_s(0, 0, 21);
    let none = (c.g[S1][0] as i64) <= 0;
    c.swc1(0, sp0 + 0xa0);
    if none {
        return Ok(());
    }
    c.cycles += 2;
    c.g[S0][0] = c.g[S1][0];
    loop {
        c.cycles += 12;
        c.g[A1][0] = Addr(oc391_at(c, S3, 0x4a0)).lw(c);
        c.g[A0][0] = c.g[S3][0];
        c.g[A2][0] = sx(sp0 + 0x60);
        c.g[A3][0] = sx(sp0 + 0x70);
        c.g[T0][0] = c.g[S7][0];
        c.g[T1][0] = sx(sp0 + 0xa0);
        call_ptr(c, 0x001f_1190, 0x0021_f614)?; // HUD_DrawSprite
        c.g[S0][0] = sx(r32(c, S0).wrapping_sub(1));
        c.lwc1(0, sp0 + 0x60);
        c.add_s(0, 0, 20);
        let more = c.g[S0][0] != 0;
        c.swc1(0, sp0 + 0x60);
        if !more {
            return Ok(());
        }
        if event_due(c) {
            deliver_event_here(c, 0x0021_f5f8);
        }
    }
}

// ---------------------------------------------------------------------------
// HUD_DrawTextLerp (0x1f1e28)

pub(crate) const HUD_LERP_GET_ELEM_POS: Callee = Callee {
    addr: 0x001e_91f8,
    f: ee::s04::HUD_GetElemPos,
};

pub(crate) const HUD_LERP_GET_ELEM_SCALE: Callee = Callee {
    addr: 0x001e_9290,
    f: ee::s04::HUD_GetElemScale,
};

pub(crate) const HUD_LERP_ALIGN_ELEM_POS: Callee = Callee {
    addr: 0x001f_10f8,
    f: ee::s04::HUD_AlignElemPos,
};

pub(crate) const HUD_LERP_GET_ELEM_COLOR: Callee = Callee {
    addr: 0x001e_91d0,
    f: ee::s04::HUD_GetElemColorRotated,
};

/// A HUD element definition is 0x24 bytes; `+0x20`/`+0x21` its horizontal
/// and vertical alignment; 0x7f in the arguments means "the element's".
pub(crate) const HUD_ELEM_SIZE: u64 = 0x24;

pub(crate) const HUD_ALIGN_DEFAULT: u64 = 0x7f;

/// `void HUD_DrawTextLerp(HUD* ctx, Font* font, HUDElem* defs, int idx1,
/// int idx2, const char* str, int a5, V2* scale_mul, float t, V2* pos_off,
/// Colour* colour, float* rect, int align, int valign)` (0x1f1e28): draw
/// `str` between the layouts of elements `idx1` and `idx2` at `t`: both
/// positions (aligned for the text's size) and scales are interpolated, the
/// colour too (or `colour` faded by `1 - t`); optionally offset, and the
/// resulting rectangle stored in `rect`.
pub fn hud_draw_text_lerp(c: &mut Cpu) {
    use crate::game::ai::control::handplantcontrol::{vu_scale, vu_spill, vu_sub};
    use ssx3_ee_rt::vu0::Src;
    guest(c, |c| {
        c.cycles += 49;
        let frame = Frame::open(c, 0x210);
        let sp0 = sp(c);
        c.g[AT][0] = 0x3f80_0000; // 1.0f
        c.mtc1(1, 0);
        frame.save(c, S0, 0x1f0);
        frame.save(c, S1, 0x1e0);
        c.g[S0][0] = HUD_ELEM_SIZE;
        frame.save(c, S2, 0x1d0);
        c.g[S1][0] = c.g[T3][0]; // scale_mul
        frame.save(c, S3, 0x1c0);
        c.g[S2][0] = c.g[A1][0]; // font
        frame.save(c, S4, 0x1b0);
        frame.save(c, S5, 0x1a0);
        c.g[S4][0] = c.g[A2][0]; // defs
        frame.save(c, S6, 0x190);
        c.g[A2][0] = sx(sp0 + 0x10);
        frame.save(c, S7, 0x180);
        frame.save(c, FP, 0x170);
        c.g[S7][0] = c.g[T0][0]; // idx2
        frame.save_fpr(c, 20, 0x200);
        c.g[FP][0] = c.g[A3][0]; // idx1
        frame.save_ra(c, 0x160);
        c.mov_s(20, 12); // t
        c.g[S5][0] = Addr(sp0 + 0x228).lw(c); // align
        c.g[A3][0] = 0;
        c.lwc1(2, oc391_at(c, S2, 0x30));
        Addr(sp0 + 0x154).sw(c, c.g[T1][0]); // str
        c.g[S6][0] = Addr(sp0 + 0x230).lw(c); // valign
        c.mov_s(12, 2);
        c.lwc1(1, oc391_at(c, S2, 0x34));
        c.g[A1][0] = c.g[T1][0];
        Addr(sp0 + 0x150).sw(c, c.g[A0][0]); // ctx
        Addr(sp0 + 0x158).sw(c, c.g[T2][0]); // a5
        c.mov_s(13, 1);
        c.swc1(0, sp0 + 4); // scale = (1, 1)
        c.g[A0][0] = c.g[S2][0];
        c.swc1(0, sp0);
        c.swc1(2, oc391_at(c, S2, 0x38));
        c.swc1(1, oc391_at(c, S2, 0x3c));
        call_ptr(c, 0x0039_1fb0, 0x001f_1ec4)?; // Font_MeasureText(font, str, &r, 0)
                                                // Element 1: position and scale.
        c.mult(0, V0, FP, S0);
        c.g[A1][0] = sx(sp0 + 0x20);
        c.g[S3][0] = sx(r32(c, S4).wrapping_add(r32(c, V0)));
        c.g[A0][0] = c.g[S3][0];
        HUD_LERP_GET_ELEM_POS.call(c, 0x001f_1ed8)?;
        c.g[A0][0] = c.g[S3][0];
        c.g[A1][0] = sx(sp0 + 0x30);
        HUD_LERP_GET_ELEM_SCALE.call(c, 0x001f_1ee4)?;
        c.lwc1(0, sp0 + 0x30);
        if c.g[S1][0] != 0 {
            c.cycles += 7;
            c.lwc1(2, r32(c, S1));
            c.lwc1(3, oc391_at(c, S1, 4));
            c.lwc1(1, sp0 + 0x34);
            c.mul_s(0, 0, 2);
            c.mul_s(1, 1, 3);
            c.swc1(0, sp0 + 0x30);
            c.swc1(1, sp0 + 0x34);
        }
        // Element 2.
        c.cycles += 10;
        c.mult(0, V0, S7, S0);
        c.g[A1][0] = sx(sp0 + 0x40);
        c.g[S0][0] = sx(r32(c, V0).wrapping_add(r32(c, S4)));
        c.g[A0][0] = c.g[S0][0];
        HUD_LERP_GET_ELEM_POS.call(c, 0x001f_1f1c)?;
        c.g[A0][0] = c.g[S0][0];
        c.g[A1][0] = sx(sp0 + 0x50);
        HUD_LERP_GET_ELEM_SCALE.call(c, 0x001f_1f28)?;
        c.lwc1(1, sp0 + 0x50);
        if c.g[S1][0] != 0 {
            c.cycles += 7;
            c.lwc1(3, oc391_at(c, S1, 4));
            c.lwc1(2, r32(c, S1));
            c.lwc1(0, sp0 + 0x54);
            c.mul_s(1, 1, 2);
            c.mul_s(0, 0, 3);
            c.swc1(1, sp0 + 0x50);
            c.swc1(0, sp0 + 0x54);
        }
        // The text's size at both scales.
        c.cycles += 16;
        c.lwc1(3, sp0 + 0x18);
        c.g[V0][0] = HUD_ALIGN_DEFAULT;
        c.lwc1(2, sp0 + 0x1c);
        c.lwc1(0, sp0 + 0x30);
        c.lwc1(1, sp0 + 0x34);
        c.lwc1(5, sp0 + 0x50);
        c.mul_s(0, 3, 0);
        c.lwc1(4, sp0 + 0x54);
        c.mul_s(1, 2, 1);
        c.mul_s(3, 3, 5);
        c.mul_s(2, 2, 4);
        c.swc1(0, sp0 + 0x80);
        c.swc1(1, sp0 + 0x84);
        c.swc1(3, sp0 + 0x90);
        c.swc1(2, sp0 + 0x94);
        // The alignments: the argument, or the element's when 0x7f.
        if c.g[S5][0] == c.g[V0][0] {
            c.cycles += 2;
            c.g[T1][0] = Addr(oc391_at(c, S3, 0x20)).lb(c);
        } else {
            c.cycles += 3;
            c.g[V0][0] = sx(r32(c, S5) << 24);
            c.g[T1][0] = sx(((r32(c, V0) as i32) >> 24) as u32);
            c.g[V0][0] = HUD_ALIGN_DEFAULT;
        }
        hud_lerp_align(c, S6, FP, 0x21, T2, 2);
        hud_lerp_align(c, S5, S7, 0x20, S1, 3);
        hud_lerp_align(c, S6, S7, 0x21, S0, 3);
        // Align both layouts for the text's size.
        c.cycles += 48;
        c.g[A0][0] = Addr(sp0 + 0x150).lw(c);
        c.g[A2][0] = sx(sp0 + 0x20);
        c.g[T3][0] = Addr(sp0 + 0x158).lw(c);
        c.g[A1][0] = sx(sp0 + 0x60);
        c.g[A3][0] = sx(sp0 + 0x80);
        c.g[T0][0] = c.g[SP][0];
        HUD_LERP_ALIGN_ELEM_POS.call(c, 0x001f_2024)?;
        c.g[A0][0] = Addr(sp0 + 0x150).lw(c);
        c.g[A2][0] = sx(sp0 + 0x40);
        c.g[T3][0] = Addr(sp0 + 0x158).lw(c);
        c.g[T1][0] = c.g[S1][0];
        c.g[T2][0] = c.g[S0][0];
        c.g[A1][0] = sx(sp0 + 0x70);
        c.g[A3][0] = sx(sp0 + 0x90);
        c.g[T0][0] = c.g[SP][0];
        HUD_LERP_ALIGN_ELEM_POS.call(c, 0x001f_2048)?;
        // Interpolate: pos = out1 + (out2 - out1) t, esc = esc1 + (esc2 - esc1) t.
        c.lwc1(8, sp0 + 0x30);
        c.lwc1(9, sp0 + 0x34);
        c.lwc1(0, sp0 + 0x50);
        c.lwc1(1, sp0 + 0x54);
        c.lwc1(6, sp0 + 0x60);
        c.sub_s(0, 0, 8);
        c.lwc1(7, sp0 + 0x64);
        c.sub_s(1, 1, 9);
        c.lwc1(2, sp0 + 0x70);
        c.lwc1(3, sp0 + 0x74);
        c.sub_s(2, 2, 6);
        c.swc1(0, sp0 + 0xc0);
        c.sub_s(3, 3, 7);
        c.swc1(1, sp0 + 0xc4);
        c.mul_s(0, 0, 20);
        c.g[A0][0] = Addr(sp0 + 0x210).lw(c); // pos_off
        c.mul_s(4, 2, 20);
        c.swc1(2, sp0 + 0xe0);
        c.mul_s(5, 3, 20);
        c.swc1(3, sp0 + 0xe4);
        c.mul_s(1, 1, 20);
        c.add_s(3, 4, 6);
        c.swc1(4, sp0 + 0xd0);
        c.add_s(2, 5, 7);
        c.swc1(5, sp0 + 0xd4);
        c.add_s(0, 0, 8);
        c.add_s(1, 1, 9);
        c.swc1(3, sp0 + 0xb0);
        c.swc1(2, sp0 + 0xb4);
        c.swc1(0, sp0 + 0xa0);
        c.swc1(1, sp0 + 0xa4);
        if c.g[A0][0] != 0 {
            c.cycles += 6;
            c.lwc1(0, oc391_at(c, A0, 4));
            c.lwc1(1, r32(c, A0));
            c.add_s(0, 2, 0);
            c.add_s(1, 3, 1);
            c.swc1(0, sp0 + 0xb4);
            c.swc1(1, sp0 + 0xb0);
        }
        // The rectangle.
        c.cycles += 3;
        c.g[A1][0] = Addr(sp0 + 0x220).lw(c);
        c.lwc1(1, sp0 + 0xa0);
        if c.g[A1][0] != 0 {
            c.cycles += 11;
            let rect = r32(c, A1);
            c.lwc1(2, sp0 + 0x18);
            c.lwc1(0, sp0 + 0x1c);
            c.lwc1(3, sp0 + 0xa4);
            c.mul_s(2, 2, 1);
            c.lwc1(4, sp0 + 0xb0);
            c.mul_s(0, 0, 3);
            c.lwc1(1, sp0 + 0xb4);
            c.swc1(4, rect);
            c.swc1(1, rect + 4);
            c.swc1(0, rect + 0xc);
            c.swc1(2, rect + 8);
        }
        // The colour.
        c.cycles += 3;
        c.g[A2][0] = Addr(sp0 + 0x218).lw(c);
        c.g[A3][0] = c.g[A2][0];
        if c.g[A2][0] == 0 {
            // Interpolate the elements' colours (alpha of the second 0).
            c.cycles += 47;
            c.g[S0][0] = HUD_ELEM_SIZE;
            c.g[A1][0] = sx(sp0 + 0xf0);
            c.mult(0, V0, FP, S0);
            c.g[A0][0] = sx(r32(c, V0).wrapping_add(r32(c, S4)));
            HUD_LERP_GET_ELEM_COLOR.call(c, 0x001f_2138)?;
            c.mult(0, V0, S7, S0);
            c.g[A1][0] = sx(sp0 + 0x100);
            c.g[A0][0] = sx(r32(c, V0).wrapping_add(r32(c, S4)));
            HUD_LERP_GET_ELEM_COLOR.call(c, 0x001f_2148)?;
            Addr(sp0 + 0x10c).sw(c, 0);
            vu_sub(c, sp0 + 0x100, sp0 + 0xf0);
            vu_spill(c, frame, 0x140, &[0x130]);
            c.mfc1(3, 20);
            vu_scale(c, 3, sp0 + 0x130);
            vu_spill(c, frame, 0x140, &[0x120]);
            c.lqc2(3, sp0 + 0x120);
            c.lqc2(4, sp0 + 0xf0);
            c.vu0().add(0b1111, 5, 3, Src::Vec(4));
            vu_spill(c, frame, 0x140, &[0x110]);
            // (x, y, z, w) -> (w, x, y, z)
            c.lwc1(0, sp0 + 0x11c);
            c.lwc1(1, sp0 + 0x110);
            c.lwc1(2, sp0 + 0x114);
            c.lwc1(3, sp0 + 0x118);
            c.swc1(0, sp0 + 0x120);
            c.swc1(1, sp0 + 0x124);
            c.swc1(2, sp0 + 0x128);
            c.swc1(3, sp0 + 0x12c);
            hud_pip_copy16(c, V1, A0, sp0 + 0x120, sp0 + 0xd0);
        } else {
            // The given colour, its first component faded by 1 - t.
            c.cycles += 15;
            c.g[AT][0] = 0x3f80_0000; // 1.0f
            c.mtc1(1, 1);
            hud_pip_copy16(c, V0, V1, r32(c, A3), sp0 + 0xd0);
            c.sub_s(1, 1, 20);
            c.lwc1(0, sp0 + 0xd0);
            c.mul_s(0, 0, 1);
            c.swc1(0, sp0 + 0xd0);
        }
        c.g[V0][0] = Addr(oc391_at(c, GP, 0u32.wrapping_sub(0x854))).lw(c);
        // Layer, colour and scale onto the font, draw, restore the scale.
        c.cycles += 51;
        c.g[A3][0] = 0xffff_ffff_ffff_fc1f;
        c.g[V1][0] = Addr(oc391_at(c, S4, 0x3ca)).lb(c);
        c.g[A0][0] = c.g[S2][0];
        c.g[A2][0] = Addr(oc391_at(c, V0, 0xe84)).lw(c);
        c.g[V1][0] = sx(r32(c, V1) << 5);
        c.g[A1][0] = Addr(sp0 + 0x154).lw(c);
        c.g[V0][0] = Addr(oc391_at(c, A2, 8)).lw(c);
        c.g[V1][0] &= 0x3e0;
        c.g[V0][0] &= c.g[A3][0];
        c.g[V0][0] |= c.g[V1][0];
        Addr(oc391_at(c, A2, 8)).sw(c, c.g[V0][0]);
        hud_pip_copy16(c, A2, A3, sp0 + 0xd0, oc391_at(c, S2, 0x40));
        c.lwc1(2, sp0 + 0xa0);
        c.lwc1(3, sp0 + 0xa4);
        c.lwc1(1, oc391_at(c, S2, 0x30));
        c.lwc1(0, oc391_at(c, S2, 0x34));
        c.mul_s(1, 1, 2);
        c.lwc1(12, sp0 + 0xb0);
        c.mul_s(0, 0, 3);
        c.lwc1(13, sp0 + 0xb4);
        c.swc1(1, oc391_at(c, S2, 0x38));
        c.swc1(0, oc391_at(c, S2, 0x3c));
        call_ptr(c, 0x0039_1cb0, 0x001f_2294)?; // Font_DrawText
        c.lwc1(3, sp0);
        c.lwc1(2, sp0 + 4);
        c.lwc1(1, oc391_at(c, S2, 0x30));
        c.lwc1(0, oc391_at(c, S2, 0x34));
        c.mul_s(1, 1, 3);
        c.mul_s(0, 0, 2);
        c.swc1(1, oc391_at(c, S2, 0x38));
        c.swc1(0, oc391_at(c, S2, 0x3c));
        frame.restore(c, S0, 0x1f0);
        frame.restore(c, S1, 0x1e0);
        frame.restore(c, S3, 0x1c0);
        frame.restore(c, S2, 0x1d0);
        frame.restore(c, S4, 0x1b0);
        frame.restore(c, S5, 0x1a0);
        frame.restore(c, S6, 0x190);
        frame.restore(c, S7, 0x180);
        frame.restore(c, FP, 0x170);
        frame.restore_ra(c, 0x160);
        frame.restore_fpr(c, 20, 0x200);
        frame.close(c);
        Ok(())
    })
}

/// One alignment of [`hud_draw_text_lerp`] (v0 = 0x7f on entry): `out` =
/// the argument in `arg` (sign-extended byte), or, when it is 0x7f, the byte
/// at `+field` of element `idx`; `head` is the original's entry cost (2 for
/// the first such block, 3 for the later ones, which reload v0).
pub(crate) fn hud_lerp_align(
    c: &mut Cpu,
    arg: usize,
    idx: usize,
    field: u32,
    out: usize,
    head: u64,
) {
    c.cycles += head;
    c.g[V0][0] = HUD_ALIGN_DEFAULT;
    let default = c.g[arg][0] == c.g[V0][0];
    c.g[V0][0] = sx(r32(c, arg) << 24);
    if default {
        c.cycles += 5;
        c.g[V0][0] = HUD_ELEM_SIZE;
        c.mult(0, V1, idx, V0);
        c.g[V0][0] = sx(r32(c, V1).wrapping_add(r32(c, S4)));
        c.g[out][0] = Addr(oc391_at(c, V0, field)).lb(c);
    } else {
        c.cycles += 1;
        c.g[out][0] = sx(((r32(c, V0) as i32) >> 24) as u32);
    }
}

// ---------------------------------------------------------------------------
// HUD_DrawControlHint (0x21d9a0)

/// The HUD root's per-player block (`players[idx]`, stride 0x8c): the rider
/// index at +0x48.
pub(crate) const HUD_CONTROL_HINT_PLAYER_STRIDE: u32 = 0x8c;

pub(crate) const HUD_CONTROL_HINT_PLAYER_RIDER: u32 = 0x48;

/// The icon text slots of the two control maps.
pub(crate) const HUD_CONTROL_HINT_ICON_TEXT: u32 = 0x6ac;

pub(crate) const HUD_CONTROL_HINT_ICON_TEXT_ALT: u32 = 0x7f8;

/// The HUD's sprite table (`sprites[0x20]`): 0x10 the gauge end piece,
/// 0x11 the middle, 0x12/0x13 the button cap (control map 0 / other).
pub(crate) const HUD_CONTROL_HINT_SPRITES: u32 = 0x494;

pub(crate) const HUD_CONTROL_HINT_END_SPRITE: u32 = 0x4d4;

pub(crate) const HUD_CONTROL_HINT_MID_SPRITE: u32 = 0x4d8;

/// The layout elements: the icon (+0x7bc) and the gauge (+0x798).
pub(crate) const HUD_CONTROL_HINT_ICON_ELEM: u32 = 0x7bc;

pub(crate) const HUD_CONTROL_HINT_GAUGE_ELEM: u32 = 0x798;

/// The fill colour (`D_004C8668`, an `sColour` of 4 floats).
pub(crate) const HUD_CONTROL_HINT_FILL_COLOUR: u32 = 0x004c_8668;

/// gp-relative: the fill margins' "initialised" flag and the margins.
pub(crate) const HUD_CONTROL_HINT_MARGIN_INIT: i32 = 0x1da8;

pub(crate) const HUD_CONTROL_HINT_MARGIN_X: i32 = 0x2a38;

pub(crate) const HUD_CONTROL_HINT_MARGIN_Y: i32 = 0x2a3c;

#[inline(always)]
pub(crate) fn hint_mul(c: &mut Cpu, d: usize, a: usize, b: usize) {
    let v = fr(c, a) * fr(c, b);
    setf(c, d, v);
}

#[inline(always)]
pub(crate) fn hint_add(c: &mut Cpu, d: usize, a: usize, b: usize) {
    let v = fr(c, a) + fr(c, b);
    setf(c, d, v);
}

#[inline(always)]
pub(crate) fn hint_sub(c: &mut Cpu, d: usize, a: usize, b: usize) {
    let v = fr(c, a) - fr(c, b);
    setf(c, d, v);
}

/// The renderer's slot-71 draw (`renderer->vt[0x238]`, 4 vertices at a2):
/// `t0 = renderer`, `v1 = vtable`, `a0 = renderer + delta`, `v0 = method`.
#[inline(always)]
pub(crate) fn hint_draw_quad(c: &mut Cpu, ret_to: u32) -> Flow {
    c.g[T0][0] = c.lw(gp(c, -0x854));
    c.g[V1][0] = c.lw(at(c, T0, 0x10d8));
    c.g[A0][0] = c.lh(at(c, V1, 0x238));
    c.g[V0][0] = c.lw(at(c, V1, 0x23c));
    let target = c.g[V0][0] as u32;
    c.g[A0][0] = add32(c.g[T0][0], c.g[A0][0]);
    call_ptr(c, target, ret_to)
}

/// `HUD_DrawControlHint(float fill (f12), float alpha (f13), HudRoot* hud,
/// char* elems, sGaugeBar* bar, int idx, int icon, float scale[2])`
/// (0x21d9a0): a horizontal gauge with a control hint. With `icon`, the
/// button icon's text (`HUD_DrawIconText`, the control map of rider `idx`
/// picks the slot); then the button cap (sprite 0x12 or 0x13, by control
/// map), the end piece, `bar->count > 0` a middle piece, the mirrored end
/// piece, and when `fill > 0` the fill rectangle (`HUD_DrawRect`) inside
/// lazily initialised 3-pixel margins.
///
/// Stack: a (pos) +0, sc +0x10, t (size) +0x20, pos copy +0x30, p +0x40,
/// v +0x50, four vertices +0x60 (stride 0x30: uv q, colour g b a r,
/// position at +0x20), position temp +0x120/+0x130, fill size +0x140,
/// colour +0x150, unit scale +0x160. Frame 0x240.
pub fn hud_draw_control_hint(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 39;
        let frame = Frame::open(c, 0x240);
        let s = sp(c);
        frame.save(c, S0, 0x200);
        frame.save(c, S3, 0x1d0);
        c.g[S0][0] = c.g[T0][0];
        frame.save(c, S4, 0x1c0);
        c.g[S3][0] = c.g[A1][0];
        frame.save(c, S5, 0x1b0);
        c.g[S4][0] = c.g[A0][0];
        frame.save(c, S6, 0x1a0);
        c.g[S5][0] = c.g[T1][0];
        frame.save(c, FP, 0x180);
        c.g[S6][0] = c.g[A3][0];
        frame.save_fpr(c, 25, 0x238);
        c.g[FP][0] = c.g[A2][0];
        frame.save_fpr(c, 24, 0x230);
        c.f[25] = c.f[13];
        frame.save(c, S1, 0x1f0);
        c.f[24] = c.f[12];
        frame.save(c, S2, 0x1e0);
        frame.save(c, S7, 0x190);
        frame.save_ra(c, 0x170);
        frame.save_fpr(c, 23, 0x228);
        frame.save_fpr(c, 22, 0x220);
        frame.save_fpr(c, 21, 0x218);
        frame.save_fpr(c, 20, 0x210);
        // alt = control map of players[idx].rider (BE interface 1).
        call_ptr(c, 0x0014_dc80, 0x0021_da08)?;
        c.g[A0][0] = c.g[V0][0];
        c.g[A1][0] = 1;
        call_ptr(c, 0x0014_dd58, 0x0021_da14)?;
        c.g[V1][0] = HUD_CONTROL_HINT_PLAYER_STRIDE as u64;
        c.g[A0][0] = c.g[V0][0];
        c.mult(0, V1, S6, V1);
        c.g[V1][0] = add32(c.g[S4][0], c.g[V1][0]);
        c.g[A1][0] = c.lw(at(c, V1, HUD_CONTROL_HINT_PLAYER_RIDER));
        call_ptr(c, 0x0014_7618, 0x0021_da2c)?;
        c.g[S7][0] = c.g[V0][0];
        c.g[S2][0] = sx(p(s, 0x10));
        c.g[S1][0] = sx(p(s, 0x20));
        if c.g[S0][0] == 0 {
            c.cycles += 1;
        } else {
            // The icon: position, scale, colour; its text in the slot of
            // the rider's control map.
            c.cycles += 12;
            c.g[S0][0] = add32(c.g[S3][0], HUD_CONTROL_HINT_ICON_ELEM as u64);
            c.g[A1][0] = c.g[SP][0];
            c.g[A0][0] = c.g[S0][0];
            call_ptr(c, 0x001e_91f8, 0x0021_da4c)?;
            c.g[A1][0] = c.g[S2][0];
            c.g[A0][0] = c.g[S0][0];
            call_ptr(c, 0x001e_9290, 0x0021_da58)?;
            c.g[A0][0] = c.g[S0][0];
            c.g[A1][0] = c.g[S1][0];
            call_ptr(c, 0x001e_91a8, 0x0021_da64)?;
            c.g[T0][0] = c.lb(at(c, S3, 0x7dc));
            let (slot, copy_reg, cycles, ret_to) = if c.g[S7][0] == 0 {
                (HUD_CONTROL_HINT_ICON_TEXT, V0, 12, 0x0021_da94)
            } else {
                (HUD_CONTROL_HINT_ICON_TEXT_ALT, T4, 10, 0x0021_dac4)
            };
            c.cycles += cycles;
            c.g[A0][0] = add32(c.g[S4][0], slot as u64);
            c.g[T1][0] = c.lb(at(c, S3, 0x7dd));
            c.g[A1][0] = sx(p(s, 0x30));
            c.g[A2][0] = c.g[S2][0];
            c.g[copy_reg][0] = c.ld(s);
            let v = c.g[copy_reg][0];
            c.sd(p(s, 0x30), v);
            c.g[A3][0] = c.g[S1][0];
            call_ptr(c, 0x001e_95a0, ret_to)?;
            if c.g[S7][0] != 0 {
                c.cycles += 1;
            }
        }
        c.g[S0][0] = add32(c.g[S3][0], HUD_CONTROL_HINT_GAUGE_ELEM as u64);

        // The gauge element: a (pos), t (size), sc (scale * scale[]).
        c.cycles += 52;
        c.g[A1][0] = c.g[SP][0];
        c.g[A0][0] = c.g[S0][0];
        call_ptr(c, 0x001e_91f8, 0x0021_dad4)?;
        c.g[A2][0] = 0;
        c.g[A0][0] = c.g[S0][0];
        c.g[A1][0] = c.g[S1][0];
        call_ptr(c, 0x001e_9220, 0x0021_dae4)?;
        c.g[A0][0] = c.g[S0][0];
        c.g[A1][0] = c.g[S2][0];
        call_ptr(c, 0x001e_9290, 0x0021_daf0)?;
        c.lwc1(0, at(c, S5, 4));
        c.g[T0][0] = sx(p(s, 0x50));
        c.lwc1(2, at(c, S5, 0));
        c.g[S2][0] = c.g[T0][0];
        c.lwc1(4, p(s, 0x10));
        c.g[A3][0] = c.g[S1][0];
        c.lwc1(3, p(s, 0x14));
        c.g[A0][0] = c.g[S4][0];
        hint_mul(c, 4, 4, 2);
        c.lwc1(1, p(s, 0x20));
        hint_mul(c, 3, 3, 0);
        fconst(c, 2, 0x3f80_0000);
        c.lwc1(0, p(s, 0x24));
        c.g[A1][0] = sx(p(s, 0x40));
        hint_mul(c, 1, 1, 4);
        c.g[T1][0] = c.lb(at(c, S3, 0x7b8));
        hint_mul(c, 0, 0, 3);
        c.g[T2][0] = c.lb(at(c, S3, 0x7b9));
        c.g[A2][0] = c.g[SP][0];
        c.g[T3][0] = c.g[S6][0];
        c.swc1(2, p(s, 0x54));
        c.swc1(0, p(s, 0x24));
        c.swc1(1, p(s, 0x20));
        c.swc1(4, p(s, 0x10));
        c.swc1(3, p(s, 0x14));
        c.swc1(2, p(s, 0x50));
        // p (+0x40) = the aligned position of size t, unit scale v.
        call_ptr(c, 0x001f_10f8, 0x0021_db60)?;
        // Draw row of the gauge (draw state flags bits 5..9).
        c.g[V0][0] = c.lw(gp(c, -0x854));
        c.g[A1][0] = 0xffff_ffff_ffff_fc1f;
        c.g[V1][0] = c.lb(at(c, S3, 0x7ba));
        c.g[S0][0] = sx(p(s, 0x60));
        c.g[A0][0] = c.lw(at(c, V0, 0xe84));
        c.g[T0][0] = add32(c.g[S4][0], HUD_CONTROL_HINT_SPRITES as u64);
        c.g[V1][0] = shl32(c.g[V1][0], 5);
        c.g[A3][0] = u64::MAX;
        c.g[V0][0] = c.lw(at(c, A0, 8));
        c.g[V1][0] &= 0x3e0;
        c.g[A2][0] = 3;
        c.g[V0][0] &= c.g[A1][0];
        c.g[V0][0] |= c.g[V1][0];
        let v = c.g[V0][0];
        c.sw(at(c, A0, 8), v);
        // The vertex array's (empty) constructor loop.
        loop {
            c.cycles += 7;
            c.g[A2][0] = add32(c.g[A2][0], u32::MAX as u64);
            c.g[A0][0] = 0x80;
            if c.g[A2][0] == c.g[A3][0] {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, 0x0021_db98);
            }
        }
        // Vertex colours (r = alpha * 128, g b a = 0x80) and q = 1.
        c.cycles += 11;
        fconst(c, 0, 0x4300_0000);
        fconst(c, 1, 0x3f80_0000);
        c.g[V1][0] = c.g[S0][0];
        hint_mul(c, 0, 25, 0);
        c.g[A2][0] = add32(c.g[S0][0], 0xc0);
        let red = fr(c, 0).to_i32() as u32;
        c.f[2] = red;
        c.g[A1][0] = sx(red);
        let v = c.g[A1][0];
        c.sw(at(c, V1, 0x1c), v);
        loop {
            c.cycles += 8;
            let grey = c.g[A0][0];
            c.sw(at(c, V1, 0x10), grey);
            c.sw(at(c, V1, 0x14), grey);
            c.sw(at(c, V1, 0x18), grey);
            c.swc1(1, at(c, V1, 8));
            c.g[V1][0] = add32(c.g[V1][0], 0x30);
            c.g[V0][0] = ((c.g[V1][0] as i64) < (c.g[A2][0] as i64)) as u64;
            if c.g[V0][0] == 0 {
                break;
            }
            let v = c.g[A1][0];
            c.sw(at(c, V1, 0x1c), v);
            if event_due(c) {
                deliver_event_here(c, 0x0021_dbe0);
            }
        }

        // The button cap: 20 * sc square, vertically centred on t.
        c.cycles += 160;
        c.lwc1(3, p(s, 0x14));
        c.g[V0][0] = 0x48;
        fconst(c, 5, 0x41a0_0000);
        c.g[V1][0] = 0x4c;
        c.lwc1(2, p(s, 0x24));
        if c.g[S7][0] == 0 {
            c.g[V1][0] = c.g[V0][0];
        }
        hint_mul(c, 3, 3, 5);
        fconst(c, 6, 0x3f00_0000);
        c.lwc1(0, p(s, 0x10));
        c.g[V1][0] = add32(c.g[T0][0], c.g[V1][0]);
        c.lwc1(4, p(s, 0x44));
        c.g[A1][0] = 4;
        hint_sub(c, 2, 2, 3);
        c.lwc1(1, p(s, 0x40));
        hint_mul(c, 0, 0, 5);
        c.g[A0][0] = c.lw(r32(c, V1));
        c.swc1(1, p(s, 0x120));
        c.g[A2][0] = c.g[S0][0];
        hint_mul(c, 2, 2, 6);
        c.swc1(3, p(s, 0x54));
        c.swc1(0, p(s, 0x50));
        c.g[A3][0] = 0;
        c.g[T0][0] = c.lw(gp(c, -0x854));
        hint_add(c, 4, 4, 2);
        fconst(c, 21, 0x3f80_0000);
        fconst(c, 23, 0x4040_0000);
        c.swc1(4, p(s, 0x124));
        c.g[V1][0] = c.lw(at(c, T0, 0xe84));
        c.g[V0][0] = c.lw(r32(c, A0));
        let v = c.g[V0][0];
        c.sh(at(c, V1, 0x10), v);
        // setUV(cap).
        c.lwc1(0, at(c, A0, 0x10));
        c.lwc1(3, p(s, 0x120));
        c.swc1(0, p(s, 0x60));
        c.lwc1(2, p(s, 0x124));
        c.lwc1(0, at(c, A0, 0xc));
        c.swc1(0, p(s, 0x64));
        c.lwc1(1, at(c, A0, 0x14));
        c.swc1(1, p(s, 0x90));
        c.lwc1(0, at(c, A0, 0xc));
        c.swc1(0, p(s, 0x94));
        c.lwc1(1, at(c, A0, 0x10));
        c.swc1(1, p(s, 0xc0));
        c.lwc1(0, at(c, A0, 0x18));
        c.swc1(0, p(s, 0xc4));
        c.lwc1(1, at(c, A0, 0x14));
        c.swc1(1, p(s, 0xf0));
        c.lwc1(0, at(c, A0, 0x18));
        // Positions through the temp at +0x130.
        c.swc1(3, p(s, 0x130));
        c.swc1(0, p(s, 0xf4));
        c.swc1(2, p(s, 0x134));
        c.lwc1(1, p(s, 0x50));
        c.sw(p(s, 0x138), 0);
        c.swc1(21, p(s, 0x13c));
        hint_add(c, 1, 3, 1);
        c.lwc1(0, p(s, 0x54));
        c.lq(V1, p(s, 0x130));
        c.swc1(1, p(s, 0x130));
        hint_add(c, 0, 2, 0);
        c.sw(p(s, 0x138), 0);
        c.sq(V1, p(s, 0x80));
        c.lq(V0, p(s, 0x130));
        c.swc1(3, p(s, 0x130));
        c.swc1(0, p(s, 0x134));
        c.sw(p(s, 0x138), 0);
        c.sq(V0, p(s, 0xb0));
        c.lq(V1, p(s, 0x130));
        c.swc1(1, p(s, 0x130));
        c.sw(p(s, 0x138), 0);
        c.sq(V1, p(s, 0xe0));
        c.lq(V0, p(s, 0x130));
        c.sq(V0, p(s, 0x110));
        hint_draw_quad(c, 0x0021_dd44)?;

        // The end piece: p.x += v.x + 3 sc.x, t.x -= the same; v = p;
        // segW (f22) = sc.x * bar->scale * 9.
        c.lwc1(0, p(s, 0x10));
        c.g[A1][0] = 4;
        c.lwc1(1, p(s, 0x50));
        c.g[A2][0] = c.g[S0][0];
        hint_mul(c, 0, 0, 23);
        c.lwc1(3, p(s, 0x40));
        c.lwc1(2, p(s, 0x20));
        c.g[A3][0] = 0;
        c.g[V1][0] = c.lw(at(c, S4, HUD_CONTROL_HINT_END_SPRITE));
        hint_add(c, 1, 1, 0);
        c.lwc1(4, r32(c, FP));
        c.g[T0][0] = c.lw(gp(c, -0x854));
        fconst(c, 0, 0x4110_0000);
        hint_sub(c, 2, 2, 1);
        hint_add(c, 3, 3, 1);
        hint_mul(c, 4, 4, 0);
        c.swc1(2, p(s, 0x20));
        c.swc1(3, p(s, 0x40));
        c.g[V0][0] = c.ld(p(s, 0x40));
        let v = c.g[V0][0];
        c.sd(p(s, 0x50), v);
        c.g[A0][0] = c.lw(at(c, T0, 0xe84));
        c.g[V0][0] = c.lw(r32(c, V1));
        c.lwc1(0, p(s, 0x10));
        let v = c.g[V0][0];
        c.sh(at(c, A0, 0x10), v);
        hint_mul(c, 22, 0, 4);
        c.lwc1(1, at(c, V1, 0x10));
        c.lwc1(3, p(s, 0x40));
        c.swc1(1, p(s, 0x60));
        c.lwc1(2, p(s, 0x44));
        hint_add(c, 4, 3, 22);
        c.lwc1(0, at(c, V1, 0xc));
        c.swc1(0, p(s, 0x64));
        c.lwc1(1, at(c, V1, 0x14));
        c.swc1(1, p(s, 0x90));
        c.lwc1(0, at(c, V1, 0xc));
        c.swc1(0, p(s, 0x94));
        c.lwc1(1, at(c, V1, 0x10));
        c.swc1(1, p(s, 0xc0));
        c.lwc1(0, at(c, V1, 0x18));
        c.swc1(0, p(s, 0xc4));
        c.lwc1(1, at(c, V1, 0x14));
        c.swc1(1, p(s, 0xf0));
        c.lwc1(0, at(c, V1, 0x18));
        c.swc1(0, p(s, 0xf4));
        c.swc1(3, p(s, 0x120));
        c.sw(p(s, 0x128), 0);
        c.swc1(2, p(s, 0x124));
        c.swc1(21, p(s, 0x12c));
        c.lwc1(0, p(s, 0x24));
        c.lq(V1, p(s, 0x120));
        c.swc1(4, p(s, 0x120));
        hint_add(c, 0, 2, 0);
        c.sw(p(s, 0x128), 0);
        c.sq(V1, p(s, 0x80));
        c.lq(V0, p(s, 0x120));
        c.swc1(3, p(s, 0x120));
        c.swc1(0, p(s, 0x124));
        c.sw(p(s, 0x128), 0);
        c.sq(V0, p(s, 0xb0));
        c.lq(V1, p(s, 0x120));
        c.swc1(4, p(s, 0x120));
        c.sw(p(s, 0x128), 0);
        c.sq(V1, p(s, 0xe0));
        c.lq(V0, p(s, 0x120));
        c.sq(V0, p(s, 0x110));
        hint_draw_quad(c, 0x0021_de6c)?;
        c.lwc1(0, p(s, 0x40));
        c.g[V0][0] = c.lw(at(c, FP, 4));
        hint_add(c, 0, 0, 22);
        c.swc1(0, p(s, 0x40));

        if (c.g[V0][0] as i64) > 0 {
            // The middle piece: width (f20) t.x - 2 segW.
            c.cycles += 60;
            c.g[V0][0] = c.lw(at(c, S4, HUD_CONTROL_HINT_MID_SPRITE));
            hint_add(c, 1, 22, 22);
            c.g[A0][0] = c.lw(gp(c, -0x854));
            c.g[A1][0] = 4;
            c.g[T0][0] = c.lw(r32(c, V0));
            c.g[A2][0] = c.g[S0][0];
            c.g[V1][0] = c.lw(at(c, A0, 0xe84));
            c.g[A3][0] = 0;
            let v = c.g[T0][0];
            c.sh(at(c, V1, 0x10), v);
            c.lwc1(0, at(c, V0, 0x10));
            c.lwc1(20, p(s, 0x20));
            c.swc1(0, p(s, 0x60));
            hint_sub(c, 20, 20, 1);
            c.lwc1(3, p(s, 0x40));
            c.lwc1(0, at(c, V0, 0xc));
            c.lwc1(2, p(s, 0x44));
            c.swc1(0, p(s, 0x64));
            hint_add(c, 4, 3, 20);
            c.lwc1(0, at(c, V0, 0x14));
            c.swc1(0, p(s, 0x90));
            c.lwc1(1, at(c, V0, 0xc));
            c.swc1(1, p(s, 0x94));
            c.lwc1(0, at(c, V0, 0x10));
            c.swc1(0, p(s, 0xc0));
            c.lwc1(1, at(c, V0, 0x18));
            c.swc1(1, p(s, 0xc4));
            c.lwc1(0, at(c, V0, 0x14));
            c.swc1(0, p(s, 0xf0));
            c.lwc1(0, p(s, 0x24));
            c.lwc1(1, at(c, V0, 0x18));
            c.swc1(3, p(s, 0x120));
            c.swc1(2, p(s, 0x124));
            c.sw(p(s, 0x128), 0);
            hint_add(c, 2, 2, 0);
            c.swc1(21, p(s, 0x12c));
            c.swc1(1, p(s, 0xf4));
            c.lq(V0, p(s, 0x120));
            c.swc1(4, p(s, 0x120));
            c.sw(p(s, 0x128), 0);
            c.sq(V0, p(s, 0x80));
            c.lq(V0, p(s, 0x120));
            c.swc1(3, p(s, 0x120));
            c.sw(p(s, 0x128), 0);
            c.swc1(2, p(s, 0x124));
            c.sq(V0, p(s, 0xb0));
            c.lq(V1, p(s, 0x120));
            c.swc1(4, p(s, 0x120));
            c.sw(p(s, 0x128), 0);
            c.sq(V1, p(s, 0xe0));
            c.lq(V0, p(s, 0x120));
            c.sq(V0, p(s, 0x110));
            hint_draw_quad(c, 0x0021_df64)?;
            c.lwc1(0, p(s, 0x40));
            hint_add(c, 0, 0, 20);
            c.swc1(0, p(s, 0x40));
        }

        // The mirrored end piece (setUVFlip).
        c.cycles += 61;
        c.g[V1][0] = c.lw(at(c, S4, HUD_CONTROL_HINT_END_SPRITE));
        c.g[A2][0] = c.g[S0][0];
        c.g[T0][0] = c.lw(gp(c, -0x854));
        c.g[A1][0] = 4;
        c.g[A0][0] = c.lw(r32(c, V1));
        c.g[A3][0] = 0;
        c.g[V0][0] = c.lw(at(c, T0, 0xe84));
        let v = c.g[A0][0];
        c.sh(at(c, V0, 0x10), v);
        c.lwc1(0, at(c, V1, 0x14));
        c.lwc1(3, p(s, 0x40));
        c.swc1(0, p(s, 0x60));
        c.lwc1(2, p(s, 0x44));
        hint_add(c, 4, 3, 22);
        c.lwc1(0, at(c, V1, 0xc));
        c.swc1(0, p(s, 0x64));
        c.lwc1(1, at(c, V1, 0x10));
        c.swc1(1, p(s, 0x90));
        c.lwc1(0, at(c, V1, 0xc));
        c.swc1(0, p(s, 0x94));
        c.lwc1(1, at(c, V1, 0x14));
        c.swc1(1, p(s, 0xc0));
        c.lwc1(0, at(c, V1, 0x18));
        c.swc1(0, p(s, 0xc4));
        c.lwc1(1, at(c, V1, 0x10));
        c.swc1(1, p(s, 0xf0));
        c.lwc1(0, at(c, V1, 0x18));
        c.swc1(3, p(s, 0x120));
        c.swc1(2, p(s, 0x124));
        c.sw(p(s, 0x128), 0);
        c.swc1(21, p(s, 0x12c));
        c.swc1(0, p(s, 0xf4));
        c.lq(V1, p(s, 0x120));
        c.swc1(4, p(s, 0x120));
        c.sw(p(s, 0x128), 0);
        c.sq(V1, p(s, 0x80));
        c.lq(V0, p(s, 0x120));
        c.sq(V0, p(s, 0xb0));
        c.lwc1(0, p(s, 0x24));
        c.swc1(3, p(s, 0x120));
        hint_add(c, 2, 2, 0);
        c.sw(p(s, 0x128), 0);
        c.swc1(2, p(s, 0x124));
        c.lq(V1, p(s, 0x120));
        c.swc1(4, p(s, 0x120));
        c.sw(p(s, 0x128), 0);
        c.sq(V1, p(s, 0xe0));
        c.lq(V0, p(s, 0x120));
        c.sq(V0, p(s, 0x110));
        hint_draw_quad(c, 0x0021_e048)?;
        c.lwc1(0, p(s, 0x40));
        setf(c, 1, FpuF32::ZERO);
        hint_add(c, 0, 0, 22);
        let fill = fr(c, 24);
        let empty = le(c, fill, FpuF32::ZERO);
        c.swc1(0, p(s, 0x40));

        if !empty {
            // The fill: margins (3, 3) set once, scaled by sc.
            c.cycles += 3;
            c.g[V0][0] = c.lw(gp(c, HUD_CONTROL_HINT_MARGIN_INIT));
            c.lwc1(2, p(s, 0x10));
            if c.g[V0][0] == 0 {
                c.cycles += 5;
                c.g[V0][0] = 1;
                c.swc1(23, gp(c, HUD_CONTROL_HINT_MARGIN_Y));
                let v = c.g[V0][0];
                c.sw(gp(c, HUD_CONTROL_HINT_MARGIN_INIT), v);
                c.swc1(23, gp(c, HUD_CONTROL_HINT_MARGIN_X));
                c.lwc1(2, p(s, 0x10));
            }
            c.cycles += 56;
            c.g[V0][0] = 0x004d_0000;
            c.lwc1(1, gp(c, HUD_CONTROL_HINT_MARGIN_X));
            c.g[T3][0] = 0xffff_ffff_ffff_fc1f;
            c.lwc1(4, p(s, 0x14));
            c.g[A0][0] = c.g[S4][0];
            hint_mul(c, 1, 1, 2);
            c.lwc1(0, gp(c, HUD_CONTROL_HINT_MARGIN_Y));
            c.lwc1(2, p(s, 0x20));
            c.g[A1][0] = c.g[S2][0];
            hint_mul(c, 0, 0, 4);
            c.lwc1(3, p(s, 0x24));
            hint_add(c, 4, 1, 1);
            c.swc1(1, p(s, 0x120));
            c.g[T2][0] = c.lw(gp(c, -0x854));
            c.g[A2][0] = sx(p(s, 0x140));
            hint_add(c, 1, 0, 0);
            c.swc1(0, p(s, 0x124));
            hint_sub(c, 2, 2, 4);
            c.g[A3][0] = sx(p(s, 0x160));
            c.g[V1][0] = c.lb(at(c, S3, 0x7ba));
            c.g[T0][0] = sx(p(s, 0x150));
            hint_sub(c, 3, 3, 1);
            hint_mul(c, 2, 2, 24);
            c.g[V1][0] = add32(c.g[V1][0], 1);
            c.g[V1][0] = shl32(c.g[V1][0], 5);
            c.swc1(3, p(s, 0x144));
            c.g[V1][0] &= 0x3e0;
            c.swc1(2, p(s, 0x140));
            c.g[T1][0] = sx(HUD_CONTROL_HINT_FILL_COLOUR);
            c.g[T4][0] = c.ld(HUD_CONTROL_HINT_FILL_COLOUR);
            c.g[T5][0] = c.ld(HUD_CONTROL_HINT_FILL_COLOUR + 8);
            let (lo, hi) = (c.g[T4][0], c.g[T5][0]);
            c.sd(p(s, 0x150), lo);
            c.sd(p(s, 0x158), hi);
            // colour.r *= alpha; v += margins.
            c.lwc1(0, p(s, 0x150));
            c.lwc1(1, p(s, 0x50));
            c.lwc1(2, p(s, 0x54));
            hint_mul(c, 0, 0, 25);
            c.lwc1(3, p(s, 0x120));
            c.lwc1(4, p(s, 0x124));
            hint_add(c, 1, 1, 3);
            c.swc1(0, p(s, 0x150));
            hint_add(c, 2, 2, 4);
            c.swc1(1, p(s, 0x50));
            c.swc1(2, p(s, 0x54));
            // Draw row + 1.
            c.g[T1][0] = c.lw(at(c, T2, 0xe84));
            c.g[V0][0] = c.lw(at(c, T1, 8));
            c.g[V0][0] &= c.g[T3][0];
            c.g[V0][0] |= c.g[V1][0];
            let v = c.g[V0][0];
            c.sw(at(c, T1, 8), v);
            c.swc1(21, p(s, 0x164));
            c.swc1(21, p(s, 0x160));
            call_ptr(c, 0x001f_1338, 0x0021_e164)?;
        }

        c.cycles += 18;
        frame.restore(c, S0, 0x200);
        frame.restore(c, S1, 0x1f0);
        frame.restore(c, S2, 0x1e0);
        frame.restore(c, S3, 0x1d0);
        frame.restore(c, S4, 0x1c0);
        frame.restore(c, S5, 0x1b0);
        frame.restore(c, S6, 0x1a0);
        frame.restore(c, S7, 0x190);
        frame.restore(c, FP, 0x180);
        frame.restore_ra(c, 0x170);
        frame.restore_fpr(c, 25, 0x238);
        frame.restore_fpr(c, 24, 0x230);
        frame.restore_fpr(c, 23, 0x228);
        frame.restore_fpr(c, 22, 0x220);
        frame.restore_fpr(c, 21, 0x218);
        frame.restore_fpr(c, 20, 0x210);
        frame.close(c);
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// HUD_DrawWrappedText (0x1f2aa0)

pub(crate) const WRAPPED_TEXT_ELEM_SIZE: Callee = Callee {
    addr: 0x001e_9220,
    f: ee::s04::HUD_GetElemSize,
};

pub(crate) const WRAPPED_TEXT_ELEM_POS: Callee = Callee {
    addr: 0x001e_91f8,
    f: ee::s04::HUD_GetElemPos,
};

pub(crate) const WRAPPED_TEXT_ELEM_SCALE: Callee = Callee {
    addr: 0x001e_9290,
    f: ee::s04::HUD_GetElemScale,
};

pub(crate) const WRAPPED_TEXT_ELEM_COLOR: Callee = Callee {
    addr: 0x001e_91a8,
    f: ee::s04::HUD_GetElemColor,
};

/// `void HUD_DrawWrappedText(cOvStateHud* self, cFont* font, HudElemDef*
/// defs, int idx, const char* str, int flags, float* rect)` (0x1f2aa0): split
/// `str` into lines (at most 50 chars) that fit the element's width at its
/// scale, set the font colour and the draw state's 5-bit field from the
/// element, align the block vertically (+0x21: 0 centre, >0 bottom), and draw
/// each line aligned by +0x20 (mirrored around x = 640 with `flags & 1`; the
/// alignment flips too unless `flags & 2`). `rect` (if any) receives the
/// block's {min x, top, max width, height}. Resets the font scale to 1.
pub fn hud_draw_wrapped_text(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 50;
        let frame = Frame::open(c, 0x230);
        frame.save(c, S0, 0x1f0);
        frame.save(c, S7, 0x180);
        c.g[S0][0] = 0x24;
        c.g[S7][0] = c.g[A3][0];
        frame.save(c, S6, 0x190);
        c.mult(0, V0, S7, S0);
        frame.save(c, S3, 0x1c0);
        frame.save(c, S4, 0x1b0);
        c.g[S6][0] = c.g[A2][0];
        frame.save(c, S1, 0x1e0);
        c.g[S4][0] = c.g[A0][0];
        frame.save(c, S2, 0x1d0);
        c.g[S3][0] = c.g[A1][0];
        c.g[S0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[S6][0] as u32));
        frame.save(c, S5, 0x1a0);
        frame.save(c, FP, 0x170);
        c.g[S1][0] = c.g[T0][0];
        c.g[A1][0] = c.g[SP][0];
        frame.save_ra(c, 0x160);
        for (k, f) in [25usize, 24, 23, 22, 21, 20].into_iter().enumerate() {
            if k == 1 {
                c.g[S2][0] = c.g[T2][0];
            }
            if k == 2 {
                c.g[A2][0] = 0;
            }
            if k == 3 {
                c.g[A0][0] = c.g[S0][0];
            }
            if k == 4 {
                c.g[S5][0] = 0;
            }
            frame.save_fpr(c, f, 0x228 - 8 * k as u32);
        }
        let a = frame.at(c, 0x150);
        c.sw(a, c.g[T1][0]); // flags
        WRAPPED_TEXT_ELEM_SIZE.call(c, 0x001f_2b20)?; // wrap[2] at sp+0
        c.g[A1][0] = sx(frame.at(c, 0x10));
        c.g[A0][0] = c.g[S0][0];
        WRAPPED_TEXT_ELEM_POS.call(c, 0x001f_2b2c)?; // pos[2] at sp+0x10
        c.g[A1][0] = sx(frame.at(c, 0x20));
        c.g[A0][0] = c.g[S0][0];
        WRAPPED_TEXT_ELEM_SCALE.call(c, 0x001f_2b38)?; // scale[2] at sp+0x20
                                                       // The wrap font's scale: f38/f3c = f30/f34 * scale.
        let sp_ = sp(c);
        c.g[V0][0] = c.lw((c.g[S4][0] as u32).wrapping_add(0x428));
        let wf = c.g[V0][0] as u32;
        c.g[FP][0] = sx(sp_.wrapping_add(0x130));
        c.lwc1(1, sp_.wrapping_add(0x20));
        c.g[A1][0] = c.g[S1][0];
        c.lwc1(0, wf.wrapping_add(0x30));
        c.lwc1(2, wf.wrapping_add(0x34));
        c.mul_s(0, 0, 1);
        c.swc1(0, wf.wrapping_add(0x38));
        c.lwc1(1, sp_.wrapping_add(0x24));
        c.mul_s(2, 2, 1);
        c.swc1(2, wf.wrapping_add(0x3c));
        // Split into lines (50 bytes each at sp+0x30).
        if c.g[A1][0] != 0 {
            c.cycles += 2;
            c.g[S0][0] = sx(sp_.wrapping_add(0x30));
            c.g[A0][0] = c.lw((c.g[S4][0] as u32).wrapping_add(0x428));
            loop {
                c.cycles += 10;
                c.g[A2][0] = c.g[S0][0];
                c.lwc1(13, sp_);
                c.g[A3][0] = 0x32;
                c.lwc1(12, (c.g[A0][0] as u32).wrapping_add(0x38));
                c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x32));
                c.g[S5][0] = sx((c.g[S5][0] as u32).wrapping_add(0x1));
                call_ptr(c, 0x0039_2430, 0x001f_2b8c)?; // Font_WrapLine
                c.g[A1][0] = c.g[V0][0];
                if c.g[A1][0] == 0 {
                    break;
                }
                c.g[A0][0] = c.lw((c.g[S4][0] as u32).wrapping_add(0x428));
                if event_due(c) {
                    deliver_event_here(c, 0x001f_2b70);
                }
            }
        }
        // Colour, the draw state's field, the block height and its top.
        c.cycles += 36;
        c.g[S0][0] = 0x24;
        c.g[A1][0] = c.g[FP][0];
        c.mult(0, V0, S7, S0);
        c.g[S0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[S6][0] as u32));
        c.g[A0][0] = c.g[S0][0];
        WRAPPED_TEXT_ELEM_COLOR.call(c, 0x001f_2bb0)?; // colour at sp+0x130
        let font = c.g[S3][0] as u32;
        c.ldl(V1, sp_.wrapping_add(0x137));
        c.ldr(V1, sp_.wrapping_add(0x130));
        c.ldl(A0, sp_.wrapping_add(0x13f));
        c.ldr(A0, sp_.wrapping_add(0x138));
        c.sdl(V1, font.wrapping_add(0x47));
        c.sdr(V1, font.wrapping_add(0x40));
        c.sdl(A0, font.wrapping_add(0x4f));
        c.sdr(A0, font.wrapping_add(0x48));
        c.mtc1(S5, 3);
        c.cvt_s_w(3, 3);
        c.g[A1][0] = 0xffff_ffff_ffff_fc1f;
        let gp = c.g[GP][0] as u32;
        c.g[V0][0] = c.lw(gp.wrapping_sub(0x854));
        c.g[V1][0] = c.lb((c.g[S0][0] as u32).wrapping_add(0x22));
        c.g[A0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0xe84));
        c.g[V1][0] = sx((c.g[V1][0] as u32) << 5);
        c.g[V0][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x8));
        c.g[V1][0] &= 0x3e0;
        c.g[V0][0] &= c.g[A1][0];
        c.g[V0][0] |= c.g[V1][0];
        c.sw((c.g[A0][0] as u32).wrapping_add(0x8), c.g[V0][0]);
        c.lwc1(0, font.wrapping_add(0x14));
        c.cvt_s_w(0, 0);
        c.lwc1(1, font.wrapping_add(0x34));
        c.lwc1(2, sp_.wrapping_add(0x24));
        c.g[V0][0] = c.lb((c.g[S0][0] as u32).wrapping_add(0x21));
        c.mul_s(0, 0, 1);
        c.lwc1(13, sp_.wrapping_add(0x14));
        c.mul_s(23, 0, 2); // line height
        c.mul_s(1, 23, 3); // block height
        if c.g[V0][0] == 0 {
            c.cycles += 5;
            c.g[AT][0] = 0x3f00_0000;
            c.mtc1(1, 0);
            c.mul_s(0, 1, 0);
            c.sub_s(13, 13, 0);
        } else {
            c.cycles += 2;
            if (c.g[V0][0] as i64) > 0 {
                c.sub_s(13, 13, 1);
            }
        }
        c.cycles += 2;
        c.mov_s(22, 13); // y
        if c.g[S2][0] != 0 {
            c.cycles += 6;
            let rect = c.g[S2][0] as u32;
            c.g[AT][0] = 0x4780_0000;
            c.mtc1(1, 0);
            c.swc1(1, rect.wrapping_add(0xc));
            c.swc1(0, rect);
            c.swc1(22, rect.wrapping_add(0x4));
            c.sw(rect.wrapping_add(0x8), 0);
        }
        // Draw the lines.
        c.cycles += 2;
        let any = (c.g[S5][0] as i64) > 0;
        c.g[S1][0] = 0;
        if any {
            c.cycles += 11;
            c.g[V0][0] = 0x24;
            c.g[A0][0] = c.lw(sp_.wrapping_add(0x150));
            c.mult(0, V1, S7, V0);
            c.g[AT][0] = 0x4420_0000;
            c.mtc1(1, 25);
            c.g[AT][0] = 0x3f00_0000;
            c.mtc1(1, 24);
            c.g[S4][0] = c.g[A0][0] & 0x2;
            c.g[S0][0] = sx(sp_.wrapping_add(0x30));
            c.g[S7][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[S6][0] as u32));
            c.g[S6][0] = c.g[A0][0] & 0x1;
            loop {
                c.cycles += 11;
                c.lwc1(12, font.wrapping_add(0x38));
                c.g[A0][0] = c.g[S3][0];
                c.lwc1(13, font.wrapping_add(0x3c));
                c.g[A1][0] = c.g[S0][0];
                c.g[A2][0] = 0;
                c.g[A3][0] = 0;
                call_ptr(c, 0x0039_1fb0, 0x001f_2cb4)?; // Font_MeasureText
                c.mov_s(21, 0); // w
                c.lwc1(20, sp_.wrapping_add(0x10)); // x
                let mirrored = c.g[S6][0] != 0;
                c.g[V1][0] = c.lb((c.g[S7][0] as u32).wrapping_add(0x20));
                if mirrored {
                    c.cycles += 3;
                    c.sub_s(20, 25, 20);
                    c.g[V0][0] = sx(0u32.wrapping_sub(c.g[V1][0] as u32));
                    if c.g[S4][0] == 0 {
                        c.g[V1][0] = c.g[V0][0];
                    }
                }
                c.cycles += 2;
                if c.g[V1][0] == 0 {
                    c.cycles += 3;
                    c.mul_s(0, 21, 24);
                    c.sub_s(20, 20, 0);
                } else {
                    c.cycles += 2;
                    if (c.g[V1][0] as i64) > 0 {
                        c.sub_s(20, 20, 21);
                    }
                }
                c.cycles += 7;
                c.g[A0][0] = c.g[S3][0];
                c.mov_s(12, 20);
                c.mov_s(13, 22);
                c.g[A1][0] = c.g[S0][0];
                call_ptr(c, 0x0039_1cb0, 0x001f_2d00)?; // Font_DrawText
                if c.g[S2][0] != 0 {
                    let rect = c.g[S2][0] as u32;
                    c.cycles += 5;
                    c.lwc1(0, rect);
                    c.c_lt_s(20, 0);
                    if c.fcc() {
                        c.swc1(20, rect);
                    }
                    c.cycles += 5;
                    c.lwc1(0, rect.wrapping_add(0x8));
                    c.c_lt_s(0, 21);
                    if c.fcc() {
                        c.swc1(21, rect.wrapping_add(0x8));
                    }
                    c.cycles += 1;
                }
                c.g[S1][0] = sx((c.g[S1][0] as u32).wrapping_add(0x1));
                c.cycles += 4;
                c.add_s(22, 22, 23);
                c.g[V0][0] = ((c.g[S1][0] as i64) < (c.g[S5][0] as i64)) as u64;
                c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x32));
                if c.g[V0][0] == 0 {
                    break;
                }
                if event_due(c) {
                    deliver_event_here(c, 0x001f_2c98);
                }
            }
        }
        // Scale back to 1.
        c.cycles += 26;
        c.g[AT][0] = 0x3f80_0000;
        c.mtc1(1, 0);
        c.lwc1(2, font.wrapping_add(0x30));
        c.lwc1(1, font.wrapping_add(0x34));
        c.swc1(0, sp_.wrapping_add(0x144));
        c.swc1(1, font.wrapping_add(0x3c));
        c.swc1(2, font.wrapping_add(0x38));
        frame.restore(c, S0, 0x1f0);
        frame.restore(c, S1, 0x1e0);
        frame.restore(c, S2, 0x1d0);
        frame.restore(c, S3, 0x1c0);
        frame.restore(c, S4, 0x1b0);
        frame.restore(c, S5, 0x1a0);
        frame.restore(c, S6, 0x190);
        frame.restore(c, S7, 0x180);
        frame.restore(c, FP, 0x170);
        frame.restore_ra(c, 0x160);
        for (k, f) in [25usize, 24, 23, 22, 21, 20].into_iter().enumerate() {
            frame.restore_fpr(c, f, 0x228 - 8 * k as u32);
        }
        c.swc1(0, sp_.wrapping_add(0x140));
        frame.close(c);
        Ok(())
    })
}

/// The gcc block copy of a by-value struct: 0x20 bytes per round from the
/// address in register `src` to the one in `dst` until `src` reaches the end
/// address in `lim`. Four 8-byte chunks per round go through `regs`, with
/// unaligned `ldl/ldr` + `sdl/sdr` pairs (19 cycles a round) when the source
/// is not 8-byte aligned, plain `ld`/`sd` (11 cycles) otherwise. `head`
/// is the loop head the back-edge event check reports. Leaves `src`/`dst`
/// advanced; the caller charges the exit cycles.
pub(crate) fn oc738_copy_blocks(
    c: &mut Cpu,
    src: usize,
    dst: usize,
    lim: usize,
    aligned: bool,
    regs: [usize; 4],
    head: u32,
) {
    loop {
        let from = c.g[src][0] as u32;
        let to = c.g[dst][0] as u32;
        if aligned {
            c.cycles += 11;
            for (k, &r) in regs.iter().enumerate() {
                c.g[r][0] = c.ld(from.wrapping_add(8 * k as u32));
            }
            for (k, &r) in regs.iter().enumerate() {
                c.sd(to.wrapping_add(8 * k as u32), c.g[r][0]);
            }
        } else {
            c.cycles += 19;
            for (k, &r) in regs.iter().enumerate() {
                c.ldl(r, from.wrapping_add(8 * k as u32 + 7));
                c.ldr(r, from.wrapping_add(8 * k as u32));
            }
            for (k, &r) in regs.iter().enumerate() {
                c.sdl(r, to.wrapping_add(8 * k as u32 + 7));
                c.sdr(r, to.wrapping_add(8 * k as u32));
            }
        }
        c.g[src][0] = sx(from.wrapping_add(0x20));
        let more = c.g[src][0] != c.g[lim][0];
        c.g[dst][0] = sx(to.wrapping_add(0x20));
        if !more {
            return;
        }
        if event_due(c) {
            deliver_event_here(c, head);
        }
    }
}

/// Epilogue of `HUD_DrawOptionIconText`.
pub(crate) fn oc738_option_icon_text_exit(c: &mut Cpu, frame: Frame) {
    frame.restore(c, S0, 0x340);
    frame.restore(c, S1, 0x330);
    frame.restore(c, S2, 0x320);
    frame.restore(c, S3, 0x310);
    frame.restore(c, S4, 0x300);
    frame.restore(c, S5, 0x2f0);
    frame.restore_ra(c, 0x2e0);
    frame.restore_fpr(c, 20, 0x350);
    frame.close(c);
}

/// `void HUD_DrawOptionIconText(HudObj* self, HudData* data, float progress)`
/// (0x220ad0), the C++ `cOVStateHUD1P_renderNISSkipMessage`: draws the
/// "skip" message of a cutscene, fading it in and out with `progress`
/// (`f12`, 0..1). The element's position and scale come from the HUD
/// definition at `data + 0xad4`; while a script plays and the option
/// interface (a 0x288-byte struct copied to the stack) says so, the text
/// shrinks to 0.75 and moves up 60 units. The colour alpha follows a tent
/// of `progress`; the text goes through `HUD_DrawIconText` with the shadow
/// offset set to (2, 2) and the draw state's bit group set from the data.
pub fn hud_draw_option_icon_text(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 30;
        let frame = Frame::open(c, 0x360);
        frame.save(c, S2, 0x320);
        frame.save(c, S0, 0x340);
        c.g[S2][0] = c.g[A1][0];
        frame.save(c, S1, 0x330);
        c.g[S0][0] = sx((c.g[S2][0] as u32).wrapping_add(0xad4));
        frame.save_fpr(c, 20, 0x350);
        c.g[S1][0] = c.g[A0][0];
        frame.save(c, S5, 0x2f0);
        c.g[A1][0] = c.g[SP][0];
        frame.save(c, S3, 0x310);
        c.mov_s(20, 12);
        frame.save(c, S4, 0x300);
        frame.save_ra(c, 0x2e0);
        c.g[A0][0] = c.g[S0][0];
        call_ptr(c, 0x001e_91f8, 0x0022_0b10)?; // HUD_GetElemPos(elem, &pos)
        c.g[A1][0] = sx(sp(c).wrapping_add(0x10));
        c.g[A0][0] = c.g[S0][0];
        c.g[S5][0] = c.g[A1][0];
        call_ptr(c, 0x001e_9290, 0x0022_0b20)?; // HUD_GetElemScale(elem, &scale)
        call_ptr(c, 0x0014_dc80, 0x0022_0b28)?; // BELibrary_GetInstance
        c.g[A0][0] = c.g[V0][0];
        c.g[A1][0] = 0x4;
        call_ptr(c, 0x0014_dd58, 0x0022_0b34)?; // BELibrary_GetInterface(be, 4)

        // A copy of the option interface (0x535610, 0x280 bytes) on the stack.
        c.g[V1][0] = 0x0053_0000;
        c.g[A1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x5610));
        c.g[V0][0] = c.g[A1][0] & 0x7;
        let aligned = c.g[V0][0] == 0;
        c.g[A0][0] = sx(sp(c).wrapping_add(0x20));
        c.cycles += 5;
        c.g[A2][0] = c.g[S0][0];
        c.g[V0][0] = sx((c.g[A1][0] as u32).wrapping_add(0x280));
        c.g[S0][0] = sx(sp(c).wrapping_add(0x2b0));
        c.g[S4][0] = sx(sp(c).wrapping_add(0x2d0));
        c.g[S3][0] = sx((c.g[S1][0] as u32).wrapping_add(0xb48));
        if aligned {
            oc738_copy_blocks(c, A1, A0, V0, true, [T2, V1, A3, T0], 0x0022_0bc4);
            c.cycles += 1;
        } else {
            oc738_copy_blocks(c, A1, A0, V0, false, [V1, A3, T0, T1], 0x0022_0b5c);
            c.cycles += 2;
        }
        c.g[V1][0] = Addr((c.g[GP][0] as u32).wrapping_sub(0x84c)).lw(c);

        // The trailing 8 bytes, then the "script playing" adjustment.
        c.cycles += 7;
        let src = c.g[A1][0] as u32;
        let dst = c.g[A0][0] as u32;
        c.ldl(T1, src.wrapping_add(0x7));
        c.ldr(T1, src);
        c.sdl(T1, dst.wrapping_add(0x7));
        c.sdr(T1, dst);
        c.g[V0][0] = Addr((c.g[V1][0] as u32).wrapping_add(0x504)).lw(c);
        let not_playing = c.g[V0][0] == 0;
        c.g[V0][0] = Addr(sp(c).wrapping_add(0x20)).lw(c);
        if !not_playing {
            c.cycles += 5;
            c.g[V1][0] = 0x0030_0000;
            c.g[A0][0] = 0x0020_0000;
            c.g[V0][0] &= c.g[V1][0];
            let mode2 = c.g[V0][0] == c.g[A0][0];
            c.lwc1(0, sp(c).wrapping_add(0x14));
            if !mode2 {
                c.cycles += 9;
                c.lwc1(1, sp(c).wrapping_add(0x4));
                c.g[AT][0] = 0x3f40_0000;
                c.mtc1(1, 2);
                c.g[AT][0] = 0x4270_0000;
                c.mtc1(1, 3);
                c.mul_s(0, 0, 2);
                c.sub_s(1, 1, 3);
                c.swc1(0, sp(c).wrapping_add(0x14));
                c.swc1(1, sp(c).wrapping_add(0x4));
            }
        }

        // The colour, its alpha scaled by a tent of the progress.
        c.cycles += 9;
        c.g[A0][0] = c.g[A2][0];
        c.g[A1][0] = c.g[S0][0];
        call_ptr(c, 0x001e_91a8, 0x0022_0c54)?; // HUD_GetElemColor(elem, &colour)
        c.g[AT][0] = 0x3f00_0000;
        c.mtc1(1, 0);
        c.c_le_s(20, 0);
        let rising = c.fcc();
        c.lwc1(0, sp(c).wrapping_add(0x2b0));
        if rising {
            c.cycles += 4;
            c.add_s(1, 20, 20);
            c.mul_s(0, 0, 1);
            c.swc1(0, sp(c).wrapping_add(0x2b0));
        } else {
            c.cycles += 7;
            c.g[AT][0] = 0x3f80_0000;
            c.mtc1(1, 0);
            c.lwc1(1, sp(c).wrapping_add(0x2b0));
            c.sub_s(0, 0, 20);
            c.add_s(0, 0, 0);
            c.mul_s(1, 1, 0);
            c.swc1(1, sp(c).wrapping_add(0x2b0));
        }

        // Shadow offset (2, 2), the draw state's bit group, the draw call.
        c.cycles += 40;
        c.g[AT][0] = 0x4000_0000;
        c.mtc1(1, 0);
        c.g[T1][0] = 0xffff_ffff_ffff_fc1f;
        c.g[V0][0] = Addr((c.g[S1][0] as u32).wrapping_add(0xb50)).lw(c);
        c.g[A0][0] = c.g[S3][0];
        c.swc1(0, sp(c).wrapping_add(0x2c4));
        c.g[A1][0] = c.g[S4][0];
        c.swc1(0, sp(c).wrapping_add(0x2c0));
        c.g[A2][0] = c.g[S5][0];
        c.ldl(8, sp(c).wrapping_add(0x2c7));
        c.ldr(8, sp(c).wrapping_add(0x2c0));
        let font = c.g[V0][0] as u32;
        c.sdl(8, font.wrapping_add(0x2f));
        c.sdr(8, font.wrapping_add(0x28));
        c.g[A3][0] = c.g[S0][0];
        c.g[V0][0] = Addr((c.g[GP][0] as u32).wrapping_sub(0x854)).lw(c);
        c.g[V1][0] = Addr((c.g[S2][0] as u32).wrapping_add(0xaf6)).lb(c);
        c.g[T0][0] = Addr((c.g[V0][0] as u32).wrapping_add(0xe84)).lw(c);
        c.g[V1][0] = sx((c.g[V1][0] as u32) << 5);
        c.g[V0][0] = Addr((c.g[T0][0] as u32).wrapping_add(0x8)).lw(c);
        c.g[V1][0] &= 0x3e0;
        c.g[V0][0] &= c.g[T1][0];
        c.g[V0][0] |= c.g[V1][0];
        let state = c.g[T0][0] as u32;
        c.sw(state.wrapping_add(0x8), c.g[V0][0]);
        c.ldl(8, sp(c).wrapping_add(0x7));
        c.ldr(8, sp(c));
        c.sdl(8, sp(c).wrapping_add(0x2d7));
        c.sdr(8, sp(c).wrapping_add(0x2d0));
        c.g[T1][0] = Addr((c.g[S2][0] as u32).wrapping_add(0xaf5)).lb(c);
        c.g[T0][0] = Addr((c.g[S2][0] as u32).wrapping_add(0xaf4)).lb(c);
        call_ptr(c, 0x001e_95a0, 0x0022_0d10)?; // HUD_DrawIconText
        oc738_option_icon_text_exit(c, frame);
        Ok(())
    });
}

/// `HUD_DrawTextLerpW` (0x1f25e0): draws a text between two HUD elements of the 0x24-byte
/// element table: position, scale and colour are blended with the factor in
/// `f12`, optionally scaled and offset, aligned through `HUD_AlignElemPos`, then
/// measured and drawn with `Font_MeasureTextW` / `Font_DrawTextW`.
///
/// Every register, cycle and call of the generated body is kept (labelled
/// blocks mirror its branches).
pub fn hud_draw_text_lerp_w(c: &mut Cpu) {
    guest(c, |c| {
        'b_1f26c0: {
            c.cycles += 49;
            c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x210));
            c.g[AT][0] = 0x3f800000;
            c.mtc1(1, 0);
            c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x1f0));
            c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x1e0));
            c.g[S0][0] = 0x24;
            c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x1d0));
            c.g[S1][0] = c.g[T3][0];
            c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x1c0));
            c.g[S2][0] = c.g[A1][0];
            c.sq(20, (c.g[SP][0] as u32).wrapping_add(0x1b0));
            c.sq(21, (c.g[SP][0] as u32).wrapping_add(0x1a0));
            c.g[S4][0] = c.g[A2][0];
            c.sq(22, (c.g[SP][0] as u32).wrapping_add(0x190));
            c.g[A2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x10));
            c.sq(23, (c.g[SP][0] as u32).wrapping_add(0x180));
            c.sq(30, (c.g[SP][0] as u32).wrapping_add(0x170));
            c.g[S7][0] = c.g[T0][0];
            c.swc1(20, (c.g[SP][0] as u32).wrapping_add(0x200));
            c.g[FP][0] = c.g[A3][0];
            c.sd((c.g[SP][0] as u32).wrapping_add(0x160), c.g[RA][0]);
            c.mov_s(20, 12);
            c.g[S5][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x228));
            c.g[A3][0] = 0u64;
            c.lwc1(2, (c.g[S2][0] as u32).wrapping_add(0x30));
            c.sw((c.g[SP][0] as u32).wrapping_add(0x154), c.g[T1][0]);
            c.g[S6][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x230));
            c.mov_s(12, 2);
            c.lwc1(1, (c.g[S2][0] as u32).wrapping_add(0x34));
            c.g[A1][0] = c.g[T1][0];
            c.sw((c.g[SP][0] as u32).wrapping_add(0x150), c.g[A0][0]);
            c.sw((c.g[SP][0] as u32).wrapping_add(0x158), c.g[T2][0]);
            c.mov_s(13, 1);
            c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0x4));
            c.g[A0][0] = c.g[S2][0];
            c.swc1(0, c.g[SP][0] as u32);
            c.swc1(2, (c.g[S2][0] as u32).wrapping_add(0x38));
            c.g[RA][0] = sx(0x001f267c);
            c.swc1(1, (c.g[S2][0] as u32).wrapping_add(0x3c));
            call_ptr(c, 0x003921f0, 0x001f267c)?;
            c.mult(0, 2, 30, 16);
            c.g[A1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x20));
            c.g[S3][0] = sx((c.g[S4][0] as u32).wrapping_add(c.g[V0][0] as u32));
            c.g[RA][0] = sx(0x001f2690);
            c.g[A0][0] = c.g[S3][0];
            Callee {
                addr: 0x001e91f8,
                f: ee::s04::HUD_GetElemPos,
            }
            .call(c, 0x001f2690)?;
            c.g[A0][0] = c.g[S3][0];
            c.g[RA][0] = sx(0x001f269c);
            c.g[A1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x30));
            Callee {
                addr: 0x001e9290,
                f: ee::s04::HUD_GetElemScale,
            }
            .call(c, 0x001f269c)?;
            let t = c.g[S1][0] == 0u64;
            c.lwc1(0, (c.g[SP][0] as u32).wrapping_add(0x30));
            if t {
                break 'b_1f26c0;
            } else {
                c.cycles += 7;
                c.lwc1(2, c.g[S1][0] as u32);
                c.lwc1(3, (c.g[S1][0] as u32).wrapping_add(0x4));
                c.lwc1(1, (c.g[SP][0] as u32).wrapping_add(0x34));
                c.mul_s(0, 0, 2);
                c.mul_s(1, 1, 3);
                c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0x30));
                c.swc1(1, (c.g[SP][0] as u32).wrapping_add(0x34));
                break 'b_1f26c0;
            }
        }
        'b_1f2704: {
            c.cycles += 10;
            c.mult(0, 2, 23, 16);
            c.g[A1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x40));
            c.g[S0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[S4][0] as u32));
            c.g[RA][0] = sx(0x001f26d4);
            c.g[A0][0] = c.g[S0][0];
            Callee {
                addr: 0x001e91f8,
                f: ee::s04::HUD_GetElemPos,
            }
            .call(c, 0x001f26d4)?;
            c.g[A0][0] = c.g[S0][0];
            c.g[RA][0] = sx(0x001f26e0);
            c.g[A1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x50));
            Callee {
                addr: 0x001e9290,
                f: ee::s04::HUD_GetElemScale,
            }
            .call(c, 0x001f26e0)?;
            let t = c.g[S1][0] == 0u64;
            c.lwc1(1, (c.g[SP][0] as u32).wrapping_add(0x50));
            if t {
                break 'b_1f2704;
            } else {
                c.cycles += 7;
                c.lwc1(3, (c.g[S1][0] as u32).wrapping_add(0x4));
                c.lwc1(2, c.g[S1][0] as u32);
                c.lwc1(0, (c.g[SP][0] as u32).wrapping_add(0x54));
                c.mul_s(1, 1, 2);
                c.mul_s(0, 0, 3);
                c.swc1(1, (c.g[SP][0] as u32).wrapping_add(0x50));
                c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0x54));
                break 'b_1f2704;
            }
        }
        'b_1f2758: {
            'b_1f274c: {
                c.cycles += 16;
                c.lwc1(3, (c.g[SP][0] as u32).wrapping_add(0x18));
                c.g[V0][0] = 0x7f;
                c.lwc1(2, (c.g[SP][0] as u32).wrapping_add(0x1c));
                c.lwc1(0, (c.g[SP][0] as u32).wrapping_add(0x30));
                c.lwc1(1, (c.g[SP][0] as u32).wrapping_add(0x34));
                c.lwc1(5, (c.g[SP][0] as u32).wrapping_add(0x50));
                c.mul_s(0, 3, 0);
                c.lwc1(4, (c.g[SP][0] as u32).wrapping_add(0x54));
                c.mul_s(1, 2, 1);
                c.mul_s(3, 3, 5);
                c.mul_s(2, 2, 4);
                c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0x80));
                c.swc1(1, (c.g[SP][0] as u32).wrapping_add(0x84));
                c.swc1(3, (c.g[SP][0] as u32).wrapping_add(0x90));
                let t = c.g[S5][0] != c.g[V0][0];
                c.swc1(2, (c.g[SP][0] as u32).wrapping_add(0x94));
                if t {
                    break 'b_1f274c;
                } else {
                    c.cycles += 2;
                    let t = true;
                    c.g[T1][0] = c.lb((c.g[S3][0] as u32).wrapping_add(0x20));
                    if t {
                        break 'b_1f2758;
                    } else {
                        break 'b_1f274c;
                    }
                }
            }
            c.cycles += 3;
            c.g[V0][0] = sx((c.g[S5][0] as u32) << 24);
            c.g[T1][0] = sx(((c.g[V0][0] as u32) as i32 >> 24) as u32);
            c.g[V0][0] = 0x7f;
            break 'b_1f2758;
        }
        'b_1f2778: {
            'b_1f2774: {
                c.cycles += 2;
                let t = c.g[S6][0] != c.g[V0][0];
                c.g[V0][0] = sx((c.g[S6][0] as u32) << 24);
                if t {
                    break 'b_1f2774;
                } else {
                    c.cycles += 5;
                    c.g[V0][0] = 0x24;
                    c.mult(0, 3, 30, 2);
                    c.g[V0][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[S4][0] as u32));
                    let t = true;
                    c.g[T2][0] = c.lb((c.g[V0][0] as u32).wrapping_add(0x21));
                    if t {
                        break 'b_1f2778;
                    } else {
                        break 'b_1f2774;
                    }
                }
            }
            c.cycles += 1;
            c.g[T2][0] = sx(((c.g[V0][0] as u32) as i32 >> 24) as u32);
            break 'b_1f2778;
        }
        'b_1f279c: {
            'b_1f2798: {
                c.cycles += 3;
                c.g[V0][0] = 0x7f;
                let t = c.g[S5][0] != c.g[V0][0];
                c.g[V0][0] = sx((c.g[S5][0] as u32) << 24);
                if t {
                    break 'b_1f2798;
                } else {
                    c.cycles += 5;
                    c.g[V0][0] = 0x24;
                    c.mult(0, 3, 23, 2);
                    c.g[V0][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[S4][0] as u32));
                    let t = true;
                    c.g[S1][0] = c.lb((c.g[V0][0] as u32).wrapping_add(0x20));
                    if t {
                        break 'b_1f279c;
                    } else {
                        break 'b_1f2798;
                    }
                }
            }
            c.cycles += 1;
            c.g[S1][0] = sx(((c.g[V0][0] as u32) as i32 >> 24) as u32);
            break 'b_1f279c;
        }
        'b_1f27c0: {
            'b_1f27bc: {
                c.cycles += 3;
                c.g[V0][0] = 0x7f;
                let t = c.g[S6][0] != c.g[V0][0];
                c.g[V0][0] = sx((c.g[S6][0] as u32) << 24);
                if t {
                    break 'b_1f27bc;
                } else {
                    c.cycles += 5;
                    c.g[V0][0] = 0x24;
                    c.mult(0, 3, 23, 2);
                    c.g[V0][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[S4][0] as u32));
                    let t = true;
                    c.g[S0][0] = c.lb((c.g[V0][0] as u32).wrapping_add(0x21));
                    if t {
                        break 'b_1f27c0;
                    } else {
                        break 'b_1f27bc;
                    }
                }
            }
            c.cycles += 1;
            c.g[S0][0] = sx(((c.g[V0][0] as u32) as i32 >> 24) as u32);
            break 'b_1f27c0;
        }
        'b_1f2898: {
            c.cycles += 48;
            c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x150));
            c.g[A2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x20));
            c.g[T3][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x158));
            c.g[A1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x60));
            c.g[A3][0] = sx((c.g[SP][0] as u32).wrapping_add(0x80));
            c.g[RA][0] = sx(0x001f27dc);
            c.g[T0][0] = c.g[SP][0];
            Callee {
                addr: 0x001f10f8,
                f: ee::s04::HUD_AlignElemPos,
            }
            .call(c, 0x001f27dc)?;
            c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x150));
            c.g[A2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x40));
            c.g[T3][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x158));
            c.g[T1][0] = c.g[S1][0];
            c.g[T2][0] = c.g[S0][0];
            c.g[A1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x70));
            c.g[A3][0] = sx((c.g[SP][0] as u32).wrapping_add(0x90));
            c.g[RA][0] = sx(0x001f2800);
            c.g[T0][0] = c.g[SP][0];
            Callee {
                addr: 0x001f10f8,
                f: ee::s04::HUD_AlignElemPos,
            }
            .call(c, 0x001f2800)?;
            c.lwc1(8, (c.g[SP][0] as u32).wrapping_add(0x30));
            c.lwc1(9, (c.g[SP][0] as u32).wrapping_add(0x34));
            c.lwc1(0, (c.g[SP][0] as u32).wrapping_add(0x50));
            c.lwc1(1, (c.g[SP][0] as u32).wrapping_add(0x54));
            c.lwc1(6, (c.g[SP][0] as u32).wrapping_add(0x60));
            c.sub_s(0, 0, 8);
            c.lwc1(7, (c.g[SP][0] as u32).wrapping_add(0x64));
            c.sub_s(1, 1, 9);
            c.lwc1(2, (c.g[SP][0] as u32).wrapping_add(0x70));
            c.lwc1(3, (c.g[SP][0] as u32).wrapping_add(0x74));
            c.sub_s(2, 2, 6);
            c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0xc0));
            c.sub_s(3, 3, 7);
            c.swc1(1, (c.g[SP][0] as u32).wrapping_add(0xc4));
            c.mul_s(0, 0, 20);
            c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x210));
            c.mul_s(4, 2, 20);
            c.swc1(2, (c.g[SP][0] as u32).wrapping_add(0xe0));
            c.mul_s(5, 3, 20);
            c.swc1(3, (c.g[SP][0] as u32).wrapping_add(0xe4));
            c.mul_s(1, 1, 20);
            c.add_s(3, 4, 6);
            c.swc1(4, (c.g[SP][0] as u32).wrapping_add(0xd0));
            c.add_s(2, 5, 7);
            c.swc1(5, (c.g[SP][0] as u32).wrapping_add(0xd4));
            c.add_s(0, 0, 8);
            c.add_s(1, 1, 9);
            c.swc1(3, (c.g[SP][0] as u32).wrapping_add(0xb0));
            c.swc1(2, (c.g[SP][0] as u32).wrapping_add(0xb4));
            c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0xa0));
            let t = c.g[A0][0] == 0u64;
            c.swc1(1, (c.g[SP][0] as u32).wrapping_add(0xa4));
            if t {
                break 'b_1f2898;
            } else {
                c.cycles += 6;
                c.lwc1(0, (c.g[A0][0] as u32).wrapping_add(0x4));
                c.lwc1(1, c.g[A0][0] as u32);
                c.add_s(0, 2, 0);
                c.add_s(1, 3, 1);
                c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0xb4));
                c.swc1(1, (c.g[SP][0] as u32).wrapping_add(0xb0));
                break 'b_1f2898;
            }
        }
        'b_1f28d0: {
            c.cycles += 3;
            c.g[A1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x220));
            let t = c.g[A1][0] == 0u64;
            c.lwc1(1, (c.g[SP][0] as u32).wrapping_add(0xa0));
            if t {
                break 'b_1f28d0;
            } else {
                c.cycles += 11;
                c.lwc1(2, (c.g[SP][0] as u32).wrapping_add(0x18));
                c.lwc1(0, (c.g[SP][0] as u32).wrapping_add(0x1c));
                c.lwc1(3, (c.g[SP][0] as u32).wrapping_add(0xa4));
                c.mul_s(2, 2, 1);
                c.lwc1(4, (c.g[SP][0] as u32).wrapping_add(0xb0));
                c.mul_s(0, 0, 3);
                c.lwc1(1, (c.g[SP][0] as u32).wrapping_add(0xb4));
                c.swc1(4, c.g[A1][0] as u32);
                c.swc1(1, (c.g[A1][0] as u32).wrapping_add(0x4));
                c.swc1(0, (c.g[A1][0] as u32).wrapping_add(0xc));
                c.swc1(2, (c.g[A1][0] as u32).wrapping_add(0x8));
                break 'b_1f28d0;
            }
        }
        'b_1f29d4: {
            'b_1f2998: {
                c.cycles += 3;
                c.g[A2][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x218));
                let t = c.g[A2][0] != 0u64;
                c.g[A3][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x218));
                if t {
                    break 'b_1f2998;
                } else {
                    c.cycles += 47;
                    c.g[S0][0] = 0x24;
                    c.g[A1][0] = sx((c.g[SP][0] as u32).wrapping_add(0xf0));
                    c.mult(0, 2, 30, 16);
                    c.g[RA][0] = sx(0x001f28f0);
                    c.g[A0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[S4][0] as u32));
                    Callee {
                        addr: 0x001e91d0,
                        f: ee::s04::HUD_GetElemColorRotated,
                    }
                    .call(c, 0x001f28f0)?;
                    c.mult(0, 2, 23, 16);
                    c.g[A1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x100));
                    c.g[RA][0] = sx(0x001f2900);
                    c.g[A0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[S4][0] as u32));
                    Callee {
                        addr: 0x001e91d0,
                        f: ee::s04::HUD_GetElemColorRotated,
                    }
                    .call(c, 0x001f2900)?;
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x10c), 0u64);
                    c.lqc2(3, (c.g[SP][0] as u32).wrapping_add(0x100));
                    c.lqc2(4, (c.g[SP][0] as u32).wrapping_add(0xf0));
                    c.vu0().sub(0b1111, 5, 3, Src::Vec(4));
                    c.sqc2(5, (c.g[SP][0] as u32).wrapping_add(0x140));
                    c.lq(2, (c.g[SP][0] as u32).wrapping_add(0x140));
                    c.sq(2, (c.g[SP][0] as u32).wrapping_add(0x130));
                    c.mfc1(3, 20);
                    c.lqc2(4, (c.g[SP][0] as u32).wrapping_add(0x130));
                    c.qmtc2(3, 3);
                    c.vu0().mul(0b1111, 5, 4, Src::Bc(3, X));
                    c.sqc2(5, (c.g[SP][0] as u32).wrapping_add(0x140));
                    c.lq(2, (c.g[SP][0] as u32).wrapping_add(0x140));
                    c.sq(2, (c.g[SP][0] as u32).wrapping_add(0x120));
                    c.lqc2(3, (c.g[SP][0] as u32).wrapping_add(0x120));
                    c.lqc2(4, (c.g[SP][0] as u32).wrapping_add(0xf0));
                    c.vu0().add(0b1111, 5, 3, Src::Vec(4));
                    c.sqc2(5, (c.g[SP][0] as u32).wrapping_add(0x140));
                    c.lq(2, (c.g[SP][0] as u32).wrapping_add(0x140));
                    c.sq(2, (c.g[SP][0] as u32).wrapping_add(0x110));
                    c.lwc1(0, (c.g[SP][0] as u32).wrapping_add(0x11c));
                    c.lwc1(1, (c.g[SP][0] as u32).wrapping_add(0x110));
                    c.lwc1(2, (c.g[SP][0] as u32).wrapping_add(0x114));
                    c.lwc1(3, (c.g[SP][0] as u32).wrapping_add(0x118));
                    c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0x120));
                    c.swc1(1, (c.g[SP][0] as u32).wrapping_add(0x124));
                    c.swc1(2, (c.g[SP][0] as u32).wrapping_add(0x128));
                    c.swc1(3, (c.g[SP][0] as u32).wrapping_add(0x12c));
                    c.ldl(3, (c.g[SP][0] as u32).wrapping_add(0x127));
                    c.ldr(3, (c.g[SP][0] as u32).wrapping_add(0x120));
                    c.ldl(4, (c.g[SP][0] as u32).wrapping_add(0x12f));
                    c.ldr(4, (c.g[SP][0] as u32).wrapping_add(0x128));
                    c.sdl(3, (c.g[SP][0] as u32).wrapping_add(0xd7));
                    c.sdr(3, (c.g[SP][0] as u32).wrapping_add(0xd0));
                    c.sdl(4, (c.g[SP][0] as u32).wrapping_add(0xdf));
                    c.sdr(4, (c.g[SP][0] as u32).wrapping_add(0xd8));
                    let t = true;
                    c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x854));
                    if t {
                        break 'b_1f29d4;
                    } else {
                        break 'b_1f2998;
                    }
                }
            }
            c.cycles += 15;
            c.g[AT][0] = 0x3f800000;
            c.mtc1(1, 1);
            c.ldl(2, (c.g[A3][0] as u32).wrapping_add(0x7));
            c.ldr(2, c.g[A3][0] as u32);
            c.ldl(3, (c.g[A3][0] as u32).wrapping_add(0xf));
            c.ldr(3, (c.g[A3][0] as u32).wrapping_add(0x8));
            c.sdl(2, (c.g[SP][0] as u32).wrapping_add(0xd7));
            c.sdr(2, (c.g[SP][0] as u32).wrapping_add(0xd0));
            c.sdl(3, (c.g[SP][0] as u32).wrapping_add(0xdf));
            c.sdr(3, (c.g[SP][0] as u32).wrapping_add(0xd8));
            c.sub_s(1, 1, 20);
            c.lwc1(0, (c.g[SP][0] as u32).wrapping_add(0xd0));
            c.mul_s(0, 0, 1);
            c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0xd0));
            c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x854));
            break 'b_1f29d4;
        }
        c.cycles += 51;
        c.g[A3][0] = 0xfffffffffffffc1f;
        c.g[V1][0] = c.lb((c.g[S4][0] as u32).wrapping_add(0x3ca));
        c.g[A0][0] = c.g[S2][0];
        c.g[A2][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0xe84));
        c.g[V1][0] = sx((c.g[V1][0] as u32) << 5);
        c.g[A1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x154));
        c.g[V0][0] = c.lw((c.g[A2][0] as u32).wrapping_add(0x8));
        c.g[V1][0] = c.g[V1][0] & 0x3e0;
        c.g[V0][0] = c.g[V0][0] & c.g[A3][0];
        c.g[V0][0] = c.g[V0][0] | c.g[V1][0];
        c.sw((c.g[A2][0] as u32).wrapping_add(0x8), c.g[V0][0]);
        c.ldl(6, (c.g[SP][0] as u32).wrapping_add(0xd7));
        c.ldr(6, (c.g[SP][0] as u32).wrapping_add(0xd0));
        c.ldl(7, (c.g[SP][0] as u32).wrapping_add(0xdf));
        c.ldr(7, (c.g[SP][0] as u32).wrapping_add(0xd8));
        c.sdl(6, (c.g[S2][0] as u32).wrapping_add(0x47));
        c.sdr(6, (c.g[S2][0] as u32).wrapping_add(0x40));
        c.sdl(7, (c.g[S2][0] as u32).wrapping_add(0x4f));
        c.sdr(7, (c.g[S2][0] as u32).wrapping_add(0x48));
        c.lwc1(2, (c.g[SP][0] as u32).wrapping_add(0xa0));
        c.lwc1(3, (c.g[SP][0] as u32).wrapping_add(0xa4));
        c.lwc1(1, (c.g[S2][0] as u32).wrapping_add(0x30));
        c.lwc1(0, (c.g[S2][0] as u32).wrapping_add(0x34));
        c.mul_s(1, 1, 2);
        c.lwc1(12, (c.g[SP][0] as u32).wrapping_add(0xb0));
        c.mul_s(0, 0, 3);
        c.lwc1(13, (c.g[SP][0] as u32).wrapping_add(0xb4));
        c.swc1(1, (c.g[S2][0] as u32).wrapping_add(0x38));
        c.g[RA][0] = sx(0x001f2a4c);
        c.swc1(0, (c.g[S2][0] as u32).wrapping_add(0x3c));
        call_ptr(c, 0x00391e30, 0x001f2a4c)?;
        c.lwc1(3, c.g[SP][0] as u32);
        c.lwc1(2, (c.g[SP][0] as u32).wrapping_add(0x4));
        c.lwc1(1, (c.g[S2][0] as u32).wrapping_add(0x30));
        c.lwc1(0, (c.g[S2][0] as u32).wrapping_add(0x34));
        c.mul_s(1, 1, 3);
        c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x1f0));
        c.mul_s(0, 0, 2);
        c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x1e0));
        c.lq(19, (c.g[SP][0] as u32).wrapping_add(0x1c0));
        c.swc1(1, (c.g[S2][0] as u32).wrapping_add(0x38));
        c.swc1(0, (c.g[S2][0] as u32).wrapping_add(0x3c));
        c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x1d0));
        c.lq(20, (c.g[SP][0] as u32).wrapping_add(0x1b0));
        c.lq(21, (c.g[SP][0] as u32).wrapping_add(0x1a0));
        c.lq(22, (c.g[SP][0] as u32).wrapping_add(0x190));
        c.lq(23, (c.g[SP][0] as u32).wrapping_add(0x180));
        c.lq(30, (c.g[SP][0] as u32).wrapping_add(0x170));
        c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x160));
        c.lwc1(20, (c.g[SP][0] as u32).wrapping_add(0x200));
        let t = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x210));
        c.pc = t;
        return Ok(());
    });
}

/// `HUD_DrawWrappedTextW` (0x1f2db0, `cOVStateHUD1P_renderMultiText1` in the fork): draws a
/// string wrapped at the element's width: the string is cut into lines with
/// `Font_FindLineBreakW`, the block is aligned by the element's flags (optionally
/// mirrored), each line is measured and drawn, and the covered rectangle is
/// returned through the optional rect pointer.
///
/// Every register, cycle and call of the generated body is kept (labelled
/// blocks mirror its branches).
pub fn hud_draw_wrapped_text_w(c: &mut Cpu) {
    guest(c, |c| {
        'b_1f2ea8: {
            c.cycles += 50;
            c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x330));
            c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x2c0));
            c.sq(20, (c.g[SP][0] as u32).wrapping_add(0x2b0));
            c.g[S3][0] = c.g[A1][0];
            c.sq(21, (c.g[SP][0] as u32).wrapping_add(0x2a0));
            c.g[S4][0] = c.g[A0][0];
            c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x2e0));
            c.g[S5][0] = c.g[A2][0];
            c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x2d0));
            c.g[S1][0] = c.g[T0][0];
            c.sq(23, (c.g[SP][0] as u32).wrapping_add(0x280));
            c.g[A1][0] = c.g[SP][0];
            c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x2f0));
            c.g[S7][0] = c.g[A3][0];
            c.sq(22, (c.g[SP][0] as u32).wrapping_add(0x290));
            c.g[S2][0] = c.g[T2][0];
            c.sq(30, (c.g[SP][0] as u32).wrapping_add(0x270));
            c.g[A2][0] = 0u64;
            c.sd((c.g[SP][0] as u32).wrapping_add(0x260), c.g[RA][0]);
            c.g[A0][0] = sx((c.g[S5][0] as u32).wrapping_add(0x414));
            c.swc1(25, (c.g[SP][0] as u32).wrapping_add(0x328));
            c.g[S6][0] = 0u64;
            c.swc1(24, (c.g[SP][0] as u32).wrapping_add(0x320));
            c.swc1(23, (c.g[SP][0] as u32).wrapping_add(0x318));
            c.swc1(22, (c.g[SP][0] as u32).wrapping_add(0x310));
            c.swc1(21, (c.g[SP][0] as u32).wrapping_add(0x308));
            c.swc1(20, (c.g[SP][0] as u32).wrapping_add(0x300));
            c.g[RA][0] = sx(0x001f2e24);
            c.sw((c.g[SP][0] as u32).wrapping_add(0x250), c.g[T1][0]);
            Callee {
                addr: 0x001e9220,
                f: ee::s04::HUD_GetElemSize,
            }
            .call(c, 0x001f2e24)?;
            c.g[S0][0] = 0x24;
            c.g[A1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x10));
            c.mult(0, 2, 23, 16);
            c.g[S0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[S5][0] as u32));
            c.g[RA][0] = sx(0x001f2e3c);
            c.g[A0][0] = c.g[S0][0];
            Callee {
                addr: 0x001e91f8,
                f: ee::s04::HUD_GetElemPos,
            }
            .call(c, 0x001f2e3c)?;
            c.g[A1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x20));
            c.g[RA][0] = sx(0x001f2e48);
            c.g[A0][0] = c.g[S0][0];
            Callee {
                addr: 0x001e9290,
                f: ee::s04::HUD_GetElemScale,
            }
            .call(c, 0x001f2e48)?;
            c.g[V0][0] = c.lw((c.g[S4][0] as u32).wrapping_add(0x428));
            c.g[FP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x230));
            c.lwc1(1, (c.g[SP][0] as u32).wrapping_add(0x20));
            c.g[A1][0] = c.g[S1][0];
            c.lwc1(0, (c.g[V0][0] as u32).wrapping_add(0x30));
            c.lwc1(2, (c.g[V0][0] as u32).wrapping_add(0x34));
            c.mul_s(0, 0, 1);
            c.swc1(0, (c.g[V0][0] as u32).wrapping_add(0x38));
            c.lwc1(1, (c.g[SP][0] as u32).wrapping_add(0x24));
            c.mul_s(2, 2, 1);
            let t = c.g[A1][0] == 0u64;
            c.swc1(2, (c.g[V0][0] as u32).wrapping_add(0x3c));
            if t {
                break 'b_1f2ea8;
            } else {
                c.cycles += 2;
                c.g[S0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x30));
                c.g[A0][0] = c.lw((c.g[S4][0] as u32).wrapping_add(0x428));
                'l_1f2e80: loop {
                    c.cycles += 10;
                    c.g[A2][0] = c.g[S0][0];
                    c.lwc1(13, c.g[SP][0] as u32);
                    c.g[A3][0] = 0x32;
                    c.lwc1(12, (c.g[A0][0] as u32).wrapping_add(0x38));
                    c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x64));
                    c.g[RA][0] = sx(0x001f2e9c);
                    c.g[S6][0] = sx((c.g[S6][0] as u32).wrapping_add(0x1));
                    call_ptr(c, 0x00392680, 0x001f2e9c)?;
                    c.g[A1][0] = c.g[V0][0];
                    if c.g[A1][0] != 0u64 {
                        c.g[A0][0] = c.lw((c.g[S4][0] as u32).wrapping_add(0x428));
                        if event_due(c) {
                            deliver_event_here(c, 0x001f2e80);
                        }
                        continue 'l_1f2e80;
                    } else {
                        break 'b_1f2ea8;
                    }
                }
            }
        }
        'b_1f2f54: {
            'b_1f2f4c: {
                c.cycles += 36;
                c.g[S0][0] = 0x24;
                c.g[A1][0] = c.g[FP][0];
                c.mult(0, 2, 23, 16);
                c.g[S0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[S5][0] as u32));
                c.g[RA][0] = sx(0x001f2ec0);
                c.g[A0][0] = c.g[S0][0];
                Callee {
                    addr: 0x001e91a8,
                    f: ee::s04::HUD_GetElemColor,
                }
                .call(c, 0x001f2ec0)?;
                c.ldl(3, (c.g[SP][0] as u32).wrapping_add(0x237));
                c.ldr(3, (c.g[SP][0] as u32).wrapping_add(0x230));
                c.ldl(4, (c.g[SP][0] as u32).wrapping_add(0x23f));
                c.ldr(4, (c.g[SP][0] as u32).wrapping_add(0x238));
                c.sdl(3, (c.g[S3][0] as u32).wrapping_add(0x47));
                c.sdr(3, (c.g[S3][0] as u32).wrapping_add(0x40));
                c.sdl(4, (c.g[S3][0] as u32).wrapping_add(0x4f));
                c.sdr(4, (c.g[S3][0] as u32).wrapping_add(0x48));
                c.mtc1(22, 3);
                c.cvt_s_w(3, 3);
                c.g[A1][0] = 0xfffffffffffffc1f;
                c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x854));
                c.g[V1][0] = c.lb((c.g[S0][0] as u32).wrapping_add(0x22));
                c.g[A0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0xe84));
                c.g[V1][0] = sx((c.g[V1][0] as u32) << 5);
                c.g[V0][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x8));
                c.g[V1][0] = c.g[V1][0] & 0x3e0;
                c.g[V0][0] = c.g[V0][0] & c.g[A1][0];
                c.g[V0][0] = c.g[V0][0] | c.g[V1][0];
                c.sw((c.g[A0][0] as u32).wrapping_add(0x8), c.g[V0][0]);
                c.lwc1(0, (c.g[S3][0] as u32).wrapping_add(0x14));
                c.cvt_s_w(0, 0);
                c.lwc1(1, (c.g[S3][0] as u32).wrapping_add(0x34));
                c.lwc1(2, (c.g[SP][0] as u32).wrapping_add(0x24));
                c.g[V0][0] = c.lb((c.g[S0][0] as u32).wrapping_add(0x21));
                c.mul_s(0, 0, 1);
                c.lwc1(13, (c.g[SP][0] as u32).wrapping_add(0x14));
                c.mul_s(23, 0, 2);
                let t = c.g[V0][0] != 0u64;
                c.mul_s(1, 23, 3);
                if t {
                    break 'b_1f2f4c;
                } else {
                    c.cycles += 5;
                    c.g[AT][0] = 0x3f000000;
                    c.mtc1(1, 0);
                    c.mul_s(0, 1, 0);
                    let t = true;
                    c.sub_s(13, 13, 0);
                    if t {
                        break 'b_1f2f54;
                    } else {
                        break 'b_1f2f4c;
                    }
                }
            }
            c.cycles += 2;
            if (c.g[V0][0] as i64) > 0 {
                c.sub_s(13, 13, 1);
                break 'b_1f2f54;
            } else {
                break 'b_1f2f54;
            }
        }
        'b_1f2f74: {
            c.cycles += 2;
            let t = c.g[S2][0] == 0u64;
            c.mov_s(22, 13);
            if t {
                break 'b_1f2f74;
            } else {
                c.cycles += 6;
                c.g[AT][0] = 0x47800000;
                c.mtc1(1, 0);
                c.swc1(1, (c.g[S2][0] as u32).wrapping_add(0xc));
                c.swc1(0, c.g[S2][0] as u32);
                c.swc1(22, (c.g[S2][0] as u32).wrapping_add(0x4));
                c.sw((c.g[S2][0] as u32).wrapping_add(0x8), 0u64);
                break 'b_1f2f74;
            }
        }
        'b_1f3054: {
            c.cycles += 2;
            let t = (c.g[S6][0] as i64) <= 0;
            c.g[S1][0] = 0u64;
            if t {
                break 'b_1f3054;
            } else {
                c.cycles += 11;
                c.g[V0][0] = 0x24;
                c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x250));
                c.mult(0, 3, 23, 2);
                c.g[AT][0] = 0x44200000;
                c.mtc1(1, 25);
                c.g[AT][0] = 0x3f000000;
                c.mtc1(1, 24);
                c.g[S4][0] = c.g[A0][0] & 0x2;
                c.g[S0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x30));
                c.g[S7][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[S5][0] as u32));
                c.g[S5][0] = c.g[A0][0] & 0x1;
                'l_1f2fa8: loop {
                    'b_1f2fe0: {
                        c.cycles += 11;
                        c.lwc1(12, (c.g[S3][0] as u32).wrapping_add(0x38));
                        c.g[A0][0] = c.g[S3][0];
                        c.lwc1(13, (c.g[S3][0] as u32).wrapping_add(0x3c));
                        c.g[A1][0] = c.g[S0][0];
                        c.g[A2][0] = 0u64;
                        c.g[RA][0] = sx(0x001f2fc4);
                        c.g[A3][0] = 0u64;
                        call_ptr(c, 0x003921f0, 0x001f2fc4)?;
                        c.mov_s(21, 0);
                        c.lwc1(20, (c.g[SP][0] as u32).wrapping_add(0x10));
                        let t = c.g[S5][0] == 0u64;
                        c.g[V1][0] = c.lb((c.g[S7][0] as u32).wrapping_add(0x20));
                        if t {
                            break 'b_1f2fe0;
                        } else {
                            c.cycles += 3;
                            c.sub_s(20, 25, 20);
                            c.g[V0][0] = sx(0u32.wrapping_sub(c.g[V1][0] as u32));
                            if c.g[S4][0] == 0 {
                                c.g[V1][0] = c.g[V0][0];
                            }
                            break 'b_1f2fe0;
                        }
                    }
                    'b_1f2ffc: {
                        'b_1f2ff4: {
                            c.cycles += 2;
                            let t = c.g[V1][0] != 0u64;

                            if t {
                                break 'b_1f2ff4;
                            } else {
                                c.cycles += 3;
                                c.mul_s(0, 21, 24);
                                let t = true;
                                c.sub_s(20, 20, 0);
                                if t {
                                    break 'b_1f2ffc;
                                } else {
                                    break 'b_1f2ff4;
                                }
                            }
                        }
                        c.cycles += 2;
                        if (c.g[V1][0] as i64) > 0 {
                            c.sub_s(20, 20, 21);
                            break 'b_1f2ffc;
                        } else {
                            break 'b_1f2ffc;
                        }
                    }
                    'b_1f3044: {
                        c.cycles += 7;
                        c.g[A0][0] = c.g[S3][0];
                        c.mov_s(12, 20);
                        c.mov_s(13, 22);
                        c.g[RA][0] = sx(0x001f3010);
                        c.g[A1][0] = c.g[S0][0];
                        call_ptr(c, 0x00391e30, 0x001f3010)?;
                        if c.g[S2][0] == 0u64 {
                            c.g[S1][0] = sx((c.g[S1][0] as u32).wrapping_add(0x1));
                            break 'b_1f3044;
                        } else {
                            'b_1f302c: {
                                c.cycles += 5;
                                c.lwc1(0, c.g[S2][0] as u32);
                                c.c_lt_s(20, 0);
                                if c.fcc() {
                                    c.swc1(20, c.g[S2][0] as u32);
                                    break 'b_1f302c;
                                } else {
                                    break 'b_1f302c;
                                }
                            }
                            'b_1f3040: {
                                c.cycles += 5;
                                c.lwc1(0, (c.g[S2][0] as u32).wrapping_add(0x8));
                                c.c_lt_s(0, 21);
                                if c.fcc() {
                                    c.swc1(21, (c.g[S2][0] as u32).wrapping_add(0x8));
                                    break 'b_1f3040;
                                } else {
                                    break 'b_1f3040;
                                }
                            }
                            c.cycles += 1;
                            c.g[S1][0] = sx((c.g[S1][0] as u32).wrapping_add(0x1));
                            break 'b_1f3044;
                        }
                    }
                    c.cycles += 4;
                    c.add_s(22, 22, 23);
                    c.g[V0][0] = ((c.g[S1][0] as i64) < (c.g[S6][0] as i64)) as u64;
                    let t = c.g[V0][0] != 0u64;
                    c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x64));
                    if t {
                        if event_due(c) {
                            deliver_event_here(c, 0x001f2fa8);
                        }
                        continue 'l_1f2fa8;
                    } else {
                        break 'b_1f3054;
                    }
                }
            }
        }
        c.cycles += 26;
        c.g[AT][0] = 0x3f800000;
        c.mtc1(1, 0);
        c.lwc1(2, (c.g[S3][0] as u32).wrapping_add(0x30));
        c.lwc1(1, (c.g[S3][0] as u32).wrapping_add(0x34));
        c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0x244));
        c.swc1(1, (c.g[S3][0] as u32).wrapping_add(0x3c));
        c.swc1(2, (c.g[S3][0] as u32).wrapping_add(0x38));
        c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x2f0));
        c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x2e0));
        c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x2d0));
        c.lq(19, (c.g[SP][0] as u32).wrapping_add(0x2c0));
        c.lq(20, (c.g[SP][0] as u32).wrapping_add(0x2b0));
        c.lq(21, (c.g[SP][0] as u32).wrapping_add(0x2a0));
        c.lq(22, (c.g[SP][0] as u32).wrapping_add(0x290));
        c.lq(23, (c.g[SP][0] as u32).wrapping_add(0x280));
        c.lq(30, (c.g[SP][0] as u32).wrapping_add(0x270));
        c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x260));
        c.lwc1(25, (c.g[SP][0] as u32).wrapping_add(0x328));
        c.lwc1(24, (c.g[SP][0] as u32).wrapping_add(0x320));
        c.lwc1(23, (c.g[SP][0] as u32).wrapping_add(0x318));
        c.lwc1(22, (c.g[SP][0] as u32).wrapping_add(0x310));
        c.lwc1(21, (c.g[SP][0] as u32).wrapping_add(0x308));
        c.lwc1(20, (c.g[SP][0] as u32).wrapping_add(0x300));
        c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0x240));
        let t = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x330));
        c.pc = t;
        return Ok(());
    });
}

/// HUD element table entry size (`elems + index * 0x24`).
pub(crate) const RACE_TIME_ELEM_SIZE: u32 = 0x24;

/// Element index of the race-time panel (`flag == 0`) and of the small variant.
pub(crate) const RACE_TIME_ELEM: u32 = 0x42;

pub(crate) const RACE_TIME_ELEM_SMALL: u32 = 0x1b;

/// `self` fields: the two textures and the time font.
pub(crate) const RACE_TIME_TEX: u32 = 0x4b4;

pub(crate) const RACE_TIME_TEX_SMALL: u32 = 0x49c;

pub(crate) const RACE_TIME_FONT: u32 = 0x42c;

/// Mode byte (0 or 5: clock time, otherwise a points count), the per-rider
/// value table and the two `sprintf` formats.
#[cfg(test)]
pub(crate) const RACE_TIME_MODE: u32 = 0x0053_5c10;

#[cfg(test)]
pub(crate) const RACE_TIME_VALUES: u32 = 0x0053_6640;

#[cfg(test)]
pub(crate) const RACE_TIME_FMT_CLOCK: u32 = 0x0046_ed68;

#[cfg(test)]
pub(crate) const RACE_TIME_FMT_COUNT: u32 = 0x004a_2138;

/// Text colour (16 bytes) copied into the font.
#[cfg(test)]
pub(crate) const RACE_TIME_COLOUR: u32 = 0x004c_8808;

/// `void cOVStateHUD1P::DrawRaceTime(self, elems, rider, x, flag)`
/// (0x0021f660): draws the race-time sprite panel (`HUD_DrawSprite`, element
/// 0x42, or the small element 0x1b when `flag != 0`); with `flag == 0` it also
/// prints the rider's time (`h:mm:ss`, or a points count in other modes) in
/// the HUD font, centred on the panel with the shared colour.
/// Args: a0 `self`, a1 element table, a2 rider (index at +0), a3 `x`, t0 `flag`.
pub fn c_ov_state_hud1p_draw_race_time(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 25;
        let frame = Frame::open(c, 0x150);
        let sp0 = sp(c);
        let gp = c.g[GP][0] as u32;
        c.g[V0][0] = Addr(gp.wrapping_sub(0x848)).lw(c); // world
        frame.save(c, S3, 0x110);
        frame.save(c, S4, 0x100);
        c.g[S3][0] = c.g[A3][0]; // x
        frame.save(c, S6, 0xe0);
        c.g[S4][0] = c.g[A0][0]; // self
        frame.save(c, FP, 0xc0);
        c.g[S6][0] = c.g[T0][0]; // flag
        frame.save(c, S0, 0x140);
        c.g[FP][0] = c.g[A2][0]; // rider
        frame.save(c, S1, 0x130);
        frame.save(c, S2, 0x120);
        frame.save(c, S5, 0xf0);
        frame.save(c, S7, 0xd0);
        frame.save_ra(c, 0xb0);
        c.g[A0][0] = Addr((c.g[V0][0] as u32).wrapping_add(0x84)).lw(c);
        c.g[V1][0] = Addr(c.g[FP][0] as u32).lw(c);
        c.g[V0][0] = Addr((c.g[A0][0] as u32).wrapping_add(0xc)).lw(c);
        c.g[V1][0] = sx((c.g[V1][0] as u32) << 2);
        c.g[A0][0] = RACE_TIME_ELEM as u64;
        c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[V1][0] as u32));
        c.g[S5][0] = Addr((c.g[S4][0] as u32).wrapping_add(RACE_TIME_TEX)).lw(c);
        let small = c.g[S6][0] != 0;
        c.g[S7][0] = Addr((c.g[V0][0] as u32).wrapping_add(0x28)).lw(c); // rider object
        if small {
            c.cycles += 2;
            c.g[S5][0] = Addr((c.g[S4][0] as u32).wrapping_add(RACE_TIME_TEX_SMALL)).lw(c);
            c.g[A0][0] = RACE_TIME_ELEM_SMALL as u64;
        }

        // The sprite: position / size / scale of the element, aligned, drawn.
        c.cycles += 60;
        c.g[S0][0] = RACE_TIME_ELEM_SIZE as u64;
        c.g[AT][0] = 0x3f80_0000;
        c.mtc1(AT, 0);
        c.mult(0, V0, A0, S0);
        c.g[S2][0] = sx(sp0.wrapping_add(0x20)); // &a
        c.swc1(0, sp0.wrapping_add(0x4)); // scale = (1, 1)
        c.swc1(0, sp0);
        c.g[S0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[A1][0] as u32)); // element
        c.g[A1][0] = c.g[S2][0];
        c.g[A0][0] = c.g[S0][0];
        call_ptr(c, 0x001e_91f8, 0x0021_f6f8)?; // HUD_GetElemPos(e, &a)
        c.g[S1][0] = sx(sp0.wrapping_add(0x30)); // &size
        c.g[A2][0] = c.g[S5][0];
        c.g[A0][0] = c.g[S0][0];
        c.g[A1][0] = c.g[S1][0];
        call_ptr(c, 0x001e_9220, 0x0021_f70c)?; // HUD_GetElemSize(e, &size, tex)
        c.g[A1][0] = sx(sp0.wrapping_add(0x40)); // &sc
        c.g[A0][0] = c.g[S0][0];
        call_ptr(c, 0x001e_9290, 0x0021_f718)?; // HUD_GetElemScale(e, &sc)
        c.lwc1(0, sp0.wrapping_add(0x30));
        c.g[T3][0] = c.g[S3][0]; // x
        c.lwc1(1, sp0.wrapping_add(0x34));
        c.g[S3][0] = sx(sp0.wrapping_add(0x10)); // &p
        c.lwc1(2, sp0.wrapping_add(0x40));
        c.g[A2][0] = c.g[S2][0];
        c.lwc1(3, sp0.wrapping_add(0x44));
        c.g[T0][0] = c.g[SP][0];
        c.mul_s(0, 0, 2); // size *= sc
        c.g[A3][0] = c.g[S1][0];
        c.mul_s(1, 1, 3);
        c.g[A0][0] = c.g[S4][0];
        c.g[A1][0] = c.g[S3][0];
        c.swc1(0, sp0.wrapping_add(0x30));
        c.swc1(1, sp0.wrapping_add(0x34));
        c.g[T2][0] = Addr((c.g[S0][0] as u32).wrapping_add(0x21)).lb(c);
        c.g[T1][0] = Addr((c.g[S0][0] as u32).wrapping_add(0x20)).lb(c);
        call_ptr(c, 0x001f_10f8, 0x0021_f760)?; // HUD_AlignElemPos(self, &p, &a, &size, &scale, ax, ay, x)
        c.g[S2][0] = sx(sp0.wrapping_add(0x50)); // &colour
        c.g[A0][0] = c.g[S0][0];
        c.g[A1][0] = c.g[S2][0];
        call_ptr(c, 0x001e_91a8, 0x0021_f770)?; // HUD_GetElemColor(e, &colour)
        c.g[V0][0] = Addr(gp.wrapping_sub(0x854)).lw(c); // renderer
        c.g[T0][0] = !0x3e0u64; // clears the layer bits
        c.g[V1][0] = Addr((c.g[S0][0] as u32).wrapping_add(0x22)).lb(c);
        c.g[A1][0] = c.g[S5][0];
        c.g[T2][0] = Addr((c.g[V0][0] as u32).wrapping_add(0xe84)).lw(c); // draw state
        c.g[A2][0] = c.g[S3][0];
        c.g[V1][0] = sx((c.g[V1][0] as u32) << 5);
        c.g[A3][0] = c.g[S1][0];
        c.g[V0][0] = Addr((c.g[T2][0] as u32).wrapping_add(0x8)).lw(c);
        c.g[V1][0] &= 0x3e0;
        c.g[T1][0] = c.g[S2][0];
        c.g[A0][0] = c.g[S4][0];
        c.g[V0][0] &= c.g[T0][0];
        c.g[V0][0] |= c.g[V1][0];
        c.g[T0][0] = c.g[SP][0];
        let state = (c.g[T2][0] as u32).wrapping_add(0x8);
        let word = c.g[V0][0];
        Addr(state).sw(c, word); // state flags with the element's layer
        call_ptr(c, 0x001f_1190, 0x0021_f7b4)?; // HUD_DrawSprite(self, tex, &p, &size, &scale, &colour)
        let small = c.g[S6][0] != 0;
        frame.restore(c, S0, 0x140);
        if !small {
            c.cycles += 19;
            call_ptr(c, 0x0014_dc80, 0x0021_f7c4)?; // cBE_getBE()
            c.g[A0][0] = c.g[V0][0];
            c.g[A1][0] = 0;
            call_ptr(c, 0x0014_dd58, 0x0021_f7d0)?; // BELibrary_GetInterface(be, 0)
            c.g[A1][0] = Addr((c.g[S7][0] as u32).wrapping_add(0x6c0)).lw(c);
            c.g[V0][0] = 0x0053_0000;
            c.g[S0][0] = Addr((c.g[V0][0] as u32).wrapping_add(0x5c10)).lb(c); // mode
            c.g[V1][0] = sx((c.g[S7][0] as u32).wrapping_add(0x6c0)); // being
            c.g[A0][0] = Addr((c.g[A1][0] as u32).wrapping_add(0x38)).lh(c);
            c.g[V0][0] = Addr((c.g[A1][0] as u32).wrapping_add(0x3c)).lw(c);
            let method = c.g[V0][0] as u32;
            c.g[A0][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[A0][0] as u32));
            call_ptr(c, method, 0x0021_f7f0)?; // being->getAIIndex()
            c.g[V1][0] = 0x0053_0000;
            c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
            c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x6640));
            c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[V1][0] as u32));
            let mode_zero = c.g[S0][0] == 0;
            c.g[V1][0] = Addr(c.g[V0][0] as u32).lw(c); // value
            let clock = if mode_zero {
                true
            } else {
                c.cycles += 3;
                c.g[V0][0] = 0x5;
                if c.g[S0][0] != c.g[V0][0] {
                    c.g[A2][0] = Addr((c.g[FP][0] as u32).wrapping_add(0x7c)).lw(c);
                    false
                } else {
                    true
                }
            };
            if clock {
                // value / 60 ticks to seconds -> h:mm:ss
                c.cycles += 7;
                c.mtc1(V1, 0);
                c.cvt_s_w(0, 0);
                c.lwc1(1, gp.wrapping_sub(0x5344));
                c.g[V1][0] = 0xe10;
                c.g[V0][0] = 0xe10;
                c.cycles += 18;
                c.g[A3][0] = 0x3c;
                c.mul_s(0, 0, 1);
                c.g[V0][0] = 0x3c;
                c.g[S0][0] = sx(sp0.wrapping_add(0x60)); // buf
                c.cvt_w_s(1, 0);
                c.mfc1(A2, 1);
                c.g[A1][0] = 0x0047_0000;
                c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x1298));
                c.div(0, A2, V1); // t / 3600
                c.g[A2][0] = c.lo[0];
                c.g[V0][0] = c.hi[0];
                c.div(0, V0, A3); // rem / 60
                c.g[A3][0] = c.lo[0];
                c.g[T0][0] = c.hi[0];
                c.g[A0][0] = c.g[S0][0];
                call_ptr(c, 0x0041_7828, 0x0021_f870)?; // sprintf(buf, fmt, h, m, s)
                c.g[A1][0] = c.g[S0][0];
            } else {
                // value + rider->points
                c.cycles += 7;
                c.g[S0][0] = sx(sp0.wrapping_add(0x60));
                c.g[A1][0] = 0x004a_0000;
                c.g[A0][0] = c.g[S0][0];
                c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x2138));
                c.g[A2][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[A2][0] as u32));
                call_ptr(c, 0x0041_7828, 0x0021_f890)?; // sprintf(buf, fmt, n)
                c.g[A1][0] = c.g[S0][0];
            }

            // Centre the text on the panel (p += (size.x * 0.5, size.y)), shared
            // colour, draw, then restore the font scale.
            c.cycles += 59;
            c.lwc1(0, sp0.wrapping_add(0x30));
            c.g[V1][0] = 0x004d_0000;
            c.g[AT][0] = 0x3f00_0000;
            c.mtc1(AT, 1);
            c.lwc1(2, sp0.wrapping_add(0x10));
            c.mul_s(0, 0, 1);
            c.lwc1(3, sp0.wrapping_add(0x14));
            c.lwc1(4, sp0.wrapping_add(0x40));
            c.lwc1(1, sp0.wrapping_add(0x44));
            c.lwc1(5, sp0.wrapping_add(0x34));
            c.add_s(2, 2, 0);
            c.lwc1(6, gp.wrapping_sub(0x5340));
            c.add_s(3, 3, 5);
            c.g[V0][0] = Addr((c.g[S4][0] as u32).wrapping_add(RACE_TIME_FONT)).lw(c);
            c.mul_s(1, 1, 6);
            c.swc1(2, sp0.wrapping_add(0x10));
            c.mul_s(4, 4, 6);
            c.swc1(3, sp0.wrapping_add(0x14));
            c.swc1(1, sp0.wrapping_add(0x44));
            c.swc1(4, sp0.wrapping_add(0x40));
            let font = c.g[V0][0] as u32;
            c.lwc1(0, font.wrapping_add(0x30));
            c.lwc1(2, font.wrapping_add(0x34));
            c.mul_s(0, 0, 4);
            c.swc1(0, font.wrapping_add(0x38));
            c.lwc1(1, sp0.wrapping_add(0x44));
            c.mul_s(2, 2, 1);
            c.swc1(2, font.wrapping_add(0x3c));
            c.g[A3][0] = sx((c.g[V1][0] as u32).wrapping_sub(0x77f8));
            let src = c.g[A3][0] as u32;
            c.ldl(2, src.wrapping_add(0x7));
            c.ldr(2, src);
            c.ldl(4, src.wrapping_add(0xf));
            c.ldr(4, src.wrapping_add(0x8));
            c.sdl(2, sp0.wrapping_add(0xa7));
            c.sdr(2, sp0.wrapping_add(0xa0));
            c.sdl(4, sp0.wrapping_add(0xaf));
            c.sdr(4, sp0.wrapping_add(0xa8));
            c.g[V0][0] = Addr((c.g[S4][0] as u32).wrapping_add(RACE_TIME_FONT)).lw(c);
            c.ldl(3, sp0.wrapping_add(0xa7));
            c.ldr(3, sp0.wrapping_add(0xa0));
            c.ldl(4, sp0.wrapping_add(0xaf));
            c.ldr(4, sp0.wrapping_add(0xa8));
            let font = c.g[V0][0] as u32;
            c.sdl(3, font.wrapping_add(0x47));
            c.sdr(3, font.wrapping_add(0x40));
            c.sdl(4, font.wrapping_add(0x4f));
            c.sdr(4, font.wrapping_add(0x48));
            c.g[A0][0] = Addr((c.g[S4][0] as u32).wrapping_add(RACE_TIME_FONT)).lw(c);
            c.lwc1(12, sp0.wrapping_add(0x10));
            c.lwc1(13, sp0.wrapping_add(0x14));
            call_ptr(c, 0x0039_2908, 0x0021_f958)?; // Font_DrawTextCentered(font, x, y, buf)
            c.g[V0][0] = Addr((c.g[S4][0] as u32).wrapping_add(RACE_TIME_FONT)).lw(c);
            c.lwc1(1, sp0);
            let font = c.g[V0][0] as u32;
            c.lwc1(0, font.wrapping_add(0x30));
            c.lwc1(2, font.wrapping_add(0x34));
            c.mul_s(0, 0, 1);
            c.swc1(0, font.wrapping_add(0x38));
            c.lwc1(1, sp0.wrapping_add(0x4));
            c.mul_s(2, 2, 1);
            c.swc1(2, font.wrapping_add(0x3c));
            frame.restore(c, S0, 0x140);
        }
        c.cycles += 11;
        frame.restore(c, S1, 0x130);
        frame.restore(c, S2, 0x120);
        frame.restore(c, S3, 0x110);
        frame.restore(c, S4, 0x100);
        frame.restore(c, S5, 0xf0);
        frame.restore(c, S6, 0xe0);
        frame.restore(c, S7, 0xd0);
        frame.restore(c, FP, 0xc0);
        frame.restore_ra(c, 0xb0);
        frame.close(c);
        Ok(())
    })
}

/// `cOVStateHUD1P_DrawCollectedCount(self, obj, rider, x, animFrame)`
/// (0x21f9b0): when the current section is active, draw the "collected / total"
/// HUD element: the icon bitmap, pulsing (sin-table scale) while `animFrame`
/// (f12) is below 0.44, then the `%d/%d` text through `sprintf` and
/// `cFont_text` (0x391cb0) with the font scale restored afterwards.
pub fn c_ov_state_hud1p_draw_collected_count(c: &mut Cpu) {
    guest(c, |c| {
        'b_21fcf8: {
            c.cycles += 28;
            c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x160));
            c.g[V1][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
            c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x110));
            c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x100));
            c.g[S2][0] = c.g[A3][0];
            c.sq(21, (c.g[SP][0] as u32).wrapping_add(0xe0));
            c.g[S3][0] = c.g[A0][0];
            c.sq(30, (c.g[SP][0] as u32).wrapping_add(0xb0));
            c.g[S5][0] = c.g[A1][0];
            c.swc1(22, (c.g[SP][0] as u32).wrapping_add(0x150));
            c.g[FP][0] = c.g[A2][0];
            c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x130));
            c.mov_s(22, 12);
            c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x120));
            c.sq(20, (c.g[SP][0] as u32).wrapping_add(0xf0));
            c.sq(22, (c.g[SP][0] as u32).wrapping_add(0xd0));
            c.sq(23, (c.g[SP][0] as u32).wrapping_add(0xc0));
            c.sd((c.g[SP][0] as u32).wrapping_add(0xa0), c.g[RA][0]);
            c.swc1(23, (c.g[SP][0] as u32).wrapping_add(0x158));
            c.swc1(21, (c.g[SP][0] as u32).wrapping_add(0x148));
            c.swc1(20, (c.g[SP][0] as u32).wrapping_add(0x140));
            c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x84));
            c.g[A0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x78));
            c.g[S6][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x1bc));
            c.g[A1][0] = c.g[S6][0];
            Callee {
                addr: 0x0022d390,
                f: ee::s05::f_0022d390,
            }
            .call(c, 0x0021fa18)?;
            let t = c.g[V0][0] == 0u64;
            c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x130));
            if t {
                break 'b_21fcf8;
            } else {
                'b_21faa8: {
                    c.cycles += 14;
                    c.g[AT][0] = 0x3f800000;
                    c.mtc1(1, 20);
                    c.lwc1(23, (c.g[GP][0] as u32).wrapping_sub(0x533c));
                    c.swc1(20, c.g[SP][0] as u32);
                    c.mov_s(21, 20);
                    c.swc1(20, (c.g[SP][0] as u32).wrapping_add(0x4));
                    call_ptr(c, 0x0014dc80, 0x0021fa3c)?;
                    c.g[A0][0] = c.g[V0][0];
                    c.g[A1][0] = 0xa;
                    call_ptr(c, 0x0014dd58, 0x0021fa48)?;
                    c.c_lt_s(22, 23);
                    let t = !c.fcc();
                    c.g[S7][0] = c.g[V0][0];
                    if t {
                        break 'b_21faa8;
                    } else {
                        c.cycles += 20;
                        c.lwc1(1, (c.g[GP][0] as u32).wrapping_sub(0x5338));
                        c.g[V1][0] = 0x500000;
                        c.lwc1(0, (c.g[GP][0] as u32).wrapping_sub(0x5334));
                        c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x4fb8));
                        c.mul_s(1, 22, 1);
                        c.lwc1(2, (c.g[GP][0] as u32).wrapping_sub(0x5330));
                        c.lwc1(3, (c.g[GP][0] as u32).wrapping_sub(0x532c));
                        c.mul_s(0, 1, 0);
                        c.mul_s(1, 1, 1);
                        c.mul_s(0, 0, 2);
                        c.sub_s(1, 20, 1);
                        c.cvt_w_s(2, 0);
                        c.mfc1(2, 2);
                        c.g[V0][0] = c.g[V0][0] & 0x1ff;
                        c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
                        c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[V1][0] as u32));
                        c.lwc1(0, c.g[V0][0] as u32);
                        c.mul_s(0, 0, 3);
                        c.mul_s(0, 0, 1);
                        c.add_s(21, 0, 20);
                        break 'b_21faa8;
                    }
                }
                'b_21fc20: {
                    'b_21fbf4: {
                        c.cycles += 78;
                        c.g[S1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x20));
                        c.g[S4][0] = sx((c.g[S5][0] as u32).wrapping_add(0x804));
                        c.g[A1][0] = c.g[S1][0];
                        c.g[A0][0] = c.g[S4][0];
                        call_ptr(c, 0x001e91f8, 0x0021fabc)?;
                        c.g[S0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x30));
                        c.g[A2][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0x4a8));
                        c.g[A0][0] = c.g[S4][0];
                        c.g[A1][0] = c.g[S0][0];
                        call_ptr(c, 0x001e9220, 0x0021fad0)?;
                        c.g[A1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x40));
                        c.g[A0][0] = c.g[S4][0];
                        call_ptr(c, 0x001e9290, 0x0021fadc)?;
                        c.lwc1(3, (c.g[SP][0] as u32).wrapping_add(0x30));
                        c.g[T3][0] = c.g[S2][0];
                        c.lwc1(0, (c.g[SP][0] as u32).wrapping_add(0x34));
                        c.g[S2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x10));
                        c.lwc1(1, (c.g[SP][0] as u32).wrapping_add(0x40));
                        c.mul_s(3, 3, 21);
                        c.lwc1(2, (c.g[SP][0] as u32).wrapping_add(0x44));
                        c.mul_s(0, 0, 21);
                        c.mul_s(1, 1, 21);
                        c.g[T1][0] = c.lb((c.g[S5][0] as u32).wrapping_add(0x824));
                        c.mul_s(2, 2, 21);
                        c.g[T2][0] = c.lb((c.g[S5][0] as u32).wrapping_add(0x825));
                        c.g[A2][0] = c.g[S1][0];
                        c.swc1(3, (c.g[SP][0] as u32).wrapping_add(0x30));
                        c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0x34));
                        c.g[T0][0] = c.g[SP][0];
                        c.swc1(1, (c.g[SP][0] as u32).wrapping_add(0x40));
                        c.g[A1][0] = c.g[S2][0];
                        c.swc1(2, (c.g[SP][0] as u32).wrapping_add(0x44));
                        c.g[A0][0] = c.g[S3][0];
                        c.g[A3][0] = c.g[S0][0];
                        call_ptr(c, 0x001f10f8, 0x0021fb34)?;
                        c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x854));
                        c.g[T1][0] = 0xfffffffffffffc1f;
                        c.g[V1][0] = c.lb((c.g[S5][0] as u32).wrapping_add(0x826));
                        c.g[S1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x50));
                        c.g[A1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0xe84));
                        c.g[A2][0] = c.g[S2][0];
                        c.g[V1][0] = sx((c.g[V1][0] as u32) << 5);
                        c.g[A3][0] = c.g[S0][0];
                        c.g[V0][0] = c.lw((c.g[A1][0] as u32).wrapping_add(0x8));
                        c.g[V1][0] = c.g[V1][0] & 0x3e0;
                        c.g[A0][0] = c.g[S3][0];
                        c.g[T0][0] = c.g[SP][0];
                        c.g[V0][0] = c.g[V0][0] & c.g[T1][0];
                        c.g[V0][0] = c.g[V0][0] | c.g[V1][0];
                        c.g[T1][0] = c.g[S1][0];
                        c.sw((c.g[A1][0] as u32).wrapping_add(0x8), c.g[V0][0]);
                        c.swc1(20, (c.g[SP][0] as u32).wrapping_add(0x5c));
                        c.g[A1][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0x4a8));
                        c.swc1(20, (c.g[SP][0] as u32).wrapping_add(0x50));
                        c.swc1(20, (c.g[SP][0] as u32).wrapping_add(0x54));
                        c.swc1(20, (c.g[SP][0] as u32).wrapping_add(0x58));
                        call_ptr(c, 0x001f1190, 0x0021fb8c)?;
                        c.lwc1(0, (c.g[SP][0] as u32).wrapping_add(0x10));
                        c.c_lt_s(23, 22);
                        c.lwc1(1, (c.g[SP][0] as u32).wrapping_add(0x30));
                        c.g[V0][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0x42c));
                        c.add_s(0, 0, 1);
                        c.lwc1(4, (c.g[SP][0] as u32).wrapping_add(0x44));
                        c.lwc1(2, (c.g[SP][0] as u32).wrapping_add(0x34));
                        c.g[AT][0] = 0x3f000000;
                        c.mtc1(1, 5);
                        c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0x10));
                        c.lwc1(3, (c.g[SP][0] as u32).wrapping_add(0x14));
                        c.lwc1(0, (c.g[V0][0] as u32).wrapping_add(0x14));
                        c.cvt_s_w(0, 0);
                        c.lwc1(1, (c.g[V0][0] as u32).wrapping_add(0x34));
                        c.mul_s(0, 0, 1);
                        c.mul_s(0, 0, 4);
                        c.sub_s(2, 2, 0);
                        c.mul_s(2, 2, 5);
                        c.add_s(3, 3, 2);
                        let t = !c.fcc();
                        c.swc1(3, (c.g[SP][0] as u32).wrapping_add(0x14));
                        if t {
                            break 'b_21fbf4;
                        } else {
                            c.cycles += 5;
                            c.g[A0][0] = c.g[S4][0];
                            c.g[A1][0] = c.g[S1][0];
                            call_ptr(c, 0x001e91a8, 0x0021fbec)?;
                            let t = true;
                            c.g[V1][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0x42c));
                            if t {
                                break 'b_21fc20;
                            } else {
                                break 'b_21fbf4;
                            }
                        }
                    }
                    c.cycles += 11;
                    c.g[V0][0] = 0x4d0000;
                    c.g[A2][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x79b8));
                    c.ldl(3, (c.g[A2][0] as u32).wrapping_add(0x7));
                    c.ldr(3, c.g[A2][0] as u32);
                    c.ldl(4, (c.g[A2][0] as u32).wrapping_add(0xf));
                    c.ldr(4, (c.g[A2][0] as u32).wrapping_add(0x8));
                    c.sdl(3, (c.g[SP][0] as u32).wrapping_add(0x57));
                    c.sdr(3, (c.g[SP][0] as u32).wrapping_add(0x50));
                    c.sdl(4, (c.g[SP][0] as u32).wrapping_add(0x5f));
                    c.sdr(4, (c.g[SP][0] as u32).wrapping_add(0x58));
                    c.g[V1][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0x42c));
                    break 'b_21fc20;
                }
                c.cycles += 54;
                c.g[A1][0] = sx((c.g[FP][0] as u32).wrapping_add(0x6c0));
                c.lwc1(0, (c.g[SP][0] as u32).wrapping_add(0x40));
                c.g[S1][0] = 0x4a0000;
                c.lwc1(1, (c.g[V1][0] as u32).wrapping_add(0x30));
                c.g[S2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x60));
                c.lwc1(2, (c.g[V1][0] as u32).wrapping_add(0x34));
                c.g[S1][0] = sx((c.g[S1][0] as u32).wrapping_add(0x2300));
                c.mul_s(1, 1, 0);
                c.swc1(1, (c.g[V1][0] as u32).wrapping_add(0x38));
                c.lwc1(0, (c.g[SP][0] as u32).wrapping_add(0x44));
                c.mul_s(2, 2, 0);
                c.swc1(2, (c.g[V1][0] as u32).wrapping_add(0x3c));
                c.g[V0][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0x42c));
                c.ldl(7, (c.g[SP][0] as u32).wrapping_add(0x57));
                c.ldr(7, (c.g[SP][0] as u32).wrapping_add(0x50));
                c.ldl(3, (c.g[SP][0] as u32).wrapping_add(0x5f));
                c.ldr(3, (c.g[SP][0] as u32).wrapping_add(0x58));
                c.sdl(7, (c.g[V0][0] as u32).wrapping_add(0x47));
                c.sdr(7, (c.g[V0][0] as u32).wrapping_add(0x40));
                c.sdl(3, (c.g[V0][0] as u32).wrapping_add(0x4f));
                c.sdr(3, (c.g[V0][0] as u32).wrapping_add(0x48));
                c.g[V1][0] = c.lw((c.g[FP][0] as u32).wrapping_add(0x6c0));
                c.g[A0][0] = c.lh((c.g[V1][0] as u32).wrapping_add(0x38));
                c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x3c));
                let t = c.g[V0][0] as u32;
                c.g[A0][0] = sx((c.g[A1][0] as u32).wrapping_add(c.g[A0][0] as u32));
                call_ptr(c, t, 0x0021fc88)?;
                c.g[A2][0] = c.g[S6][0];
                c.g[A1][0] = c.g[V0][0];
                c.g[A0][0] = c.g[S7][0];
                call_ptr(c, 0x00153520, 0x0021fc98)?;
                c.g[S0][0] = c.g[V0][0];
                c.g[A0][0] = c.g[S7][0];
                c.g[A1][0] = c.g[S6][0];
                call_ptr(c, 0x00153350, 0x0021fca8)?;
                c.g[A1][0] = c.g[S1][0];
                c.g[A2][0] = c.g[S0][0];
                c.g[A3][0] = c.g[V0][0];
                c.g[A0][0] = c.g[S2][0];
                call_ptr(c, 0x00417828, 0x0021fcbc)?;
                c.g[A0][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0x42c));
                c.g[A1][0] = c.g[S2][0];
                c.lwc1(12, (c.g[SP][0] as u32).wrapping_add(0x10));
                c.lwc1(13, (c.g[SP][0] as u32).wrapping_add(0x14));
                call_ptr(c, 0x00391cb0, 0x0021fcd0)?;
                c.g[V0][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0x42c));
                c.lwc1(1, c.g[SP][0] as u32);
                c.lwc1(0, (c.g[V0][0] as u32).wrapping_add(0x30));
                c.lwc1(2, (c.g[V0][0] as u32).wrapping_add(0x34));
                c.mul_s(0, 0, 1);
                c.swc1(0, (c.g[V0][0] as u32).wrapping_add(0x38));
                c.lwc1(1, (c.g[SP][0] as u32).wrapping_add(0x4));
                c.mul_s(2, 2, 1);
                c.swc1(2, (c.g[V0][0] as u32).wrapping_add(0x3c));
                c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x130));
                break 'b_21fcf8;
            }
        }
        c.cycles += 15;
        c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x120));
        c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x110));
        c.lq(19, (c.g[SP][0] as u32).wrapping_add(0x100));
        c.lq(20, (c.g[SP][0] as u32).wrapping_add(0xf0));
        c.lq(21, (c.g[SP][0] as u32).wrapping_add(0xe0));
        c.lq(22, (c.g[SP][0] as u32).wrapping_add(0xd0));
        c.lq(23, (c.g[SP][0] as u32).wrapping_add(0xc0));
        c.lq(30, (c.g[SP][0] as u32).wrapping_add(0xb0));
        c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0xa0));
        c.lwc1(23, (c.g[SP][0] as u32).wrapping_add(0x158));
        c.lwc1(22, (c.g[SP][0] as u32).wrapping_add(0x150));
        c.lwc1(21, (c.g[SP][0] as u32).wrapping_add(0x148));
        c.lwc1(20, (c.g[SP][0] as u32).wrapping_add(0x140));
        let t = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x160));
        c.pc = t;
        Ok(())
    })
}

/// `cOVStateHUD1P_DrawMissionStatus(self, obj)` (0x21fd38): draw the mission
/// status circle: first-use initialisation of the HUD layout globals
/// (`gp+0x1dac..0x1db4` flags, `gp+0x2a40..0x2a54` sizes), the background
/// bitmap, the completed/not-completed coloured circle and the mission number
/// printed in the middle through `PrintAt` (0x1dca40).
pub fn c_ov_state_hud1p_draw_mission_status(c: &mut Cpu) {
    guest(c, |c| {
        'b_21fd8c: {
            c.cycles += 15;
            c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x100));
            c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_add(0x1dac));
            c.sq(21, (c.g[SP][0] as u32).wrapping_add(0x90));
            c.sq(23, (c.g[SP][0] as u32).wrapping_add(0x70));
            c.g[S5][0] = c.g[A0][0];
            c.sq(16, (c.g[SP][0] as u32).wrapping_add(0xe0));
            c.g[S7][0] = c.g[A1][0];
            c.sq(17, (c.g[SP][0] as u32).wrapping_add(0xd0));
            c.sq(18, (c.g[SP][0] as u32).wrapping_add(0xc0));
            c.sq(19, (c.g[SP][0] as u32).wrapping_add(0xb0));
            c.sq(20, (c.g[SP][0] as u32).wrapping_add(0xa0));
            c.sq(22, (c.g[SP][0] as u32).wrapping_add(0x80));
            c.sd((c.g[SP][0] as u32).wrapping_add(0x60), c.g[RA][0]);
            let t = c.g[V0][0] != 0u64;
            c.swc1(20, (c.g[SP][0] as u32).wrapping_add(0xf0));
            if t {
                break 'b_21fd8c;
            } else {
                c.cycles += 6;
                c.g[AT][0] = 0x3f800000;
                c.mtc1(1, 0);
                c.g[V0][0] = 0x1;
                c.sw((c.g[GP][0] as u32).wrapping_add(0x1dac), c.g[V0][0]);
                c.swc1(0, (c.g[GP][0] as u32).wrapping_add(0x2a4c));
                c.swc1(0, (c.g[GP][0] as u32).wrapping_add(0x2a48));
                break 'b_21fd8c;
            }
        }
        'b_21fdb4: {
            c.cycles += 3;
            c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_add(0x1db0));
            let t = c.g[V0][0] != 0u64;
            c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_add(0x1db4));
            if t {
                break 'b_21fdb4;
            } else {
                c.cycles += 7;
                c.g[AT][0] = 0x40c00000;
                c.mtc1(1, 0);
                c.g[V0][0] = 0x1;
                c.sw((c.g[GP][0] as u32).wrapping_add(0x1db0), c.g[V0][0]);
                c.swc1(0, (c.g[GP][0] as u32).wrapping_add(0x2a44));
                c.swc1(0, (c.g[GP][0] as u32).wrapping_add(0x2a40));
                c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_add(0x1db4));
                break 'b_21fdb4;
            }
        }
        'b_21fdd0: {
            c.cycles += 2;
            let t = c.g[V0][0] != 0u64;
            c.g[V0][0] = 0x1;
            if t {
                break 'b_21fdd0;
            } else {
                c.cycles += 5;
                c.g[AT][0] = 0x42080000;
                c.mtc1(1, 0);
                c.sw((c.g[GP][0] as u32).wrapping_add(0x1db4), c.g[V0][0]);
                c.swc1(0, (c.g[GP][0] as u32).wrapping_add(0x2a54));
                c.swc1(0, (c.g[GP][0] as u32).wrapping_add(0x2a50));
                break 'b_21fdd0;
            }
        }
        'b_21ff3c: {
            'b_21ff10: {
                c.cycles += 68;
                c.g[AT][0] = 0x3f000000;
                c.mtc1(1, 4);
                c.g[S1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x30));
                c.lwc1(0, (c.g[GP][0] as u32).wrapping_add(0x2a50));
                c.g[S2][0] = sx((c.g[S7][0] as u32).wrapping_add(0x9b4));
                c.lwc1(1, (c.g[GP][0] as u32).wrapping_add(0x2a54));
                c.g[A0][0] = c.g[S2][0];
                c.mul_s(0, 0, 4);
                c.lwc1(3, (c.g[GP][0] as u32).wrapping_add(0x2a40));
                c.mul_s(1, 1, 4);
                c.lwc1(2, (c.g[GP][0] as u32).wrapping_add(0x2a44));
                c.g[S6][0] = c.lb((c.g[S7][0] as u32).wrapping_add(0x9d6));
                c.g[A1][0] = c.g[S1][0];
                c.add_s(3, 3, 0);
                c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0x10));
                c.add_s(2, 2, 1);
                c.swc1(1, (c.g[SP][0] as u32).wrapping_add(0x14));
                c.g[S4][0] = sx((c.g[GP][0] as u32).wrapping_add(0x2a48));
                c.swc1(3, c.g[SP][0] as u32);
                c.swc1(2, (c.g[SP][0] as u32).wrapping_add(0x4));
                call_ptr(c, 0x001e91f8, 0x0021fe24)?;
                c.g[S0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x40));
                c.g[A2][0] = c.lw((c.g[S5][0] as u32).wrapping_add(0x4cc));
                c.g[A0][0] = c.g[S2][0];
                c.g[A1][0] = c.g[S0][0];
                call_ptr(c, 0x001e9220, 0x0021fe38)?;
                c.g[S3][0] = sx((c.g[SP][0] as u32).wrapping_add(0x10));
                c.g[T2][0] = c.lb((c.g[S7][0] as u32).wrapping_add(0x9d5));
                c.g[T1][0] = c.lb((c.g[S7][0] as u32).wrapping_add(0x9d4));
                c.g[T3][0] = 0u64;
                c.g[A2][0] = c.g[S1][0];
                c.g[A3][0] = c.g[S0][0];
                c.g[T0][0] = c.g[S4][0];
                c.g[A0][0] = c.g[S5][0];
                c.g[A1][0] = c.g[S3][0];
                call_ptr(c, 0x001f10f8, 0x0021fe60)?;
                c.g[S1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x20));
                c.g[A0][0] = c.g[S2][0];
                c.g[A1][0] = c.g[S1][0];
                call_ptr(c, 0x001e91a8, 0x0021fe70)?;
                c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x854));
                c.g[T2][0] = 0xfffffffffffffc1f;
                c.g[V1][0] = sx((c.g[S6][0] as u32) << 5);
                c.g[T0][0] = c.g[S4][0];
                c.g[A1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0xe84));
                c.g[V1][0] = c.g[V1][0] & 0x3e0;
                c.g[T1][0] = c.g[S1][0];
                c.g[A2][0] = c.g[S3][0];
                c.g[V0][0] = c.lw((c.g[A1][0] as u32).wrapping_add(0x8));
                c.g[A3][0] = c.g[S0][0];
                c.g[A0][0] = c.g[S5][0];
                c.g[V0][0] = c.g[V0][0] & c.g[T2][0];
                c.g[V0][0] = c.g[V0][0] | c.g[V1][0];
                c.sw((c.g[A1][0] as u32).wrapping_add(0x8), c.g[V0][0]);
                c.g[A1][0] = c.lw((c.g[S5][0] as u32).wrapping_add(0x4cc));
                call_ptr(c, 0x001f1190, 0x0021feb0)?;
                call_ptr(c, 0x0014dc80, 0x0021feb8)?;
                c.g[A0][0] = c.g[V0][0];
                c.g[A1][0] = 0xa;
                call_ptr(c, 0x0014dd58, 0x0021fec4)?;
                c.g[S2][0] = c.g[V0][0];
                c.g[A1][0] = c.lw((c.g[S5][0] as u32).wrapping_add(0x18c));
                c.g[A0][0] = c.g[S2][0];
                call_ptr(c, 0x00153d78, 0x0021fed4)?;
                c.g[T0][0] = c.g[S4][0];
                let t = c.g[V0][0] != 0u64;
                c.g[T1][0] = c.g[S1][0];
                if t {
                    break 'b_21ff10;
                } else {
                    c.cycles += 12;
                    c.g[V0][0] = 0x4d0000;
                    c.g[A2][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x77b8));
                    c.ldl(3, (c.g[A2][0] as u32).wrapping_add(0x7));
                    c.ldr(3, c.g[A2][0] as u32);
                    c.ldl(4, (c.g[A2][0] as u32).wrapping_add(0xf));
                    c.ldr(4, (c.g[A2][0] as u32).wrapping_add(0x8));
                    c.sdl(3, (c.g[SP][0] as u32).wrapping_add(0x27));
                    c.sdr(3, (c.g[SP][0] as u32).wrapping_add(0x20));
                    c.sdl(4, (c.g[SP][0] as u32).wrapping_add(0x2f));
                    c.sdr(4, (c.g[SP][0] as u32).wrapping_add(0x28));
                    let t = true;
                    c.lwc1(1, (c.g[SP][0] as u32).wrapping_add(0x10));
                    if t {
                        break 'b_21ff3c;
                    } else {
                        break 'b_21ff10;
                    }
                }
            }
            c.cycles += 11;
            c.g[V0][0] = 0x4d0000;
            c.g[A1][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x77d8));
            c.ldl(7, (c.g[A1][0] as u32).wrapping_add(0x7));
            c.ldr(7, c.g[A1][0] as u32);
            c.ldl(3, (c.g[A1][0] as u32).wrapping_add(0xf));
            c.ldr(3, (c.g[A1][0] as u32).wrapping_add(0x8));
            c.sdl(7, (c.g[SP][0] as u32).wrapping_add(0x27));
            c.sdr(7, (c.g[SP][0] as u32).wrapping_add(0x20));
            c.sdl(3, (c.g[SP][0] as u32).wrapping_add(0x2f));
            c.sdr(3, (c.g[SP][0] as u32).wrapping_add(0x28));
            c.lwc1(1, (c.g[SP][0] as u32).wrapping_add(0x10));
            break 'b_21ff3c;
        }
        c.cycles += 96;
        c.g[S6][0] = sx((c.g[S6][0] as u32).wrapping_add(0x1));
        c.lwc1(0, (c.g[GP][0] as u32).wrapping_add(0x2a40));
        c.g[S0][0] = 0xfffffffffffffc1f;
        c.lwc1(2, (c.g[GP][0] as u32).wrapping_add(0x2a44));
        c.g[A1][0] = sx((c.g[S6][0] as u32) << 5);
        c.add_s(0, 1, 0);
        c.g[T2][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x854));
        c.add_s(1, 1, 2);
        c.g[A1][0] = c.g[A1][0] & 0x3e0;
        c.g[A2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x50));
        c.g[A3][0] = sx((c.g[GP][0] as u32).wrapping_add(0x2a50));
        c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0x50));
        c.g[A0][0] = c.g[S5][0];
        c.swc1(1, (c.g[SP][0] as u32).wrapping_add(0x54));
        c.g[S6][0] = sx((c.g[S6][0] as u32).wrapping_add(0x2));
        c.g[V1][0] = c.lw((c.g[T2][0] as u32).wrapping_add(0xe84));
        c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x8));
        c.g[V0][0] = c.g[V0][0] & c.g[S0][0];
        c.g[V0][0] = c.g[V0][0] | c.g[A1][0];
        c.sw((c.g[V1][0] as u32).wrapping_add(0x8), c.g[V0][0]);
        c.g[A1][0] = c.lw((c.g[S5][0] as u32).wrapping_add(0x4d0));
        call_ptr(c, 0x001f1190, 0x0021ff94)?;
        c.g[V0][0] = c.lw((c.g[S5][0] as u32).wrapping_add(0x42c));
        c.g[A0][0] = c.g[S2][0];
        c.lwc1(1, (c.g[GP][0] as u32).wrapping_sub(0x5328));
        c.lwc1(20, (c.g[V0][0] as u32).wrapping_add(0x14));
        c.cvt_s_w(20, 20);
        c.lwc1(0, (c.g[V0][0] as u32).wrapping_add(0x34));
        c.g[A1][0] = c.lw((c.g[S5][0] as u32).wrapping_add(0x18c));
        c.mul_s(20, 20, 0);
        c.mul_s(20, 20, 1);
        call_ptr(c, 0x00154240, 0x0021ffbc)?;
        c.g[A0][0] = c.lw((c.g[S5][0] as u32).wrapping_add(0x42c));
        c.g[V1][0] = 0x4d0000;
        c.g[A1][0] = sx((c.g[V1][0] as u32).wrapping_sub(0x7798));
        c.ldl(6, (c.g[A1][0] as u32).wrapping_add(0x7));
        c.ldr(6, c.g[A1][0] as u32);
        c.ldl(7, (c.g[A1][0] as u32).wrapping_add(0xf));
        c.ldr(7, (c.g[A1][0] as u32).wrapping_add(0x8));
        c.sdl(6, (c.g[SP][0] as u32).wrapping_add(0x27));
        c.sdr(6, (c.g[SP][0] as u32).wrapping_add(0x20));
        c.sdl(7, (c.g[SP][0] as u32).wrapping_add(0x2f));
        c.sdr(7, (c.g[SP][0] as u32).wrapping_add(0x28));
        c.ldl(6, (c.g[SP][0] as u32).wrapping_add(0x27));
        c.ldr(6, (c.g[SP][0] as u32).wrapping_add(0x20));
        c.ldl(8, (c.g[SP][0] as u32).wrapping_add(0x2f));
        c.ldr(8, (c.g[SP][0] as u32).wrapping_add(0x28));
        c.sdl(6, (c.g[A0][0] as u32).wrapping_add(0x47));
        c.sdr(6, (c.g[A0][0] as u32).wrapping_add(0x40));
        c.sdl(8, (c.g[A0][0] as u32).wrapping_add(0x4f));
        c.sdr(8, (c.g[A0][0] as u32).wrapping_add(0x48));
        c.g[A3][0] = sx((c.g[S6][0] as u32) << 5);
        c.lwc1(2, (c.g[GP][0] as u32).wrapping_sub(0x5324));
        c.g[A2][0] = sx((c.g[V0][0] as u32).wrapping_add(0x1));
        c.g[A0][0] = c.lw((c.g[S5][0] as u32).wrapping_add(0x42c));
        c.g[A3][0] = c.g[A3][0] & 0x3e0;
        c.g[A1][0] = 0x4a0000;
        c.lwc1(0, (c.g[A0][0] as u32).wrapping_add(0x30));
        c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x2138));
        c.lwc1(1, (c.g[A0][0] as u32).wrapping_add(0x34));
        c.mul_s(0, 0, 2);
        c.mul_s(1, 1, 2);
        c.swc1(0, (c.g[A0][0] as u32).wrapping_add(0x38));
        c.swc1(1, (c.g[A0][0] as u32).wrapping_add(0x3c));
        c.g[V1][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x854));
        c.g[A0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0xe84));
        c.g[V0][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x8));
        c.g[V0][0] = c.g[V0][0] & c.g[S0][0];
        c.g[V0][0] = c.g[V0][0] | c.g[A3][0];
        c.sw((c.g[A0][0] as u32).wrapping_add(0x8), c.g[V0][0]);
        c.lwc1(0, (c.g[SP][0] as u32).wrapping_add(0x4));
        c.lwc1(13, (c.g[SP][0] as u32).wrapping_add(0x14));
        c.lwc1(1, c.g[SP][0] as u32);
        c.add_s(13, 13, 0);
        c.lwc1(12, (c.g[SP][0] as u32).wrapping_add(0x10));
        c.g[A0][0] = c.lw((c.g[S5][0] as u32).wrapping_add(0x42c));
        c.add_s(12, 12, 1);
        c.sub_s(13, 13, 20);
        call_ptr(c, 0x001dca40, 0x00220078)?;
        c.g[V0][0] = c.lw((c.g[S5][0] as u32).wrapping_add(0x42c));
        c.lq(16, (c.g[SP][0] as u32).wrapping_add(0xe0));
        c.lwc1(0, (c.g[V0][0] as u32).wrapping_add(0x30));
        c.lwc1(1, (c.g[V0][0] as u32).wrapping_add(0x34));
        c.lq(17, (c.g[SP][0] as u32).wrapping_add(0xd0));
        c.lq(18, (c.g[SP][0] as u32).wrapping_add(0xc0));
        c.lq(19, (c.g[SP][0] as u32).wrapping_add(0xb0));
        c.lq(20, (c.g[SP][0] as u32).wrapping_add(0xa0));
        c.lq(21, (c.g[SP][0] as u32).wrapping_add(0x90));
        c.lq(22, (c.g[SP][0] as u32).wrapping_add(0x80));
        c.lq(23, (c.g[SP][0] as u32).wrapping_add(0x70));
        c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x60));
        c.lwc1(20, (c.g[SP][0] as u32).wrapping_add(0xf0));
        c.swc1(0, (c.g[V0][0] as u32).wrapping_add(0x38));
        c.swc1(1, (c.g[V0][0] as u32).wrapping_add(0x3c));
        let t = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x100));
        c.pc = t;
        Ok(())
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::difftest::check;

    use crate::difftest::compare;

    use crate::difftest::fakes::machine;

    use crate::difftest::fakes::FAKE;

    use crate::difftest::fill;
    use crate::difftest::fresh;
    use crate::difftest::put_words;

    use crate::difftest::seed_count;
    use crate::difftest::Rng;
    use crate::difftest::DATA;
    use crate::difftest::GAME_GP;

    use crate::difftest::SP as TEST_SP;

    pub(crate) use crate::game::fe::fepopup::tests::base_14 as base_3;
    pub(crate) use crate::game::fe::fepopup::tests::check_all_3 as check_all;

    pub(crate) use crate::game::render::particle::tests::f;
    pub(crate) use crate::game::render::particle::tests::gp_at;
    pub(crate) use crate::game::render::particle::tests::put_vec3;
    pub(crate) use crate::game::render::particle::tests::uf;
    pub(crate) use crate::game::render::particle::tests::SEEDS;

    use ssx3_ee as ee;
    use ssx3_ee_rt::funcs::GuestFn;

    #[test]
    fn hud_draw_position_panel_matches() {
        check(
            ee::s05::f_0021ed48__generated,
            hud_draw_position_panel,
            SEEDS,
            &|c, seed| {
                let mut r = machine(c, seed, 0x21ed, 6);
                let (hud, elems, rider, text, sprite) = (
                    DATA,
                    DATA + 0x1000,
                    DATA + 0x1c00,
                    DATA + 0x800,
                    DATA + 0x900,
                );
                c.bus.write32(hud + 0x42c, text);
                c.bus.write32(hud + 0x494, sprite);
                c.bus.write32(hud + 0x474, r.next_u32());
                for k in 0..4 {
                    c.bus.write32(hud + 0x480 + 4 * k, f(uf(&mut r, 0.0, 50.0)));
                }
                c.bus.write32(text + 0x30, f(uf(&mut r, 1.0, 20.0)));
                c.bus.write32(text + 0x34, f(uf(&mut r, 1.0, 20.0)));
                // 48 HUD elements: position, size, colour, alignment, row.
                for i in 0..48u32 {
                    let e = elems + 0x24 * i;
                    c.bus.write16(e, (r.next_u32() % 640) as u16);
                    c.bus.write16(e + 2, (r.next_u32() % 448) as u16);
                    c.bus.write16(e + 4, (r.next_u32() % 64) as u16);
                    c.bus.write16(e + 6, (r.next_u32() % 64) as u16);
                    for k in 0..4 {
                        c.bus.write32(e + 0x10 + 4 * k, f(uf(&mut r, 0.0, 1.0)));
                    }
                    c.bus.write8(e + 0x20, (r.next_u32() % 3) as u8);
                    c.bus.write8(e + 0x21, (r.next_u32() % 3) as u8);
                    c.bus.write8(e + 0x22, (r.next_u32() % 8) as u8);
                }
                // The ordinal digit table and the two-character string.
                let digits: Vec<u32> = (0..9).map(|_| r.next_u32() % 40).collect();
                put_words(c, 0x0046_ed40, &digits);
                c.bus.write8(0x004a_22e8, b'0');
                c.bus.write8(0x004a_22e9, 0);
                c.bus.write32(gp_at(-0xf28), DATA + 0x1800);
                fill(c, &mut r, DATA + 0x1800, 4);
                c.bus.write32(gp_at(-0x854), DATA + 0x1900);
                c.bus.write32(DATA + 0x1900 + 0xe84, DATA + 0x1a00);
                c.bus.write32(DATA + 0x1a00 + 8, r.next_u32());
                for off in [0x5358, 0x5354, 0x5350, 0x534c, 0x5348] {
                    c.bus.write32(gp_at(-off), f(uf(&mut r, 0.1, 2.0)));
                }
                put_vec3(c, &mut r, DATA + 0x1b00, 0.5, 2.0);
                put_vec3(c, &mut r, DATA + 0x1b10, 0.5, 2.0);
                put_vec3(c, &mut r, rider + 0x54, 0.0, 200.0);
                c.bus.write32(rider + 0x60, f(uf(&mut r, 0.0, 200.0)));
                c.bus.write32(rider + 0x64, f(uf(&mut r, -0.5, 1.8)));
                c.bus.write32(TEST_SP, r.next_u32() % 8);
                c.g[A0][0] = sx(hud);
                c.g[A1][0] = sx(elems);
                c.g[A2][0] = sx(rider);
                c.g[A3][0] = (seed % 2) as u64;
                c.g[T0][0] = (r.next_u32() % 8) as u64;
                c.g[T1][0] = sx(DATA + 0x1b00);
                c.g[T2][0] = sx(DATA + 0x1b10);
                c.g[T3][0] = (seed / 2 % 3) as u64;
            },
        );
    }

    // ----------------------------------------------------------------- HUD

    pub(crate) const ENTRY: u32 = 0x001e_c3f8;

    /// Dummy singletons the renderer dereferences (zeroed RAM).
    pub(crate) const BE_3: u32 = DATA + 0x4_0000;
    // BELibrary instance (gp-0x1f04)
    pub(crate) const WC: u32 = DATA + 0x4_1000;
    // renderer/world-cache singleton (gp-0x854)
    pub(crate) const W_2: u32 = DATA + 0x4_2000;
    // world (gp-0x848)
    pub(crate) const RM: u32 = DATA + 0x4_2100;
    // its race manager (world+0x84)
    pub(crate) const RACE: u32 = DATA + 0x4_2200;
    // the current race (race manager+0xc)
    pub(crate) const TXT: u32 = DATA + 0x4_3000;
    // the text/glyph objects the HUD draws through
    pub(crate) const SEEDS_5: u32 = 120;

    /// The `self+0x3c4` element kinds the renderer switches on (0x1f07f0).
    pub(crate) const ELEM_KINDS: [u32; 4] = [0x8, 0x50, 0x3a, 0x9];

    /// The 1P HUD state at `DATA` plus the globals the renderer dereferences:
    /// the BELibrary singleton (`gp-0x1f04`), the renderer (`gp-0x854`) and the
    /// world (`gp-0x848`) point at zeroed dummies, so all the real callees take
    /// their short paths and every element pointer resolves into RAM.  The
    /// flags, counters and timer values drive the branches; `machine` sets the
    /// fake-call hooks (an indirect target of 0 lands in the `miss` hook), a
    /// game-like `gp`, and an unwind at one of the fake calls for some seeds.
    pub(crate) fn setup_2(c: &mut Cpu, seed: u32, entry: u32) {
        let mut r = machine(c, seed, 0x001e_c3f8, 32);
        c.bus.write32(gp_at(-0x1f04), BE_3);
        c.bus.write32(gp_at(-0x854), WC);
        c.bus.write32(gp_at(-0x848), W_2);
        // HUD "visible" global: non-zero returns through the epilogue at once.
        c.bus
            .write32(gp_at(0x1450), if seed % 8 == 0 { 1 } else { 0 });
        // world -> race manager -> current race.  Every list the callees walk
        // is empty or one entry: the rider/entry counts are 0 or 1, and the
        // element records the renderer dereferences are all zero (a NULL record
        // pointer is what 0x1ecc40 turns into `s4 = 0`, i.e. a 0-length record
        // list at 0x1ed854/0x1ef6d8).
        c.bus.write32(W_2 + 0x84, RM);
        c.bus.write32(RM + 0x84, RM);
        c.bus.write32(RM + 0xc, RACE);
        c.bus.write32(RM + 0x10, seed % 2);
        c.bus.write32(RACE + 0x78, 0);
        c.bus.write32(RACE + 0x7c, seed % 2);
        c.bus.write32(RACE + 0x1c, seed % 2);
        c.bus.write32(RACE + 0x18, 0);
        // Element / text objects (`self+0x42c` is the glyph object every text
        // element is drawn with).
        for (i, off) in [
            0x428u32, 0x42c, 0x4b8, 0x4bc, 0x4c0, 0x4c4, 0x4c8, 0x4f4, 0x4f8, 0x538,
        ]
        .into_iter()
        .enumerate()
        {
            c.bus.write32(DATA + off, TXT + 0x100 * i as u32);
        }
        // Per-frame state: the flag word and the element list.  Only the
        // fading-text bit (0x10000) is left set sometimes.  The wrapped-text
        // elements (flags 0x20000/0x40000, and the per-element 0x4000 bit that
        // 0x1ed8fc tests) are kept off: their `HUD_DrawWrappedText(W_2)` wrapper
        // loops until the layout helper (0x392680) reports the end of the
        // string, and for a zeroed text buffer that helper hands back the
        // buffer pointer instead of 0, so the wrapper spins forever.  The
        // element array at `self+0x48` stays zero (a 2-entry list of empty
        // records, bounded by the byte index at 0x1f07b4), and the counters
        // that scale the bars are zero.
        c.bus.write32(DATA + 0x3cc, ((seed & 1) as u32) << 16);
        c.bus.write32(DATA + 0x3c0, 0);
        c.bus.write32(
            DATA + 0x3c4,
            ELEM_KINDS[(seed >> 1) as usize % ELEM_KINDS.len()],
        );
        c.bus.write32(DATA + 0x3c8, 0);
        c.bus.write32(DATA + 0x3d8, (seed >> 2) & 1);
        // Timer / fade values, read as floats (0x180/0x184/0x188 are integer
        // time components used by HUD_DrawTime, so they stay 0).
        for off in [0x190u32, 0x194, 0x198, 0xc94] {
            c.bus.write32(DATA + off, r.edge_f32());
        }
        // The name/mission wide strings are empty (0-terminated, no line to
        // wrap).
        c.bus.write16(DATA + 0x944, 0);
        c.bus.write16(DATA + 0xa48, 0);
        c.g[A0][0] = DATA as u64;
        c.g[S6][0] = DATA as u64;
        c.pc = entry;
    }

    /// A strict differential run: every GPR (caller-saved scratch included),
    /// every FPR and LO/HI must match.
    pub(crate) fn strict(
        generated: GuestFn,
        hand: GuestFn,
        seeds: u32,
        setup_2: &dyn Fn(&mut Cpu, u32),
    ) {
        for seed in 0..seed_count(seeds) {
            let r = compare(generated, hand, &|c| setup_2(c, seed));
            assert!(r.hard.is_empty(), "seed {seed} hard: {:#?}", r.hard);
            assert!(r.soft.is_empty(), "seed {seed} soft: {:#?}", r.soft);
            assert!(r.lohi.is_empty(), "seed {seed} lohi: {:#?}", r.lohi);
        }
    }

    #[test]
    fn c_ov_state_hud1p_render_matches() {
        strict(
            ee::s04::f_001ec3f8__generated,
            c_ov_state_hud1p_render,
            SEEDS_5,
            &|c, seed| setup_2(c, seed, ENTRY),
        );
    }

    /// The same comparison entered at each loop head, with the frame already
    /// open and the callee-saved registers holding loop state, as the trampoline
    /// re-enters the function after an event.
    ///
    /// NOTE: this test is intentionally absent.  A synthetic fixture cannot
    /// supply the loop state a real resume would carry: 0x1ec8c4/0x1ec91c are
    /// the bodies of `while (a0 != v0) { copy 0x20 bytes; }`, 0x1ef758 and
    /// 0x1f0718 step a byte counter by a register (`s2`/`s3`) and 0x1f0630 by
    /// `s7`, so arbitrary registers make those loops run to the cycle budget.
    /// The whole `match` is still there, so the port accepts every one of the
    /// 13 heads; only the fixture for entering mid-loop is unbounded.

    /// The fixture must actually walk the element list (otherwise the
    /// comparison above proves nothing).
    #[test]
    fn c_ov_state_hud1p_render_covers_paths() {
        let mut costs = std::collections::BTreeSet::new();
        for seed in 0..32 {
            let mut c = fresh();
            setup_2(&mut c, seed, ENTRY);
            crate::difftest::run_generated(&mut c, ee::s04::f_001ec3f8__generated);
            costs.insert(c.cycles);
        }
        assert!(
            costs.len() >= 15,
            "fixture reaches only {} distinct paths: {costs:?}",
            costs.len()
        );
    }

    pub(crate) const HUD_CTX: u32 = DATA + 0x1_0000;

    pub(crate) const HUD_FONT: u32 = DATA + 0x1_1000;

    pub(crate) const HUD_DEFS: u32 = DATA + 0x1_2000;

    pub(crate) const HUD_TEXT: u32 = DATA + 0x1_3000;

    pub(crate) const HUD_RECT: u32 = DATA + 0x1_4000;

    pub(crate) const HUD_COLOR: u32 = DATA + 0x1_5000;

    #[test]
    fn hud_draw_text_elem_w_matches() {
        check_all(
            ee::s04::f_001f22e8__generated,
            hud_draw_text_elem_w,
            20,
            &|c, seed| {
                let mut r = base_3(c, seed, 0x001f_22e8, 12);
                let sp = c.g[SP][0] as u32;
                c.g[A0][0] = sx(HUD_CTX);
                c.g[A1][0] = sx(HUD_FONT);
                c.g[A2][0] = sx(HUD_TEXT);
                c.g[A3][0] = sx(if seed % 2 == 0 { 0 } else { HUD_RECT });
                c.g[T0][0] = sx(seed % 4); // element index
                c.g[T1][0] = sx(if seed % 3 == 0 { 0 } else { HUD_COLOR });
                c.g[T2][0] = sx(if seed % 2 == 0 { 0 } else { HUD_DEFS });
                c.g[T3][0] = sx(seed % 3);
                // Stack arguments: the colour pointer, definition index, flags
                // and align (read back at `sp+0x140`.. after the frame opens).
                c.bus
                    .write32(sp + 0x0, if seed % 4 == 1 { HUD_COLOR } else { 0 });
                c.bus.write32(sp + 0x8, seed % 4);
                c.bus
                    .write32(sp + 0x10, [0u32, 1, 0x7f, 0xff][seed as usize % 4]);
                c.bus
                    .write32(sp + 0x18, [0u32, 1, 0x7f, 0xff][(seed / 4) as usize % 4]);
                c.bus.write8(HUD_TEXT, b'H');
                c.bus.write8(HUD_TEXT + 1, b'i');
                c.bus.write8(HUD_TEXT + 2, 0);
                c.bus.write32(HUD_FONT + 0x30, r.f32(1.0));
                c.bus.write32(HUD_FONT + 0x34, r.f32(1.0));
                for i in 0..6 {
                    c.bus
                        .write32(HUD_DEFS + 0x24 * (seed % 4) + 4 * i, r.next_u32() % 0x40);
                }
                c.bus.write32(HUD_DEFS + 0x22, r.next_u32() % 0x10);
            },
        );
    }

    /// The dummy objects of the `cOVStateHUD1P_Update` fixture.
    mod hud1p_fx {}

    use crate::difftest::fakes::covered;

    /// A guest function that returns `*(u32*)a0` (`lw v0, 0(a0); jr ra`):
    /// a real vtable target for results a fake cannot give (negative
    /// 64-bit values).
    pub(crate) const GET_WORD: u32 = 0x0027_43c0;

    // ---------------------------------------------------- LoadIndicator_Draw

    use ssx3_ee_rt::Cpu;

    /// A 16-byte aligned object in the lower half of the test data area
    /// (clear of the fake-call log at 0x90_0000).
    pub(crate) fn obj(r: &mut Rng) -> u32 {
        DATA + (r.next_u32() & 0x7_fff0)
    }

    /// HUD_DrawTextElem: with and without a scale multiplier, position
    /// offset, output rectangle and caller colour; alignment from the
    /// arguments or the element (0x7f); the font's draw callback is a fake
    /// (some seeds unwind there).
    #[test]
    fn hud_draw_text_elem_matches() {
        use super::hud_text::*;
        use crate::difftest::fakes::FAKE;
        use crate::difftest::{fill, SP};
        let setup = |c: &mut Cpu, seed: u32| {
            let mut r = machine(c, seed, 0x1b30, 1);
            c.pc = 0x001f_1b30;
            // Renderer: render state and the font draw callback (a fake).
            let renderer = obj(&mut r);
            let state = obj(&mut r);
            let vt = obj(&mut r);
            c.bus.write32(GAME_GP - GP_RENDERER, renderer);
            c.bus.write32(GAME_GP + 0x2a90, renderer);
            c.bus.write32(renderer + RENDER_STATE, state);
            c.bus.write32(state + 0x8, r.next_u32());
            c.bus.write32(renderer + 0x10d8, vt);
            c.bus.write16(vt + 0x280, (r.next_u32() & 0x3f0) as u16);
            c.bus.write32(vt + 0x284, FAKE);
            // Font, element definitions, empty string.
            let font = obj(&mut r);
            for off in (0..0x70).step_by(4) {
                c.bus.write32(font + off, r.f32(4.0));
            }
            if seed % 5 == 0 {
                c.bus.write32(font + 0x28, 0);
                c.bus.write32(font + 0x2c, 0);
            }
            let defs = obj(&mut r);
            fill(c, &mut r, defs, 0x24);
            for i in 0..4 {
                for off in (0..0x20).step_by(4) {
                    c.bus.write32(defs + 0x24 * i + off, r.f32(100.0));
                }
            }
            let text = obj(&mut r);
            c.bus.write8(text, 0);
            let opt = |c: &mut Cpu, r: &mut Rng, on: bool| -> u32 {
                if on {
                    let p = obj(r);
                    for i in 0..4 {
                        c.bus.write32(p + 4 * i, r.f32(2.0));
                    }
                    p
                } else {
                    0
                }
            };
            c.g[A0][0] = obj(&mut r) as u64;
            c.g[A1][0] = font as u64;
            c.g[A2][0] = defs as u64;
            c.g[A3][0] = (r.next_u32() % 4) as u64;
            c.g[T0][0] = text as u64;
            c.g[T1][0] = (r.next_u32() % 3) as u64;
            c.g[T2][0] = opt(c, &mut r, seed % 2 == 0) as u64;
            c.g[T3][0] = opt(c, &mut r, seed % 3 == 0) as u64;
            let color = opt(c, &mut r, seed % 4 < 2);
            let rect = opt(c, &mut r, seed % 5 < 3);
            c.bus.write32(SP, color);
            c.bus.write32(SP + 0x8, rect);
            let align = if seed % 2 == 1 {
                0x7f
            } else {
                r.next_u32() % 3
            };
            let flags = if seed % 7 < 4 { 0x7f } else { r.next_u32() % 3 };
            c.bus.write32(SP + 0x10, align);
            c.bus.write32(SP + 0x18, flags);
        };
        check(
            ee::s04::f_001f1b30__generated,
            hud_draw_text_elem,
            300,
            &setup,
        );
    }

    pub(crate) fn put_cstr(c: &mut Cpu, at: u32, s: &[u8]) {
        for (i, b) in s.iter().enumerate() {
            c.bus.write8(at + i as u32, *b);
        }
        c.bus.write8(at + s.len() as u32, 0);
    }

    /// HUD_DrawTime: the font renderer (gp+0x2a90) whose DrawText is a
    /// fake (may unwind), a font with random sizes and shadow offsets
    /// (often zero), glyph tables, the HUD's widths and separator ":";
    /// times whose groups start with '1' (one or two) or not; flags 0..7
    /// (fraction, '+' / '-' sign); real HUD_AlignElemPos, Font_DrawText,
    /// sprintf and the varargs draw.
    #[test]
    fn hud_draw_time_matches() {
        use crate::difftest::fakes::covered;
        use hud_time::*;
        const HUD: u32 = DATA + 0x1_0000;
        const FONT_AT: u32 = DATA + 0x1_1000;
        const VT: u32 = DATA + 0x1_2000;
        const ARGS: u32 = DATA + 0x1_3000;
        covered(
            ee::s04::f_001f1840__generated,
            hud_draw_time,
            200,
            &|c, seed| {
                let mut r = machine(c, seed, 0x1f_1840, 6);
                c.pc = 0x001f_1840;
                for off in (0..0x100).step_by(8) {
                    c.bus.write16(VT + off, ((r.next_u32() % 16) * 4) as u16);
                    c.bus.write32(VT + off + 4, FAKE + 2 * off);
                }
                let rend = DATA + 0x1_8000;
                c.bus.write32(GAME_GP + 0x2a90, rend);
                c.bus
                    .write32(rend + 0x10d8, VT - 0x280 + 8 * (r.next_u32() % 8));
                let state = DATA + 0x1_c000 + 4 * (r.next_u32() % 16);
                c.bus.write32(rend + 0xe84, state);
                fill(c, &mut r, state & !0xf, 0x20);
                // The font.
                fill(c, &mut r, FONT_AT, 0x20);
                for i in 0..8 {
                    c.bus
                        .write32(FONT_AT + 0x18 + 4 * i, uf(&mut r, 0.5, 30.0).to_bits());
                }
                for i in 0..2 {
                    let v = if r.next_u32() % 2 == 0 { 0 } else { r.f32(3.0) };
                    c.bus.write32(FONT_AT + 0x28 + 4 * i, v);
                }
                c.bus.write32(FONT_AT + FONT_LINES, 1 + r.next_u32() % 3);
                let codes = DATA + 0x3000;
                let n = 1 + r.next_u32() % 40;
                let mut code = 0;
                for i in 0..n {
                    code += 1 + r.next_u32() % 6;
                    c.bus.write16(codes + 2 * i, code as u16);
                }
                fill(c, &mut r, DATA + 0x4000, 0x400);
                c.bus.write32(FONT_AT, n);
                c.bus.write32(FONT_AT + 4, codes);
                c.bus
                    .write32(FONT_AT + 8, DATA + 0x4000 + 12 * (r.next_u32() % 8));
                c.bus.write32(FONT_AT + 0xc, r.next_u32() % 64);
                c.bus.write32(FONT_AT + 0x10, 64 + r.next_u32() % 128);
                // The HUD.
                fill(c, &mut r, HUD + 0x160, 0x8);
                for off in [SEP_W, DIGIT_W, SIGN_ADVANCE, ONE_W] {
                    c.bus.write32(HUD + off, uf(&mut r, 1.0, 24.0).to_bits());
                }
                c.bus.write32(HUD + FONT, FONT_AT);
                c.bus.write32(HUD + SEPARATOR, ARGS + 0x100);
                put_cstr(c, ARGS + 0x100, b":");
                put_cstr(c, STR_PLUS, b"+");
                put_cstr(c, STR_MINUS, b"-");
                put_cstr(c, FMT_TWO_DIGITS, b"%02d");
                put_cstr(c, FMT_FRACTION, b".%02d");
                // pos, scale, colour; the stack arguments.
                for k in 0..2 {
                    c.bus
                        .write32(ARGS + 4 * k, uf(&mut r, 0.0, 600.0).to_bits());
                    c.bus
                        .write32(ARGS + 0x10 + 4 * k, uf(&mut r, 0.25, 3.0).to_bits());
                }
                let colour = ARGS + 0x20 + r.next_u32() % 8;
                for k in 0..16 {
                    c.bus.write8(colour + k, r.next_u32() as u8);
                }
                c.bus.write32(crate::difftest::SP, colour);
                for k in 1..4 {
                    c.bus.write32(crate::difftest::SP + 8 * k, r.next_u32() % 4);
                }
                let group = |r: &mut Rng| -> u64 {
                    let v = match r.next_u32() % 5 {
                        0 => 11,
                        1 => 10 + r.next_u32() % 10,
                        2 => 1 + 10 * (r.next_u32() % 10),
                        3 => r.next_u32() % 100,
                        _ => r.next_u32() % 10,
                    };
                    v as u64
                };
                c.g[A0][0] = HUD as u64;
                c.g[A1][0] = group(&mut r);
                c.g[A2][0] = group(&mut r);
                c.g[A3][0] = group(&mut r);
                c.g[T0][0] = group(&mut r);
                c.g[T1][0] = (r.next_u32() % 8) as u64;
                c.g[T2][0] = ARGS as u64;
                c.g[T3][0] = (ARGS + 0x10) as u64;
            },
        );
    }

    pub(crate) use crate::game::visualfx::boardwakefx::tests::oc238_uf;

    pub(crate) fn oc238_cstr(c: &mut Cpu, at: u32, s: &[u8]) {
        for (i, b) in s.iter().enumerate() {
            c.bus.write8(at + i as u32, *b);
        }
        c.bus.write8(at + s.len() as u32, 0);
    }

    /// HUD_DrawTimeElem: element definitions with random positions, scales,
    /// colours and alignments; with and without scale multiplier, position
    /// offset and caller colour; the real HUD_DrawTime behind it (the HUD
    /// fixture of its own test: font renderer whose DrawText is a fake that
    /// may unwind).
    #[test]
    fn hud_draw_time_elem_matches() {
        use crate::game::fe::ovstatehud::hud_time::*;
        const HUD: u32 = DATA + 0x1_0000;
        const FONT_AT: u32 = DATA + 0x1_1000;
        const VT: u32 = DATA + 0x1_2000;
        const ARGS: u32 = DATA + 0x1_3000;
        const DEFS: u32 = DATA + 0x1_4000;
        covered(
            ee::s04::f_001f16c0__generated,
            hud_draw_time_elem,
            200,
            &|c, seed| {
                let mut r = machine(c, seed, 0x1f_16c0, 6);
                c.pc = 0x001f_16c0;
                for off in (0..0x100).step_by(8) {
                    c.bus.write16(VT + off, ((r.next_u32() % 16) * 4) as u16);
                    c.bus.write32(VT + off + 4, FAKE + 2 * off);
                }
                let rend = DATA + 0x1_8000;
                c.bus.write32(GAME_GP + 0x2a90, rend);
                c.bus
                    .write32(rend + 0x10d8, VT - 0x280 + 8 * (r.next_u32() % 8));
                let state = DATA + 0x1_c000 + 4 * (r.next_u32() % 16);
                c.bus.write32(rend + 0xe84, state);
                fill(c, &mut r, state & !0xf, 0x20);
                // The font.
                fill(c, &mut r, FONT_AT, 0x20);
                for i in 0..8 {
                    c.bus.write32(
                        FONT_AT + 0x18 + 4 * i,
                        oc238_uf(&mut r, 0.5, 30.0).to_bits(),
                    );
                }
                for i in 0..2 {
                    let v = if r.next_u32() % 2 == 0 { 0 } else { r.f32(3.0) };
                    c.bus.write32(FONT_AT + 0x28 + 4 * i, v);
                }
                c.bus.write32(FONT_AT + FONT_LINES, 1 + r.next_u32() % 3);
                let codes = DATA + 0x3000;
                let n = 1 + r.next_u32() % 40;
                let mut code = 0;
                for i in 0..n {
                    code += 1 + r.next_u32() % 6;
                    c.bus.write16(codes + 2 * i, code as u16);
                }
                fill(c, &mut r, DATA + 0x4000, 0x400);
                c.bus.write32(FONT_AT, n);
                c.bus.write32(FONT_AT + 4, codes);
                c.bus
                    .write32(FONT_AT + 8, DATA + 0x4000 + 12 * (r.next_u32() % 8));
                c.bus.write32(FONT_AT + 0xc, r.next_u32() % 64);
                c.bus.write32(FONT_AT + 0x10, 64 + r.next_u32() % 128);
                // The HUD.
                fill(c, &mut r, HUD + 0x160, 0x8);
                for off in [SEP_W, DIGIT_W, SIGN_ADVANCE, ONE_W] {
                    c.bus
                        .write32(HUD + off, oc238_uf(&mut r, 1.0, 24.0).to_bits());
                }
                c.bus.write32(HUD + FONT, FONT_AT);
                c.bus.write32(HUD + SEPARATOR, ARGS + 0x100);
                oc238_cstr(c, ARGS + 0x100, b":");
                oc238_cstr(c, STR_PLUS, b"+");
                oc238_cstr(c, STR_MINUS, b"-");
                oc238_cstr(c, FMT_TWO_DIGITS, b"%02d");
                oc238_cstr(c, FMT_FRACTION, b".%02d");
                // Element definitions: pos (s16), scale, colour, alignment.
                for i in 0..4 {
                    let d = DEFS + 0x24 * i;
                    fill(c, &mut r, d, 9);
                    c.bus.write16(d, (r.next_u32() % 600) as u16);
                    c.bus.write16(d + 2, (r.next_u32() % 400) as u16);
                    c.bus.write32(d + 8, oc238_uf(&mut r, 0.25, 2.0).to_bits());
                    c.bus
                        .write32(d + 0xc, oc238_uf(&mut r, 0.25, 2.0).to_bits());
                    c.bus.write8(d + 0x20, (r.next_u32() % 4) as u8);
                    c.bus.write8(d + 0x21, (r.next_u32() % 4) as u8);
                }
                // Optional scale multiplier, position offset, colour.
                let opt = |c: &mut Cpu, r: &mut Rng, on: bool, at: u32| -> u32 {
                    if on {
                        for k in 0..4 {
                            c.bus.write32(at + 4 * k, oc238_uf(r, 0.5, 2.0).to_bits());
                        }
                        at
                    } else {
                        0
                    }
                };
                let scale_mul = opt(c, &mut r, seed % 2 == 0, ARGS + 0x40);
                let pos_off = opt(c, &mut r, seed % 3 == 0, ARGS + 0x50);
                let colour = if seed % 4 < 2 {
                    let at = ARGS + 0x60 + r.next_u32() % 8;
                    for k in 0..16 {
                        c.bus.write8(at + k, r.next_u32() as u8);
                    }
                    at
                } else {
                    0
                };
                let sp0 = crate::difftest::SP;
                c.bus.write32(sp0, r.next_u32() % 4);
                c.bus.write32(sp0 + 0x8, scale_mul);
                c.bus.write32(sp0 + 0x10, pos_off);
                c.bus.write32(sp0 + 0x18, colour);
                let group = |r: &mut Rng| -> u64 {
                    let v = match r.next_u32() % 5 {
                        0 => 11,
                        1 => 10 + r.next_u32() % 10,
                        2 => 1 + 10 * (r.next_u32() % 10),
                        3 => r.next_u32() % 100,
                        _ => r.next_u32() % 10,
                    };
                    v as u64
                };
                c.g[A0][0] = HUD as u64;
                c.g[A1][0] = group(&mut r);
                c.g[A2][0] = group(&mut r);
                c.g[A3][0] = group(&mut r);
                c.g[T0][0] = group(&mut r);
                c.g[T1][0] = (r.next_u32() % 8) as u64;
                c.g[T2][0] = DEFS as u64;
                c.g[T3][0] = (r.next_u32() % 4) as u64;
            },
        );
    }

    /// `HUD_DrawPanelSegment`: heights below and above 72 (4 or 8
    /// vertices), random colours, position and texture coordinates; the
    /// renderer's strip slot is a fake (some calls unwind).
    #[test]
    fn hud_draw_panel_segment_matches() {
        use super::hud_seg::*;
        use crate::difftest::fakes::{covered, machine, FAKE};
        use crate::difftest::GAME_GP;
        covered(
            ee::s05::f_0021ea00__generated,
            hud_draw_panel_segment,
            200,
            &|c, seed| {
                let mut r = machine(c, seed, 0x0021_ea00, 1);
                c.pc = 0x0021_ea00;
                let (colour, pos, renderer, vt) = (DATA, DATA + 0x20, DATA + 0x1000, DATA + 0x3000);
                c.bus.write32(GAME_GP - RENDERER_GP, renderer);
                c.bus.write32(renderer + RENDERER_VT, vt);
                let delta = (r.next_u32() as i16 as i32 % 64) & !3;
                c.bus.write16(vt + VT_DRAW_STRIP, delta as u16);
                c.bus.write32(vt + VT_DRAW_STRIP + 4, FAKE);
                for i in 0..4 {
                    let ch = (r.next_u32() % 1000) as f32 / 500.0;
                    c.bus.write32(colour + 4 * i, ch.to_bits());
                }
                c.bus.write32(pos, r.f32(640.0));
                c.bus.write32(pos + 4, r.f32(480.0));
                c.g[A1][0] = sx(colour);
                c.g[A2][0] = sx(pos);
                c.f[12] = ((r.next_u32() % 400) as f32 / 2.0).to_bits();
                c.f[13] = match seed % 4 {
                    0 => 72.0f32.to_bits(),
                    1 => ((r.next_u32() % 72) as f32).to_bits(),
                    _ => (72.5 + (r.next_u32() % 300) as f32).to_bits(),
                };
                for f in 14..18 {
                    c.f[f] = r.f32(1.0);
                }
            },
        );
    }

    pub(crate) fn rider_ind_f(x: f32) -> u32 {
        x.to_bits()
    }

    pub(crate) fn rider_ind_uf(r: &mut Rng, lo: f32, hi: f32) -> f32 {
        lo + (r.next_u32() as f32 / u32::MAX as f32) * (hi - lo)
    }

    /// A HUD element at `e`: position, size (sometimes <= 0: the texture's
    /// size is used), scale, colour, alignment and row.
    pub(crate) fn rider_ind_elem(c: &mut Cpu, r: &mut Rng, e: u32) {
        c.bus.write16(e, (r.next_u32() % 640) as u16);
        c.bus.write16(e + 2, (r.next_u32() % 448) as u16);
        c.bus
            .write16(e + 4, ((r.next_u32() % 80) as i16 - 12) as u16);
        c.bus
            .write16(e + 6, ((r.next_u32() % 80) as i16 - 12) as u16);
        c.bus.write32(e + 8, rider_ind_f(rider_ind_uf(r, 0.5, 2.0)));
        c.bus
            .write32(e + 0xc, rider_ind_f(rider_ind_uf(r, 0.5, 2.0)));
        for k in 0..4 {
            c.bus
                .write32(e + 0x10 + 4 * k, rider_ind_f(rider_ind_uf(r, 0.0, 1.0)));
        }
        c.bus.write8(e + 0x20, (r.next_u32() % 3) as u8);
        c.bus.write8(e + 0x21, (r.next_u32() % 3) as u8);
        c.bus.write8(e + 0x22, (r.next_u32() % 8) as u8);
    }

    use crate::difftest::fakes::LOG_RESULTS;

    use crate::difftest::fakes::vtable;

    use crate::difftest::fakes::fall_back;
    use crate::difftest::fakes::hook;

    pub(crate) use crate::game::ai::rider::tests::oc396_fake;
    pub(crate) use crate::game::ai::rider::tests::oc396_fake_call;
    pub(crate) use crate::game::ai::rider::tests::OC396_CTRL;
    pub(crate) use crate::game::ai::rider::tests::OC396_MAGIC;
    pub(crate) use crate::game::ai::rider::tests::OC396_RET;
    pub(crate) use crate::game::fe::feridermanager::tests::put_str_oc396;
    use std::ptr::addr_of_mut;
    use std::sync::atomic::AtomicUsize;

    /// The fading text box against the generated body: the slide-in from
    /// the bottom and from the side, all three alignments, 0-4 lines with
    /// the first, lit and dimmed colours, the renderer and `Font_DrawText`'s
    /// vtable calls faked (some unwinding).
    #[test]
    fn hud_draw_fading_text_matches() {
        use fading_text::*;
        check(
            ee::s05::f_002204a0__generated,
            hud_draw_fading_text,
            300,
            &|c, seed| {
                let mut r = machine(c, seed, 0x2204a0, 8);
                c.pc = 0x0022_04a0;
                let hud = DATA;
                let elems = DATA + 0x1000;
                let text_a = DATA + 0x2000;
                let text_b = DATA + 0x2100;
                let screen = DATA + 0x2200;
                let draw = DATA + 0x2300;
                let sprites = DATA + 0x2400;
                let g = DATA + 0x3000;
                let vt = DATA + 0x4000;
                // The game object G (gp-0x854, also Font_DrawText's gp+0x2a90):
                // the renderer vtable (+0x10d8) and the draw state (+0xe84).
                c.bus.write32(GAME_GP.wrapping_sub(0x854), g);
                c.bus.write32(GAME_GP.wrapping_add(0x2a90), g);
                c.bus.write32(g + 0x10d8, vt);
                c.bus.write32(g + 0xe84, draw);
                c.bus.write32(draw + 8, r.next_u32());
                for (i, off) in [0x150u32, 0x238, 0x280].into_iter().enumerate() {
                    let delta = (r.next_u32() as i16 as i32 & !3 & 0xff) as u16;
                    c.bus.write16(vt + off, delta);
                    c.bus.write32(vt + off + 4, FAKE + 0x10 * i as u32);
                }
                // The first call returns the screen (scale at +8).
                c.bus.write32(LOG_RESULTS, screen);
                c.bus.write32(screen + 8, f(uf(&mut r, 0.5, 2.0)));
                // Static colours and scale constants.
                for base in [COLOUR_FIRST, COLOUR_LIT, COLOUR_DIM] {
                    for k in 0..4 {
                        c.bus.write32(base + 4 * k, f(uf(&mut r, 0.0, 1.0)));
                    }
                }
                c.bus
                    .write32(GAME_GP.wrapping_sub(0x530c), f(uf(&mut r, 0.5, 1.5)));
                c.bus
                    .write32(GAME_GP.wrapping_sub(0x5308), f(uf(&mut r, 0.0, 10.0)));
                // The element: position, size, scale, colour, alignment, row.
                let e = elems + ELEM;
                c.bus.write16(e, (r.next_u32() % 640) as u16);
                c.bus.write16(e + 2, (r.next_u32() % 448) as u16);
                c.bus.write16(e + 4, (r.next_u32() % 300) as u16);
                c.bus.write16(e + 6, (r.next_u32() % 200) as u16);
                c.bus.write32(e + 8, f(uf(&mut r, 0.5, 2.0)));
                c.bus.write32(e + 0xc, f(uf(&mut r, 0.5, 2.0)));
                for k in 0..4 {
                    c.bus.write32(e + 0x10 + 4 * k, f(uf(&mut r, 0.0, 1.0)));
                }
                c.bus.write8(e + 0x20, ((seed / 2 % 3) as i8 - 1) as u8);
                c.bus.write8(e + 0x21, ((r.next_u32() % 3) as i8 - 1) as u8);
                c.bus.write8(e + 0x22, (r.next_u32() % 8) as u8);
                // The HUD.
                let fade = if seed % 3 == 0 {
                    uf(&mut r, 1.0, 2.0)
                } else {
                    uf(&mut r, 0.0, 1.0)
                };
                c.bus.write32(hud + FADE, f(fade));
                c.bus.write32(hud + ALPHA, f(uf(&mut r, 0.0, 1.0)));
                let lines = if seed % 7 == 0 {
                    0
                } else {
                    1 + r.next_u32() % 4
                };
                c.bus.write32(hud + LINE_COUNT, lines);
                c.bus
                    .write32(hud + LIT_LINES, (r.next_u32() % 5).wrapping_sub(1));
                c.bus.write32(hud + BOX_SIZE, f(uf(&mut r, 60.0, 300.0)));
                c.bus
                    .write32(hud + BOX_SIZE + 4, f(uf(&mut r, 20.0, 200.0)));
                for i in 0..4 {
                    let l = hud + LINES + LINE_STRIDE * i;
                    c.bus.write8(l, b'A' + i as u8);
                    c.bus.write8(l + 1, 0);
                    c.bus.write32(
                        hud + LINE_WIDTH + LINE_STRIDE * i,
                        f(uf(&mut r, 0.0, 200.0)),
                    );
                    c.bus.write32(
                        hud + LINE_HEIGHT + LINE_STRIDE * i,
                        f(uf(&mut r, 5.0, 30.0)),
                    );
                }
                c.bus.write32(hud + TEXT_B, text_b);
                c.bus.write32(hud + TEXT_A, text_a);
                for t in [text_a, text_b] {
                    for k in 0..10 {
                        c.bus.write32(t + 0x18 + 4 * k, f(uf(&mut r, 0.0, 2.0)));
                    }
                    c.bus.write32(t + 0x60, r.next_u32());
                }
                for i in 0..3 {
                    let s = sprites + 0x40 * i;
                    c.bus.write32(hud + SPRITES + 0x50 + 4 * i, s);
                    c.bus.write32(s, r.next_u32());
                    for k in 0..4 {
                        c.bus.write32(s + 0xc + 4 * k, f(uf(&mut r, 0.0, 1.0)));
                    }
                }
                c.g[A0][0] = sx(hud);
                c.g[A1][0] = sx(elems);
                c.g[A2][0] = if seed % 2 == 0 {
                    0
                } else {
                    r.next_u32() as u64 | 1
                };
            },
        );
    }

    /// HUD_DrawPipMeter: 0..5 pips, aligned (the real HUD_AlignElemPos) or
    /// centred on a position, with or without a scale, with or without a
    /// texture (the real HUD_DrawSprite returns early); the sprite draw is a
    /// fake renderer method.
    #[test]
    fn hud_draw_pip_meter_matches() {
        check(
            ee::s05::f_0021f338__generated,
            hud_draw_pip_meter,
            300,
            &|c, seed| {
                let mut r = machine(c, seed, 0x21f338, 6);
                c.pc = 0x0021_f338;
                let (hud, obj) = (DATA, DATA + 0x1000);
                let (pos, scale) = (DATA + 0x2000, DATA + 0x2100);
                let tex = DATA + 0x4000;
                c.g[A0][0] = sx(hud);
                c.g[A1][0] = sx(obj);
                c.g[A2][0] = sx(seed % 6);
                c.g[A3][0] = sx(r.next_u32() % 3);
                c.g[T0][0] = if seed % 3 == 0 { 0 } else { sx(pos) };
                c.g[T1][0] = if seed % 4 == 0 { 0 } else { sx(scale) };
                c.f[12] = r.f32(1.0);
                for k in 0..0x28u32 {
                    c.bus.write32(HUD_PIP_COLOURS + 4 * k, r.f32(1.0));
                }
                crate::game::fe::ovstatehud::tests::rider_ind_elem(c, &mut r, obj + 0x240);
                c.bus.write32(pos, r.f32(300.0));
                c.bus.write32(pos + 4, r.f32(300.0));
                c.bus.write32(scale, r.f32(2.0));
                c.bus.write32(scale + 4, r.f32(2.0));
                c.bus
                    .write32(hud + 0x4a0, if seed % 5 == 0 { 0 } else { tex });
                c.bus.write32(tex, r.next_u32() % 64);
                for j in 1..8 {
                    c.bus.write32(tex + 4 * j, r.f32(64.0));
                }
                // The renderer (gp-0x854): draw state and a fake sprite method.
                let renderer = DATA + 0x6000;
                c.bus.write32(GAME_GP.wrapping_sub(0x854), renderer);
                c.bus.write32(renderer + 0xe84, DATA + 0x7800);
                c.bus.write32(DATA + 0x7800 + 8, r.next_u32());
                let vt = vtable(c, &mut r, &[0x238]);
                c.bus.write32(renderer + 0x10d8, vt);
            },
        );
    }

    /// HUD_DrawTextLerp: two random elements, an empty string (the real
    /// MeasureText), with or without a scale multiplier, position offset,
    /// rectangle and colour, alignments given or 0x7f (the elements'), t in
    /// [0, 1]; the real HUD element getters, AlignElemPos and DrawText (its
    /// renderer method a fake).
    #[test]
    fn hud_draw_text_lerp_matches() {
        check(
            ee::s04::f_001f1e28__generated,
            hud_draw_text_lerp,
            300,
            &|c, seed| {
                let mut r = machine(c, seed, 0x1f1e28, 2);
                c.pc = 0x001f_1e28;
                let ctx = DATA;
                let font = DATA + 0x1000;
                let defs = DATA + 0x2000;
                let text = DATA + 0x3000;
                let mul = DATA + 0x3100;
                let off = DATA + 0x3200;
                let colour = DATA + 0x3300;
                let rect = DATA + 0x3400;
                let caller = crate::difftest::SP;
                for k in 0..0x40u32 {
                    c.bus.write32(ctx + 4 * k, r.f32(100.0));
                }
                for k in 0..0x20u32 {
                    c.bus.write32(font + 4 * k, r.f32(4.0));
                }
                for i in 0..27u32 {
                    crate::game::fe::ovstatehud::tests::rider_ind_elem(c, &mut r, defs + 0x24 * i);
                }
                let (i1, i2) = (r.next_u32() % 6, r.next_u32() % 6);
                c.g[A0][0] = sx(ctx);
                c.g[A1][0] = sx(font);
                c.g[A2][0] = sx(defs);
                c.g[A3][0] = sx(i1);
                c.g[T0][0] = sx(i2);
                c.g[T1][0] = sx(text);
                c.g[T2][0] = sx(r.next_u32() % 3);
                c.g[T3][0] = if seed % 3 == 0 { 0 } else { sx(mul) };
                c.f[12] = (((r.next_u32() % 1001) as f32) / 1000.0).to_bits();
                c.bus.write32(mul, r.f32(2.0));
                c.bus.write32(mul + 4, r.f32(2.0));
                c.bus.write32(off, r.f32(50.0));
                c.bus.write32(off + 4, r.f32(50.0));
                for k in 0..4 {
                    c.bus.write32(colour + 4 * k, r.f32(1.0));
                }
                // The stack arguments.
                c.bus.write32(caller, if seed % 4 == 0 { 0 } else { off });
                c.bus
                    .write32(caller + 8, if seed % 2 == 0 { 0 } else { colour });
                c.bus
                    .write32(caller + 0x10, if seed % 5 == 0 { 0 } else { rect });
                let align = |r: &mut Rng, s: u32| if s % 3 == 0 { 0x7f } else { r.next_u32() % 3 };
                let a = align(&mut r, seed / 2);
                let v = align(&mut r, seed / 3);
                c.bus.write32(caller + 0x18, a);
                c.bus.write32(caller + 0x20, v);
                // Renderers: the draw state (gp-0x854) and the font's (gp+0x2a90).
                let renderer = DATA + 0x6000;
                c.bus.write32(GAME_GP.wrapping_sub(0x854), renderer);
                c.bus.write32(GAME_GP + 0x2a90, renderer);
                c.bus.write32(renderer + 0xe84, DATA + 0x7800);
                c.bus.write32(DATA + 0x7800 + 8, r.next_u32());
                let vt = vtable(c, &mut r, &[0x288]);
                c.bus.write32(renderer + 0x10d8, vt);
            },
        );
    }

    /// `HUD_DrawControlHint`: with and without the icon (control map 0 or
    /// another: both text slots, empty), both caps, middle piece on and off
    /// (`bar->count` <= 0 / > 0), fill <= 0 (no fill) or positive, the
    /// fill margins set or still to initialise. The BE interface method and
    /// the renderer's draw slot are fakes (some calls unwind).
    #[test]
    fn hud_draw_control_hint_matches() {
        covered(
            ee::s05::f_0021d9a0__generated,
            hud_draw_control_hint,
            250,
            &|c, seed| {
                let mut r = machine(c, seed, 0x0021_d9a0, 6);
                let (hud, elems, bar, scale) = (DATA, DATA + 0x2000, DATA + 0x3000, DATA + 0x3010);
                // The HUD's sprites 0x10..0x13: texture id and UV rectangle.
                for k in 0x10..0x14u32 {
                    let sprite = DATA + 0x4000 + 0x40 * k;
                    c.bus
                        .write32(hud + HUD_CONTROL_HINT_SPRITES + 4 * k, sprite);
                    c.bus.write32(sprite, r.next_u32() % 64);
                    for j in 1..8 {
                        c.bus
                            .write32(sprite + 4 * j, rider_ind_f(rider_ind_uf(&mut r, 0.0, 64.0)));
                    }
                }
                // Icon text slots without text: HUD_DrawIconText returns at once.
                c.bus.write32(hud + HUD_CONTROL_HINT_ICON_TEXT + 0x18, 0);
                c.bus
                    .write32(hud + HUD_CONTROL_HINT_ICON_TEXT_ALT + 0x18, 0);
                // players[idx].rider -> player slot -> control map byte.
                let idx = seed % 2;
                let rider = r.next_u32() % 4;
                c.bus.write32(
                    hud + HUD_CONTROL_HINT_PLAYER_STRIDE * idx + HUD_CONTROL_HINT_PLAYER_RIDER,
                    rider,
                );
                let slot = r.next_u32() % 4;
                c.bus.write32(0x0053_05b0 + 4 * rider, slot);
                let map = if seed % 3 == 0 {
                    0
                } else {
                    1 + r.next_u32() % 3
                };
                c.bus.write8(0x0053_4fe0 + 0x1c * slot + 0x13, map as u8);
                // The gauge and icon elements (with their align/row bytes).
                rider_ind_elem(c, &mut r, elems + HUD_CONTROL_HINT_GAUGE_ELEM);
                rider_ind_elem(c, &mut r, elems + HUD_CONTROL_HINT_ICON_ELEM);
                // The bar: segment scale and middle count.
                c.bus
                    .write32(bar, rider_ind_f(rider_ind_uf(&mut r, 0.2, 2.0)));
                let count = match seed % 4 {
                    0 => 0,
                    1 => (r.next_u32() % 5) as i32 - 5,
                    _ => 1 + (r.next_u32() % 8) as i32,
                };
                c.bus.write32(bar + 4, count as u32);
                for i in 0..2 {
                    c.bus
                        .write32(scale + 4 * i, rider_ind_f(rider_ind_uf(&mut r, 0.5, 2.0)));
                }
                // Fill colour and the margins (set, or still to initialise).
                for i in 0..4 {
                    c.bus.write32(
                        HUD_CONTROL_HINT_FILL_COLOUR + 4 * i,
                        rider_ind_f(rider_ind_uf(&mut r, 0.0, 1.0)),
                    );
                }
                let init = if seed % 5 == 0 { 0 } else { 1 };
                c.bus.write32(
                    GAME_GP.wrapping_add(HUD_CONTROL_HINT_MARGIN_INIT as u32),
                    init,
                );
                for off in [HUD_CONTROL_HINT_MARGIN_X, HUD_CONTROL_HINT_MARGIN_Y] {
                    c.bus.write32(
                        GAME_GP.wrapping_add(off as u32),
                        rider_ind_f(rider_ind_uf(&mut r, 0.0, 6.0)),
                    );
                }
                // Renderer (gp-0x854): draw state (+0xe84) and the vtable
                // (+0x10d8) whose slot 0x238 is a fake.
                let (renderer, state, vt) = (DATA + 0x6000, DATA + 0x7800, DATA + 0x7000);
                c.bus.write32(GAME_GP.wrapping_sub(0x854), renderer);
                c.bus.write32(renderer + 0xe84, state);
                c.bus.write32(state + 8, r.next_u32());
                c.bus.write32(renderer + 0x10d8, vt);
                let delta = (r.next_u32() as i16 as i32 % 64) & !3;
                c.bus.write16(vt + 0x238, delta as u16);
                c.bus.write32(vt + 0x23c, FAKE);
                // BELibrary and its interface (a fake method).
                c.bus
                    .write32(GAME_GP.wrapping_sub(0x1f04), DATA + 0x30_0000);
                c.bus.write32(GAME_GP.wrapping_sub(0x1efc), 0);
                c.bus.write32(0x0053_08a8, DATA + 0x5000);
                c.bus.write32(DATA + 0x5004, DATA + 0x5100);
                c.bus.write16(DATA + 0x5100 + 8, 0);
                c.bus.write32(DATA + 0x5100 + 0xc, FAKE);
                // Arguments.
                c.g[A0][0] = sx(hud);
                c.g[A1][0] = sx(elems);
                c.g[A2][0] = sx(bar);
                c.g[A3][0] = idx as u64;
                c.g[T0][0] = if seed % 3 == 1 {
                    0
                } else {
                    1 + (r.next_u32() % 4) as u64
                };
                c.g[T1][0] = sx(scale);
                let fill = match seed % 6 {
                    0 => 0.0,
                    1 => -rider_ind_uf(&mut r, 0.01, 1.0),
                    _ => rider_ind_uf(&mut r, 0.01, 1.0),
                };
                c.f[12] = rider_ind_f(fill);
                c.f[13] = rider_ind_f(rider_ind_uf(&mut r, 0.0, 1.0));
                c.pc = 0x0021_d9a0;
            },
        );
    }

    oc396_fake!(
        oc396_fake_elem_size,
        OC396_PREV_ELEM_SIZE,
        0x001e_9220,
        ee::s04::f_001e9220__generated
    );

    oc396_fake!(
        oc396_fake_elem_pos,
        OC396_PREV_ELEM_POS,
        0x001e_91f8,
        ee::s04::f_001e91f8__generated
    );

    oc396_fake!(
        oc396_fake_elem_scale,
        OC396_PREV_ELEM_SCALE,
        0x001e_9290,
        ee::s04::f_001e9290__generated
    );

    oc396_fake!(
        oc396_fake_elem_color,
        OC396_PREV_ELEM_COLOR,
        0x001e_91a8,
        ee::s04::f_001e91a8__generated
    );

    oc396_fake!(
        oc396_fake_measure_text,
        OC396_PREV_MEASURE_TEXT,
        0x0039_1fb0,
        ee::s12::f_00391fb0__generated
    );

    oc396_fake!(
        oc396_fake_draw_text,
        OC396_PREV_DRAW_TEXT,
        0x0039_1cb0,
        ee::s12::f_00391cb0__generated
    );

    /// Wrapped HUD text with the element queries and the font's measure and
    /// draw faked, the real line splitter on a simple fixed-width font: a few
    /// strings (one to three lines, none), every alignment, mirrored or not,
    /// with or without the rectangle.
    #[test]
    fn hud_draw_wrapped_text_matches() {
        hook(
            addr_of_mut!(ee::s04::OVERRIDE_001E9220),
            oc396_fake_elem_size,
            &OC396_PREV_ELEM_SIZE,
        );
        hook(
            addr_of_mut!(ee::s04::OVERRIDE_001E91F8),
            oc396_fake_elem_pos,
            &OC396_PREV_ELEM_POS,
        );
        hook(
            addr_of_mut!(ee::s04::OVERRIDE_001E9290),
            oc396_fake_elem_scale,
            &OC396_PREV_ELEM_SCALE,
        );
        hook(
            addr_of_mut!(ee::s04::OVERRIDE_001E91A8),
            oc396_fake_elem_color,
            &OC396_PREV_ELEM_COLOR,
        );
        hook(
            addr_of_mut!(ee::s12::OVERRIDE_00391FB0),
            oc396_fake_measure_text,
            &OC396_PREV_MEASURE_TEXT,
        );
        hook(
            addr_of_mut!(ee::s12::OVERRIDE_00391CB0),
            oc396_fake_draw_text,
            &OC396_PREV_DRAW_TEXT,
        );
        const TEXTS: &[&[u8]] = &[
            b"HELLO WORLD",
            b"THE QUICK BROWN FOX JUMPS",
            b"A",
            b"",
            b"VERYLONGWORDWITHOUTSPACES",
            b"  LEADING SPACES",
            b"ONE TWO THREE FOUR FIVE",
        ];
        covered(
            ee::s04::f_001f2aa0__generated,
            hud_draw_wrapped_text,
            300,
            &|c, seed| {
                let mut r = machine(c, seed, 0x001f_2aa0, 10);
                c.pc = 0x001f_2aa0;
                c.bus.write32(OC396_CTRL, OC396_MAGIC);
                for k in 0..8 {
                    let w = (r.next_u32() % 150) as f32;
                    c.bus.write32(OC396_RET + 4 * k, w.to_bits());
                }
                // The element's wrap size, position, scale and colour (the fakes
                // leave the caller's frame as it is).
                let fb = crate::difftest::SP - 0x230;
                put_words(c, fb, &[100.0f32.to_bits(), 20.0f32.to_bits()]);
                put_words(c, fb + 0x10, &[r.f32(300.0), r.f32(200.0)]);
                let sc = [1.0f32, 0.5, 2.0][(r.next_u32() % 3) as usize];
                put_words(c, fb + 0x20, &[sc.to_bits(), 1.0f32.to_bits()]);
                fill(c, &mut r, fb + 0x130, 4);
                // The font: chars 0x20..0x7e, 6 wide, advance 8.
                let this = DATA + 0x100;
                let font = DATA + 0x1000;
                let glyphs = DATA + 0x2000;
                c.bus.write32(this + 0x428, font);
                put_words(c, font, &[0x5f, glyphs, 0, 0x20, 0x7e, 12]);
                c.bus.write32(font + 0x28, 0);
                c.bus.write32(font + 0x30, 1.0f32.to_bits());
                c.bus.write32(font + 0x34, 1.5f32.to_bits());
                for ch in 0..0x5f {
                    let g = glyphs + 12 * ch;
                    c.bus.write8(g + 2, 6);
                    c.bus.write8(g + 8, 8);
                    c.bus.write8(g + 9, 0);
                }
                let defs = DATA + 0x3000;
                let idx = r.next_u32() % 3;
                let d = defs + 0x24 * idx;
                c.bus.write8(d + 0x20, [0xffu8, 0, 1][(seed % 3) as usize]);
                c.bus
                    .write8(d + 0x21, [0u8, 1, 0xff][(seed / 3 % 3) as usize]);
                c.bus.write8(d + 0x22, r.next_u32() as u8);
                let gr = DATA + 0x6000;
                c.bus.write32(GAME_GP - 0x854, gr);
                c.bus.write32(gr + 0xe84, DATA + 0x6100);
                c.bus.write32(DATA + 0x6108, r.next_u32());
                let text = DATA + 0x4000;
                put_str_oc396(c, text, TEXTS[(seed / 9) as usize % TEXTS.len()]);
                let rect = DATA + 0x5000;
                fill(c, &mut r, rect, 4);
                c.g[A0][0] = sx(this);
                c.g[A1][0] = sx(font);
                c.g[A2][0] = sx(defs);
                c.g[A3][0] = idx as u64;
                c.g[T0][0] = if seed % 13 == 0 { 0 } else { sx(text) };
                c.g[T1][0] = (seed % 4) as u64;
                c.g[T2][0] = if seed % 5 == 0 { 0 } else { sx(rect) };
            },
        );
    }

    use crate::difftest::fakes;

    pub(crate) use crate::game::sound::asyncsys::tests::oc738_install_fakes;
    pub(crate) use crate::game::sound::asyncsys::tests::oc738_machine;

    /// `HUD_DrawOptionIconText`: the option struct's mode word (the 0x300000
    /// bits equal 0x200000 or not), script playing or not, and progress on
    /// both sides of 0.5. The last callee (`HUD_DrawIconText`) is the real
    /// one and returns at once (the message object's text is empty). The
    /// option interface address is constant and 8-byte aligned, so the
    /// unaligned copy is not reachable from here.
    #[test]
    fn hud_draw_option_icon_text_matches() {
        oc738_install_fakes();
        fakes::covered(
            ee::s05::f_00220ad0__generated,
            hud_draw_option_icon_text,
            300,
            &|c, seed| {
                let mut r = oc738_machine(c, seed, 0x22_0ad0, 5);
                let (obj, data, engine) = (DATA + 0x4000, DATA + 0x6000, DATA + 0x3000);
                let (grman, state, font) = (DATA + 0x7000, DATA + 0x8000, DATA + 0x9000);
                fill(c, &mut r, 0x0053_5610, 0xa2);
                let mode = [0u32, 0x0020_0000, 0x0010_0000, 0x0030_0000, r.next_u32()]
                    [(seed % 5) as usize];
                c.bus.write32(0x0053_5610, mode);
                c.bus.write32(GAME_GP.wrapping_sub(0x84c), engine);
                c.bus.write32(engine + 0x504, (seed / 5) % 2);
                c.bus.write32(GAME_GP.wrapping_sub(0x854), grman);
                c.bus.write32(grman + 0xe84, state);
                c.bus.write32(state + 8, r.next_u32());
                c.bus.write32(obj + 0xb50, font);
                for i in 0..3 {
                    c.bus.write8(data + 0xaf4 + i, r.next_u32() as u8);
                }
                c.g[A0][0] = sx(obj);
                c.g[A1][0] = sx(data);
                c.f[12] = [
                    0x3e80_0000u32,
                    0x3f00_0000,
                    0x3f40_0000,
                    0x3f80_0000,
                    0,
                    r.edge_f32(),
                ][((seed / 10) % 6) as usize];
                c.pc = 0x0022_0ad0;
            },
        );
    }

    use crate::difftest::elf_image;
    use crate::difftest::run_generated;

    /// Control words of the `cOVStateHUD1P_Init` fixture (per machine): the
    /// gate for the callee fakes, and the "return -1" flags of the two
    /// texture-size calls.
    pub(crate) const OC751_CTRL: u32 = DATA + 0x20_0000;

    pub(crate) const OC751_MAGIC: u32 = 0x0c75_1d0c;

    /// Values the layout fakes (`HUD_GetElemPos`/`Size`/`Scale`) write.
    pub(crate) const OC751_FLOATS: [f32; 12] = [
        0.0, 1.0, 20.0, 30.0, 54.0, 60.0, 77.0, 100.0, 240.0, 400.0, 640.0, 0.5,
    ];

    /// A fake callee: logs the call like `fakes::fake_call`; the three layout
    /// getters also write a pair of floats through `a1`, so the bar-size
    /// arithmetic of the caller sees varied sizes.
    pub(crate) fn oc751_fake_call(c: &mut Cpu, addr: u32) {
        let out = c.g[A1][0] as u32;
        let ra = c.g[RA][0] as u32;
        let h = fakes::mix(c.cycles ^ (addr as u64) << 20 ^ out as u64);
        fakes::fake_call(c, addr);
        if c.pc == ra && matches!(addr, 0x001e_91f8 | 0x001e_9220 | 0x001e_9290) {
            let x = OC751_FLOATS[(h % 12) as usize];
            let y = OC751_FLOATS[((h >> 8) % 12) as usize];
            c.bus.write32(out, x.to_bits());
            c.bus.write32(out + 4, y.to_bits());
        }
    }

    /// The `miss` hook of the fixture: the texture-size method pointers
    /// (`FAKE + 0x10` width, `FAKE + 0x20` height) return -1 when the flag
    /// word asks for it, to reach the unsigned-conversion paths.
    pub(crate) fn oc751_miss(c: &mut Cpu, target: u32) {
        let ra = c.g[RA][0] as u32;
        fakes::fake_call(c, target);
        let flags = c.bus.read32(OC751_CTRL + 4);
        let neg =
            (target == FAKE + 0x10 && flags & 1 != 0) || (target == FAKE + 0x20 && flags & 2 != 0);
        if c.pc == ra && neg {
            c.g[V0][0] = sx(0xffff_fff0);
        }
    }

    macro_rules! oc751_fakes {
        ($(($fake:ident, $prev:ident, $slot:expr, $gen:expr, $addr:expr)),* $(,)?) => {
            $(
                static $prev: AtomicUsize = AtomicUsize::new(0);
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(OC751_CTRL) != OC751_MAGIC {
                        return fakes::fall_back(c, &$prev, $gen);
                    }
                    oc751_fake_call(c, $addr);
                }
            )*
            pub(crate) fn oc751_install_fakes() {
                use std::ptr::addr_of_mut;
                $( fakes::hook(addr_of_mut!($slot), $fake, &$prev); )*
            }
        };
    }

    oc751_fakes!(
        (
            oc751_fake_317670,
            OC751_PREV_317670,
            ee::s10::OVERRIDE_00317670,
            ee::s10::f_00317670__generated,
            0x0031_7670
        ),
        (
            oc751_fake_3177f0,
            OC751_PREV_3177F0,
            ee::s10::OVERRIDE_003177F0,
            ee::s10::f_003177f0__generated,
            0x0031_77f0
        ),
        (
            oc751_fake_398380,
            OC751_PREV_398380,
            ee::s13::OVERRIDE_00398380,
            ee::s13::f_00398380__generated,
            0x0039_8380
        ),
        (
            oc751_fake_3983f0,
            OC751_PREV_3983F0,
            ee::s13::OVERRIDE_003983F0,
            ee::s13::f_003983f0__generated,
            0x0039_83f0
        ),
        (
            oc751_fake_20eb50,
            OC751_PREV_20EB50,
            ee::s05::OVERRIDE_0020EB50,
            ee::s05::f_0020eb50__generated,
            0x0020_eb50
        ),
        (
            oc751_fake_14dc80,
            OC751_PREV_14DC80,
            ee::s01::OVERRIDE_0014DC80,
            ee::s01::f_0014dc80__generated,
            0x0014_dc80
        ),
        (
            oc751_fake_14dd58,
            OC751_PREV_14DD58,
            ee::s01::OVERRIDE_0014DD58,
            ee::s01::f_0014dd58__generated,
            0x0014_dd58
        ),
        (
            oc751_fake_391fb0,
            OC751_PREV_391FB0,
            ee::s12::OVERRIDE_00391FB0,
            ee::s12::f_00391fb0__generated,
            0x0039_1fb0
        ),
        (
            oc751_fake_3dca40,
            OC751_PREV_3DCA40,
            ee::s14::OVERRIDE_003DCA40,
            ee::s14::f_003dca40__generated,
            0x003d_ca40
        ),
        (
            oc751_fake_3dc9f8,
            OC751_PREV_3DC9F8,
            ee::s14::OVERRIDE_003DC9F8,
            ee::s14::f_003dc9f8__generated,
            0x003d_c9f8
        ),
        (
            oc751_fake_1e9220,
            OC751_PREV_1E9220,
            ee::s04::OVERRIDE_001E9220,
            ee::s04::f_001e9220__generated,
            0x001e_9220
        ),
        (
            oc751_fake_1e9290,
            OC751_PREV_1E9290,
            ee::s04::OVERRIDE_001E9290,
            ee::s04::f_001e9290__generated,
            0x001e_9290
        ),
        (
            oc751_fake_1e91f8,
            OC751_PREV_1E91F8,
            ee::s04::OVERRIDE_001E91F8,
            ee::s04::f_001e91f8__generated,
            0x001e_91f8
        ),
        (
            oc751_fake_1f10f8,
            OC751_PREV_1F10F8,
            ee::s04::OVERRIDE_001F10F8,
            ee::s04::f_001f10f8__generated,
            0x001f_10f8
        ),
        (
            oc751_fake_1e94e0,
            OC751_PREV_1E94E0,
            ee::s04::OVERRIDE_001E94E0,
            ee::s04::f_001e94e0__generated,
            0x001e_94e0
        ),
        (
            oc751_fake_1e9540,
            OC751_PREV_1E9540,
            ee::s04::OVERRIDE_001E9540,
            ee::s04::f_001e9540__generated,
            0x001e_9540
        ),
    );

    /// Fixture objects (all inside `DATA`, clear of the fakes' log).
    pub(crate) const OC751_HUD: u32 = DATA + 0x5_0000;

    pub(crate) const OC751_ENGINE: u32 = DATA + 0x5_2000;

    pub(crate) const OC751_WORLD: u32 = DATA + 0x6_0000;

    pub(crate) const OC751_RM: u32 = DATA + 0x6_1000;

    pub(crate) const OC751_RACE: u32 = DATA + 0x6_2000;

    pub(crate) const OC751_RIDER: u32 = DATA + 0x6_3000;

    pub(crate) const OC751_RIDER_CHAR: u32 = DATA + 0x6_4000;

    pub(crate) const OC751_BEING_VT: u32 = DATA + 0x6_8000;

    pub(crate) const OC751_LOCALE: u32 = DATA + 0x6_9000;

    pub(crate) const OC751_LOCALE_VT: u32 = DATA + 0x6_9100;

    pub(crate) const OC751_APP: u32 = DATA + 0x7_0000;

    pub(crate) const OC751_GFX: u32 = DATA + 0x7_2000;

    /// `gTextPictDB`: 0x24-byte entries, hash 0 ends the table.
    pub(crate) const OC751_PICT_DB: u32 = 0x004c_8980;

    /// The option word (language in bits 22..24).
    pub(crate) const OC751_OPTION: u32 = 0x0053_5610;

    /// The `cOVStateHUD1P_Init` fixture for `seed`: a HUD state with its
    /// engine, a texture table of 0..6 entries, a race of 0..3 riders (each
    /// local or not), the app's graphics object (texture sizes, sometimes
    /// negative), the locale object and a random language.
    pub(crate) fn oc751_fixture(c: &mut Cpu, seed: u32) {
        let mut r = machine(c, seed, 0x001e_9ad0, 100);
        elf_image(c);
        oc751_install_fakes();
        c.bus.write32(OC751_CTRL, OC751_MAGIC);
        c.hooks.miss = oc751_miss;
        let pick = |r: &mut Rng, n: u32| r.next_u32() % n;
        let gp_at = |off: i32| (GAME_GP as i32 + off) as u32;
        c.bus.write32(OC751_CTRL + 4, pick(&mut r, 4));
        // Globals: the world, the app, the strings and the pointer table.
        c.bus.write32(gp_at(-0x848), OC751_WORLD);
        c.bus.write32(gp_at(-0x854), OC751_APP);
        for off in [-0xf04, -0xf0c, -0xf18, -0xf20, -0xf1c] {
            c.bus.write32(gp_at(off), r.next_u32());
        }
        // The texture table.
        let entries = pick(&mut r, 7);
        for i in 0..8u32 {
            let e = OC751_PICT_DB + 0x24 * i;
            let hash = if i < entries { r.next_u32() | 1 } else { 0 };
            c.bus.write32(e, hash);
            c.bus.write32(e + 4, r.next_u32());
        }
        // The HUD state and its engine.
        c.bus.write32(OC751_HUD + 0x10, OC751_ENGINE);
        c.bus.write32(OC751_ENGINE + 8, DATA + 0x5_3000);
        // World: race manager (+0x84) -> race (+0xc); the locale (+0x8c).
        c.bus.write32(OC751_WORLD + 0x84, OC751_RM);
        c.bus.write32(OC751_RM + 0xc, OC751_RACE);
        let riders = pick(&mut r, 4);
        c.bus.write32(OC751_RACE + 0x7c, riders);
        for i in 0..3u32 {
            let rider = OC751_RIDER + 0x100 * i;
            let chr = OC751_RIDER_CHAR + 0x1000 * i;
            c.bus.write32(OC751_RACE + 0x40 + 4 * i, rider);
            c.bus.write32(rider + 0x18, chr);
            c.bus.write32(chr + 0x87c, pick(&mut r, 2));
            c.bus.write32(chr + 0x6c0, OC751_BEING_VT);
        }
        c.bus.write16(OC751_BEING_VT + 0x38, 0);
        c.bus.write32(OC751_BEING_VT + 0x3c, FAKE + 0x40);
        c.bus.write32(OC751_WORLD + 0x8c, OC751_LOCALE);
        c.bus.write32(OC751_LOCALE + 4, OC751_LOCALE_VT);
        c.bus.write16(OC751_LOCALE_VT + 0x20, 0);
        c.bus.write32(OC751_LOCALE_VT + 0x24, FAKE + 0x50);
        // The app: the graphics object whose methods return the texture sizes.
        c.bus.write32(OC751_APP + 0xf50, r.next_u32());
        c.bus.write32(OC751_APP + 0x10d8, OC751_GFX);
        c.bus.write16(OC751_GFX + 0x1c0, 0);
        c.bus.write32(OC751_GFX + 0x1c4, FAKE + 0x10);
        c.bus.write16(OC751_GFX + 0x1c8, 0);
        c.bus.write32(OC751_GFX + 0x1cc, FAKE + 0x20);
        // The option word: a random language (0..5) in bits 22..24.
        let lang = pick(&mut r, 6);
        c.bus
            .write32(OC751_OPTION, (r.next_u32() & !(7 << 22)) | (lang << 22));
        c.g[A0][0] = sx(OC751_HUD);
        c.pc = 0x001e_9ad0;
    }

    /// The fixture must reach several distinct paths of the function.
    #[test]
    fn c_ov_state_hud1p_init_covers_paths() {
        let mut costs = std::collections::BTreeSet::new();
        for seed in 0..48 {
            let mut c = fresh();
            oc751_fixture(&mut c, seed);
            run_generated(&mut c, ee::s04::f_001e9ad0__generated);
            costs.insert(c.cycles);
        }
        assert!(costs.len() >= 6, "fixture reaches only {costs:?}");
    }

    /// The word that arms oc754's callee fakes in a machine's RAM.
    pub(crate) const OC754_CTRL: u32 = DATA + 0x30_0000;

    pub(crate) const OC754_MAGIC: u32 = 0x0754_f4ce;

    /// The mailbox word of the fake for `addr` (0: the fake's own pointer).
    pub(crate) fn oc754_mail(addr: u32) -> u32 {
        DATA + 0x30_1000 + (addr & 0xffc)
    }

    /// Arm the gated fakes in this machine.
    pub(crate) fn oc754_arm(c: &mut Cpu) {
        c.bus.write32(OC754_CTRL, OC754_MAGIC);
    }

    /// Make the fake for `addr` return 0.
    pub(crate) fn oc754_force_zero(c: &mut Cpu, addr: u32) {
        c.bus.write32(oc754_mail(addr), 1);
    }

    pub(crate) use crate::game::fe::fepopupmisc::tests::oc962_lerp_fixture;

    pub(crate) use crate::game::fe::fepopupmisc::tests::oc962_wrapped_fixture;

    /// `HUD_DrawTextLerpW`: blend of two element layouts (position, scale,
    /// colour) with all the optional pointer and selector variants.
    #[test]
    fn hud_draw_text_lerp_w_matches() {
        check(
            ee::s04::f_001f25e0__generated,
            hud_draw_text_lerp_w,
            200,
            &|c, seed| oc962_lerp_fixture(c, seed, 10),
        );
    }

    /// `HUD_DrawWrappedTextW`: wraps a string into lines, positions them by
    /// the element's alignment (mirrored flags) and draws each line.
    #[test]
    fn hud_draw_wrapped_text_w_matches() {
        check(
            ee::s04::f_001f2db0__generated,
            hud_draw_wrapped_text_w,
            160,
            &|c, seed| oc962_wrapped_fixture(c, seed, 10),
        );
    }

    /// `cOVStateHUD1P_DrawRaceTime`: element 0x42 (flag 0: sprite plus time
    /// text) or 0x1b (flag 1: sprite only); the texture present or missing;
    /// every mode byte (0 and 5: `h:mm:ss`, others: value + rider points;
    /// the clock value positive, negative and huge); the real element
    /// getters, `HUD_AlignElemPos`, `HUD_DrawSprite`, `Font_MeasureText`,
    /// `Font_DrawText`, `sprintf`, `cBE_getBE`/`GetInterface` and a real
    /// `getAIIndex` (reads a word of the being); renderer methods are fakes
    /// and some seeds unwind there.
    #[test]
    fn c_ov_state_hud1p_draw_race_time_matches() {
        const HUD: u32 = DATA + 0x2000;
        const RIDER: u32 = DATA + 0x3000;
        const WORLD: u32 = DATA + 0x3800;
        const ELEMS: u32 = DATA + 0x4000;
        const RIDER_OBJ: u32 = DATA + 0x5000;
        const BEING_VT: u32 = DATA + 0x5800;
        const BE_LIB: u32 = DATA + 0x6000;
        const RENDERER: u32 = DATA + 0x7000;
        const DRAW_STATE: u32 = DATA + 0x7800;
        const TEX: u32 = DATA + 0x7c00;
        const FONT_AT: u32 = DATA + 0x8000;
        const RENDERER_VT: u32 = DATA + 0x9000;
        const GLYPHS: u32 = DATA + 0xa000;
        const CODES: u32 = DATA + 0xa800;
        check(
            ee::s05::f_0021f660__generated,
            c_ov_state_hud1p_draw_race_time,
            300,
            &|c, seed| {
                let mut r = machine(c, seed, 0x21_f660, 4);
                c.pc = 0x0021_f660;
                let gp = |off: i32| GAME_GP.wrapping_add(off as u32);
                let small = seed % 4 == 0;
                let index = r.next_u32() % 4;
                // The rider (index, points), world -> race -> slots -> object.
                c.bus.write32(RIDER, index);
                c.bus.write32(RIDER + 0x7c, r.next_u32() % 2000);
                c.bus.write32(gp(-0x848), WORLD);
                c.bus.write32(WORLD + 0x84, DATA + 0x3900);
                c.bus.write32(DATA + 0x3900 + 0xc, DATA + 0x3a00);
                c.bus.write32(DATA + 0x3a00 + 0x28 + 4 * index, RIDER_OBJ);
                // The being (+0x6c0): vtable slot 7 = a real word getter on
                // this + 0x20, which holds the AI index.
                let ai = r.next_u32() % 8;
                c.bus.write32(RIDER_OBJ + 0x6c0, BEING_VT);
                c.bus.write16(BEING_VT + 0x38, 0x20);
                c.bus.write32(BEING_VT + 0x3c, GET_WORD);
                c.bus.write32(RIDER_OBJ + 0x6e0, ai);
                // Mode byte and the per-rider value table.
                let mode = [0u8, 5, 1, 2, 0xff, 5][(seed / 4 % 6) as usize];
                c.bus.write8(RACE_TIME_MODE, mode);
                for k in 0..8 {
                    let v = match r.next_u32() % 6 {
                        0 => 0xffff_ff00 | (r.next_u32() & 0xff),   // negative
                        1 => 0x7fff_0000 | (r.next_u32() & 0xffff), // huge
                        2 => 216_000 + r.next_u32() % 40,           // around an hour
                        _ => r.next_u32() % 600_000,
                    };
                    c.bus.write32(RACE_TIME_VALUES + 4 * k, v);
                }
                put_cstr(c, RACE_TIME_FMT_CLOCK, b"%d:%02d:%02d");
                put_cstr(c, RACE_TIME_FMT_COUNT, b"%d pts");
                c.bus.write32(gp(-0x5344), rider_ind_f(1.0 / 60.0));
                c.bus
                    .write32(gp(-0x5340), rider_ind_f(rider_ind_uf(&mut r, 0.5, 2.5)));
                for k in 0..4 {
                    c.bus.write32(RACE_TIME_COLOUR + 4 * k, r.next_u32());
                }
                // BELibrary and its interface 0 (a fake method).
                c.bus.write32(gp(-0x1f04), DATA + 0x30_0000);
                c.bus.write32(gp(-0x1efc), 0);
                c.bus.write32(0x0053_08a8, BE_LIB);
                c.bus.write32(BE_LIB + 4, BE_LIB + 0x100);
                c.bus.write16(BE_LIB + 0x100 + 8, 0);
                c.bus.write32(BE_LIB + 0x100 + 0xc, FAKE);
                // The renderer (draw state and two fake methods).
                c.bus.write32(gp(-0x854), RENDERER);
                c.bus.write32(gp(0x2a90), RENDERER);
                c.bus.write32(RENDERER + 0xe84, DRAW_STATE);
                c.bus.write32(DRAW_STATE + 8, r.next_u32());
                c.bus.write32(RENDERER + 0x10d8, RENDERER_VT);
                for (i, off) in [0x238u32, 0x280].into_iter().enumerate() {
                    c.bus
                        .write16(RENDERER_VT + off, (r.next_u32() as u16) & 0xfc);
                    c.bus.write32(RENDERER_VT + off + 4, FAKE + 0x10 * i as u32);
                }
                // The HUD: textures and the time font (glyph table, codes).
                let tex = if seed % 7 == 3 { 0 } else { TEX };
                c.bus.write32(HUD + RACE_TIME_TEX, tex);
                c.bus.write32(HUD + RACE_TIME_TEX_SMALL, tex);
                c.bus.write32(TEX, r.next_u32() % 64);
                for j in 1..8 {
                    c.bus
                        .write32(TEX + 4 * j, rider_ind_f(rider_ind_uf(&mut r, 0.0, 64.0)));
                }
                c.bus.write32(HUD + RACE_TIME_FONT, FONT_AT);
                fill(c, &mut r, FONT_AT, 0x20);
                for i in 0..8 {
                    c.bus.write32(
                        FONT_AT + 0x18 + 4 * i,
                        rider_ind_f(rider_ind_uf(&mut r, 0.5, 30.0)),
                    );
                }
                for i in 0..2 {
                    let v = if r.next_u32() % 2 == 0 {
                        0
                    } else {
                        rider_ind_f(rider_ind_uf(&mut r, 0.0, 3.0))
                    };
                    c.bus.write32(FONT_AT + 0x28 + 4 * i, v);
                }
                let n = 1 + r.next_u32() % 40;
                let mut code = 0;
                for i in 0..n {
                    code += 1 + r.next_u32() % 6;
                    c.bus.write16(CODES + 2 * i, code as u16);
                }
                fill(c, &mut r, GLYPHS, 0x400);
                c.bus.write32(FONT_AT, n);
                c.bus.write32(FONT_AT + 4, CODES);
                c.bus.write32(FONT_AT + 8, GLYPHS + 12 * (r.next_u32() % 8));
                c.bus.write32(FONT_AT + 0xc, r.next_u32() % 64);
                c.bus.write32(FONT_AT + 0x10, 64 + r.next_u32() % 128);
                // The two panel elements.
                rider_ind_elem(c, &mut r, ELEMS + RACE_TIME_ELEM_SIZE * RACE_TIME_ELEM);
                rider_ind_elem(
                    c,
                    &mut r,
                    ELEMS + RACE_TIME_ELEM_SIZE * RACE_TIME_ELEM_SMALL,
                );
                c.g[A0][0] = sx(HUD);
                c.g[A1][0] = sx(ELEMS);
                c.g[A2][0] = sx(RIDER);
                c.g[A3][0] = (r.next_u32() % 640) as u64;
                c.g[T0][0] = small as u64;
            },
        );
    }

    use std::collections::BTreeSet;

    /// Gate word of this module's fakes (its own address and magic in the
    /// machine's RAM, so other tests' machines run the real bodies).
    pub(crate) const OC1529_CTRL: u32 = DATA + 0x20_0000;

    pub(crate) const OC1529_MAGIC: u32 = 0x1529_f00d;

    /// Result mailbox of the "localised string getter" dummy target
    /// ([`OC1529_LOC`]): the value the vtable call returns in v0.
    pub(crate) const OC1529_LOCRES: u32 = DATA + 0x20_0100;

    /// Forced results by call ordinal (`+ 4 * n`): 0 = the fake's own
    /// pointer, 1 = zero, anything else = that value.
    pub(crate) const OC1529_Q: u32 = DATA + 0x20_0200;

    /// A function nobody here calls directly; fixtures put its address in a
    /// vtable slot so the call through the table reaches a gated fake.
    pub(crate) const OC1529_LOC: u32 = 0x003d_edc0;

    /// Every faked callee: a gated fake in its override slot that logs the
    /// call (all registers) and answers from its result queue.
    macro_rules! oc1529_fakes {
        ($($name:ident, $addr:expr, $slot:path, $gen:path;)*) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(OC1529_CTRL) != OC1529_MAGIC {
                        return fakes::fall_back(c, fakes::prev_cell($name), $gen);
                    }
                    oc1529_fake(c, $addr);
                }
            )*
            /// Puts every fake in its override slot (once per process).
            fn oc1529_hook() {
                $( fakes::hook(addr_of_mut!($slot), $name, fakes::prev_cell($name)); )*
            }
        };
    }

    oc1529_fakes! {
        oc1529_fake_0014dc80, 0x0014_dc80, ee::s01::OVERRIDE_0014DC80, ee::s01::f_0014dc80__generated;
        oc1529_fake_0014dd58, 0x0014_dd58, ee::s01::OVERRIDE_0014DD58, ee::s01::f_0014dd58__generated;
        oc1529_fake_001509c0, 0x0015_09c0, ee::s01::OVERRIDE_001509C0, ee::s01::f_001509c0__generated;
        oc1529_fake_00317670, 0x0031_7670, ee::s10::OVERRIDE_00317670, ee::s10::f_00317670__generated;
        oc1529_fake_00198af0, 0x0019_8af0, ee::s03::OVERRIDE_00198AF0, ee::s03::f_00198af0__generated;
        oc1529_fake_002c27c0, 0x002c_27c0, ee::s08::OVERRIDE_002C27C0, ee::s08::f_002c27c0__generated;
        oc1529_fake_00153390, 0x0015_3390, ee::s01::OVERRIDE_00153390, ee::s01::f_00153390__generated;
        oc1529_fake_00153688, 0x0015_3688, ee::s01::OVERRIDE_00153688, ee::s01::f_00153688__generated;
        oc1529_fake_00154368, 0x0015_4368, ee::s01::OVERRIDE_00154368, ee::s01::f_00154368__generated;
        oc1529_fake_001544d0, 0x0015_44d0, ee::s01::OVERRIDE_001544D0, ee::s01::f_001544d0__generated;
        oc1529_fake_002c26d0, 0x002c_26d0, ee::s08::OVERRIDE_002C26D0, ee::s08::f_002c26d0__generated;
        oc1529_fake_00158960, 0x0015_8960, ee::s01::OVERRIDE_00158960, ee::s01::f_00158960__generated;
        oc1529_fake_00413af8, 0x0041_3af8, ee::s15::OVERRIDE_00413AF8, ee::s15::f_00413af8__generated;
        oc1529_fake_00417828, 0x0041_7828, ee::s15::OVERRIDE_00417828, ee::s15::f_00417828__generated;
        oc1529_fake_003a0e90, 0x003a_0e90, ee::s13::OVERRIDE_003A0E90, ee::s13::f_003a0e90__generated;
        oc1529_fake_0022d390, 0x0022_d390, ee::s05::OVERRIDE_0022D390, ee::s05::f_0022d390__generated;
        oc1529_fake_001e91f8, 0x001e_91f8, ee::s04::OVERRIDE_001E91F8, ee::s04::f_001e91f8__generated;
        oc1529_fake_001e9220, 0x001e_9220, ee::s04::OVERRIDE_001E9220, ee::s04::f_001e9220__generated;
        oc1529_fake_001e9290, 0x001e_9290, ee::s04::OVERRIDE_001E9290, ee::s04::f_001e9290__generated;
        oc1529_fake_001f10f8, 0x001f_10f8, ee::s04::OVERRIDE_001F10F8, ee::s04::f_001f10f8__generated;
        oc1529_fake_001f1190, 0x001f_1190, ee::s04::OVERRIDE_001F1190, ee::s04::f_001f1190__generated;
        oc1529_fake_001e91a8, 0x001e_91a8, ee::s04::OVERRIDE_001E91A8, ee::s04::f_001e91a8__generated;
        oc1529_fake_00391cb0, 0x0039_1cb0, ee::s12::OVERRIDE_00391CB0, ee::s12::f_00391cb0__generated;
        oc1529_fake_00153520, 0x0015_3520, ee::s01::OVERRIDE_00153520, ee::s01::f_00153520__generated;
        oc1529_fake_00153350, 0x0015_3350, ee::s01::OVERRIDE_00153350, ee::s01::f_00153350__generated;
        oc1529_fake_00153d78, 0x0015_3d78, ee::s01::OVERRIDE_00153D78, ee::s01::f_00153d78__generated;
        oc1529_fake_00154240, 0x0015_4240, ee::s01::OVERRIDE_00154240, ee::s01::f_00154240__generated;
        oc1529_fake_001dca40, 0x001d_ca40, ee::s04::OVERRIDE_001DCA40, ee::s04::f_001dca40__generated;
        oc1529_fake_00416210, 0x0041_6210, ee::s15::OVERRIDE_00416210, ee::s15::f_00416210__generated;
        oc1529_fake_0028bb10, 0x0028_bb10, ee::s07::OVERRIDE_0028BB10, ee::s07::f_0028bb10__generated;
        oc1529_fake_002aa648, 0x002a_a648, ee::s08::OVERRIDE_002AA648, ee::s08::f_002aa648__generated;
        oc1529_fake_002adee8, 0x002a_dee8, ee::s08::OVERRIDE_002ADEE8, ee::s08::f_002adee8__generated;
        oc1529_fake_00317e50, 0x0031_7e50, ee::s10::OVERRIDE_00317E50, ee::s10::f_00317e50__generated;
        oc1529_fake_002b0ae8, 0x002b_0ae8, ee::s08::OVERRIDE_002B0AE8, ee::s08::f_002b0ae8__generated;
        oc1529_fake_002b3398, 0x002b_3398, ee::s08::OVERRIDE_002B3398, ee::s08::f_002b3398__generated;
        oc1529_fake_002a6b50, 0x002a_6b50, ee::s08::OVERRIDE_002A6B50, ee::s08::f_002a6b50__generated;
        oc1529_fake_003dedc0, 0x003d_edc0, ee::s14::OVERRIDE_003DEDC0, ee::s14::f_003dedc0__generated;
    }

    /// The logged call; its result comes from the mailbox (the dummy vtable
    /// target) or from the queue slot of this call's ordinal.
    pub(crate) fn oc1529_fake(c: &mut Cpu, target: u32) {
        let n = c.bus.read32(fakes::LOG_COUNT);
        fakes::fake_call(c, target);
        if target == OC1529_LOC {
            let w = c.bus.read32(OC1529_LOCRES);
            c.g[V0][0] = sx(w);
        } else if n < 32 {
            let w = c.bus.read32(OC1529_Q + 4 * n);
            if w == 1 {
                c.g[V0][0] = 0;
            } else if w != 0 {
                c.g[V0][0] = sx(w);
            }
        }
    }

    /// Hooked fakes, scrambled registers, the game image, the gate on.
    pub(crate) fn oc1529_machine(c: &mut Cpu, seed: u32, salt: u64, calls: u32) -> Rng {
        oc1529_hook();
        let r = fakes::machine(c, seed, salt, calls);
        elf_image(c);
        c.bus.write32(OC1529_CTRL, OC1529_MAGIC);
        r
    }

    /// Distinct cycle totals of the generated body over the seeds: the
    /// fixture's path count.
    pub(crate) fn oc1529_paths(
        generated: GuestFn,
        seeds: u32,
        setup: &dyn Fn(&mut Cpu, u32),
    ) -> usize {
        let mut seen = BTreeSet::new();
        for seed in 0..seeds {
            let mut c = crate::difftest::fresh();
            setup(&mut c, seed);
            let before = c.cycles;
            run_generated(&mut c, generated);
            seen.insert(c.cycles - before);
        }
        seen.len()
    }

    /// A random halfword this-pointer delta (multiple of 4).
    pub(crate) fn oc1529_delta(r: &mut Rng) -> u16 {
        (r.next_u32() as i16 as i32 & !3) as u16
    }

    /// Collected-count HUD element: the section active or not, the animation
    /// frame below, at and above the pulse threshold.
    pub(crate) fn collected_setup(c: &mut Cpu, seed: u32) {
        let mut r = oc1529_machine(c, seed, 0x0021_f9b0, 12);
        let sp = crate::difftest::SP;
        fill(c, &mut r, sp - 0x160, 0x58);
        let (w, x, y) = (DATA + 0x1000, DATA + 0x1100, DATA + 0x1200);
        let (g, d, f, q1) = (DATA + 0x1300, DATA + 0x1400, DATA + 0x1500, DATA + 0x1600);
        let (obj, this, rider) = (DATA + 0x4000, DATA + 0x5000, DATA + 0x6000);
        fill(c, &mut r, obj, 0x220);
        fill(c, &mut r, this, 0x140);
        fill(c, &mut r, f, 0x20);
        fill(c, &mut r, d, 4);
        fill(c, &mut r, y, 0x80);
        c.bus.write32(GAME_GP - 0x848, w);
        c.bus.write32(w + 0x84, x);
        c.bus.write32(x + 0x78, y);
        c.bus.write32(GAME_GP - 0x854, g);
        c.bus.write32(g + 0xe84, d);
        c.bus.write32(this + 0x42c, f);
        c.bus.write32(f + 0x14, r.next_u32() % 40);
        c.bus.write32(f + 0x30, r.f32(4.0));
        c.bus.write32(f + 0x34, r.f32(4.0));
        c.bus.write32(rider + 0x6c0, q1);
        let delta = oc1529_delta(&mut r);
        c.bus.write16(q1 + 0x38, delta);
        c.bus.write32(q1 + 0x3c, OC1529_LOC);
        c.bus.write32(OC1529_LOCRES, DATA + 0x3100);
        // The first call is the section-active test: zero for some seeds.
        c.bus.write32(OC1529_Q, if seed % 7 == 0 { 1 } else { 0 });
        let frames = [0.1f32, 0.3, 0.439_954_28, 0.9, -0.2, 0.43, 0.44, 2.0];
        c.f[12] = frames[(seed % 8) as usize].to_bits();
        c.g[A0][0] = sx(this);
        c.g[A1][0] = sx(obj);
        c.g[A2][0] = sx(rider);
        c.g[A3][0] = sx(r.next_u32());
    }

    /// `cOVStateHUD1P_DrawCollectedCount`: inactive section, each animation
    /// frame band, calls unwinding.
    #[test]
    fn c_ov_state_hud1p_draw_collected_count_matches() {
        fakes::covered(
            ee::s05::f_0021f9b0__generated,
            c_ov_state_hud1p_draw_collected_count,
            200,
            &collected_setup,
        );
        let n = oc1529_paths(ee::s05::f_0021f9b0__generated, 200, &collected_setup);
        assert!(n >= 4, "fixture reaches too few paths: {n}");
    }

    /// Mission-status HUD element: the three first-use flags set or clear,
    /// the mission completed or not (result of the 8th call).
    pub(crate) fn mission_setup(c: &mut Cpu, seed: u32) {
        let mut r = oc1529_machine(c, seed, 0x0021_fd38, 11);
        let sp = crate::difftest::SP;
        fill(c, &mut r, sp - 0x100, 0x40);
        let (g, d, f) = (DATA + 0x7000, DATA + 0x1400, DATA + 0x1500);
        let (obj, this) = (DATA + 0x4000, DATA + 0x5000);
        fill(c, &mut r, obj, 0x240);
        fill(c, &mut r, this, 0x140);
        fill(c, &mut r, f, 0x20);
        fill(c, &mut r, d, 4);
        c.bus.write32(GAME_GP + 0x1dac, seed & 1);
        c.bus.write32(GAME_GP + 0x1db0, (seed >> 1) & 1);
        c.bus.write32(GAME_GP + 0x1db4, (seed >> 2) & 1);
        for off in [0x2a40u32, 0x2a44, 0x2a48, 0x2a4c, 0x2a50, 0x2a54] {
            c.bus.write32(GAME_GP + off, r.f32(50.0));
        }
        c.bus.write32(GAME_GP - 0x854, g);
        c.bus.write32(g + 0xe84, d);
        c.bus.write32(this + 0x42c, f);
        c.bus.write32(f + 0x14, r.next_u32() % 40);
        c.bus.write32(f + 0x30, r.f32(4.0));
        c.bus.write32(f + 0x34, r.f32(4.0));
        // The mission-completed query is always the 8th call (ordinal 7).
        c.bus
            .write32(OC1529_Q + 4 * 7, if (seed >> 3) & 1 == 1 { 1 } else { 0 });
        c.g[A0][0] = sx(this);
        c.g[A1][0] = sx(obj);
    }

    /// `cOVStateHUD1P_DrawMissionStatus`: every first-use flag combination,
    /// completed and open missions, calls unwinding.
    #[test]
    fn c_ov_state_hud1p_draw_mission_status_matches() {
        fakes::covered(
            ee::s05::f_0021fd38__generated,
            c_ov_state_hud1p_draw_mission_status,
            200,
            &mission_setup,
        );
        let n = oc1529_paths(ee::s05::f_0021fd38__generated, 200, &mission_setup);
        assert!(n >= 8, "fixture reaches too few paths: {n}");
    }
}
