//! `src/sound/soundsys.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use ssx3_ee_rt::funcs::GuestFn;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// Callees and fixed addresses.

pub(crate) mod callee {}

/// Cross-shard direct calls the generator emitted as `call_indirect`.
pub(crate) mod table {}

/// Cross-shard direct calls the generator emitted as `call_indirect`.
pub(crate) mod addr {}

/// `GetHashValue32` (0x317670) and the UI object lookups, which the generator
/// emitted as cross-shard `call_indirect`s.
pub(crate) mod table_callee {}

// ---------------------------------------------------------------------------
// Crowd audio.

// ---------------------------------------------------------------------------
// INI parser.

// ---------------------------------------------------------------------------
// PS2 sound manager and its SPU-block free list.

// ---------------------------------------------------------------------------
// Audio curve evaluation.

// ---------------------------------------------------------------------------
// Audio scoring.

// ---------------------------------------------------------------------------
// Sound.

// ---------------------------------------------------------------------------
// Audio.

// ---------------------------------------------------------------------------
// Sound (s08).

// ---------------------------------------------------------------------------
// Audio character masks: two jump-table lookups in `.rodata`.

// ---------------------------------------------------------------------------
// The body.

// ---------------------------------------------------------------------------
// Audio.

// ---------------------------------------------------------------------------
// Ini parser, script engine, replay and codec.

// ---------------------------------------------------------------------------
// Audio.

// ---------------------------------------------------------------------------
// Audio and parser helpers.

// ---------------------------------------------------------------------------
// INI parser.

// ---------------------------------------------------------------------------
// Crowd audio.

// ---------------------------------------------------------------------------
// Crowd audio.

// ---------------------------------------------------------------------------
// Audio.

// ---------------------------------------------------------------------------
// `SSXAudioSystem_DJSay212E`/`SSXAudioSystem_DJSay212F` (0x2a2cf0/0x2a2da0): if
// DJ speech is on, push speech context `id` (0x212e/0x212f) and hand the
// language and context masks to the speech system.

// ---------------------------------------------------------------------------
// `IniParser_ReadQuotedString` (0x2a7cf0): skip whitespace, expect a quote,
// copy characters until the closing quote, expect a quote, terminate the
// string and return its buffer.

// ---------------------------------------------------------------------------
// DJ speech wrappers.

// ---------------------------------------------------------------------------
// Audio announcer lines.

// ---------------------------------------------------------------------------
// SSXAudioSystem_DJSay20E9 (0x00002a23d0).

// ---------------------------------------------------------------------------
// DJ / arcade speech wrappers.

// ---------------------------------------------------------------------------
// MIDI play-parameter ring buffer.

// ---------------------------------------------------------------------------
// Audio: play a sound.

// ---------------------------------------------------------------------------
// Audio: rail-change sound.

// ---------------------------------------------------------------------------
// Audio: looping effect.

pub(crate) mod tracked {}

pub(crate) mod pending_speech {}

pub(crate) mod speech_callee {}

pub(crate) mod object_loop {}

pub(crate) mod object_loop_callee {}

// ---------------------------------------------------------------------------
// SSXAudioSystem_UpdateRaceLoopSfx (0x29d290)

pub(crate) mod airborne_riders {}

pub(crate) mod loop_sfx {}

// ------------------------------------------- SSXAudioSystem_UpdateUberSpeech

// ---------------------------------------------------------------------------
// CrowdAudio_Update (0x2a6d18)

// ---------------------------------------------------------------------------
// SSXAudioSystem_CalcSurfaceLoopRemoteGroup0 (0x293b50)

// -------------------------------------------- SSXAudioSystem_PlayWallHitSound

pub(crate) mod rider_air_state {}

// -- 0x002a77c8 CrowdAudio_GetInstanceReaction -------------------------------

// ---------------------------------------------------------------------------
// SSXAudioSystem_PlayBoostEmptySound

// ---------------------------------------------------------------------------
// SSXAudioSystem_OnRacePositionChange

// ---------------------------------------------------------------------------
// SSXAudioSystem_IsTrackedSoundPlaying (0x295028, sound/soundsys.cpp)

// from the ring

