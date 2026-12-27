//! `cOVStateHUD1P` (0xC98, `docs/plans/typed-state.md`): the race HUD, one per local player (the
//! tables `gHUD1P` and `gHUD2P` hold its layout). Place, time, trick score, boost and wipeout
//! meters, the countdown, the messages and the radio's title are its state.
//!
//! `cOVStateHUD1P_ctor` adopts the HUD; freeing its block drops it. The struct is `partial`: it
//! names the class's own fields from 0x48 on and owns only those. What stays guest bytes:
//!
//! - the `cUIState` base (0x00..0x48: list links, vtable, the state words, the screen list);
//! - the four `tTextPictLine`s (`TEXT_UBER_HELP`, `TEXT_RECOVER_HELP`, `TEXT_RECOVER_HELP_ALT`,
//!   `TEXT_SKIP_MESSAGE`, 0x14c each): generic text-and-picture lines that other code builds and
//!   draws by pointer;
//! - `mGlow` (`GLOW`, 0x474): an embedded `cTextureElement`, adopted as its own
//!   [`TextureElement`](crate::ui::TextureElement);
//! - the text buffers (the messages `MESSAGE` and `NET_STATUS_MESSAGE`, the radio lines'
//!   strings at `BIG_RADIO_TEXT` and the slope-style scores at `SLOPE_STYLE_PLACE`): string code
//!   fills and draws them by pointer; the numbers beside them are named;
//! - `unk_3B8` and `unk_3BC` (no retail code reads them).
//!
//! The HUD is read through [`read_hud`] and [`with_hud`], which use the guest bytes when no typed
//! HUD lives at the address (a fixture's HUD). Neither adopts.

use ssx3_ee_rt::Cpu;

ssx3_ee_rt::guest_record! {
    /// `cHUDRadar` (0x3c): the course-progress tracker of one rider's panel. The reference names
    /// no member (`unk_XXX`); the names are ours, from what `calcLayout` and the renders do.
    pub struct HudRadar: 0x3c {
        0x00 =>
            /// `unk_000`: where the trophy-box text line is drawn (x, y).
            pub text_pos: [f32; 2],
        0x08 =>
            /// `unk_008`: the strip's top.
            pub strip_top: f32,
        0x0c =>
            /// `unk_00C`: the strip's bottom.
            pub strip_bottom: f32,
        0x10 =>
            /// `unk_010`: the strip's centre x.
            pub strip_center_x: f32,
        0x14 =>
            /// `unk_014`: the top of the bar below the top arrow.
            pub bar_top: f32,
        0x18 =>
            /// `unk_018`: the bottom arrow's row.
            pub bottom_arrow_row: f32,
        0x1c =>
            /// `unk_01C`: pixels per course unit (the strip's height / 10000).
            pub pixels_per_unit: f32,
        0x20 =>
            /// `unk_020`: the tracker's `tRect` (x, y, w, h), copied from `calcLayout`'s area.
            pub rect: [f32; 4],
        0x30 =>
            /// `unk_030`: the rectangle's h / 10000, split screen's pixels per unit.
            pub split_pixels_per_unit: f32,
        0x34 =>
            /// `unk_034`: the viewer's AI index of the last frame.
            pub viewer_ai_index: i32,
        0x38 =>
            /// The vptr (`cHUDRadar_vtbl`, one slot).
            pub vptr: u32,
    }
}

