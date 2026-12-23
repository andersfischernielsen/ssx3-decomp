//! `src/sound/soundsys.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::abi::r32;
#[cfg(test)]
use crate::abi::ret;

use crate::call::call_ptr;
use crate::call::guest;
use crate::call::sp;
use crate::call::Callee;

use crate::call::Frame;

use crate::events::back_edge_unwinds;
use crate::events::deliver_event_here;
use crate::events::event_due;

use crate::guest::Addr;

use ssx3_ee as ee;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;

use ssx3_ee_rt::funcs::GuestFn;

use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[
    (0x002a_7ea8, ini_parser_read_int, "IniParser_ReadInt"),
    (0x002a_6d78, crowd_audio_load, "CrowdAudio_Load"),
    (0x002a_7e60, ini_parser_read_float, "IniParser_ReadFloat"),
    (
        0x002a_7040,
        crowd_audio_parse_config,
        "CrowdAudio_ParseConfig",
    ),
    (
        0x002a_8d90,
        ps2_sound_manager_set_output_mode,
        "PS2SoundManager_SetOutputMode",
    ),
];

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

/// `SSXAudioSystem.bankMonitor` (+0): the monitor whose push queue the
/// sound goes through.
#[cfg(test)]
pub(crate) const AUDIO_SYS_MONITOR: u32 = 0x0;

/// `SSXAudioSystem.pushBank` / `.pushSample` (+4 / +8): per-queue-entry
/// word arrays.
#[cfg(test)]
pub(crate) const AUDIO_SYS_PUSH_BANK: u32 = 0x4;

#[cfg(test)]
pub(crate) const AUDIO_SYS_PUSH_SAMPLE: u32 = 0x8;

/// `SSXAudioSystem.sndRoot` (+0x118): `*root` is the sound bank monitor.
#[cfg(test)]
pub(crate) const AUDIO_SYS_SND_ROOT: u32 = 0x118;

/// `Rider.isHuman` / `Rider.isLocal`.
#[cfg(test)]
pub(crate) const RIDER_AUDIO_HUMAN: u32 = 0x874;

#[cfg(test)]
pub(crate) const RIDER_AUDIO_LOCAL: u32 = 0x87c;

/// The bank monitor's push queue (`monitor + 0x1d8`) and its entry count
/// (`queue + 0x1c`, i.e. `monitor + 0x1f4`).
#[cfg(test)]
pub(crate) const MONITOR_PUSH_QUEUE: u32 = 0x1d8;

pub(crate) const MONITOR_PUSH_COUNT: u32 = 0x1f4;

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

pub(crate) mod rs207d {

    /// `float` along-track progress; speech only while it is negative.
    pub const PROGRESS: u32 = 0x470;

    /// `float` heading angle (radians) of the passed rider.
    pub const HEADING: u32 = 0x4cc;

    /// The rider's embedded scripting object (its vtable pointer).
    pub const OBJ: u32 = 0x6c0;

    /// "Local" flag (0: not the local player).
    pub const LOCAL: u32 = 0x87c;

    /// Object vtable slots (`{i16 delta; pad; fn}`): direction vector,
    /// position, "is AI".
    pub const VT_DIR: u32 = 0x10;

    pub const VT_POS: u32 = 0x28;

    pub const VT_IS_AI: u32 = 0x48;

    /// Audio system: the speech system and the last pass time.
    pub const SPEECH: u32 = 0x5560;

    pub const LAST_PASS: u32 = 0x582c;

    /// Race manager: the race time.
    pub const RACE_TIME: u32 = 0x8;

    /// gp: speech settings (`+0x550` speech mode), the post hook, the
    /// listener radius and the three distance limits.
    pub const SPEECH_SETTINGS_GP: u32 = 0x84c;

    pub const SPEECH_MODE: u32 = 0x550;

    pub const POST_HOOK_GP: u32 = 0x173c;

    pub const RADIUS_GP: u32 = 0x5e8;

    pub const MIN_GAP_GP: u32 = 0x456c;

    pub const MAX_GAP_GP: u32 = 0x4568;

    pub const FAR_GAP_GP: u32 = 0x4564;
}

// ---------------------------------------------------------------------------
// SSXAudioSystem_StartObjectLoop

// ---------------------------------------------------------------------------
// SSXAudioSystem_StartWipeoutLoop2 (0x296e80).

pub(crate) const RS207D_IS_SPEECH_VOLUME_ON: Callee = Callee {
    addr: 0x0029_f0a0,
    f: ee::s08::SSXAudioSystem_IsSpeechVolumeOn,
};

pub(crate) const RS207D_IS_INSTANCE_READY: Callee = Callee {
    addr: 0x002b_0e28,
    f: ee::s08::SpeechSystem_IsInstanceReady,
};

pub(crate) const RS207D_GET_RIDER_SPEECH_MASK: Callee = Callee {
    addr: 0x0029_f330,
    f: ee::s08::SSXAudioSystem_GetRiderSpeechMask,
};

pub(crate) const RS207D_GET_RIDER_VOICE_MASK: Callee = Callee {
    addr: 0x002a_1d48,
    f: ee::s08::SSXAudioSystem_GetRiderVoiceMask,
};

pub(crate) const RS207D_GET_RIDER_RIVALRY: Callee = Callee {
    addr: 0x002a_1820,
    f: ee::s08::SSXAudioSystem_GetRiderRivalry,
};

pub(crate) const RS207D_SET_EVENT_CONTEXT: Callee = Callee {
    addr: 0x002b_1458,
    f: ee::s08::SpeechSystem_SetEventContext,
};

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

/// `IniParser::SkipWhitespace` (0x2a78f8).
pub(crate) const OC711_INI_SKIP_WS: Callee = Callee {
    addr: 0x002a_78f8,
    f: ee::s08::f_002a78f8,
};

/// `IniParser::ReadToken` (0x2a7da0).
pub(crate) const OC711_INI_READ_TOKEN: Callee = Callee {
    addr: 0x002a_7da0,
    f: ee::s08::f_002a7da0,
};

/// `int IniParser_ReadInt(IniParser* self)` (0x2a7ea8, `FileParser_GetInt`):
/// skips blanks, reads the next token into the buffer at `self+0xc`, and
/// returns the integer `sscanf(buffer, fmt, &value)` stored (fmt at 0x4a3738).
pub fn ini_parser_read_int(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 17;
        let frame = Frame::open(c, 0x30);
        frame.save(c, S0, 0x20);
        frame.save_ra(c, 0x10);
        c.g[S0][0] = c.g[A0][0];
        OC711_INI_SKIP_WS.call(c, 0x002a_7ebc)?;
        c.g[A0][0] = c.g[S0][0];
        OC711_INI_READ_TOKEN.call(c, 0x002a_7ec4)?;
        c.g[A1][0] = 0x004a_0000;
        c.g[A0][0] = sx((c.g[S0][0] as u32).wrapping_add(0xc));
        c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x3738));
        c.g[A2][0] = c.g[SP][0];
        call_ptr(c, 0x0041_78b0, 0x002a_7ed8)?;
        c.g[V0][0] = Addr(sp(c)).lw(c);
        frame.restore(c, S0, 0x20);
        frame.restore_ra(c, 0x10);
        frame.close(c);
        Ok(())
    });
}

// ---------------------------------------------------------------------------
// IniParser_NextSection

/// `IniParser::SkipWhitespace` (0x2a78f8).
pub(crate) const OC752_INI_SKIP_WS: Callee = Callee {
    addr: 0x002a_78f8,
    f: ee::s08::f_002a78f8,
};

/// `IniParser::ReadToken` (0x2a7da0).
pub(crate) const OC752_INI_READ_TOKEN: Callee = Callee {
    addr: 0x002a_7da0,
    f: ee::s08::f_002a7da0,
};

/// `float IniParser_ReadFloat(IniParser* self)` (0x2a7e60, `FileParser_GetFloat`):
/// skips blanks, reads the next token into the buffer at `self+0xc`, and
/// returns the float `sscanf(buffer, fmt, &value)` stored (fmt at 0x4a3730,
/// `"%f"`); the result is loaded into `f0` from the stack slot.
pub fn ini_parser_read_float(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 17;
        let frame = Frame::open(c, 0x30);
        frame.save(c, S0, 0x20);
        frame.save_ra(c, 0x10);
        c.g[S0][0] = c.g[A0][0];
        OC752_INI_SKIP_WS.call(c, 0x002a_7e74)?;
        c.g[A0][0] = c.g[S0][0];
        OC752_INI_READ_TOKEN.call(c, 0x002a_7e7c)?;
        c.g[A1][0] = 0x004a_0000;
        c.g[A0][0] = sx((c.g[S0][0] as u32).wrapping_add(0xc));
        c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x3730));
        c.g[A2][0] = c.g[SP][0];
        call_ptr(c, 0x0041_78b0, 0x002a_7e90)?;
        let value = frame.at(c, 0);
        c.lwc1(0, value);
        frame.restore(c, S0, 0x20);
        frame.restore_ra(c, 0x10);
        frame.close(c);
        Ok(())
    });
}

// ---------------------------------------------------------------------------
// SSXAudioSystem_PlayMultiplierSfx (0x29ced8)

/// `void CrowdAudio_Load(CrowdSys* self, char* name, char* ext, int n, int a4)` (0x2a6d78).
///
/// Allocates `n` crowd voices (0x190 bytes each, `"CrowdInstances"`), clears
/// the three crowd entries and their curves (`0x2a4cf8`), initialises every
/// voice (`CrowdAudio_InitInstance`) with the cheer bank (`a4`), then parses
/// the `.inf` file `name`: the GLOBAL section and the section `ext` (each
/// through `0x2a7040` when found).
pub fn crowd_audio_load(c: &mut Cpu) {
    guest(c, |c| {
        'b_2a6e0c: {
            c.cycles += 31;
            c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x8c0));
            c.g[V0][0] = 0x190;
            c.sq(23, (c.g[SP][0] as u32).wrapping_add(0x840));
            c.g[S7][0] = c.g[A3][0];
            c.sq(22, (c.g[SP][0] as u32).wrapping_add(0x850));
            c.mult(0, 2, 23, 2);
            c.sw((c.g[SP][0] as u32).wrapping_add(0x810), c.g[A1][0]);
            c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x8b0));
            c.g[S6][0] = c.g[A0][0];
            c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x8a0));
            c.g[A1][0] = 0x480000;
            c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x890));
            c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x3108));
            c.sq(20, (c.g[SP][0] as u32).wrapping_add(0x870));
            c.g[A0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x10));
            c.sw((c.g[SP][0] as u32).wrapping_add(0x814), c.g[A2][0]);
            c.g[A3][0] = 0u64;
            c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x880));
            c.g[A2][0] = 0u64;
            c.sq(21, (c.g[SP][0] as u32).wrapping_add(0x860));
            c.g[S4][0] = sx((c.g[S6][0] as u32).wrapping_add(0x18));
            c.sq(30, (c.g[SP][0] as u32).wrapping_add(0x830));
            c.g[S1][0] = sx((c.g[S7][0] as u32).wrapping_sub(0x1));
            c.sd((c.g[SP][0] as u32).wrapping_add(0x820), c.g[RA][0]);
            c.sw((c.g[S6][0] as u32).wrapping_add(0x14), c.g[S7][0]);
            c.sw((c.g[SP][0] as u32).wrapping_add(0x818), c.g[T0][0]);
            call_ptr(c, 0x00317e30, 0x002a6de4)?;
            c.g[S2][0] = sx((c.g[V0][0] as u32).wrapping_add(0x10));
            c.sw(c.g[V0][0] as u32, c.g[S7][0]);
            let t = c.g[S7][0] == 0u64;
            c.g[S0][0] = c.g[S2][0];
            if t {
                break 'b_2a6e0c;
            } else {
                c.cycles += 1;
                c.g[S3][0] = 0xffffffffffffffff;
                'l_2a6df8: loop {
                    c.cycles += 5;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[S1][0] = sx((c.g[S1][0] as u32).wrapping_sub(0x1));
                    call_ptr(c, 0x002a4d68, 0x002a6e04)?;
                    let t = c.g[S1][0] != c.g[S3][0];
                    c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x190));
                    if t {
                        if event_due(c) {
                            deliver_event_here(c, 0x002a6df8);
                        }
                        continue 'l_2a6df8;
                    } else {
                        break 'b_2a6e0c;
                    }
                }
            }
        }
        c.cycles += 9;
        c.sw(c.g[S4][0] as u32, c.g[S2][0]);
        c.g[S5][0] = sx((c.g[S6][0] as u32).wrapping_add(0x34));
        c.g[S4][0] = sx((c.g[S6][0] as u32).wrapping_add(0x4c));
        c.g[S3][0] = sx((c.g[S6][0] as u32).wrapping_add(0x1c));
        c.g[S0][0] = sx((c.g[S6][0] as u32).wrapping_add(0x6c));
        c.g[S2][0] = sx((c.g[S6][0] as u32).wrapping_add(0x68));
        c.g[S1][0] = sx((c.g[S6][0] as u32).wrapping_add(0x64));
        c.g[FP][0] = sx((c.g[S6][0] as u32).wrapping_add(0x168));
        'l_2a6e30: loop {
            c.cycles += 17;
            c.sw(c.g[S1][0] as u32, 0u64);
            c.g[A0][0] = c.g[S4][0];
            c.sw(c.g[S2][0] as u32, 0u64);
            c.g[S4][0] = sx((c.g[S4][0] as u32).wrapping_add(0x54));
            c.sw(c.g[S0][0] as u32, 0u64);
            c.g[S2][0] = sx((c.g[S2][0] as u32).wrapping_add(0x54));
            c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x54));
            c.g[S1][0] = sx((c.g[S1][0] as u32).wrapping_add(0x54));
            call_ptr(c, 0x002a4cf8, 0x002a6e54)?;
            c.g[A0][0] = c.g[S5][0];
            call_ptr(c, 0x002a4cf8, 0x002a6e5c)?;
            c.g[S5][0] = sx((c.g[S5][0] as u32).wrapping_add(0x54));
            c.g[A0][0] = c.g[S3][0];
            call_ptr(c, 0x002a4cf8, 0x002a6e68)?;
            c.g[V0][0] = ((c.g[S0][0] as i64) < (c.g[FP][0] as i64)) as u64;
            let t = c.g[V0][0] != 0u64;
            c.g[S3][0] = sx((c.g[S3][0] as u32).wrapping_add(0x54));
            if t {
                if event_due(c) {
                    deliver_event_here(c, 0x002a6e30);
                }
                continue 'l_2a6e30;
            } else {
                'b_2a6e9c: {
                    c.cycles += 2;
                    let t = (c.g[S7][0] as i64) <= 0;
                    c.g[A3][0] = c.g[S7][0];
                    if t {
                        break 'b_2a6e9c;
                    } else {
                        c.cycles += 1;
                        c.g[V1][0] = 0u64;
                        'l_2a6e80: loop {
                            c.cycles += 7;
                            c.g[V0][0] = c.lw((c.g[S6][0] as u32).wrapping_add(0x18));
                            c.g[A3][0] = sx((c.g[A3][0] as u32).wrapping_sub(0x1));
                            c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x818));
                            c.g[V0][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                            c.sw((c.g[V0][0] as u32).wrapping_add(0xd8), c.g[A0][0]);
                            let t = c.g[A3][0] != 0u64;
                            c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x190));
                            if t {
                                if event_due(c) {
                                    deliver_event_here(c, 0x002a6e80);
                                }
                                continue 'l_2a6e80;
                            } else {
                                break 'b_2a6e9c;
                            }
                        }
                    }
                }
                'b_2a6ed4: {
                    c.cycles += 12;
                    c.g[A1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x810));
                    c.g[A0][0] = c.g[SP][0];
                    c.g[A2][0] = 0x100;
                    call_ptr(c, 0x002a77f8, 0x002a6eac)?;
                    c.g[V1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x4));
                    c.g[A1][0] = 0x4a0000;
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x3570));
                    c.g[A0][0] = c.g[SP][0];
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x8), c.g[V1][0]);
                    call_ptr(c, 0x002a7bf8, 0x002a6ec4)?;
                    let t = c.g[V0][0] == 0u64;
                    c.g[A0][0] = c.g[S6][0];
                    if t {
                        break 'b_2a6ed4;
                    } else {
                        c.cycles += 2;
                        c.g[A1][0] = c.g[SP][0];
                        call_ptr(c, 0x002a7040, 0x002a6ed4)?;
                        break 'b_2a6ed4;
                    }
                }
                'b_2a6ef8: {
                    c.cycles += 7;
                    c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x4));
                    c.g[A0][0] = c.g[SP][0];
                    c.g[A1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x814));
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x8), c.g[V0][0]);
                    call_ptr(c, 0x002a7bf8, 0x002a6ee8)?;
                    let t = c.g[V0][0] == 0u64;
                    c.g[A0][0] = c.g[S6][0];
                    if t {
                        break 'b_2a6ef8;
                    } else {
                        c.cycles += 2;
                        c.g[A1][0] = c.g[SP][0];
                        call_ptr(c, 0x002a7040, 0x002a6ef8)?;
                        break 'b_2a6ef8;
                    }
                }
                c.cycles += 15;
                c.g[A0][0] = c.g[SP][0];
                c.g[A1][0] = 0x2;
                call_ptr(c, 0x002a7890, 0x002a6f04)?;
                c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x8b0));
                c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x8a0));
                c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x890));
                c.lq(19, (c.g[SP][0] as u32).wrapping_add(0x880));
                c.lq(20, (c.g[SP][0] as u32).wrapping_add(0x870));
                c.lq(21, (c.g[SP][0] as u32).wrapping_add(0x860));
                c.lq(22, (c.g[SP][0] as u32).wrapping_add(0x850));
                c.lq(23, (c.g[SP][0] as u32).wrapping_add(0x840));
                c.lq(30, (c.g[SP][0] as u32).wrapping_add(0x830));
                c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x820));
                let t = c.g[RA][0] as u32;
                c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x8c0));
                c.pc = t;
                return Ok(());
            }
        }
    });
}

