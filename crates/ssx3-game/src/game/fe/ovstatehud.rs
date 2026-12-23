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
    (0x001f_1840, hud_draw_time, "HUD_DrawTime"),
    (0x001f_1b30, hud_draw_text_elem, "HUD_DrawTextElem"),
    (0x001f_16c0, hud_draw_time_elem, "HUD_DrawTimeElem"),
    (0x0021_ea00, hud_draw_panel_segment, "HUD_DrawPanelSegment"),
    (0x0021_f338, hud_draw_pip_meter, "HUD_DrawPipMeter"),
    (0x0022_04a0, hud_draw_fading_text, "HUD_DrawFadingText"),
    (
        0x0022_0ad0,
        hud_draw_option_icon_text,
        "HUD_DrawOptionIconText",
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

// ---------------------------------------------------------------------------
// HUD and pause screens.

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
}