ssx3_ee_rt::guest_record! {
    /// `tHUDRiderInfo` (0x8c): one local rider's panel.
    pub struct HudRiderInfo: 0x8c {
        0x00 =>
            /// `rider`: the local rider's AI index.
            pub rider: i32,
        0x04 =>
            /// `playerID`: the rider's index in the race.
            pub player_id: i32,
        0x08 =>
            /// `radar`: the course-progress tracker.
            pub radar: HudRadar,
        0x44 =>
            /// `currRank`: -1 for none.
            pub curr_rank: i32,
        0x48 =>
            /// `rankAnimFrame`.
            pub rank_anim_frame: f32,
        0x4c =>
            /// `rankGlowFrame`.
            pub rank_glow_frame: f32,
        0x50 =>
            /// `rankType`.
            pub rank_type: i32,
        0x54 =>
            /// `uberGlowColour`: a `tARGB` (a, r, g, b).
            pub uber_glow_colour: [f32; 4],
        0x64 =>
            /// `uberGlowFrame`.
            pub uber_glow_frame: f32,
        0x68 =>
            /// `uberSpinFrame`.
            pub uber_spin_frame: f32,
        0x6c =>
            /// `lastPotentialTrickLevel`.
            pub last_potential_trick_level: i32,
        0x70 =>
            /// `potentialTrickLevelChangeAnimFrame`.
            pub potential_trick_level_change_anim_frame: f32,
        0x74 =>
            /// `beatPointChallenge`: a bool in a word.
            pub beat_point_challenge: i32,
        0x78 =>
            /// `pointChallengeSuccessAnimFrame`.
            pub point_challenge_success_anim_frame: f32,
        0x7c =>
            /// `pointOffset`.
            pub point_offset: i32,
        0x80 =>
            /// `renderFilterMask`: the render flags this panel takes away.
            pub render_filter_mask: u32,
        0x84 =>
            /// `renderAddMask`: the render flags this panel adds.
            pub render_add_mask: u32,
        0x88 =>
            /// `renderCenterAreaDisplay`: an `eRenderCenterAreaDisplay`.
            pub render_center_area_display: i32,
    }
}

ssx3_ee_rt::guest_record! {
    /// The numbers of a `tSSPlaceInfo` (0x18: `scoreText[16]` at 0, these from +0x10). The text
    /// stays guest bytes, as the radio lines do: string code fills and draws it by pointer.
    pub struct SsPlace: 0x8 {
        0x0 =>
            /// `aiIndex`: the rider's AI index, -1 for none.
            pub ai_index: i32,
        0x4 =>
            /// `scoreOffsetX`: the score text's extent.
            pub score_offset_x: f32,
    }
}

ssx3_ee_rt::guest_record! {
    /// `tBarConfig` (0x8): a segmented bar's layout.
    pub struct BarConfig: 0x8 {
        0x0 =>
            /// `partScale`: the scale that fits the segments.
            pub part_scale: f32,
        0x4 =>
            /// `numMidSegments`.
            pub num_mid_segments: i32,
    }
}