// ---------------------------------------------------------------------------
// SSXAudioSystem_TrackSound (0x295628)
// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// SSXAudioSystem_StartBoostSound (0x298d90)
// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// SSXAudioSystem_CalcSurfaceLoopGroup1.

pub(crate) mod wipeout_rider {}

pub(crate) mod wipeout_queue {}

// ---------------------------------------------------------------------------
// 0x002974a0 SSXAudioSystem_PlayObjectSound

pub(crate) mod rs207d {}

// ---------------------------------------------------------------------------
// SSXAudioSystem_StartObjectLoop

// ---------------------------------------------------------------------------
// SSXAudioSystem_StartWipeoutLoop2 (0x296e80).

// ---------------------------------------------------------------------------
// 0x002a77a8 CrowdAudio_PitchBendCallback

// ---------------------------------------------------------------------------
// CrowdAudio_InstanceSetSourceParam (0x2a5cd8).

// ---------------------------------------------------------------------------
// SSXAudioSystem_StartBoardEdgeLoop (0x292508)

pub(crate) mod closer_view {}

pub(crate) mod wipeout_recover {

    // Cross-shard direct calls (emitted as `call_indirect`).
}

// ---------------------------------------------------------------------------
// SSXAudioSystem_StartWipeoutLoop (0x296868).
//
// The first of two wipeout loops: the same code as
// SSXAudioSystem_StartWipeoutLoop2 (0x296e80) with its own handle slot
// (+0x774), record kind (0x33) and record default (0x4a36b0).

// ---------------------------------------------------------------------------
// 0x002910e0 SSXAudioSystem_StartAmbienceLoop

// ---------------------------------------------------------------------------
// SND_FireEvents (0x3b5f98)
// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// CrowdAudio_UpdatePitchBend (0x2a68b0)
// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// SSXAudioSystem_StopCharacterSpeech (0x2a1028)

// ---------------------------------------------------------------------------
// SSXAudioSystem_GetSpeechCategory (0x29eee0)
// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// SSXAudioSystem_PlayWipeoutCrowdReaction (0x2961f0)
// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// SSXAudioSystem_GetRiderSpeedVolume (0x290c40)

// ---------------------------------------------------------------------------
// 0x0029f378 SSXAudioSystem_GetGruntVoice

// ---------------------------------------------------------------------------
// 0x002a10c0 SSXAudioSystem_IsCharacterSpeaking

// ---------------------------------------------------------------------------
// 0x0029ab08 SSXAudioSystem_ResetBoostTickPitch

// ---------------------------------------------------------------------------
// SSXAudioSystem_CalcEdgeLoopGroup1 (0x293dc0)

// ---------------------------------------------------------------------------
// SSXAudioSystem_CalcSurfaceLoopRemoteGroup1 (0x293b70)

// ---------------------------------------------------------------------------
// Audio_EvalCurveTable (0x290c10)

// ---------------------------------------------------------------------------
// SSXAudioSystem_GetSpeechCategoryVolume (0x29f000)

// ---------------------------------------------------------------------------
// SSXAudioSystem_GetRiderRivalry (0x2a1820)

// ---------------------------------------------------------------------------
// SSXAudioSystem_RiderSay2077 (0x2a0e70)

// ---------------------------------------------------------------------------
// SSXAudioSystem_GetGruntBankId (0x29f620)

/// The rider's audio object (`self+0x6c0`).
pub const GRUNT_RIDER_AUDIO: u32 = 0x6c0;

// ---------------------------------------------------------------------------
// SSXAudioSystem_StopWipeoutLoop2 / _StopWipeoutLoop (0x297438 / 0x296e20).

// ---------------------------------------------------------------------------
// SSXAudioSystem_GetRiderSpeechMask (0x29f330).

// --------------------------------------- SSXAudioSystem_GetRiderVoiceMask

// ------------------------------------------------ SSXAudioSystem_GetFadeMask

pub(crate) mod landing_rider {}

// ---------------------------------------------------------------------------
// SSXAudioSystem_UpdateBoostMeterSounds

// ---------------------------------------------------------------------------
// SSXAudioSystem_PlayRiderGrunt (0x29f660)