// 0x00289470 SSXAudioSystem_ReadPlaylistNames: a `loop { match pc` block
// dispatcher with no `__entries` twin, skipped.

/// `CrowdAudio_ParseConfig` (0x002a7040): the normal entry, converted from the generated body
/// (a `match pc` / labelled-block body: every register, cycle and call kept).
/// Any other `pc` (a resume after an unwound callee or event) runs the
/// generated body (at install: its `__generated` alias).
pub fn crowd_audio_parse_config(c: &mut Cpu) {
    if c.pc != 0x002a7040 {
        return crowd_audio_parse_config_resume(c);
    }
    guest(c, |c| {
        let mut pc: u32 = 0x002a7040;
        loop {
            match pc {
                0x002a7040 => {
                    c.cycles += 15;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x4a0));
                    c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x460));
                    c.sq(21, (c.g[SP][0] as u32).wrapping_add(0x440));
                    c.g[S3][0] = c.g[A1][0];
                    c.sq(22, (c.g[SP][0] as u32).wrapping_add(0x430));
                    c.g[S5][0] = c.g[A0][0];
                    c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x490));
                    c.g[S6][0] = 0x54;
                    c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x480));
                    c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x470));
                    c.sq(20, (c.g[SP][0] as u32).wrapping_add(0x450));
                    c.sq(23, (c.g[SP][0] as u32).wrapping_add(0x420));
                    c.sq(30, (c.g[SP][0] as u32).wrapping_add(0x410));
                    let t = true;
                    c.sd((c.g[SP][0] as u32).wrapping_add(0x400), c.g[RA][0]);
                    if t {
                        pc = 0x002a7280;
                        continue;
                    }
                    pc = 0x002a707c;
                    continue;
                }
                0x002a707c => {
                    c.cycles += 1;
                    pc = 0x002a7080;
                    continue;
                }
                0x002a7080 => {
                    c.cycles += 12;
                    c.g[A0][0] = c.g[S3][0];
                    c.g[A1][0] = c.g[S1][0];
                    c.g[RA][0] = sx(0x002a7090);
                    c.g[A2][0] = c.g[SP][0];
                    Callee {
                        addr: 0x002a7ff8,
                        f: ee::s08::IniParser_GetString,
                    }
                    .call(c, 0x002a7090)?;
                    c.mult(0, 2, 20, 22);
                    c.g[A1][0] = c.g[SP][0];
                    c.g[A2][0] = 0u64;
                    c.g[A0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[S5][0] as u32));
                    c.g[RA][0] = sx(0x002a70a8);
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x34));
                    Callee {
                        addr: 0x002a4c28,
                        f: ee::s08::CrowdAudio_AddSampleFile,
                    }
                    .call(c, 0x002a70a8)?;
                    let t = true;

                    if t {
                        pc = 0x002a7280;
                        continue;
                    }
                    pc = 0x002a70b0;
                    continue;
                }
                0x002a70b0 => {
                    c.cycles += 12;
                    c.g[A0][0] = c.g[S3][0];
                    c.g[A1][0] = c.g[S1][0];
                    c.g[RA][0] = sx(0x002a70c0);
                    c.g[A2][0] = c.g[SP][0];
                    Callee {
                        addr: 0x002a7ff8,
                        f: ee::s08::IniParser_GetString,
                    }
                    .call(c, 0x002a70c0)?;
                    c.mult(0, 2, 20, 22);
                    c.g[A1][0] = c.g[SP][0];
                    c.g[A2][0] = 0u64;
                    c.g[A0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[S5][0] as u32));
                    c.g[RA][0] = sx(0x002a70d8);
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x4c));
                    Callee {
                        addr: 0x002a4c28,
                        f: ee::s08::CrowdAudio_AddSampleFile,
                    }
                    .call(c, 0x002a70d8)?;
                    let t = true;

                    if t {
                        pc = 0x002a7280;
                        continue;
                    }
                    pc = 0x002a70e0;
                    continue;
                }
                0x002a70e0 => {
                    c.cycles += 8;
                    c.mult(0, 2, 20, 22);
                    c.g[A1][0] = c.g[S1][0];
                    c.g[A0][0] = c.g[S3][0];
                    c.g[A2][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[S5][0] as u32));
                    c.g[RA][0] = sx(0x002a70f8);
                    c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_add(0x64));
                    Callee {
                        addr: 0x002a8070,
                        f: ee::s08::IniParser_GetFloat,
                    }
                    .call(c, 0x002a70f8)?;
                    let t = true;

                    if t {
                        pc = 0x002a7280;
                        continue;
                    }
                    pc = 0x002a7100;
                    continue;
                }
                0x002a7100 => {
                    c.cycles += 8;
                    c.mult(0, 2, 20, 22);
                    c.g[A1][0] = c.g[S1][0];
                    c.g[A0][0] = c.g[S3][0];
                    c.g[A2][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[S5][0] as u32));
                    c.g[RA][0] = sx(0x002a7118);
                    c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_add(0x68));
                    Callee {
                        addr: 0x002a8070,
                        f: ee::s08::IniParser_GetFloat,
                    }
                    .call(c, 0x002a7118)?;
                    let t = true;

                    if t {
                        pc = 0x002a7280;
                        continue;
                    }
                    pc = 0x002a7120;
                    continue;
                }
                0x002a7120 => {
                    c.cycles += 7;
                    c.g[A1][0] = c.g[S1][0];
                    c.g[A0][0] = c.g[S3][0];
                    c.g[A2][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[S5][0] as u32));
                    c.g[RA][0] = sx(0x002a7134);
                    c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_add(0x6c));
                    Callee {
                        addr: 0x002a8070,
                        f: ee::s08::IniParser_GetFloat,
                    }
                    .call(c, 0x002a7134)?;
                    let t = true;

                    if t {
                        pc = 0x002a7280;
                        continue;
                    }
                    pc = 0x002a713c;
                    continue;
                }
                0x002a713c => {
                    c.cycles += 7;
                    c.g[A0][0] = c.g[S3][0];
                    c.g[RA][0] = sx(0x002a7148);
                    c.g[S4][0] = 0u64;
                    Callee {
                        addr: 0x002a7da0,
                        f: ee::s08::IniParser_ReadToken,
                    }
                    .call(c, 0x002a7148)?;
                    c.g[FP][0] = 0x4a0000;
                    c.g[S1][0] = c.g[V0][0];
                    let t = true;
                    c.g[S7][0] = 0x480000;
                    if t {
                        pc = 0x002a7210;
                        continue;
                    }
                    pc = 0x002a7158;
                    continue;
                }
                0x002a7158 => {
                    c.cycles += 10;
                    c.g[RA][0] = sx(0x002a7160);
                    call_ptr(c, 0x00417828, 0x002a7160)?;
                    c.g[A0][0] = c.g[S1][0];
                    c.g[RA][0] = sx(0x002a716c);
                    c.g[A1][0] = c.g[S0][0];
                    call_ptr(c, 0x0041aa88, 0x002a716c)?;
                    c.g[V1][0] = 0x480000;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[A1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x3118));
                    let t = c.g[V0][0] == 0u64;
                    c.g[A2][0] = c.g[S2][0];
                    if t {
                        if back_edge_unwinds(c, 0x002a7080) {
                            return Ok(());
                        }
                        pc = 0x002a7080;
                        continue;
                    }
                    pc = 0x002a7180;
                    continue;
                }
                0x002a7180 => {
                    c.cycles += 10;
                    c.g[RA][0] = sx(0x002a7188);
                    call_ptr(c, 0x00417828, 0x002a7188)?;
                    c.g[A0][0] = c.g[S1][0];
                    c.g[RA][0] = sx(0x002a7194);
                    c.g[A1][0] = c.g[S0][0];
                    call_ptr(c, 0x0041aa88, 0x002a7194)?;
                    c.g[V1][0] = 0x480000;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[A1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x3128));
                    let t = c.g[V0][0] == 0u64;
                    c.g[A2][0] = c.g[S2][0];
                    if t {
                        if back_edge_unwinds(c, 0x002a70b0) {
                            return Ok(());
                        }
                        pc = 0x002a70b0;
                        continue;
                    }
                    pc = 0x002a71a8;
                    continue;
                }
                0x002a71a8 => {
                    c.cycles += 9;
                    c.g[RA][0] = sx(0x002a71b0);
                    call_ptr(c, 0x00417828, 0x002a71b0)?;
                    c.g[A0][0] = c.g[S1][0];
                    c.g[RA][0] = sx(0x002a71bc);
                    c.g[A1][0] = c.g[S0][0];
                    call_ptr(c, 0x0041aa88, 0x002a71bc)?;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[A1][0] = sx((c.g[FP][0] as u32).wrapping_add(0x3718));
                    let t = c.g[V0][0] == 0u64;
                    c.g[A2][0] = c.g[S2][0];
                    if t {
                        if back_edge_unwinds(c, 0x002a70e0) {
                            return Ok(());
                        }
                        pc = 0x002a70e0;
                        continue;
                    }
                    pc = 0x002a71cc;
                    continue;
                }
                0x002a71cc => {
                    c.cycles += 9;
                    c.g[RA][0] = sx(0x002a71d4);
                    call_ptr(c, 0x00417828, 0x002a71d4)?;
                    c.g[A0][0] = c.g[S1][0];
                    c.g[RA][0] = sx(0x002a71e0);
                    c.g[A1][0] = c.g[S0][0];
                    call_ptr(c, 0x0041aa88, 0x002a71e0)?;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[A1][0] = sx((c.g[S7][0] as u32).wrapping_add(0x3138));
                    let t = c.g[V0][0] == 0u64;
                    c.g[A2][0] = c.g[S2][0];
                    if t {
                        if back_edge_unwinds(c, 0x002a7100) {
                            return Ok(());
                        }
                        pc = 0x002a7100;
                        continue;
                    }
                    pc = 0x002a71f0;
                    continue;
                }
                0x002a71f0 => {
                    c.cycles += 7;
                    c.g[RA][0] = sx(0x002a71f8);
                    call_ptr(c, 0x00417828, 0x002a71f8)?;
                    c.g[A1][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x002a7204);
                    c.g[A0][0] = c.g[S1][0];
                    call_ptr(c, 0x0041aa88, 0x002a7204)?;
                    let t = c.g[V0][0] == 0u64;
                    c.mult(0, 2, 20, 22);
                    if t {
                        if back_edge_unwinds(c, 0x002a7120) {
                            return Ok(());
                        }
                        pc = 0x002a7120;
                        continue;
                    }
                    pc = 0x002a720c;
                    continue;
                }
                0x002a720c => {
                    c.cycles += 1;
                    c.g[S4][0] = c.g[S2][0];
                    pc = 0x002a7210;
                    continue;
                }
                0x002a7210 => {
                    c.cycles += 8;
                    c.g[V0][0] = 0x4a0000;
                    c.g[S0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x200));
                    c.g[S2][0] = sx((c.g[S4][0] as u32).wrapping_add(0x1));
                    c.g[A1][0] = sx((c.g[V0][0] as u32).wrapping_add(0x3708));
                    c.g[A0][0] = c.g[S0][0];
                    c.g[V0][0] = ((c.g[S4][0] as i64) < 3i64) as u64;
                    let t = c.g[V0][0] == 0u64;
                    c.g[A2][0] = c.g[S2][0];
                    if t {
                        pc = 0x002a7280;
                        continue;
                    }
                    pc = 0x002a7230;
                    continue;
                }
                0x002a7230 => {
                    c.cycles += 10;
                    c.g[RA][0] = sx(0x002a7238);
                    call_ptr(c, 0x00417828, 0x002a7238)?;
                    c.g[A0][0] = c.g[S1][0];
                    c.g[RA][0] = sx(0x002a7244);
                    c.g[A1][0] = c.g[S0][0];
                    call_ptr(c, 0x0041aa88, 0x002a7244)?;
                    c.g[V1][0] = 0x4a0000;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[A1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x3710));
                    let t = c.g[V0][0] != 0u64;
                    c.g[A2][0] = c.g[S2][0];
                    if t {
                        if back_edge_unwinds(c, 0x002a7158) {
                            return Ok(());
                        }
                        pc = 0x002a7158;
                        continue;
                    }
                    pc = 0x002a7258;
                    continue;
                }
                0x002a7258 => {
                    c.cycles += 10;
                    c.g[A0][0] = c.g[S3][0];
                    c.g[A1][0] = c.g[S1][0];
                    c.g[RA][0] = sx(0x002a7268);
                    c.g[A2][0] = c.g[SP][0];
                    Callee {
                        addr: 0x002a7ff8,
                        f: ee::s08::IniParser_GetString,
                    }
                    .call(c, 0x002a7268)?;
                    c.mult(0, 4, 20, 22);
                    c.g[A1][0] = c.g[SP][0];
                    c.g[A2][0] = 0u64;
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x1c));
                    c.g[RA][0] = sx(0x002a7280);
                    c.g[A0][0] = sx((c.g[S5][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    Callee {
                        addr: 0x002a4c28,
                        f: ee::s08::CrowdAudio_AddSampleFile,
                    }
                    .call(c, 0x002a7280)?;
                    pc = 0x002a7280;
                    continue;
                }
                0x002a7280 => {
                    c.cycles += 4;
                    c.g[RA][0] = sx(0x002a7288);
                    c.g[A0][0] = c.g[S3][0];
                    Callee {
                        addr: 0x002a7f90,
                        f: ee::s08::IniParser_AtSectionEnd,
                    }
                    .call(c, 0x002a7288)?;
                    let t = c.g[V0][0] == 0u64;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x490));
                    if t {
                        if back_edge_unwinds(c, 0x002a713c) {
                            return Ok(());
                        }
                        pc = 0x002a713c;
                        continue;
                    }
                    pc = 0x002a7290;
                    continue;
                }
                0x002a7290 => {
                    c.cycles += 11;
                    c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x480));
                    c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x470));
                    c.lq(19, (c.g[SP][0] as u32).wrapping_add(0x460));
                    c.lq(20, (c.g[SP][0] as u32).wrapping_add(0x450));
                    c.lq(21, (c.g[SP][0] as u32).wrapping_add(0x440));
                    c.lq(22, (c.g[SP][0] as u32).wrapping_add(0x430));
                    c.lq(23, (c.g[SP][0] as u32).wrapping_add(0x420));
                    c.lq(30, (c.g[SP][0] as u32).wrapping_add(0x410));
                    c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x400));
                    let t = c.g[RA][0] as u32;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x4a0));
                    c.pc = t;
                    return Ok(());
                }
                _ => {
                    c.jump_out(pc, 0x002a7040, 0x002a72bc);
                    return Ok(());
                }
            }
        }
    });
}