ssx3_ee_rt::guest_struct! {
    /// `cOVStateHUD1P`.
    pub struct Hud1P: 0xc98 {
        0x048 =>
            /// `mRiderInfo`: one panel per local rider.
            pub rider_info: [HudRiderInfo; 2],
        0x160 =>
            /// `mbFlashIcon`: the flash icon is on (a bool in a word).
            pub flash_icon: i32,
        0x164 =>
            /// `mFlashIconPhase`: wrapped to [0, 1]; above 0.5 the icon takes its second colour.
            pub flash_icon_phase: f32,
        0x168 =>
            /// `mFlashIconTime`: seconds the icon has flashed, up to 5.
            pub flash_icon_time: f32,
        0x16c =>
            /// `mTimeSeparatorWidth`: the extent of the divider string.
            pub time_separator_width: f32,
        0x170 =>
            /// `mTimeValueWidth`: the extent of "00".
            pub time_value_width: f32,
        0x174 =>
            /// `mTimePrefixWidth`: the extent of "-".
            pub time_prefix_width: f32,
        0x178 =>
            /// `mDigitOneOffsetX`: ("00" - "11") / 4.
            pub digit_one_offset_x: f32,
        0x17c =>
            /// `mTimeHour`.
            pub time_hour: i32,
        0x180 =>
            /// `mTimeMin`.
            pub time_min: i32,
        0x184 =>
            /// `mTimeSec`.
            pub time_sec: i32,
        0x188 =>
            /// `mTimeSecFrac`.
            pub time_sec_frac: i32,
        0x18c =>
            /// `mLastMissionID`: -1 for none.
            pub last_mission_id: u32,
        0x190 =>
            /// `mBigRadioAnimFrame`.
            pub big_radio_anim_frame: f32,
        0x194 =>
            /// `mBigRadioBkgdAnimFrame`.
            pub big_radio_bkgd_anim_frame: f32,
        0x198 =>
            /// `mBigRadioTextAnimFrame`.
            pub big_radio_text_anim_frame: f32,
        0x1fc =>
            /// `mBigRadioText[0]`'s `width` and `height` (its text stays guest bytes).
            pub big_radio_text_size_0: [f32; 2],
        0x264 =>
            /// `mBigRadioText[1]`'s `width` and `height` (its text stays guest bytes).
            pub big_radio_text_size_1: [f32; 2],
        0x2cc =>
            /// `mBigRadioText[2]`'s `width` and `height` (its text stays guest bytes).
            pub big_radio_text_size_2: [f32; 2],
        0x334 =>
            /// `mBigRadioText[3]`'s `width` and `height` (its text stays guest bytes).
            pub big_radio_text_size_3: [f32; 2],
        0x39c =>
            /// `mBigRadioText[4]`'s `width` and `height` (its text stays guest bytes).
            pub big_radio_text_size_4: [f32; 2],
        0x3a4 =>
            /// `mBigRadioTextLinesNum`.
            pub big_radio_text_lines_num: i32,
        0x3a8 =>
            /// `mBigRadioTextLineSongIndexMax`.
            pub big_radio_text_line_song_index_max: i32,
        0x3ac =>
            /// `mBigRadioBkgdSize`: a `t2Vector`.
            pub big_radio_bkgd_size: [f32; 2],
        0x3b4 =>
            /// `mLastSongNameHashId`: `0xf0000000` for no song.
            pub last_song_name_hash_id: u32,
        0x3c0 =>
            /// `mEventStateFrame`: -1.0 for none.
            pub event_state_frame: f32,
        0x3c4 =>
            /// `mEventStateHFX`: the effect, 80 for none.
            pub event_state_hfx: i32,
        0x3c8 =>
            /// `mEventStateData`.
            pub event_state_data: i32,
        0x3cc =>
            /// `mRenderFlags`: what the HUD shows (`eRenderFlag` bits).
            pub render_flags: u32,
        0x3d0 =>
            /// `mTimeAlertAnimFrame`: -1.0 for none.
            pub time_alert_anim_frame: f32,
        0x3d4 =>
            /// `mbHideHUD`: a bool in a word.
            pub hide_hud: i32,
        0x3d8 =>
            /// `mHideHUDOV`: a hide count.
            pub hide_hud_ov: i32,
        0x3ec =>
            /// `mSlopeStylePlaceInfo[0]`'s numbers (its score text stays guest bytes).
            pub slope_style_place_0: SsPlace,
        0x404 =>
            /// `mSlopeStylePlaceInfo[1]`'s numbers (its score text stays guest bytes).
            pub slope_style_place_1: SsPlace,
        0x41c =>
            /// `mSlopeStylePlaceInfo[2]`'s numbers (its score text stays guest bytes).
            pub slope_style_place_2: SsPlace,
        0x424 =>
            /// `mMaxScoreTextWidth`: the widest score text.
            pub max_score_text_width: f32,
        0x428 =>
            /// `mpFEFont`: the "fefont" `cFont`.
            pub fe_font: u32,
        0x42c =>
            /// `mpHUDFont`: the "hudfont" `cFont`.
            pub hud_font: u32,
        0x430 =>
            /// `mpTimeDivider`: the time divider's C string (":" or "'").
            pub time_divider: u32,
        0x434 =>
            /// `mpCountdownElements`: `cTextureElement`s "go", "nm1w", "nm2w", "nm3w".
            pub countdown_elements: [u32; 4],
        0x444 =>
            /// `mpNumWhite`: `cTextureElement`s "nm1w" to "nm6w".
            pub num_white: [u32; 6],
        0x45c =>
            /// `mpNumOrdinal`: `cTextureElement`s "st_w", "nd_w", "rd_w", "th_w".
            pub num_ordinal: [u32; 4],
        0x46c =>
            /// `mpNumSlash`: the "slash" `cTextureElement`.
            pub num_slash: u32,
        0x470 =>
            /// `mpSwitchElem`: the "switch" `cTextureElement`.
            pub switch_elem: u32,
        0x494 =>
            /// `mpGenTexElem`: `cTextureElement`s from the `kGenTexElemID` hash table.
            pub gen_tex_elem: [u32; 26],
        0x4fc =>
            /// `mpAdrenalinElem`: `cTextureElement`s from `kAdrenalinElemTexID[5][3]`.
            pub adrenalin_elem: [[u32; 3]; 5],
        0x538 =>
            /// `mpSphereElem`: the "Sphere" `cTextureElement`.
            pub sphere_elem: u32,
        0x53c =>
            /// `mBoostBarConfig`: the vertical bars of the 1P and 2P HUD.
            pub boost_bar_config: [BarConfig; 2],
        0x54c =>
            /// `mWipeoutMeterConfig1P`.
            pub wipeout_meter_config_1p: BarConfig,
        0x554 =>
            /// `mWipeoutMeterConfig2P`.
            pub wipeout_meter_config_2p: BarConfig,
        0x55c =>
            /// `mTextUberIndexLast`: which Uber hint `TEXT_UBER_HELP` shows.
            pub text_uber_index_last: i32,
        0xa44 =>
            /// `mMessageFrame`.
            pub message_frame: f32,
        0xc94 =>
            /// `mNISSkipMessageFrame`: -1.0 for none.
            pub nis_skip_message_frame: f32,
    }
    skip [(0x474, 0x20)]
    partial: true
}