// ---------------------------------------------------------------------------
// Audio_PlayPushedSound
// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// SSXAudioSystem_PlayTakeoffSound
// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// SSXAudioSystem_RiderSay2083
// ---------------------------------------------------------------------------

// ------------------------------------ SSXAudioSystem_PlayRiderCollisionSound

// ---------------------------------------------------------------------------
// SSXAudioSystem_SpeechRiderCollision (0x2a0a30, soundsys.cpp)

// ---------------------------------------------------------------------------
// IniParser_SkipWhitespace (0x2a78f8)

// ---------------------------------------------------------------------------
// SSXAudioSystem_PlayTrickPointsTick (0x29a7d8)

// ---------------------------------------------------------------------------
// SSXAudioSystem_CalcSurfaceLoopGroup2 (0x293948)

// ---------------------------------------------------------------------------
// IniParser_NextSection

// ---------------------------------------------------------------------------
// SSXAudioSystem_PlayMultiplierSfx (0x29ced8)

// 0x00289470 SSXAudioSystem_ReadPlaylistNames: a `loop { match pc` block
// dispatcher with no `__entries` twin, skipped.

// ---------------------------------------------------------------------------
// The inlined `sndPlayVoice` of the SSXAudioSystem sound-effect triggers.
//
// `**(audio + 0x118)` is the voice array: a `params` block at `+0x1d8` (a
// stack of per-voice parameter levels) and the current level index `top` at
// `+0x1f4`. Every trigger pushes a level (`top += 1`), copies the 24-byte
// default entry (`+0x1dc..+0x1f3`) into `params[0x20][top]`, clears and
// fills the per-level arrays and then asks the voice manager for a handle.
// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// SSXAudioSystem_RiderSay20B8 (0x2a1560).

// ---------------------------------------------------------------------------
// SSXAudioSystem_TriggerSpeechEvent (0x2a19d8).

// ---------------------------------------------------------------------------
// SSXAudioSystem_ReturnTrue_1bd0 (0x2a1bd0).

// ---------------------------------------------------------------------------
// SSXAudioSystem_GetFinishSpeechMask (0x2a1e68).

// ---------------------------------------------------------------------------
// SSXAudioSystem_DJSay210B (0x2a2a10) and DJSay212D (0x2a2c30).

// ---------------------------------------------------------------------------
// SSXAudioSystem_PASay20C3 (0x2a3400).

// ---------------------------------------------------------------------------
// SSXAudioSystem_PASay20C7 (0x2a3860).

// ---------------------------------------------------------------------------
// Callees and globals.

// ---------------------------------------------------------------------------
// SSXAudioSystem_CrowdStreamDoneCallback

// ---------------------------------------------------------------------------
// SSXAudioSystem_IsSectionSpeechPending

// ---------------------------------------------------------------------------
// SSXAudioSystem_ArcadeSay20A9 / ArcadeSay2133

// ---------------------------------------------------------------------------
// CrowdAudio_InstancePlayTrick / InstancePlayFall

// ---------------------------------------------------------------------------
// `CrowdAudio_dtor` (0x2a6b50), a.k.a. `cCrowdSys::~cCrowdSys`.

#[cfg(test)]
pub(crate) mod tests {

    use crate::difftest::Rng;

    pub(crate) use crate::game::fe::festatetrophyroom::tests::w;

    // ------------------------------------------------------- sound / track slots

    // ------------------------------------------------------------- audio

    // ------------------------------------------------------------------
    // Audio.

    // ------------------------------------------------------------------
    // Sound.

    // ------------------------------------------------------ audio mask tables

    // ---------------------------------------------------------------- audio

    // -------------------------------------------------- parser, replay, codec

    // --------------------------------------------------------------- audio

    // ------------------------------------------------------------------
    // INI parser.

    // ---------------------------------------------------------------- audio

    // ------------------------------------------------------------ audio DJ

    // ------------------------------------------------------------ DJ speech

    // --------------------------------------------------------- arcade speech

    // -- 0x002947b0 SSXAudioSystem_UpdateAirborneRiders ------------------------

    // -- 0x00294678 SSXAudioSystem_UpdateRiderAirState ------------------------

    // -- 0x002a77c8 CrowdAudio_GetInstanceReaction -----------------------------

    // ------------------------------------------------------ SSXAudioSystem