/// Native resume of `crowd_audio_parse_config` (converted from the `generated` body): any entry
/// other than 0x002a7040, after an unwound callee or event.
#[allow(
    unreachable_code,
    unused_assignments,
    unused_labels,
    unused_mut,
    unused_variables
)]
fn crowd_audio_parse_config_resume(c: &mut Cpu) {
    guest(c, |c| {
        let mut pc: u32 = c.pc;
        loop {
            match pc {
                0x002a7040 => {
                    c.cycles += 15;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x4a0));
                    c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x460));
                    c.sq(21, (c.g[SP][0] as u32).wrapping_add(0x440));
                    c.g[S3][0] = c.g[A1][0];
                    c.sq(22, (c.g[SP][0] as u32).wrapping_add(0x430));
                    c.g[S5][0] = c.g[A0][0];
                    c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x490));
                    c.g[S6][0] = 0x54;
                    c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x480));
                    c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x470));
                    c.sq(20, (c.g[SP][0] as u32).wrapping_add(0x450));
                    c.sq(23, (c.g[SP][0] as u32).wrapping_add(0x420));
                    c.sq(30, (c.g[SP][0] as u32).wrapping_add(0x410));
                    let t = true;
                    c.sd((c.g[SP][0] as u32).wrapping_add(0x400), c.g[RA][0]);
                    if t {
                        pc = 0x002a7280;
                        continue;
                    }
                    pc = 0x002a707c;
                    continue;
                }
                0x002a707c => {
                    c.cycles += 1;
                    pc = 0x002a7080;
                    continue;
                }
                0x002a7080 => {
                    c.cycles += 12;
                    c.g[A0][0] = c.g[S3][0];
                    c.g[A1][0] = c.g[S1][0];
                    c.g[RA][0] = sx(0x002a7090);
                    c.g[A2][0] = c.g[SP][0];
                    Callee {
                        addr: 0x002a7ff8,
                        f: ee::s08::IniParser_GetString,
                    }
                    .call(c, 0x002a7090)?;
                    c.mult(0, 2, 20, 22);
                    c.g[A1][0] = c.g[SP][0];
                    c.g[A2][0] = 0u64;
                    c.g[A0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[S5][0] as u32));
                    c.g[RA][0] = sx(0x002a70a8);
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x34));
                    Callee {
                        addr: 0x002a4c28,
                        f: ee::s08::CrowdAudio_AddSampleFile,
                    }
                    .call(c, 0x002a70a8)?;
                    let t = true;

                    if t {
                        pc = 0x002a7280;
                        continue;
                    }
                    pc = 0x002a70b0;
                    continue;
                }
                0x002a70b0 => {
                    c.cycles += 12;
                    c.g[A0][0] = c.g[S3][0];
                    c.g[A1][0] = c.g[S1][0];
                    c.g[RA][0] = sx(0x002a70c0);
                    c.g[A2][0] = c.g[SP][0];
                    Callee {
                        addr: 0x002a7ff8,
                        f: ee::s08::IniParser_GetString,
                    }
                    .call(c, 0x002a70c0)?;
                    c.mult(0, 2, 20, 22);
                    c.g[A1][0] = c.g[SP][0];
                    c.g[A2][0] = 0u64;
                    c.g[A0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[S5][0] as u32));
                    c.g[RA][0] = sx(0x002a70d8);
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x4c));
                    Callee {
                        addr: 0x002a4c28,
                        f: ee::s08::CrowdAudio_AddSampleFile,
                    }
                    .call(c, 0x002a70d8)?;
                    let t = true;

                    if t {
                        pc = 0x002a7280;
                        continue;
                    }
                    pc = 0x002a70e0;
                    continue;
                }
                0x002a70e0 => {
                    c.cycles += 8;
                    c.mult(0, 2, 20, 22);
                    c.g[A1][0] = c.g[S1][0];
                    c.g[A0][0] = c.g[S3][0];
                    c.g[A2][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[S5][0] as u32));
                    c.g[RA][0] = sx(0x002a70f8);
                    c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_add(0x64));
                    Callee {
                        addr: 0x002a8070,
                        f: ee::s08::IniParser_GetFloat,
                    }
                    .call(c, 0x002a70f8)?;
                    let t = true;

                    if t {
                        pc = 0x002a7280;
                        continue;
                    }
                    pc = 0x002a7100;
                    continue;
                }
                0x002a7100 => {
                    c.cycles += 8;
                    c.mult(0, 2, 20, 22);
                    c.g[A1][0] = c.g[S1][0];
                    c.g[A0][0] = c.g[S3][0];
                    c.g[A2][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[S5][0] as u32));
                    c.g[RA][0] = sx(0x002a7118);
                    c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_add(0x68));
                    Callee {
                        addr: 0x002a8070,
                        f: ee::s08::IniParser_GetFloat,
                    }
                    .call(c, 0x002a7118)?;
                    let t = true;

                    if t {
                        pc = 0x002a7280;
                        continue;
                    }
                    pc = 0x002a7120;
                    continue;
                }
                0x002a7120 => {
                    c.cycles += 7;
                    c.g[A1][0] = c.g[S1][0];
                    c.g[A0][0] = c.g[S3][0];
                    c.g[A2][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[S5][0] as u32));
                    c.g[RA][0] = sx(0x002a7134);
                    c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_add(0x6c));
                    Callee {
                        addr: 0x002a8070,
                        f: ee::s08::IniParser_GetFloat,
                    }
                    .call(c, 0x002a7134)?;
                    let t = true;

                    if t {
                        pc = 0x002a7280;
                        continue;
                    }
                    pc = 0x002a713c;
                    continue;
                }
                0x002a713c => {
                    c.cycles += 7;
                    c.g[A0][0] = c.g[S3][0];
                    c.g[RA][0] = sx(0x002a7148);
                    c.g[S4][0] = 0u64;
                    Callee {
                        addr: 0x002a7da0,
                        f: ee::s08::IniParser_ReadToken,
                    }
                    .call(c, 0x002a7148)?;
                    c.g[FP][0] = 0x4a0000;
                    c.g[S1][0] = c.g[V0][0];
                    let t = true;
                    c.g[S7][0] = 0x480000;
                    if t {
                        pc = 0x002a7210;
                        continue;
                    }
                    pc = 0x002a7158;
                    continue;
                }
                0x002a7158 => {
                    c.cycles += 10;
                    c.g[RA][0] = sx(0x002a7160);
                    call_ptr(c, 0x00417828, 0x002a7160)?;
                    c.g[A0][0] = c.g[S1][0];
                    c.g[RA][0] = sx(0x002a716c);
                    c.g[A1][0] = c.g[S0][0];
                    call_ptr(c, 0x0041aa88, 0x002a716c)?;
                    c.g[V1][0] = 0x480000;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[A1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x3118));
                    let t = c.g[V0][0] == 0u64;
                    c.g[A2][0] = c.g[S2][0];
                    if t {
                        if back_edge_unwinds(c, 0x002a7080) {
                            return Ok(());
                        }
                        pc = 0x002a7080;
                        continue;
                    }
                    pc = 0x002a7180;
                    continue;
                }
                0x002a7180 => {
                    c.cycles += 10;
                    c.g[RA][0] = sx(0x002a7188);
                    call_ptr(c, 0x00417828, 0x002a7188)?;
                    c.g[A0][0] = c.g[S1][0];
                    c.g[RA][0] = sx(0x002a7194);
                    c.g[A1][0] = c.g[S0][0];
                    call_ptr(c, 0x0041aa88, 0x002a7194)?;
                    c.g[V1][0] = 0x480000;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[A1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x3128));
                    let t = c.g[V0][0] == 0u64;
                    c.g[A2][0] = c.g[S2][0];
                    if t {
                        if back_edge_unwinds(c, 0x002a70b0) {
                            return Ok(());
                        }
                        pc = 0x002a70b0;
                        continue;
                    }
                    pc = 0x002a71a8;
                    continue;
                }
                0x002a71a8 => {
                    c.cycles += 9;
                    c.g[RA][0] = sx(0x002a71b0);
                    call_ptr(c, 0x00417828, 0x002a71b0)?;
                    c.g[A0][0] = c.g[S1][0];
                    c.g[RA][0] = sx(0x002a71bc);
                    c.g[A1][0] = c.g[S0][0];
                    call_ptr(c, 0x0041aa88, 0x002a71bc)?;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[A1][0] = sx((c.g[FP][0] as u32).wrapping_add(0x3718));
                    let t = c.g[V0][0] == 0u64;
                    c.g[A2][0] = c.g[S2][0];
                    if t {
                        if back_edge_unwinds(c, 0x002a70e0) {
                            return Ok(());
                        }
                        pc = 0x002a70e0;
                        continue;
                    }
                    pc = 0x002a71cc;
                    continue;
                }
                0x002a71cc => {
                    c.cycles += 9;
                    c.g[RA][0] = sx(0x002a71d4);
                    call_ptr(c, 0x00417828, 0x002a71d4)?;
                    c.g[A0][0] = c.g[S1][0];
                    c.g[RA][0] = sx(0x002a71e0);
                    c.g[A1][0] = c.g[S0][0];
                    call_ptr(c, 0x0041aa88, 0x002a71e0)?;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[A1][0] = sx((c.g[S7][0] as u32).wrapping_add(0x3138));
                    let t = c.g[V0][0] == 0u64;
                    c.g[A2][0] = c.g[S2][0];
                    if t {
                        if back_edge_unwinds(c, 0x002a7100) {
                            return Ok(());
                        }
                        pc = 0x002a7100;
                        continue;
                    }
                    pc = 0x002a71f0;
                    continue;
                }
                0x002a71f0 => {
                    c.cycles += 7;
                    c.g[RA][0] = sx(0x002a71f8);
                    call_ptr(c, 0x00417828, 0x002a71f8)?;
                    c.g[A1][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x002a7204);
                    c.g[A0][0] = c.g[S1][0];
                    call_ptr(c, 0x0041aa88, 0x002a7204)?;
                    let t = c.g[V0][0] == 0u64;
                    c.mult(0, 2, 20, 22);
                    if t {
                        if back_edge_unwinds(c, 0x002a7120) {
                            return Ok(());
                        }
                        pc = 0x002a7120;
                        continue;
                    }
                    pc = 0x002a720c;
                    continue;
                }
                0x002a720c => {
                    c.cycles += 1;
                    c.g[S4][0] = c.g[S2][0];
                    pc = 0x002a7210;
                    continue;
                }
                0x002a7210 => {
                    c.cycles += 8;
                    c.g[V0][0] = 0x4a0000;
                    c.g[S0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x200));
                    c.g[S2][0] = sx((c.g[S4][0] as u32).wrapping_add(0x1));
                    c.g[A1][0] = sx((c.g[V0][0] as u32).wrapping_add(0x3708));
                    c.g[A0][0] = c.g[S0][0];
                    c.g[V0][0] = ((c.g[S4][0] as i64) < 3i64) as u64;
                    let t = c.g[V0][0] == 0u64;
                    c.g[A2][0] = c.g[S2][0];
                    if t {
                        pc = 0x002a7280;
                        continue;
                    }
                    pc = 0x002a7230;
                    continue;
                }
                0x002a7230 => {
                    c.cycles += 10;
                    c.g[RA][0] = sx(0x002a7238);
                    call_ptr(c, 0x00417828, 0x002a7238)?;
                    c.g[A0][0] = c.g[S1][0];
                    c.g[RA][0] = sx(0x002a7244);
                    c.g[A1][0] = c.g[S0][0];
                    call_ptr(c, 0x0041aa88, 0x002a7244)?;
                    c.g[V1][0] = 0x4a0000;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[A1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x3710));
                    let t = c.g[V0][0] != 0u64;
                    c.g[A2][0] = c.g[S2][0];
                    if t {
                        if back_edge_unwinds(c, 0x002a7158) {
                            return Ok(());
                        }
                        pc = 0x002a7158;
                        continue;
                    }
                    pc = 0x002a7258;
                    continue;
                }
                0x002a7258 => {
                    c.cycles += 10;
                    c.g[A0][0] = c.g[S3][0];
                    c.g[A1][0] = c.g[S1][0];
                    c.g[RA][0] = sx(0x002a7268);
                    c.g[A2][0] = c.g[SP][0];
                    Callee {
                        addr: 0x002a7ff8,
                        f: ee::s08::IniParser_GetString,
                    }
                    .call(c, 0x002a7268)?;
                    c.mult(0, 4, 20, 22);
                    c.g[A1][0] = c.g[SP][0];
                    c.g[A2][0] = 0u64;
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x1c));
                    c.g[RA][0] = sx(0x002a7280);
                    c.g[A0][0] = sx((c.g[S5][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    Callee {
                        addr: 0x002a4c28,
                        f: ee::s08::CrowdAudio_AddSampleFile,
                    }
                    .call(c, 0x002a7280)?;
                    pc = 0x002a7280;
                    continue;
                }
                0x002a7280 => {
                    c.cycles += 4;
                    c.g[RA][0] = sx(0x002a7288);
                    c.g[A0][0] = c.g[S3][0];
                    Callee {
                        addr: 0x002a7f90,
                        f: ee::s08::IniParser_AtSectionEnd,
                    }
                    .call(c, 0x002a7288)?;
                    let t = c.g[V0][0] == 0u64;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x490));
                    if t {
                        if back_edge_unwinds(c, 0x002a713c) {
                            return Ok(());
                        }
                        pc = 0x002a713c;
                        continue;
                    }
                    pc = 0x002a7290;
                    continue;
                }
                0x002a7290 => {
                    c.cycles += 11;
                    c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x480));
                    c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x470));
                    c.lq(19, (c.g[SP][0] as u32).wrapping_add(0x460));
                    c.lq(20, (c.g[SP][0] as u32).wrapping_add(0x450));
                    c.lq(21, (c.g[SP][0] as u32).wrapping_add(0x440));
                    c.lq(22, (c.g[SP][0] as u32).wrapping_add(0x430));
                    c.lq(23, (c.g[SP][0] as u32).wrapping_add(0x420));
                    c.lq(30, (c.g[SP][0] as u32).wrapping_add(0x410));
                    c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x400));
                    let t = c.g[RA][0] as u32;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x4a0));
                    c.pc = t;
                    return Ok(());
                }
                _ => {
                    c.jump_out(pc, 0x002a7040, 0x002a72bc);
                    return Ok(());
                }
            }
        }
    });
}