impl Hud1P {
    /// `mpFEFont`.
    pub const FE_FONT: u32 = 0x428;
    /// `mpHUDFont`.
    pub const HUD_FONT: u32 = 0x42c;
    /// `mGlow`: an embedded `cTextureElement` (0x20).
    pub const GLOW: u32 = 0x474;
    /// `mTextUberHelp`: a `tTextPictLine` (0x14c).
    pub const TEXT_UBER_HELP: u32 = 0x560;
    /// `mTextRecoverHelp`: a `tTextPictLine`.
    pub const TEXT_RECOVER_HELP: u32 = 0x6ac;
    /// `mTextRecoverHelpAlt`: a `tTextPictLine`.
    pub const TEXT_RECOVER_HELP_ALT: u32 = 0x7f8;
    /// `mSkipMessage`: a `tTextPictLine` (the render reads its font pointer at +0x8).
    pub const TEXT_SKIP_MESSAGE: u32 = 0xb48;
    /// `mMessage`: 128 UTF-16 units (0x100 bytes).
    pub const MESSAGE: u32 = 0x944;
    /// `mNetStatusMessage`: 128 UTF-16 units (0x100 bytes).
    pub const NET_STATUS_MESSAGE: u32 = 0xa48;
    /// The byte length of each message array.
    pub const MESSAGE_BYTES: u32 = 0x100;
    /// The stride of a `tTextPictLine`.
    pub const TEXT_PICT_LINE_SIZE: u32 = 0x14c;
    /// `mBigRadioText[5]`: 0x68-byte lines, a 96-byte C string then the size.
    pub const BIG_RADIO_TEXT: u32 = 0x19c;
    pub const BIG_RADIO_TEXT_STRIDE: u32 = 0x68;
    pub const BIG_RADIO_TEXT_LEN: u32 = 96;
    /// `mSlopeStylePlaceInfo[3]`: 0x18-byte lines, a 16-byte C string then [`SsPlace`].
    pub const SLOPE_STYLE_PLACE: u32 = 0x3dc;
    pub const SLOPE_STYLE_PLACE_STRIDE: u32 = 0x18;
    pub const SLOPE_STYLE_SCORE_LEN: u32 = 16;

