//! `src/sound/ssxaudio.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use ssx3_ee_rt::funcs::GuestFn;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

/// gp-relative `.lit4` constants.
pub(crate) mod pan_k {}

// ---------------------------------------------------------------------------
// Callees.

pub(crate) mod callee {}

/// The audio app / view objects: `world + 0x84` is the audio system, its
/// `+0x84` the app, and the app's `+0x10` the view count.
pub(crate) mod audio {}

// ---------------------------------------------------------------------------
// SSXAudioSystem_UpdateFade (0x287c48).

/// The fade state of an `sSaMix7C48` (offsets from the object).
pub(crate) mod fade {}

/// Cross-shard direct calls the generator emitted as `call_indirect`.
pub(crate) mod addr {}

/// `GetHashValue32` (0x317670) and the UI object lookups, which the generator
/// emitted as cross-shard `call_indirect`s.
pub(crate) mod table_callee {}

/// Cross-shard direct calls the generator emitted as `call_indirect`.
pub(crate) mod table {}

// ---------------------------------------------------------------------------
// SSX audio system.

// ---------------------------------------------------------------------------
// SSXAudioSystem_Compute3DPan.

// ---------------------------------------------------------------------------
// Audio system / music player / bank accessors.

// ---------------------------------------------------------------------------
// Audio.

// ---------------------------------------------------------------------------
// Audio system.

// ---------------------------------------------------------------------------
// Sound.

// ---------------------------------------------------------------------------
// Audio.

// ---------------------------------------------------------------------------
// SSX audio system: pause latches.

// ---------------------------------------------------------------------------
// Audio.

// ---------------------------------------------------------------------------
// Audio.

// ---------------------------------------------------------------------------
// Audio.

// ---------------------------------------------------------------------------
// Audio system.

// ---------------------------------------------------------------------------
// Audio system: unload front-end audio / song changed.

// ---------------------------------------------------------------------------
// SSXAudioSystem_SetMixPreset (0x2883b0)

// 11 channels of 0x10: +0 out, -4 gain

// 10 floats: channel 4's out times a weight

// float per channel

pub(crate) mod audio_fade {}

// ---------------------------------------- SSXAudioSystem_UpdateSpeechDucking

pub(crate) mod mix_ramp {}

// ---------------------------------------------------------------------------
// 0x00288a20 SSXAudioSystem_GetRiderListenerIndex

// ---------------------------------------------------------------------------
// SSXAudioSystem_IsAnyViewInRange (0x288c08)

// ------------------------------------------------ SSXAudioSystem_GetViewPos

// ------------------------------------------ SSXAudioSystem_StopByCallback

// ---------------------------------------------------------------------------
// SSXAudioSystem_PlayStream
// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// SSXAudioSystem_dtor (0x285210)
// ---------------------------------------------------------------------------
