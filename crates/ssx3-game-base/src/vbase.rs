//! `VbPtr`: a g++ 2.95 virtual-base pointer (`_vb$<n><Class>`), the word a class with a virtual
//! base keeps to find that base. It holds an address inside the same object.
//!
//! The rider handler has 31 of them (one per part, pointing at its `cRider`), `cSSXAudio` five
//! (its bases' shared `cBankManager`, `cStreamSys` and `cSoundSys`). Each is a typed object of
//! its own, keyed by the word's address, once the creator has written every link and adopted
//! them ([`adopt_vbases`]). Until then, and for an address no creator adopted (a fixture's, a
//! register-level caller's), [`vbase`] and [`set_vbase`] read and write the guest word exactly
//! as a raw access does.
//!
//! The vptrs stay guest words; they are not here.

use ssx3_ee_rt::Cpu;

ssx3_ee_rt::guest_struct! {
    /// A g++ 2.95 virtual-base pointer (`_vb$<n><Class>`).
    pub struct VbPtr: 0x4 {
        0x00 =>
            /// The virtual base's address.
            pub target: u32,
    }
}

/// The virtual base the word at `at` names (the typed word when it is live, else the guest word).
pub fn vbase(c: &mut Cpu, at: u32) -> u32 {
    c.read_object::<VbPtr, _>(at, |v| v.target)
}

/// Set the word at `at` (the typed word when it is live, else the guest word).
pub fn set_vbase(c: &mut Cpu, at: u32, target: u32) {
    c.with_view::<VbPtr, _>(at, |v| v.target = target);
}

/// Adopt the word at `at` as a typed object (its guest value is read once).
pub fn adopt_vbase(c: &mut Cpu, at: u32) {
    c.object::<VbPtr>(at);
}

/// Adopt the words at `base + offset` for every offset.
pub fn adopt_vbases(c: &mut Cpu, base: u32, offsets: &[u32]) {
    for &o in offsets {
        adopt_vbase(c, base.wrapping_add(o));
    }
}

/// Release the words at `base + offset` for every offset (the guest block holds their values).
pub fn release_vbases(c: &mut Cpu, base: u32, offsets: &[u32]) {
    for &o in offsets {
        c.release_object(base.wrapping_add(o));
    }
}

/// The rider handler's 31 `_vb$6cRider` words, relative to the handler (`cRiderHandler`), with
/// the part each belongs to (`riderhandler.h`).
pub const RIDER_HANDLER_VBASES: [(u32, &str); 31] = [
    (0x18, "cGroundMotion"),
    (0x24, "cAirMotion"),
    (0x70, "cWipeoutMotion"),
    (0xa0, "cStaticMotion"),
    (0x100, "cRailslideMotion"),
    (0x1b0, "cHandplantMotion"),
    (0x1c0, "cCruiseControl"),
    (0x1e4, "cBoardPressControl"),
    (0x1f0, "cPrewindControl"),
    (0x200, "cBumpControl"),
    (0x224, "cNaturalAirControl"),
    (0x288, "cSpinControl"),
    (0x2a4, "cGateControl"),
    (0x2b8, "cRailslideControl"),
    (0x340, "cWipeoutControl"),
    (0x358, "cResetControl"),
    (0x364, "cFinishLineControl"),
    (0x384, "cHandplantControl"),
    (0x398, "cUberGrindControl"),
    (0x3a0, "cVoidControl"),
    (0x3b0, "cBoardWakeFX"),
    (0x470, "cBoardSparkFX"),
    (0x520, "cBoardTrailFX"),
    (0x610, "cSpeedBoostFX"),
    (0x9c0, "cTrickBoostFX"),
    (0xad0, "cAirStreamerFX"),
    (0xaf0, "cAngerFX"),
    (0xb00, "cPlayerIndicatorFX"),
    (0xb40, "cDynamicSprayFX"),
    (0xc70, "cPunchFX"),
    (0xd20, "cCheatFX"),
];

/// The five `_vb$` words of `cSSXAudio`, relative to the allocation.
pub const AUDIO_VBASES: [(u32, &str); 5] = [
    (0x0, "cBankSys::_vb$12cBankManager"),
    (0x118, "cMusicSys::_vb$10cStreamSys"),
    (0x5560, "cSpeechSys::_vb$10cStreamSys"),
    (0x6e70, "cSndPlayOpts::_vb$9cSoundSys"),
    (0x7768, "cStreamSys::_vb$12cBankManager"),
];

/// The offsets of [`RIDER_HANDLER_VBASES`], for [`adopt_vbases`] and [`release_vbases`].
pub fn rider_handler_vbase_offsets() -> [u32; 31] {
    RIDER_HANDLER_VBASES.map(|(o, _)| o)
}