    /// `mBigRadioText[i]`'s size.
    pub fn big_radio_text_size(&mut self, i: usize) -> &mut [f32; 2] {
        match i {
            0 => &mut self.big_radio_text_size_0,
            1 => &mut self.big_radio_text_size_1,
            2 => &mut self.big_radio_text_size_2,
            3 => &mut self.big_radio_text_size_3,
            4 => &mut self.big_radio_text_size_4,
            _ => panic!("mBigRadioText[{i}] is out of range"),
        }
    }

    /// `mBigRadioText[i]`'s size, read.
    pub fn radio_text_size(&self, i: usize) -> [f32; 2] {
        match i {
            0 => self.big_radio_text_size_0,
            1 => self.big_radio_text_size_1,
            2 => self.big_radio_text_size_2,
            3 => self.big_radio_text_size_3,
            4 => self.big_radio_text_size_4,
            _ => panic!("mBigRadioText[{i}] is out of range"),
        }
    }

    /// `mSlopeStylePlaceInfo[i]`'s numbers.
    pub fn slope_style_place(&mut self, i: usize) -> &mut SsPlace {
        match i {
            0 => &mut self.slope_style_place_0,
            1 => &mut self.slope_style_place_1,
            2 => &mut self.slope_style_place_2,
            _ => panic!("mSlopeStylePlaceInfo[{i}] is out of range"),
        }
    }
}

/// Read the HUD at `addr` (the typed HUD when one lives there, else the guest bytes).
pub fn read_hud<R>(c: &mut Cpu, addr: u32, f: impl FnOnce(&Hud1P) -> R) -> R {
    c.read_object(addr, f)
}

/// Change the HUD at `addr` (the typed HUD when one lives there, else the guest bytes).
pub fn with_hud<R>(c: &mut Cpu, addr: u32, f: impl FnOnce(&mut Hud1P) -> R) -> R {
    c.with_view(addr, f)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ssx3_ee_rt::guest_struct::GuestField;

    #[test]
    fn layout() {
        Hud1P::check_layout();
        assert_eq!(Hud1P::SIZE, 0xc98);
        assert_eq!(<HudRadar as GuestField>::SIZE, 0x3c);
        assert_eq!(<HudRiderInfo as GuestField>::SIZE, 0x8c);
        assert_eq!(<SsPlace as GuestField>::SIZE, 0x8);
        assert_eq!(
            Hud1P::BIG_RADIO_TEXT + 5 * Hud1P::BIG_RADIO_TEXT_STRIDE,
            0x3a4
        );
        assert_eq!(
            Hud1P::SLOPE_STYLE_PLACE + 3 * Hud1P::SLOPE_STYLE_PLACE_STRIDE,
            0x424
        );
        assert_eq!(<BarConfig as GuestField>::SIZE, 0x8);
    }

    #[test]
    fn named_offsets_match_the_reference() {
        let at = |name: &str| {
            Hud1P::FIELDS
                .iter()
                .find(|f| f.0 == name)
                .map(|f| f.1 as u32)
                .unwrap()
        };
        assert_eq!(at("fe_font"), Hud1P::FE_FONT);
        assert_eq!(at("hud_font"), Hud1P::HUD_FONT);
        assert_eq!(at("message_frame"), Hud1P::MESSAGE + Hud1P::MESSAGE_BYTES);
        assert_eq!(at("big_radio_text_size_4"), 0x39c);
        assert_eq!(at("slope_style_place_2"), 0x41c);
        assert_eq!(Hud1P::MESSAGE_BYTES, 0x100);
        assert_eq!(at("render_flags"), 0x3cc);
        assert_eq!(at("nis_skip_message_frame"), 0xc94);
    }
}