/// `int PS2SoundManager_SetOutputMode(PS2SoundManager* self, int mode)` (0x002a8d90): reads the sound config (`SND_GetConfig`), fills in the mono/stereo/Dolby/DTS option bytes for `mode` (0..3), installs DTS and writes it back (`SND_SetConfig`); stores the mode at `self+8` and returns 1 or 2.
///
/// The normal entry, converted from the generated body
/// (a `match pc` / labelled-block body: every register, cycle and call kept).
/// Any other `pc` (a resume after an unwound callee or event) runs the
/// generated body (at install: its `__generated` alias).
pub fn ps2_sound_manager_set_output_mode(c: &mut Cpu) {
    if c.pc != 0x002a8d90 {
        return ps2_sound_manager_set_output_mode_resume(c);
    }
    guest(c, |c| {
        c.cycles += 21;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x120));
        c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x100));
        c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x110));
        c.g[S1][0] = c.g[A0][0];
        c.sq(18, (c.g[SP][0] as u32).wrapping_add(0xf0));
        c.g[S0][0] = c.g[A1][0];
        c.sd((c.g[SP][0] as u32).wrapping_add(0xe0), c.g[RA][0]);
        c.g[RA][0] = sx(0x002a8db4);
        c.g[A0][0] = c.g[SP][0];
        call_ptr(c, 0x003b4dd8, 0x002a8db4)?;
        c.g[S2][0] = 0x2;
        c.g[A1][0] = 0x32;
        c.g[V0][0] = 0x8ca0;
        c.g[V1][0] = 0x5dc0;
        c.g[A0][0] = 0x14;
        c.sh((c.g[SP][0] as u32).wrapping_add(0x2a), c.g[V0][0]);
        c.sh((c.g[SP][0] as u32).wrapping_add(0x2c), c.g[V1][0]);
        c.sb((c.g[SP][0] as u32).wrapping_add(0x41), c.g[A1][0]);
        c.sh((c.g[SP][0] as u32).wrapping_add(0x28), c.g[A0][0]);
        c.sb((c.g[SP][0] as u32).wrapping_add(0x3f), 0u64);
        let mode2 = c.g[S0][0] == c.g[S2][0];
        c.sb((c.g[SP][0] as u32).wrapping_add(0x40), c.g[A1][0]);
        // `ret` is the epilogue (0x002a8f34); leaving `apply` first writes the
        // config back (0x002a8f28) and returns 2.
        'ret: {
            'apply: {
                if mode2 {
                    // mode 2 (0x002a8e5c)
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    let changed = c.g[V0][0] != c.g[S0][0];
                    c.g[V0][0] = 0x1;
                    if !changed {
                        // already set (0x002a8e68)
                        c.cycles += 2;
                        c.g[V0][0] = 0x1;
                        break 'ret;
                    }
                    // switch to 1 (0x002a8e70)
                    c.cycles += 25;
                    c.g[V1][0] = 0x10;
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x8), c.g[V0][0]);
                    c.g[A0][0] = 0x8;
                    c.g[A1][0] = 0x30;
                    c.g[A2][0] = 0x1;
                    c.g[A3][0] = 0x6;
                    c.g[T0][0] = 0x48;
                    c.g[T1][0] = 0x140;
                    c.g[T2][0] = 0x44;
                    c.g[T3][0] = 0x28;
                    c.g[T4][0] = 0x120;
                    c.g[T5][0] = 0x24;
                    c.sb((c.g[SP][0] as u32).wrapping_add(0x2e), c.g[V1][0]);
                    c.sb((c.g[SP][0] as u32).wrapping_add(0x2f), c.g[A0][0]);
                    c.sb((c.g[SP][0] as u32).wrapping_add(0x30), c.g[A1][0]);
                    c.sb((c.g[SP][0] as u32).wrapping_add(0x49), c.g[A2][0]);
                    c.sb((c.g[SP][0] as u32).wrapping_add(0x47), c.g[S0][0]);
                    c.sb((c.g[SP][0] as u32).wrapping_add(0x4c), c.g[A3][0]);
                    c.sh((c.g[SP][0] as u32).wrapping_add(0x4e), c.g[T0][0]);
                    c.sh((c.g[SP][0] as u32).wrapping_add(0x50), c.g[T1][0]);
                    c.sh((c.g[SP][0] as u32).wrapping_add(0x52), c.g[T2][0]);
                    c.sh((c.g[SP][0] as u32).wrapping_add(0x54), c.g[T3][0]);
                    c.sh((c.g[SP][0] as u32).wrapping_add(0x56), c.g[T4][0]);
                    c.sh((c.g[SP][0] as u32).wrapping_add(0x58), c.g[T5][0]);
                    break 'apply;
                }
                // 0x002a8de4
                c.cycles += 3;
                c.g[V0][0] = ((c.g[S0][0] as i64) < 3i64) as u64;
                let high = c.g[V0][0] == 0u64;
                c.g[V0][0] = 0x3;
                if high {
                    // mode >= 3 (0x002a8e00)
                    c.cycles += 2;
                    let other = c.g[S0][0] != c.g[V0][0];
                    c.g[V0][0] = 0x1;
                    if other {
                        break 'apply;
                    }
                    c.cycles += 3;
                    c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    let same = c.g[V1][0] == c.g[V0][0];
                    c.g[V1][0] = 0x8;
                    if same {
                        break 'ret;
                    }
                    // mode 3 (0x002a8e14)
                    c.cycles += 18;
                    c.g[V0][0] = 0x10;
                    c.g[A0][0] = 0x18;
                    c.g[A1][0] = 0x4;
                    c.g[A2][0] = 0x28;
                    c.g[A3][0] = 0x120;
                    c.g[T0][0] = 0x24;
                    c.sb((c.g[SP][0] as u32).wrapping_add(0x2e), c.g[V0][0]);
                    c.sb((c.g[SP][0] as u32).wrapping_add(0x2f), c.g[V1][0]);
                    c.sb((c.g[SP][0] as u32).wrapping_add(0x30), c.g[A0][0]);
                    c.sb((c.g[SP][0] as u32).wrapping_add(0x47), c.g[A1][0]);
                    c.sb((c.g[SP][0] as u32).wrapping_add(0x4c), c.g[S0][0]);
                    c.sh((c.g[SP][0] as u32).wrapping_add(0x4e), c.g[A2][0]);
                    c.sh((c.g[SP][0] as u32).wrapping_add(0x50), c.g[A3][0]);
                    c.sh((c.g[SP][0] as u32).wrapping_add(0x52), c.g[T0][0]);
                    c.g[RA][0] = sx(0x002a8e54);
                    c.sb((c.g[SP][0] as u32).wrapping_add(0x49), c.g[S2][0]);
                    call_ptr(c, 0x003bc930, 0x002a8e54)?;
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x8), c.g[S2][0]);
                    break 'apply;
                }
                // mode < 3 (0x002a8df0)
                c.cycles += 2;
                if (c.g[S0][0] as i64) < 0 {
                    break 'apply;
                }
                // 0x002a8df8
                c.cycles += 2;
                c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                // 0x002a8ed4
                c.cycles += 3;
                c.g[T3][0] = 0x2;
                let is2 = c.g[V0][0] == c.g[T3][0];
                c.g[V1][0] = 0x10;
                if is2 {
                    if back_edge_unwinds(c, 0x002a8e68) {
                        return Ok(());
                    }
                    // 0x002a8e68
                    c.cycles += 2;
                    c.g[V0][0] = 0x1;
                    break 'ret;
                }
                // mode 0/1 (0x002a8ee0)
                c.cycles += 18;
                c.g[V0][0] = 0x1;
                c.sb((c.g[SP][0] as u32).wrapping_add(0x2e), c.g[V1][0]);
                c.g[A0][0] = 0x8;
                c.sw((c.g[S1][0] as u32).wrapping_add(0x8), c.g[V0][0]);
                c.g[A1][0] = 0x30;
                c.g[A2][0] = 0x1;
                c.g[A3][0] = 0x3;
                c.g[T0][0] = 0x28;
                c.g[T1][0] = 0x120;
                c.g[T2][0] = 0x24;
                c.sb((c.g[SP][0] as u32).wrapping_add(0x2f), c.g[A0][0]);
                c.sb((c.g[SP][0] as u32).wrapping_add(0x30), c.g[A1][0]);
                c.sb((c.g[SP][0] as u32).wrapping_add(0x49), c.g[A2][0]);
                c.sb((c.g[SP][0] as u32).wrapping_add(0x47), c.g[T3][0]);
                c.sb((c.g[SP][0] as u32).wrapping_add(0x4c), c.g[A3][0]);
                c.sh((c.g[SP][0] as u32).wrapping_add(0x4e), c.g[T0][0]);
                c.sh((c.g[SP][0] as u32).wrapping_add(0x50), c.g[T1][0]);
                c.sh((c.g[SP][0] as u32).wrapping_add(0x52), c.g[T2][0]);
            }
            // write the config back, result 2 (0x002a8f28)
            c.cycles += 3;
            c.g[RA][0] = sx(0x002a8f30);
            c.g[A0][0] = c.g[SP][0];
            call_ptr(c, 0x003b4fc0, 0x002a8f30)?;
            c.g[V0][0] = 0x2;
        }
        // epilogue (0x002a8f34)
        c.cycles += 6;
        c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x110));
        c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x100));
        c.lq(18, (c.g[SP][0] as u32).wrapping_add(0xf0));
        c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0xe0));
        let t = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x120));
        c.pc = t;
        Ok(())
    });
}