    // audio is defined in this module

    use ssx3_ee_rt::Cpu;

    // -- 0x002a1028 SSXAudioSystem_StopCharacterSpeech ------------------------

    // -- 0x002a10c0 SSXAudioSystem_IsCharacterSpeaking ------------------------

    // -- 0x0029ab08 SSXAudioSystem_ResetBoostTickPitch -----------------------

    // The world's addresses (the same ones `rs207d_world_m2` uses).

    // -- 0x290c10 Audio_EvalCurveTable --------------------------------------

    // -- 0x29f000 SSXAudioSystem_GetSpeechCategoryVolume -------------------

    // -- 0x2a1820 SSXAudioSystem_GetRiderRivalry ---------------------------

    // -- 0x2a0e70 SSXAudioSystem_RiderSay2077 ------------------------------

    // -- SSXAudioSystem_GetRiderSpeechMask ----------------------------------

    //@FAKES@

    /// Gated fakes for the callees with override slots: with the magic word
    /// at `OC749_CTRL` they return per-callee results (and may unwind); with
    /// the gate off they run what the slot held before.
    macro_rules! oc749_fakes {
        ($($fake:ident = $addr:expr, $shard:ident :: $slot:ident / $gen:ident;)*) => {
            $(
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(OC749_CTRL) != OC749_MAGIC {
                        return fakes::fall_back(c, fakes::prev_cell($fake), ee::$shard::$gen);
                    }
                    if oc749_unwind(c) {
                        return;
                    }
                    oc749_fake_body(c, $addr);
                    ret(c);
                }
            )*
        };
    }

    oc749_fakes! {}

    // -- SSXAudioSystem_OnStartGateOpen ---------------------------------------

    // Fixture objects, all in DATA+0x200000 and up: clear of the fake log
    // (DATA+0x100000) and of the pointers the fakes return (DATA..DATA+0x40000).

    macro_rules! oc807_fakes {
        ($(($fake:ident, $prev:ident, $slot:expr, $gen:expr, $addr:expr)),* $(,)?) => {
            $(
                static $prev: AtomicUsize = AtomicUsize::new(0);
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(OC807_CTRL) != OC807_MAGIC {
                        return fakes::fall_back(c, &$prev, $gen);
                    }
                    oc807_fake_call(c, $addr);
                }
            )*
        };
    }

    oc807_fakes!();

    macro_rules! oc808_fakes {
        ($(($fake:ident, $prev:ident, $slot:expr, $gen:expr, $addr:expr, $idx:expr)),* $(,)?) => {
            $(
                static $prev: AtomicUsize = AtomicUsize::new(0);
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(OC808_CTRL) != OC808_MAGIC {
                        return fakes::fall_back(c, &$prev, $gen);
                    }
                    oc808_fake_call(c, $addr, $idx);
                }
            )*
        };
    }

    oc808_fakes!();

    // ------------------------------------------------ OnDelayedSound

    macro_rules! oc1029_hooks {
        ($($slot:path => $addr:literal),* $(,)?) => {};
    }

    oc1029_hooks! {
        ee::s15::OVERRIDE_00416210 => 0x0041_6210,
        ee::s08::OVERRIDE_002B2850 => 0x002b_2850,
        ee::s07::OVERRIDE_002906B8 => 0x0029_06b8,
        ee::s13::OVERRIDE_003B58A0 => 0x003b_58a0,
        ee::s13::OVERRIDE_003B8AB8 => 0x003b_8ab8,
        ee::s13::OVERRIDE_003B58D8 => 0x003b_58d8,
        ee::s08::OVERRIDE_002AD5F0 => 0x002a_d5f0,
        ee::s07::OVERRIDE_00287968 => 0x0028_7968,
        ee::s07::OVERRIDE_00288AE0 => 0x0028_8ae0,
        ee::s07::OVERRIDE_0028B1C8 => 0x0028_b1c8,
        ee::s07::OVERRIDE_00270280 => 0x0027_0280,
    }

    // SSXAudioSystem_RiderSay20BC: the speech callees, and the table entry the
    // tail call goes through (0x4000 is outside the function table: a miss).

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

    // Fixture objects (all below the fakes' call log at DATA+0x100000).
}