/// The offsets of [`AUDIO_VBASES`], for [`adopt_vbases`] and [`release_vbases`].
pub fn audio_vbase_offsets() -> [u32; 5] {
    AUDIO_VBASES.map(|(o, _)| o)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::SsxAudio;
    use crate::race::rider::Rider;
    use crate::race::rider_handler::*;

    const AT: u32 = 0x0010_0000;

    #[test]
    fn layout() {
        VbPtr::check_layout();
        assert_eq!(VbPtr::SIZE, 4);
        let o = rider_handler_vbase_offsets();
        assert!(o.windows(2).all(|w| w[0] < w[1]));
        let a = audio_vbase_offsets();
        assert!(a.windows(2).all(|w| w[0] < w[1]));
    }

    #[test]
    fn view_then_adopted_word() {
        let mut c = Cpu::detached();
        c.bus.write32(AT + 0x18, 0x1234);
        assert_eq!(vbase(&mut c, AT + 0x18), 0x1234);
        set_vbase(&mut c, AT + 0x18, 0x5678);
        assert_eq!(c.bus.read32(AT + 0x18), 0x5678, "a view writes through");
        assert!(c.live_object::<VbPtr>(AT + 0x18).is_none());
        adopt_vbases(&mut c, AT, &[0x18, 0x24]);
        assert!(c.live_object::<VbPtr>(AT + 0x18).is_some());
        assert_eq!(vbase(&mut c, AT + 0x18), 0x5678);
        set_vbase(&mut c, AT + 0x24, 0x9abc);
        assert_eq!(vbase(&mut c, AT + 0x24), 0x9abc);
        release_vbases(&mut c, AT, &[0x18, 0x24]);
        assert!(c.live_object::<VbPtr>(AT + 0x18).is_none());
        assert_eq!(
            vbase(&mut c, AT + 0x24),
            0x9abc,
            "release flushes the value"
        );
    }

    /// No field of a generated part, the handler state, the rider or the audio system covers one
    /// of the 36 words.
    #[test]
    fn no_typed_field_covers_a_vbase_word() {
        fn clear(what: &str, base: u32, fields: &[(&str, usize, usize)], words: &[u32]) {
            for f in fields {
                let (lo, hi) = (base + f.1 as u32, base + (f.1 + f.2) as u32);
                for &w in words {
                    assert!(
                        !(lo < w + 4 && w < hi),
                        "{what}.{} [{lo:#x},{hi:#x}) covers the vbase word at {w:#x}",
                        f.0
                    );
                }
            }
        }
        let words = rider_handler_vbase_offsets();
        macro_rules! parts {
            ($($ty:ident @ $at:ident),* $(,)?) => {
                $( clear(stringify!($ty), $at, $ty::FIELDS, &words); )*
            };
        }
        parts!(
            GroundMotion @ GROUND_MOTION,
            AirMotion @ AIR_MOTION,
            WipeoutMotion @ WIPEOUT_MOTION,
            RailslideMotion @ RAILSLIDE_MOTION,
            HandplantMotion @ HANDPLANT_MOTION,
            BoardPressControl @ BOARD_PRESS_CONTROL,
            NaturalAirControl @ NATURAL_AIR_CONTROL,
            SpinControl @ SPIN_CONTROL,
            GateControl @ GATE_CONTROL,
            RailslideControl @ RAILSLIDE_CONTROL,
            WipeoutControl @ WIPEOUT_CONTROL,
            ResetControl @ RESET_CONTROL,
            FinishLineControl @ FINISH_LINE_CONTROL,
            HandplantControl @ HANDPLANT_CONTROL,
            UberGrindControl @ UBER_GRIND_CONTROL,
            BoardWakeFx @ BOARD_WAKE_FX,
            BoardSparkFx @ BOARD_SPARK_FX,
            BoardTrailFx @ BOARD_TRAIL_FX,
            SpeedBoostFx @ SPEED_BOOST_FX,
            TrickBoostFx @ TRICK_BOOST_FX,
            AirStreamerFx @ AIR_STREAMER_FX,
            AngerFx @ ANGER_FX,
            PlayerIndicatorFx @ PLAYER_INDICATOR_FX,
            DynamicSprayFx @ DYNAMIC_SPRAY_FX,
            PunchFx @ PUNCH_FX,
            CheatFx @ CHEAT_FX,
            RiderHandlerState @ RIDER_HANDLER_STATE,
        );
        // The rider sits at +0xe10 of a player (+0xf50 of a computer), after the handler's
        // last byte: its fields cannot reach a handler word.
        assert!(RIDER_HANDLER_STATE + RiderHandlerState::SIZE <= Rider::IN_PLAYER);
        assert_eq!(Rider::SIZE, 0xb40);
        let audio = audio_vbase_offsets();
        clear("SsxAudio", 0, SsxAudio::FIELDS, &audio);
    }
}