/// Native resume of `ps2_sound_manager_set_output_mode` (converted from the `generated` body): any entry
/// other than 0x002a8d90, after an unwound callee or event.
#[allow(
    unreachable_code,
    unused_assignments,
    unused_labels,
    unused_mut,
    unused_variables
)]
fn ps2_sound_manager_set_output_mode_resume(c: &mut Cpu) {
    guest(c, |c| {
        let mut pc: u32 = c.pc;
        loop {
            match pc {
                0x002a8d90 => {
                    c.cycles += 21;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x120));
                    c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x100));
                    c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x110));
                    c.g[S1][0] = c.g[A0][0];
                    c.sq(18, (c.g[SP][0] as u32).wrapping_add(0xf0));
                    c.g[S0][0] = c.g[A1][0];
                    c.sd((c.g[SP][0] as u32).wrapping_add(0xe0), c.g[RA][0]);
                    c.g[RA][0] = sx(0x002a8db4);
                    c.g[A0][0] = c.g[SP][0];
                    call_ptr(c, 0x003b4dd8, 0x002a8db4)?;
                    c.g[S2][0] = 0x2;
                    c.g[A1][0] = 0x32;
                    c.g[V0][0] = 0x8ca0;
                    c.g[V1][0] = 0x5dc0;
                    c.g[A0][0] = 0x14;
                    c.sh((c.g[SP][0] as u32).wrapping_add(0x2a), c.g[V0][0]);
                    c.sh((c.g[SP][0] as u32).wrapping_add(0x2c), c.g[V1][0]);
                    c.sb((c.g[SP][0] as u32).wrapping_add(0x41), c.g[A1][0]);
                    c.sh((c.g[SP][0] as u32).wrapping_add(0x28), c.g[A0][0]);
                    c.sb((c.g[SP][0] as u32).wrapping_add(0x3f), 0u64);
                    let t = c.g[S0][0] == c.g[S2][0];
                    c.sb((c.g[SP][0] as u32).wrapping_add(0x40), c.g[A1][0]);
                    if t {
                        pc = 0x002a8e5c;
                        continue;
                    }
                    pc = 0x002a8de4;
                    continue;
                }
                0x002a8de4 => {
                    c.cycles += 3;
                    c.g[V0][0] = ((c.g[S0][0] as i64) < 3i64) as u64;
                    let t = c.g[V0][0] == 0u64;
                    c.g[V0][0] = 0x3;
                    if t {
                        pc = 0x002a8e00;
                        continue;
                    }
                    pc = 0x002a8df0;
                    continue;
                }
                0x002a8df0 => {
                    c.cycles += 2;
                    let t = (c.g[S0][0] as i64) < 0;

                    if t {
                        pc = 0x002a8f28;
                        continue;
                    }
                    pc = 0x002a8df8;
                    continue;
                }
                0x002a8df8 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    if t {
                        pc = 0x002a8ed4;
                        continue;
                    }
                    pc = 0x002a8e00;
                    continue;
                }
                0x002a8e00 => {
                    c.cycles += 2;
                    let t = c.g[S0][0] != c.g[V0][0];
                    c.g[V0][0] = 0x1;
                    if t {
                        pc = 0x002a8f28;
                        continue;
                    }
                    pc = 0x002a8e08;
                    continue;
                }
                0x002a8e08 => {
                    c.cycles += 3;
                    c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    let t = c.g[V1][0] == c.g[V0][0];
                    c.g[V1][0] = 0x8;
                    if t {
                        pc = 0x002a8f34;
                        continue;
                    }
                    pc = 0x002a8e14;
                    continue;
                }
                0x002a8e14 => {
                    c.cycles += 18;
                    c.g[V0][0] = 0x10;
                    c.g[A0][0] = 0x18;
                    c.g[A1][0] = 0x4;
                    c.g[A2][0] = 0x28;
                    c.g[A3][0] = 0x120;
                    c.g[T0][0] = 0x24;
                    c.sb((c.g[SP][0] as u32).wrapping_add(0x2e), c.g[V0][0]);
                    c.sb((c.g[SP][0] as u32).wrapping_add(0x2f), c.g[V1][0]);
                    c.sb((c.g[SP][0] as u32).wrapping_add(0x30), c.g[A0][0]);
                    c.sb((c.g[SP][0] as u32).wrapping_add(0x47), c.g[A1][0]);
                    c.sb((c.g[SP][0] as u32).wrapping_add(0x4c), c.g[S0][0]);
                    c.sh((c.g[SP][0] as u32).wrapping_add(0x4e), c.g[A2][0]);
                    c.sh((c.g[SP][0] as u32).wrapping_add(0x50), c.g[A3][0]);
                    c.sh((c.g[SP][0] as u32).wrapping_add(0x52), c.g[T0][0]);
                    c.g[RA][0] = sx(0x002a8e54);
                    c.sb((c.g[SP][0] as u32).wrapping_add(0x49), c.g[S2][0]);
                    call_ptr(c, 0x003bc930, 0x002a8e54)?;
                    let t = true;
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x8), c.g[S2][0]);
                    if t {
                        pc = 0x002a8f28;
                        continue;
                    }
                    pc = 0x002a8e5c;
                    continue;
                }
                0x002a8e5c => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
                    let t = c.g[V0][0] != c.g[S0][0];
                    c.g[V0][0] = 0x1;
                    if t {
                        pc = 0x002a8e70;
                        continue;
                    }
                    pc = 0x002a8e68;
                    continue;
                }
                0x002a8e68 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[V0][0] = 0x1;
                    if t {
                        pc = 0x002a8f34;
                        continue;
                    }
                    pc = 0x002a8e70;
                    continue;
                }
                0x002a8e70 => {
                    c.cycles += 25;
                    c.g[V1][0] = 0x10;
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x8), c.g[V0][0]);
                    c.g[A0][0] = 0x8;
                    c.g[A1][0] = 0x30;
                    c.g[A2][0] = 0x1;
                    c.g[A3][0] = 0x6;
                    c.g[T0][0] = 0x48;
                    c.g[T1][0] = 0x140;
                    c.g[T2][0] = 0x44;
                    c.g[T3][0] = 0x28;
                    c.g[T4][0] = 0x120;
                    c.g[T5][0] = 0x24;
                    c.sb((c.g[SP][0] as u32).wrapping_add(0x2e), c.g[V1][0]);
                    c.sb((c.g[SP][0] as u32).wrapping_add(0x2f), c.g[A0][0]);
                    c.sb((c.g[SP][0] as u32).wrapping_add(0x30), c.g[A1][0]);
                    c.sb((c.g[SP][0] as u32).wrapping_add(0x49), c.g[A2][0]);
                    c.sb((c.g[SP][0] as u32).wrapping_add(0x47), c.g[S0][0]);
                    c.sb((c.g[SP][0] as u32).wrapping_add(0x4c), c.g[A3][0]);
                    c.sh((c.g[SP][0] as u32).wrapping_add(0x4e), c.g[T0][0]);
                    c.sh((c.g[SP][0] as u32).wrapping_add(0x50), c.g[T1][0]);
                    c.sh((c.g[SP][0] as u32).wrapping_add(0x52), c.g[T2][0]);
                    c.sh((c.g[SP][0] as u32).wrapping_add(0x54), c.g[T3][0]);
                    c.sh((c.g[SP][0] as u32).wrapping_add(0x56), c.g[T4][0]);
                    let t = true;
                    c.sh((c.g[SP][0] as u32).wrapping_add(0x58), c.g[T5][0]);
                    if t {
                        pc = 0x002a8f28;
                        continue;
                    }
                    pc = 0x002a8ed4;
                    continue;
                }
                0x002a8ed4 => {
                    c.cycles += 3;
                    c.g[T3][0] = 0x2;
                    let t = c.g[V0][0] == c.g[T3][0];
                    c.g[V1][0] = 0x10;
                    if t {
                        if back_edge_unwinds(c, 0x002a8e68) {
                            return Ok(());
                        }
                        pc = 0x002a8e68;
                        continue;
                    }
                    pc = 0x002a8ee0;
                    continue;
                }
                0x002a8ee0 => {
                    c.cycles += 18;
                    c.g[V0][0] = 0x1;
                    c.sb((c.g[SP][0] as u32).wrapping_add(0x2e), c.g[V1][0]);
                    c.g[A0][0] = 0x8;
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x8), c.g[V0][0]);
                    c.g[A1][0] = 0x30;
                    c.g[A2][0] = 0x1;
                    c.g[A3][0] = 0x3;
                    c.g[T0][0] = 0x28;
                    c.g[T1][0] = 0x120;
                    c.g[T2][0] = 0x24;
                    c.sb((c.g[SP][0] as u32).wrapping_add(0x2f), c.g[A0][0]);
                    c.sb((c.g[SP][0] as u32).wrapping_add(0x30), c.g[A1][0]);
                    c.sb((c.g[SP][0] as u32).wrapping_add(0x49), c.g[A2][0]);
                    c.sb((c.g[SP][0] as u32).wrapping_add(0x47), c.g[T3][0]);
                    c.sb((c.g[SP][0] as u32).wrapping_add(0x4c), c.g[A3][0]);
                    c.sh((c.g[SP][0] as u32).wrapping_add(0x4e), c.g[T0][0]);
                    c.sh((c.g[SP][0] as u32).wrapping_add(0x50), c.g[T1][0]);
                    c.sh((c.g[SP][0] as u32).wrapping_add(0x52), c.g[T2][0]);
                    pc = 0x002a8f28;
                    continue;
                }
                0x002a8f28 => {
                    c.cycles += 3;
                    c.g[RA][0] = sx(0x002a8f30);
                    c.g[A0][0] = c.g[SP][0];
                    call_ptr(c, 0x003b4fc0, 0x002a8f30)?;
                    c.g[V0][0] = 0x2;
                    pc = 0x002a8f34;
                    continue;
                }
                0x002a8f34 => {
                    c.cycles += 6;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x110));
                    c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x100));
                    c.lq(18, (c.g[SP][0] as u32).wrapping_add(0xf0));
                    c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0xe0));
                    let t = c.g[RA][0] as u32;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x120));
                    c.pc = t;
                    return Ok(());
                }
                _ => {
                    c.jump_out(pc, 0x002a8d90, 0x002a8f4c);
                    return Ok(());
                }
            }
        }
    });
}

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
    use super::*;
    use crate::difftest::check;

    pub(crate) use crate::game::fe::ovstatepause::tests::oc778_install_fakes;

    pub(crate) use crate::game::fe::uitemplatemap::tests::oc777_install_fakes;

    pub(crate) use crate::game::ui::uimenu::tests::oc754_install_fakes;

    use crate::difftest::elf_image;

    use crate::difftest::fakes;

    use crate::difftest::fakes::machine;

    use crate::difftest::fakes::FAKE;

    use crate::difftest::fill;
    use crate::difftest::put_vec;

    use crate::difftest::scramble;

    use crate::difftest::Rng;
    use crate::difftest::DATA;
    use crate::difftest::GAME_GP;

    pub(crate) use crate::game::ai::ai::tests::wf;

    pub(crate) use crate::game::fe::feasyncfile::tests::BE;

    pub(crate) use crate::game::fe::feasyncfile::tests::WORLD_2 as WORLD;

    pub(crate) use crate::game::fe::festatetrophyroom::tests::w;

    pub(crate) use crate::game::wscript::wscriptman::tests::alloc_ready;

    use ssx3_ee as ee;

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

    /// The BELibrary singleton (a zeroed dummy, so nothing reads the disc)
    /// and the world (`gp_4 - 0x848`), game module and race manager.
    pub(crate) fn globals_7(c: &mut Cpu) {
        w(c, GAME_GP.wrapping_sub(0x1f04), BE);
        w(c, GAME_GP.wrapping_sub(0x848), WORLD);
        let game = WORLD + 0x1000;
        w(c, WORLD + 0x84, game);
        let race = WORLD + 0x2000;
        w(c, game + 0xc, race);
        w(c, race + 0x7c, 0);
    }

    /// The engine's size-class pool_7 allocator.
    pub(crate) fn pool_7(c: &mut Cpu) {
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
        for (i, (slot, head)) in POOLS.into_iter().enumerate() {
            let i = i as u32;
            let p = DATA + 0x40_0000 + 0x4_0000 * i;
            let base_9 = DATA + 0x80_0000 + 0x4000 * i;
            for n in 0..8u32 {
                let node = base_9 + 0x400 * n;
                w(c, node, if n == 7 { 0 } else { node + 0x400 });
            }
            w(c, p + head, base_9);
            w(c, GAME_GP + slot, p);
        }
    }

    pub(crate) fn base_9(c: &mut Cpu, seed: u32, salt: u64, calls: u32) -> Rng {
        let r = machine(c, seed, salt, calls);
        alloc_ready(c);
        globals_7(c);
        pool_7(c);
        r
    }

    // ------------------------------------------------------------ DJ speech

    // --------------------------------------------------------- arcade speech

    // -- 0x002947b0 SSXAudioSystem_UpdateAirborneRiders ------------------------

    // -- 0x00294678 SSXAudioSystem_UpdateRiderAirState ------------------------

    // -- 0x002a77c8 CrowdAudio_GetInstanceReaction -----------------------------

    // ------------------------------------------------------ SSXAudioSystem

    /// Audio-system test world: the audio system, its bank monitor (push
    /// queue tables zeroed), a rider, the game chain for
    /// `SSXAudioSystem_IsReplayPlaying`, fake SND lock hooks.
    pub(crate) mod audio {
        use super::*;
        use crate::difftest::fakes::FAKE;
        use crate::difftest::Rng;

        pub const SYS: u32 = DATA + 0x20_0000;
        pub const MONITOR: u32 = DATA + 0x21_0000;
        pub const ROOT: u32 = DATA + 0x22_0000;
        pub const TABLES: u32 = DATA + 0x23_0000;
        pub const RIDER: u32 = DATA + 0x24_0000;
        pub const GAME: u32 = DATA + 0x25_0000;
        pub const MODULE: u32 = DATA + 0x25_1000;
        pub const REPLAY: u32 = DATA + 0x25_2000;

        /// The machine (fakes, no unwinds), the ELF image, and the world;
        /// `count` entries already in the push queue (0..=2).
        pub fn world(c: &mut Cpu, seed: u32, salt: u64, entry: u32) -> Rng {
            let mut r = machine(c, seed, salt, 0);
            elf_image(c);
            c.pc = entry;
            c.bus.write32(GAME_GP - 0x1f04, DATA + 0x26_0000); // BELibrary
            c.bus.write32(0x0045_0000 - 0x3b94, FAKE); // SND_Lock hook
            c.bus.write32(0x0045_0000 - 0x3b90, FAKE + 0x10); // SND_Unlock hook
                                                              // Replay state: not in game, no replay, or replay states 0/5/12/20.
            c.bus.write32(GAME_GP - 0x848, GAME);
            let in_game = seed % 7 != 0;
            c.bus.write32(GAME + 0x84, if in_game { MODULE } else { 0 });
            c.bus
                .write32(MODULE + 0x28, if seed % 5 == 1 { 0 } else { REPLAY });
            let replay = [0u32, 0, 5, 12, 20][(seed / 3 % 5) as usize];
            c.bus.write32(REPLAY, replay);
            // The system and its monitor.
            c.bus.write32(SYS + AUDIO_SYS_MONITOR, MONITOR);
            c.bus.write32(SYS + AUDIO_SYS_PUSH_BANK, TABLES + 0x1000);
            c.bus.write32(SYS + AUDIO_SYS_PUSH_SAMPLE, TABLES + 0x1100);
            c.bus.write32(SYS + AUDIO_SYS_SND_ROOT, ROOT);
            c.bus.write32(ROOT, MONITOR);
            for i in 0..0x400 {
                c.bus.write32(MONITOR + 4 * i, 0);
            }
            c.bus.write32(MONITOR + MONITOR_PUSH_COUNT, seed / 2 % 3);
            fill(c, &mut r, MONITOR + 0x1dc, 6); // 24-byte entry template
                                                 // Queue tables (queue + 0x20 .. + 0x84), zeroed.
            for (i, off) in [0x20u32, 0x34, 0x38, 0x3c]
                .into_iter()
                .chain((0x60..=0x84).step_by(4))
                .enumerate()
            {
                c.bus.write32(
                    MONITOR + MONITOR_PUSH_QUEUE + off,
                    TABLES + 0x100 * i as u32,
                );
            }
            for i in 0..0x1200 / 4 {
                c.bus.write32(TABLES + 4 * i, 0);
            }
            // Bank-loaded table: zero (no bank: SND_Play fails at once).
            c.bus.write32(MONITOR + 0xacc, TABLES + 0x1180);
            // Channel gains (SSXAudioSystem_GetChannelGainPtr).
            fill(c, &mut r, SYS + 0x6300, 0x40);
            c.bus.write32(SYS + 0x6358, r.f32(1.0));
            // The rider.
            c.bus
                .write32(RIDER + RIDER_AUDIO_HUMAN, (seed % 4 != 1) as u32);
            c.bus
                .write32(RIDER + RIDER_AUDIO_LOCAL, if seed % 6 == 2 { 0 } else { 1 });
            c.g[A0][0] = sx(SYS);
            c.g[A1][0] = sx(RIDER);
            r
        }
    }

    // audio is defined in this module

    /// The world of [`super::ssx_audio_system_rider_say_207d`]: the audio
    /// system, riders a / b / c (c only as the followed rider), their
    /// scripting-object vtables (real leaves: `RiderScriptObj_GetSelf`
    /// returns the object + delta, 0x1406c0 returns 0), the speech
    /// settings, the game module with one listener view, the race manager,
    /// the speech system and its event contexts, and the BE singletons.
    pub(crate) fn rs207d_world(c: &mut ssx3_ee_rt::Cpu, seed: u32) -> Rng {
        const SYS: u32 = DATA + 0x20_0000;
        const RIDER_A: u32 = DATA + 0x21_0000;
        const RIDER_B: u32 = DATA + 0x21_1000;
        const RIDER_C: u32 = DATA + 0x21_2000;
        const VTABLES: u32 = DATA + 0x21_4000;
        const SETTINGS: u32 = DATA + 0x21_5000;
        const GAME: u32 = DATA + 0x21_6000;
        const MODULE: u32 = DATA + 0x21_7000;
        const VIEWS: u32 = DATA + 0x21_8000;
        const VIEW: u32 = DATA + 0x21_8100;
        const RACE_MAN: u32 = DATA + 0x21_9000;
        const STREAMS: u32 = DATA + 0x21_a000;
        const STREAM: u32 = DATA + 0x21_a100;
        const REPLAY: u32 = DATA + 0x21_a200;
        const BE_DUMMY: u32 = DATA + 0x21_b000;
        const IFACE: u32 = DATA + 0x21_b100;
        const IFACE_VT: u32 = DATA + 0x21_b200;
        const GET_SELF: u32 = 0x0014_0ce0;
        const RETURN_0: u32 = 0x0014_06c0;
        const F_ONE: u32 = 0x3f80_0000;

        let mut r = machine(c, seed, 0x2a_0560, 12);
        elf_image(c);
        c.pc = 0x002a_0560;
        let w = |c: &mut ssx3_ee_rt::Cpu, a: u32, v: u32| c.bus.write32(a, v);
        let gp = |off: i32| (GAME_GP as i32 + off) as u32;
        // BE library: instance, interface 0 with a fake method, singletons.
        w(c, gp(-0x1f04), BE_DUMMY);
        w(c, gp(-0x1efc), 0);
        w(c, 0x0053_08a8, IFACE);
        w(c, IFACE + 4, IFACE_VT);
        w(c, IFACE_VT + 8, 0);
        w(c, IFACE_VT + 0xc, FAKE + 0x40);
        for (k, off) in [0x1f3ci32, 0x1f30, 0x1f2c, 0x1ea4].into_iter().enumerate() {
            w(c, gp(-off), BE_DUMMY + 0x400 + 0x40 * k as u32);
        }
        // Player slots 0/1/2 -> race records; a character-info byte set for
        // a (seed % 17 == 3) or b (== 4); random rivalry profiles.
        for p in 0..3u32 {
            w(c, 0x0053_05b0 + 4 * p, p);
            let rec = 0x0053_5b20 + 0x1c * p;
            w(
                c,
                rec + 0xc,
                if r.next_u32() % 3 == 0 {
                    u32::MAX
                } else {
                    r.next_u32() % 3
                },
            );
            w(c, rec + 0x10, r.next_u32());
            c.bus.write8(rec + 0x11, (r.next_u32() % 4) as u8);
        }
        c.bus.write8(0x0053_4fe0 + 0x12, (seed % 17 == 3) as u8);
        c.bus
            .write8(0x0053_4fe0 + 0x1c + 0x12, (seed % 17 == 4) as u8);
        // Speech volume (channel 4) on unless seed % 9 == 3; speech mode 2.
        w(
            c,
            SYS + 0x62bc + 0x40,
            if seed % 9 == 3 { 0 } else { F_ONE },
        );
        w(c, gp(-0x84c), SETTINGS);
        w(c, SETTINGS + 0x550, if seed % 10 == 7 { 0 } else { 2 });
        // Game module, replay (playing for seed % 13 == 5), listener view.
        w(c, gp(-0x848), GAME);
        w(c, GAME + 0x84, MODULE);
        w(c, MODULE + 0x28, if seed % 13 == 5 { REPLAY } else { 0 });
        w(c, REPLAY, 3);
        w(c, MODULE + 0xc, RACE_MAN);
        w(c, MODULE + 0x84, VIEWS);
        w(c, VIEWS + 0x10, 1);
        w(c, VIEWS + 4, VIEW);
        put_vec(c, VIEW + 0x20, [0; 4]);
        // Race manager: time vs. the last pass, the followed-rider list,
        // rider count 2 (rival lines) or 3 (BE rivalry).
        w(c, RACE_MAN + 8, 1000);
        w(c, SYS + 0x582c, if seed % 19 == 5 { 900 } else { 0 });
        w(c, RACE_MAN + 0x78, if seed % 3 == 0 { 3 } else { 2 });
        w(c, RACE_MAN + 0x7c, 2);
        let followed = [RIDER_A, RIDER_B, RIDER_C, RIDER_A][(seed / 3 % 4) as usize];
        w(c, RACE_MAN + 0x28, followed);
        w(c, RACE_MAN + 0x2c, RIDER_C);
        // Speech system: an instance stream unless seed % 12 == 6, event
        // contexts free, or a's / b's line already live (rejected).
        let speech = SYS + 0x5560;
        w(c, speech + 4, STREAMS);
        w(c, STREAMS, if seed % 12 == 6 { 0 } else { STREAM });
        w(c, STREAM + 4, 0);
        w(c, gp(0x6c4), 0);
        let live: &[u32] = match seed % 5 {
            1 => &[0x2081, 0x2080],
            2 => &[0x207f, 0x207d],
            _ => &[],
        };
        for (i, &code) in live.iter().enumerate() {
            let slot = speech + 0x18 + 0x20 * i as u32;
            w(c, slot, 1);
            w(c, slot + 4, 50);
            w(c, slot + 8, 0);
            w(c, slot + 0xc, code);
        }
        w(c, gp(0x173c), FAKE + 0x80);
        // The riders.
        let gap = [500.0f32, 1000.0, 1500.0, 2000.0][(seed / 2 % 4) as usize];
        for (i, rider) in [RIDER_A, RIDER_B, RIDER_C].into_iter().enumerate() {
            let vt = VTABLES + 0x100 * i as u32;
            let bits = seed >> (2 * i);
            let progress = match (i, seed % 11) {
                (0, 1) => 1.0f32,
                (1, 2) => 0.0,
                _ => -1.0,
            };
            w(c, rider + 0x470, progress.to_bits());
            let heading = if seed % 7 == 0 { r.f32(3.0) } else { 0 };
            w(c, rider + 0x4cc, heading);
            w(c, rider + 0x6c0, vt);
            w(c, rider + 0x86c, i as u32);
            w(c, rider + 0x874, bits & 1);
            w(c, rider + 0x87c, (bits >> 1) & 1);
            w(c, rider + 0xec, r.next_u32() % 4);
            // Slots: direction (+0x7d0), position (+0x7c0), rival player
            // index (0), "is AI" (0 or non-zero).
            c.bus.write16(vt + 0x10, 0x110);
            w(c, vt + 0x14, GET_SELF);
            c.bus.write16(vt + 0x28, 0x100);
            w(c, vt + 0x2c, GET_SELF);
            c.bus.write16(vt + 0x38, 0);
            w(c, vt + 0x3c, RETURN_0);
            c.bus.write16(vt + 0x48, 0);
            w(
                c,
                vt + 0x4c,
                if (bits >> 4) & 1 == 0 {
                    RETURN_0
                } else {
                    GET_SELF
                },
            );
            // Heard by the view unless seed % 23 puts one far away.
            let far = (i == 0 && seed % 23 == 1) || (i == 1 && seed % 23 == 2);
            let x = if far { 5000.0f32 } else { 1.0 + i as f32 };
            put_vec(
                c,
                rider + 0x7c0,
                [x.to_bits(), 2.0f32.to_bits(), 3.0f32.to_bits(), 0],
            );
            let d = if i == 0 { gap } else { 0.0 };
            put_vec(c, rider + 0x7d0, [d.to_bits(), d.to_bits(), 0, 0]);
        }
        c.g[A0][0] = SYS as u64;
        c.g[A1][0] = RIDER_A as u64;
        c.g[A2][0] = RIDER_B as u64;
        r
    }

    use crate::difftest::fakes::covered;

    use ssx3_ee_rt::cpu::sx;
    use ssx3_ee_rt::Cpu;

    // -- 0x002a1028 SSXAudioSystem_StopCharacterSpeech ------------------------

    // -- 0x002a10c0 SSXAudioSystem_IsCharacterSpeaking ------------------------

    // -- 0x0029ab08 SSXAudioSystem_ResetBoostTickPitch -----------------------

    // The world's addresses (the same ones `rs207d_world_m2` uses).

    // -- 0x290c10 Audio_EvalCurveTable --------------------------------------

    // -- 0x29f000 SSXAudioSystem_GetSpeechCategoryVolume -------------------

    // -- 0x2a1820 SSXAudioSystem_GetRiderRivalry ---------------------------

    // -- 0x2a0e70 SSXAudioSystem_RiderSay2077 ------------------------------

    use std::sync::atomic::AtomicUsize;

    use std::ptr::addr_of_mut;

    // -- SSXAudioSystem_GetRiderSpeechMask ----------------------------------

    //@FAKES@

    pub(crate) use crate::game::ui::uilistbox::tests::put;

    #[test]
    fn ini_parser_read_int_matches() {
        check(
            ee::s08::f_002a7ea8__generated,
            ini_parser_read_int,
            200,
            &|c, seed| {
                let mut r = Rng(0x002a_7ea8 ^ seed as u64);
                scramble(c, &mut r);
                let this = DATA + 0x100;
                let text = DATA + 0x400;
                put(c, this + 8, text);
                let mut s = Vec::new();
                for _ in 0..(r.next_u32() % 4) {
                    s.push(b' ');
                }
                for _ in 0..(1 + r.next_u32() % 6) {
                    s.push(b'0' + (r.next_u32() % 10) as u8);
                }
                s.push(b' ');
                for (i, &b) in s.iter().enumerate() {
                    c.bus.write8(text + i as u32, b);
                }
                c.bus.write8(text + s.len() as u32, 0);
                c.g[A0][0] = sx(this);
            },
        );
    }

    /// Control block of this module's gated callee fakes (in the machine's own
    /// RAM, away from the pool and the fakes' call log at DATA+0x100000).
    pub(crate) const OC749_CTRL: u32 = DATA + 0x21_0000;

    pub(crate) const OC749_MAGIC: u32 = 0x0749_0749;

    /// Gate on, and maybe make one of the slot fakes unwind (`CTRL+4` holds the
    /// 1-based index of the fake call that unwinds, 0: none).
    pub(crate) fn oc749_gate(c: &mut Cpu, r: &mut Rng) {
        c.bus.write32(OC749_CTRL, OC749_MAGIC);
        let at = if r.next_u32() % 5 == 0 {
            1 + r.next_u32() % 6
        } else {
            0
        };
        c.bus.write32(OC749_CTRL + 4, at);
    }

    /// The result a slot fake returns for callee `addr` (v0).
    pub(crate) fn oc749_res(c: &mut Cpu, addr: u32, v: u32) {
        c.bus.write32(OC749_CTRL + 0x1000 + (addr & 0xffff), v);
    }

    /// Per-id/slot result tables of the bolt-file fakes (8 words each).
    pub(crate) const OC749_MODEL_SLOT: u32 = OC749_CTRL + 0x100;

    pub(crate) const OC749_IS_LOADED: u32 = OC749_CTRL + 0x140;

    pub(crate) const OC749_GET_DATA: u32 = OC749_CTRL + 0x180;

    pub(crate) const OC749_FIND_BOLT: u32 = OC749_CTRL + 0x1c0;

    /// Size the file-loading fake stores through its out pointer.
    pub(crate) const OC749_LOAD_SIZE: u32 = OC749_CTRL + 0x20;

    pub(crate) fn oc749_unwind(c: &mut Cpu) -> bool {
        let at = c.bus.read32(OC749_CTRL + 4);
        let n = c.bus.read32(OC749_CTRL + 8) + 1;
        c.bus.write32(OC749_CTRL + 8, n);
        if at != 0 && n == at {
            c.pc = 0xdead_0000 | n << 4;
            return true;
        }
        false
    }

    pub(crate) fn oc749_fake_body(c: &mut Cpu, addr: u32) {
        let a2 = c.g[A2][0] as u32;
        let v = match addr {
            0x19cbe0 => c.bus.read32(OC749_MODEL_SLOT + 4 * (a2 & 7)),
            0x19e238 => c.bus.read32(OC749_IS_LOADED + 4 * (a2 & 7)),
            0x19e2b0 => c.bus.read32(OC749_GET_DATA + 4 * (a2 & 7)),
            0x14d448 => c.bus.read32(OC749_FIND_BOLT + 4 * (a2 & 7)),
            _ => c.bus.read32(OC749_CTRL + 0x1000 + (addr & 0xffff)),
        };
        if addr == 0x3e1a70 {
            let out = c.g[A1][0] as u32;
            let size = c.bus.read32(OC749_LOAD_SIZE);
            c.bus.write32(out, size);
        }
        c.g[V0][0] = sx(v);
    }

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
            pub(crate) fn oc749_install() {
                $(
                    fakes::hook(
                        std::ptr::addr_of_mut!(ee::$shard::$slot),
                        $fake,
                        fakes::prev_cell($fake),
                    );
                )*
            }
        };
    }

    oc749_fakes! {
        oc749_fake_14dc80 = 0x14dc80, s01::OVERRIDE_0014DC80 / f_0014dc80__generated;
        oc749_fake_14dd58 = 0x14dd58, s01::OVERRIDE_0014DD58 / f_0014dd58__generated;
        oc749_fake_14ad28 = 0x14ad28, s01::OVERRIDE_0014AD28 / f_0014ad28__generated;
        oc749_fake_14bdb8 = 0x14bdb8, s01::OVERRIDE_0014BDB8 / f_0014bdb8__generated;
        oc749_fake_14d448 = 0x14d448, s01::OVERRIDE_0014D448 / f_0014d448__generated;
        oc749_fake_19cbe0 = 0x19cbe0, s03::OVERRIDE_0019CBE0 / f_0019cbe0__generated;
        oc749_fake_19e238 = 0x19e238, s03::OVERRIDE_0019E238 / f_0019e238__generated;
        oc749_fake_19e2b0 = 0x19e2b0, s03::OVERRIDE_0019E2B0 / f_0019e2b0__generated;
        oc749_fake_19cc30 = 0x19cc30, s03::OVERRIDE_0019CC30 / f_0019cc30__generated;
        oc749_fake_314c00 = 0x314c00, s10::OVERRIDE_00314C00 / f_00314c00__generated;
        oc749_fake_30d8b8 = 0x30d8b8, s10::OVERRIDE_0030D8B8 / f_0030d8b8__generated;
        oc749_fake_314988 = 0x314988, s10::OVERRIDE_00314988 / f_00314988__generated;
        oc749_fake_314978 = 0x314978, s10::OVERRIDE_00314978 / f_00314978__generated;
        oc749_fake_314a40 = 0x314a40, s10::OVERRIDE_00314A40 / f_00314a40__generated;
        oc749_fake_28b528 = 0x28b528, s07::OVERRIDE_0028B528 / f_0028b528__generated;
        oc749_fake_28b2d0 = 0x28b2d0, s07::OVERRIDE_0028B2D0 / f_0028b2d0__generated;
        oc749_fake_2906b8 = 0x2906b8, s07::OVERRIDE_002906B8 / f_002906b8__generated;
        oc749_fake_288ae0 = 0x288ae0, s07::OVERRIDE_00288AE0 / f_00288ae0__generated;
        oc749_fake_2917b8 = 0x2917b8, s07::OVERRIDE_002917B8 / f_002917b8__generated;
        oc749_fake_287968 = 0x287968, s07::OVERRIDE_00287968 / f_00287968__generated;
        oc749_fake_288a20 = 0x288a20, s07::OVERRIDE_00288A20 / f_00288a20__generated;
        oc749_fake_3e1a70 = 0x3e1a70, s14::OVERRIDE_003E1A70 / f_003e1a70__generated;
        oc749_fake_3e1bb8 = 0x3e1bb8, s14::OVERRIDE_003E1BB8 / f_003e1bb8__generated;
        oc749_fake_3b6098 = 0x3b6098, s13::OVERRIDE_003B6098 / f_003b6098__generated;
        oc749_fake_3b6528 = 0x3b6528, s13::OVERRIDE_003B6528 / f_003b6528__generated;
        oc749_fake_3b6548 = 0x3b6548, s13::OVERRIDE_003B6548 / f_003b6548__generated;
        oc749_fake_252fa0 = 0x252fa0, s06::OVERRIDE_00252FA0 / f_00252fa0__generated;
        oc749_fake_2523a8 = 0x2523a8, s06::OVERRIDE_002523A8 / f_002523a8__generated;
        oc749_fake_4166f4 = 0x4166f4, s15::OVERRIDE_004166F4 / f_004166f4__generated;
        oc749_fake_416210 = 0x416210, s15::OVERRIDE_00416210 / f_00416210__generated;
        oc749_fake_2a9988 = 0x2a9988, s08::OVERRIDE_002A9988 / f_002a9988__generated;
    }

    pub(crate) use crate::game::fe::feridermanager::tests::oc777_pat;
    pub(crate) use crate::game::fe::ovstatehud::tests::oc754_arm;
    pub(crate) use crate::game::fe::ovstatehud::tests::oc754_force_zero;

    pub(crate) use crate::game::fe::ovstatepause::tests::oc778_arm;
    pub(crate) use crate::game::fe::ovstatepause::tests::oc778_mail;

    pub(crate) use crate::game::fe::uitemplatemap::tests::oc777_gate;

    pub(crate) use crate::game::fe::uitemplatemap::tests::OC777_OBJ;

    /// `IniParser_ReadFloat`: the cursor (self+8) points at text with 0-3
    /// leading blanks, an optional sign, digits, a point and digits; the
    /// real `SkipWhitespace`, `ReadToken` and `sscanf` run.
    #[test]
    fn ini_parser_read_float_matches() {
        check(
            ssx3_ee::s08::f_002a7e60__generated,
            ini_parser_read_float,
            200,
            &|c, seed| {
                let mut r = Rng(0x002a_7e60 ^ seed as u64);
                crate::difftest::scramble(c, &mut r);
                let this = DATA + 0x100;
                let text = DATA + 0x400;
                c.bus.write32(this + 8, text);
                let mut s = Vec::new();
                for _ in 0..(r.next_u32() % 4) {
                    s.push(b' ');
                }
                if seed % 3 == 0 {
                    s.push(b'-');
                }
                for _ in 0..(1 + r.next_u32() % 4) {
                    s.push(b'0' + (r.next_u32() % 10) as u8);
                }
                if seed % 5 != 0 {
                    s.push(b'.');
                    for _ in 0..(1 + r.next_u32() % 4) {
                        s.push(b'0' + (r.next_u32() % 10) as u8);
                    }
                }
                s.push(b' ');
                for (i, &b) in s.iter().enumerate() {
                    c.bus.write8(text + i as u32, b);
                }
                c.bus.write8(text + s.len() as u32, 0);
                c.g[A0][0] = sx(this);
            },
        );
    }

    pub(crate) const OC754_SYS: u32 = DATA + 0x1_0000;

    pub(crate) const OC754_MGR: u32 = DATA + 0x2_0000;

    pub(crate) const OC754_BANKS_OWNER: u32 = DATA + 0x2_1000;

    pub(crate) const OC754_BANK_TABLE: u32 = DATA + 0x2_2000;

    pub(crate) const OC754_REC: u32 = DATA + 0x3_0000;

    pub(crate) const OC754_NAME: u32 = DATA + 0x4_0000;

    // -- SSXAudioSystem_OnStartGateOpen ---------------------------------------

    /// The channel-volume jump table (0x482900, game data) that
    /// `SSXAudioSystem_SetChannelVolume` dispatches on.
    pub(crate) const OC777_CHANNEL_TABLE: [u32; 11] = [
        0x287760, 0x28776c, 0x28778c, 0x287794, 0x28779c, 0x2877a4, 0x2877ac, 0x2877b4, 0x2877bc,
        0x2877c4, 0x2877cc,
    ];

    /// The grunt-bank jump table (0x482f60, game data) of `LoadGruntBank`.
    pub(crate) const OC777_GRUNT_TABLE: [u32; 10] = [
        0x29f47c, 0x29f4ac, 0x29f524, 0x29f464, 0x29f4c4, 0x29f50c, 0x29f44c, 0x29f4f4, 0x29f494,
        0x29f4dc,
    ];

    pub(crate) fn oc777_tables(c: &mut Cpu) {
        for (i, w) in OC777_CHANNEL_TABLE.iter().enumerate() {
            c.bus.write32(0x0048_2900 + 4 * i as u32, *w);
        }
        for (i, w) in OC777_GRUNT_TABLE.iter().enumerate() {
            c.bus.write32(0x0048_2f60 + 4 * i as u32, *w);
        }
    }

    /// Make the fake for `addr` return 0.
    pub(crate) fn oc778_force_zero(c: &mut Cpu, addr: u32) {
        c.bus.write32(oc778_mail(addr), 1);
    }

    /// `CrowdAudio_Load`: `n` voices (0, 1, 3), the real
    /// `CrowdAudio_InitInstance` per voice, the section lookups forced to
    /// "not found" (the real `0x2a7040` parser is not reached), and the unwinds.
    #[test]
    fn crowd_audio_load_matches() {
        oc778_install_fakes();
        fakes::covered(
            ee::s08::f_002a6d78__generated,
            crowd_audio_load,
            240,
            &|c, seed| {
                machine(c, seed, 0x778f, 14);
                oc778_arm(c);
                oc778_force_zero(c, 0x002a_7bf8);
                c.g[A0][0] = sx(DATA + 0x1_0000);
                c.g[A1][0] = sx(DATA + 0x2_0000);
                c.g[A2][0] = sx(DATA + 0x2_1000);
                c.g[A3][0] = [0u64, 1, 3][(seed % 3) as usize];
            },
        );
    }

    // Fixture objects, all in DATA+0x200000 and up: clear of the fake log
    // (DATA+0x100000) and of the pointers the fakes return (DATA..DATA+0x40000).
    pub(crate) const OC807_CTRL: u32 = DATA + 0x20_0000;

    pub(crate) const OC807_MAGIC: u32 = 0x4f43_3830;

    pub(crate) const OC807_SELF: u32 = DATA + 0x21_0000;

    /// Per-callee scripts: 0x40 bytes at `OC807_QUEUE + (addr >> 2 & 0xfff) * 0x40`.
    pub(crate) const OC807_QUEUE: u32 = DATA + 0x30_0000;

    /// The script of the fake for `addr`: word 0 the next index, word 1 the
    /// length (0: no script, the fake's hash pointer), word 2 the bits `f0`
    /// is set to (0: leave the fake's), words 3.. the `v0` results in call
    /// order (the last one repeats).
    pub(crate) fn oc807_queue(addr: u32) -> u32 {
        OC807_QUEUE + ((addr >> 2) & 0xfff) * 0x40
    }

    /// Script the results (`v0`) of the fake for `addr`.
    pub(crate) fn oc807_script(c: &mut Cpu, addr: u32, vals: &[u32]) {
        let q = oc807_queue(addr);
        c.bus.write32(q, 0);
        c.bus.write32(q + 4, vals.len() as u32);
        for (i, v) in vals.iter().enumerate() {
            c.bus.write32(q + 12 + 4 * i as u32, *v);
        }
    }

    /// The fake callee: logs the call like `fakes::fake_call`, then applies its
    /// script unless the call unwound.
    pub(crate) fn oc807_fake_call(c: &mut Cpu, addr: u32) {
        let ra = c.g[RA][0] as u32;
        let q = oc807_queue(addr);
        let pos = c.bus.read32(q);
        let len = c.bus.read32(q + 4);
        let f0 = c.bus.read32(q + 8);
        fakes::fake_call(c, addr);
        if c.pc == ra {
            if len != 0 {
                let i = pos.min(len - 1);
                c.g[V0][0] = c.bus.read32(q + 12 + 4 * i) as u64;
                c.bus.write32(q, pos + 1);
            }
            if f0 != 0 {
                c.f[0] = f0;
            }
        }
    }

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
            pub(crate) fn oc807_install_fakes() {
                use std::ptr::addr_of_mut;
                $( fakes::hook(addr_of_mut!($slot), $fake, &$prev); )*
            }
        };
    }

    oc807_fakes!(
        (
            oc807_fake_2b35a0,
            OC807_PREV_2B35A0,
            ee::s08::OVERRIDE_002B35A0,
            ee::s08::f_002b35a0__generated,
            0x002b_35a0
        ),
        (
            oc807_fake_287930,
            OC807_PREV_287930,
            ee::s07::OVERRIDE_00287930,
            ee::s07::f_00287930__generated,
            0x0028_7930
        ),
        (
            oc807_fake_317670,
            OC807_PREV_317670,
            ee::s10::OVERRIDE_00317670,
            ee::s10::f_00317670__generated,
            0x0031_7670
        ),
        (
            oc807_fake_39f9d8,
            OC807_PREV_39F9D8,
            ee::s13::OVERRIDE_0039F9D8,
            ee::s13::f_0039f9d8__generated,
            0x0039_f9d8
        ),
        (
            oc807_fake_2906b8,
            OC807_PREV_2906B8,
            ee::s07::OVERRIDE_002906B8,
            ee::s07::f_002906b8__generated,
            0x0029_06b8
        ),
        (
            oc807_fake_2a4c28,
            OC807_PREV_2A4C28,
            ee::s08::OVERRIDE_002A4C28,
            ee::s08::f_002a4c28__generated,
            0x002a_4c28
        ),
        (
            oc807_fake_2a7ff8,
            OC807_PREV_2A7FF8,
            ee::s08::OVERRIDE_002A7FF8,
            ee::s08::f_002a7ff8__generated,
            0x002a_7ff8
        ),
        (
            oc807_fake_2a8070,
            OC807_PREV_2A8070,
            ee::s08::OVERRIDE_002A8070,
            ee::s08::f_002a8070__generated,
            0x002a_8070
        ),
        (
            oc807_fake_2a7da0,
            OC807_PREV_2A7DA0,
            ee::s08::OVERRIDE_002A7DA0,
            ee::s08::f_002a7da0__generated,
            0x002a_7da0
        ),
        (
            oc807_fake_2a7f90,
            OC807_PREV_2A7F90,
            ee::s08::OVERRIDE_002A7F90,
            ee::s08::f_002a7f90__generated,
            0x002a_7f90
        ),
        (
            oc807_fake_416210,
            OC807_PREV_416210,
            ee::s15::OVERRIDE_00416210,
            ee::s15::f_00416210__generated,
            0x0041_6210
        ),
        (
            oc807_fake_417828,
            OC807_PREV_417828,
            ee::s15::OVERRIDE_00417828,
            ee::s15::f_00417828__generated,
            0x0041_7828
        ),
        (
            oc807_fake_41aa88,
            OC807_PREV_41AA88,
            ee::s15::OVERRIDE_0041AA88,
            ee::s15::f_0041aa88__generated,
            0x0041_aa88
        ),
    );

    /// Scrambled registers, the fake hooks and their gate.
    pub(crate) fn oc807_fixture(c: &mut Cpu, seed: u32, salt: u64, calls: u32) -> Rng {
        oc807_install_fakes();
        let r = machine(c, seed, salt, calls);
        c.bus.write32(OC807_CTRL, OC807_MAGIC);
        r
    }

    /// `CrowdAudio_ParseConfig(self, ini)`: reads the crowd section of an ini
    /// file into the three 0x54-byte entries of `self`: per token (`ReadToken`)
    /// it compares the name against the printed keys (`sprintf` + `strcasecmp`)
    /// and reads sample files and floats, until the section ends. The seed
    /// varies the number of tokens and the comparison results.
    #[test]
    fn crowd_audio_parse_config_matches() {
        oc807_install_fakes();
        covered(
            ee::s08::f_002a7040__generated,
            crowd_audio_parse_config,
            240,
            &|c, seed| {
                let mut r = oc807_fixture(c, seed, 0x002a_7040, 30);
                let sections = 1 + seed % 4;
                let mut ends = vec![0u32; sections as usize];
                ends[sections as usize - 1] = 1;
                oc807_script(c, 0x002a_7f90, &ends);
                let cmp: Vec<u32> = (0..12)
                    .map(|_| (r.next_u32() % 3 == 0) as u32)
                    .chain([1])
                    .collect();
                oc807_script(c, 0x0041_aa88, &cmp);
                fill(c, &mut r, OC807_SELF, 0x100);
                c.g[A0][0] = sx(OC807_SELF);
                c.g[A1][0] = sx(OC807_SELF + 0x800);
                c.pc = 0x002a_7040;
            },
        );
    }

    /// Gate word of this module's fakes (the fakes fall back to the previous
    /// body unless a fixture writes `OC808_MAGIC` here).
    pub(crate) const OC808_CTRL: u32 = DATA + 0x80_0000;

    pub(crate) const OC808_MAGIC: u32 = 0x0808_f4e5;

    /// Scripted results, 0x100 bytes per fake: word 0 is the call cursor,
    /// words 1..64 the results (`value + 1`, 0 = the fake's default).
    pub(crate) const OC808_QUEUE: u32 = DATA + 0x82_0000;

    /// The object under construction / the parser.
    pub(crate) const OC808_OBJ: u32 = DATA + 0x84_0000;

    /// A callee fake: logs like `fakes::fake_call`, then returns the next
    /// scripted result of its queue (in `v0`, and `4 * (v & 3)` in `v1`).
    pub(crate) fn oc808_fake_call(c: &mut Cpu, addr: u32, idx: u32) {
        let q = OC808_QUEUE + idx * 0x100;
        let cur = c.bus.read32(q);
        c.bus.write32(q, cur + 1);
        let scripted = if cur < 63 {
            c.bus.read32(q + 4 + 4 * cur)
        } else {
            0
        };
        let ra = c.g[RA][0] as u32;
        fakes::fake_call(c, addr);
        if c.pc == ra && scripted != 0 {
            c.g[V0][0] = (scripted - 1) as u64;
            c.g[V1][0] = ((scripted - 1) & 3) as u64 * 4;
        }
    }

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
            pub(crate) fn oc808_install_fakes() {
                use std::ptr::addr_of_mut;
                $( fakes::hook(addr_of_mut!($slot), $fake, &$prev); )*
            }
        };
    }

    oc808_fakes!(
        (
            oc808_fake_get_config,
            OC808_PREV_GET_CONFIG,
            ee::s13::OVERRIDE_003B4DD8,
            ee::s13::f_003b4dd8__generated,
            0x003b_4dd8,
            0
        ),
        (
            oc808_fake_install_dts,
            OC808_PREV_INSTALL_DTS,
            ee::s13::OVERRIDE_003BC930,
            ee::s13::f_003bc930__generated,
            0x003b_c930,
            1
        ),
        (
            oc808_fake_set_config,
            OC808_PREV_SET_CONFIG,
            ee::s13::OVERRIDE_003B4FC0,
            ee::s13::f_003b4fc0__generated,
            0x003b_4fc0,
            2
        ),
        (
            oc808_fake_stream_params,
            OC808_PREV_STREAM_PARAMS,
            ee::s08::OVERRIDE_002AA910,
            ee::s08::f_002aa910__generated,
            0x002a_a910,
            3
        ),
        (
            oc808_fake_load_speech_inf,
            OC808_PREV_LOAD_SPEECH_INF,
            ee::s08::OVERRIDE_002B0088,
            ee::s08::f_002b0088__generated,
            0x002b_0088,
            4
        ),
        (
            oc808_fake_sound_ref_ctor,
            OC808_PREV_SOUND_REF_CTOR,
            ee::s08::OVERRIDE_002ADE88,
            ee::s08::f_002ade88__generated,
            0x002a_de88,
            5
        ),
        (
            oc808_fake_stream_array_ctor,
            OC808_PREV_STREAM_ARRAY_CTOR,
            ee::s08::OVERRIDE_002AA490,
            ee::s08::f_002aa490__generated,
            0x002a_a490,
            6
        ),
        (
            oc808_fake_ini_ctor,
            OC808_PREV_INI_CTOR,
            ee::s08::OVERRIDE_002A77F8,
            ee::s08::f_002a77f8__generated,
            0x002a_77f8,
            7
        ),
        (
            oc808_fake_find_section,
            OC808_PREV_FIND_SECTION,
            ee::s08::OVERRIDE_002A7BF8,
            ee::s08::f_002a7bf8__generated,
            0x002a_7bf8,
            8
        ),
        (
            oc808_fake_get_string,
            OC808_PREV_GET_STRING,
            ee::s08::OVERRIDE_002A7FF8,
            ee::s08::f_002a7ff8__generated,
            0x002a_7ff8,
            9
        ),
        (
            oc808_fake_at_section_end,
            OC808_PREV_AT_SECTION_END,
            ee::s08::OVERRIDE_002A7F90,
            ee::s08::f_002a7f90__generated,
            0x002a_7f90,
            10
        ),
        (
            oc808_fake_get_int,
            OC808_PREV_GET_INT,
            ee::s08::OVERRIDE_002A80D8,
            ee::s08::f_002a80d8__generated,
            0x002a_80d8,
            11
        ),
        (
            oc808_fake_get_float,
            OC808_PREV_GET_FLOAT,
            ee::s08::OVERRIDE_002A8070,
            ee::s08::f_002a8070__generated,
            0x002a_8070,
            12
        ),
        (
            oc808_fake_song_config_ctor,
            OC808_PREV_SONG_CONFIG_CTOR,
            ee::s08::OVERRIDE_002B1A98,
            ee::s08::f_002b1a98__generated,
            0x002b_1a98,
            13
        ),
        (
            oc808_fake_next_section,
            OC808_PREV_NEXT_SECTION,
            ee::s08::OVERRIDE_002A7B08,
            ee::s08::f_002a7b08__generated,
            0x002a_7b08,
            14
        ),
        (
            oc808_fake_ini_dtor,
            OC808_PREV_INI_DTOR,
            ee::s08::OVERRIDE_002A7890,
            ee::s08::f_002a7890__generated,
            0x002a_7890,
            15
        ),
        (
            oc808_fake_read_token,
            OC808_PREV_READ_TOKEN,
            ee::s08::OVERRIDE_002A7DA0,
            ee::s08::f_002a7da0__generated,
            0x002a_7da0,
            16
        ),
        (
            oc808_fake_operator_new,
            OC808_PREV_OPERATOR_NEW,
            ee::s10::OVERRIDE_00317E30,
            ee::s10::f_00317e30__generated,
            0x0031_7e30,
            17
        ),
        (
            oc808_fake_mem_alloc_named,
            OC808_PREV_MEM_ALLOC_NAMED,
            ee::s10::OVERRIDE_00317D70,
            ee::s10::f_00317d70__generated,
            0x0031_7d70,
            18
        ),
        (
            oc808_fake_strcasecmp,
            OC808_PREV_STRCASECMP,
            ee::s15::OVERRIDE_0041AA88,
            ee::s15::f_0041aa88__generated,
            0x0041_aa88,
            19
        ),
        (
            oc808_fake_strcpy,
            OC808_PREV_STRCPY,
            ee::s15::OVERRIDE_004166F4,
            ee::s15::f_004166f4__generated,
            0x0041_66f4,
            20
        ),
        (
            oc808_fake_snd_bank_man_ctor,
            OC808_PREV_SND_BANK_MAN_CTOR,
            ee::s07::OVERRIDE_0028B9B8,
            ee::s07::f_0028b9b8__generated,
            0x0028_b9b8,
            21
        ),
    );

    /// `PS2SoundManager_SetOutputMode`: modes -2..5 against the stored mode
    /// 0..3 reach every branch; the three sound-library callees are gated
    /// fakes (one unwinds on some seeds).
    #[test]
    fn ps2_sound_manager_set_output_mode_matches() {
        oc808_install_fakes();
        check(
            ee::s08::f_002a8d90__generated,
            ps2_sound_manager_set_output_mode,
            96,
            &|c, seed| {
                machine(c, seed, 0x808b, 3);
                c.pc = 0x002a_8d90;
                c.bus.write32(OC808_CTRL, OC808_MAGIC);
                let mode = [-2i32, -1, 0, 1, 2, 3, 4, 5][(seed % 8) as usize];
                c.bus.write32(OC808_OBJ + 8, (seed / 8) % 4);
                c.g[A0][0] = sx(OC808_OBJ);
                c.g[A1][0] = sx(mode as u32);
            },
        );
    }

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

    /// Gate word of this module's fakes (own address and magic in the machine's RAM:
    /// other tests' machines run the real bodies). The words after it are the
    /// mailbox the fakes answer from.
    pub(crate) const OC1600_CTRL: u32 = DATA + 0xe_0000;

    pub(crate) const OC1600_MAGIC: u32 = 0x1600_f00d;

    /// Fixture objects, clear of the allocator pools and the call log.
    pub(crate) const OC1600_BASE: u32 = DATA + 0x8_0000;

    pub(crate) fn oc1600_ans_none(_c: &mut Cpu) -> Option<u32> {
        None
    }

    /// `IsPeakGoldComplete(self, a, b, i)`: bit `i` of mailbox word 0.
    pub(crate) fn oc1600_ans_gold(c: &mut Cpu) -> Option<u32> {
        let i = c.g[A3][0] as u32 & 31;
        Some((c.bus.read32(OC1600_CTRL + 0x10) >> i) & 1)
    }

    /// `BEScoreInt_GetRecordLevel(self, i)`: nibble `i` of mailbox word 1.
    pub(crate) fn oc1600_ans_level(c: &mut Cpu) -> Option<u32> {
        let i = c.g[A1][0] as u32 & 7;
        Some((c.bus.read32(OC1600_CTRL + 0x14) >> (4 * i)) & 0xf)
    }

    /// `MessageCenter_GetNextInGroup`: mailbox word 0.
    pub(crate) fn oc1600_ans_next_in_group(c: &mut Cpu) -> Option<u32> {
        Some(c.bus.read32(OC1600_CTRL + 0x10))
    }

    /// `MessageCenter_GetUnreadCount`: mailbox word 1.
    pub(crate) fn oc1600_ans_unread(c: &mut Cpu) -> Option<u32> {
        Some(c.bus.read32(OC1600_CTRL + 0x14))
    }

    /// `StrHash(name)`: mailbox word 0 for the Cancel name, word 1 for the Continue name.
    pub(crate) fn oc1600_ans_strhash(c: &mut Cpu) -> Option<u32> {
        let word = if c.g[A0][0] as u32 == 0x0046_fa90 {
            0x10
        } else {
            0x14
        };
        Some(c.bus.read32(OC1600_CTRL + word))
    }

    /// Gated fakes on the callee slots: with the gate word set they log the call like
    /// `fakes::fake_call` does and (optionally) force the result in v0; with the gate off
    /// they run whatever the slot held before.
    macro_rules! oc1600_gated {
        ($($name:ident, $addr:expr, $slot:path, $gen:path, $ans:expr;)*) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(OC1600_CTRL) != OC1600_MAGIC {
                        return fakes::fall_back(c, fakes::prev_cell($name), $gen);
                    }
                    let ra = c.g[RA][0] as u32;
                    let answer: Option<u32> = ($ans)(c);
                    fakes::fake_call(c, $addr);
                    if c.pc == ra {
                        if let Some(v) = answer {
                            c.g[V0][0] = sx(v);
                        }
                    }
                }
            )*
            fn oc1600_hook() {
                $( fakes::hook(addr_of_mut!($slot), $name, fakes::prev_cell($name)); )*
            }
        };
    }

    oc1600_gated! {
        oc1600_fake_crt_entry, 0x0010_0008, ee::s00::OVERRIDE_00100008, ee::s00::f_00100008__generated, oc1600_ans_none;
        oc1600_fake_gold, 0x0015_7920, ee::s01::OVERRIDE_00157920, ee::s01::f_00157920__generated, oc1600_ans_gold;
        oc1600_fake_get_instance, 0x0014_dc80, ee::s01::OVERRIDE_0014DC80, ee::s01::f_0014dc80__generated, oc1600_ans_none;
        oc1600_fake_get_interface, 0x0014_dd58, ee::s01::OVERRIDE_0014DD58, ee::s01::f_0014dd58__generated, oc1600_ans_none;
        oc1600_fake_record_level, 0x0015_52b0, ee::s01::OVERRIDE_001552B0, ee::s01::f_001552b0__generated, oc1600_ans_level;
        oc1600_fake_next_in_group, 0x001e_34d8, ee::s04::OVERRIDE_001E34D8, ee::s04::f_001e34d8__generated, oc1600_ans_next_in_group;
        oc1600_fake_unread_count, 0x001e_3408, ee::s04::OVERRIDE_001E3408, ee::s04::f_001e3408__generated, oc1600_ans_unread;
        oc1600_fake_get_inbox, 0x001e_39f8, ee::s04::OVERRIDE_001E39F8, ee::s04::f_001e39f8__generated, oc1600_ans_none;
        oc1600_fake_first_unread, 0x001e_3460, ee::s04::OVERRIDE_001E3460, ee::s04::f_001e3460__generated, oc1600_ans_none;
        oc1600_fake_message_count, 0x001e_33e8, ee::s04::OVERRIDE_001E33E8, ee::s04::f_001e33e8__generated, oc1600_ans_none;
        oc1600_fake_show_message, 0x001e_5428, ee::s04::OVERRIDE_001E5428, ee::s04::f_001e5428__generated, oc1600_ans_none;
        oc1600_fake_handle_select, 0x001f_b2b8, ee::s04::OVERRIDE_001FB2B8, ee::s04::f_001fb2b8__generated, oc1600_ans_none;
        oc1600_fake_highlight_cancel, 0x001f_b588, ee::s04::OVERRIDE_001FB588, ee::s04::f_001fb588__generated, oc1600_ans_none;
        oc1600_fake_highlight_continue, 0x001f_b458, ee::s04::OVERRIDE_001FB458, ee::s04::f_001fb458__generated, oc1600_ans_none;
        oc1600_fake_str_hash, 0x0031_7670, ee::s10::OVERRIDE_00317670, ee::s10::f_00317670__generated, oc1600_ans_strhash;
        oc1600_fake_mem_free, 0x0031_7e98, ee::s10::OVERRIDE_00317E98, ee::s10::f_00317e98__generated, oc1600_ans_none;
        oc1600_fake_delete, 0x0031_7e50, ee::s10::OVERRIDE_00317E50, ee::s10::f_00317e50__generated, oc1600_ans_none;
        oc1600_fake_midi_shutdown, 0x003b_9880, ee::s13::OVERRIDE_003B9880, ee::s13::f_003b9880__generated, oc1600_ans_none;
        oc1600_fake_midi_base_dtor, 0x0028_fea0, ee::s07::OVERRIDE_0028FEA0, ee::s07::f_0028fea0__generated, oc1600_ans_none;
        oc1600_fake_bank_man_dtor, 0x0028_bb10, ee::s07::OVERRIDE_0028BB10, ee::s07::f_0028bb10__generated, oc1600_ans_none;
        oc1600_fake_sound_ref_dtor, 0x002a_dee8, ee::s08::OVERRIDE_002ADEE8, ee::s08::f_002adee8__generated, oc1600_ans_none;
        oc1600_fake_stream_buffer_dtor, 0x002a_9df0, ee::s08::OVERRIDE_002A9DF0, ee::s08::f_002a9df0__generated, oc1600_ans_none;
        oc1600_fake_free_spu_block, 0x002a_92f8, ee::s08::OVERRIDE_002A92F8, ee::s08::f_002a92f8__generated, oc1600_ans_none;
    }

    /// Machine with the fakes hooked, the gate open and a per-seed hash for the fixture.
    pub(crate) fn oc1600_machine(c: &mut Cpu, seed: u32, salt: u64, calls: u32) -> u64 {
        oc1600_hook();
        fakes::machine(c, seed, salt, calls);
        c.bus.write32(OC1600_CTRL, OC1600_MAGIC);
        fakes::mix(seed as u64 ^ salt.wrapping_mul(0x9e37_79b9))
    }
}
