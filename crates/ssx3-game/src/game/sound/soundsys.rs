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






























pub(crate) use crate::game::visualfx::boardtrailfx::p;



use crate::guest::Addr;

use ssx3_ee as ee;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;

use ssx3_ee_rt::funcs::GuestFn;




use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    (
        0x002a_0560,
        ssx_audio_system_rider_say_207d,
        "SSXAudioSystem_RiderSay207D",
    ),
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    (0x002a_7ea8, ini_parser_read_int, "IniParser_ReadInt"),
    
    
    
    
    
    
    
    (
        0x0029_b818,
        ssx_audio_system_load_trigger_bank,
        "SSXAudioSystem_LoadTriggerBank",
    ),
    
    
    
    
    
    
    (
        0x0029_f3f8,
        ssx_audio_system_load_grunt_bank,
        "SSXAudioSystem_LoadGruntBank",
    ),
    
    
    
    
    
    
    
    
    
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
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    (
        0x0029_def0,
        ssx_audio_system_set_avalanche_sound,
        "SSXAudioSystem_SetAvalancheSound",
    ),
    
    (
        0x0029_e4a0,
        ssxaudio_avalanche_sound_callback,
        "SSXAudioSystem_AvalancheSoundCallback",
    ),
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    (
        0x002a_3aa0,
        ssx_audio_system_crowd_stream_done_callback,
        "SSXAudioSystem_CrowdStreamDoneCallback",
    ),
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
];

// ---------------------------------------------------------------------------
// Callees and fixed addresses.

pub(crate) mod callee {











}

/// Cross-shard direct calls the generator emitted as `call_indirect`.
pub(crate) mod table {



}

/// Cross-shard direct calls the generator emitted as `call_indirect`.
pub(crate) mod addr {


}

/// `GetHashValue32` (0x317670) and the UI object lookups, which the generator
/// emitted as cross-shard `call_indirect`s.
pub(crate) mod table_callee {


}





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











/// A `gp_4`-relative global address.
#[inline(always)]
pub(crate) fn gp_4(c: &Cpu, off: i32) -> u32 {
    r32(c, GP).wrapping_add(off as u32)
}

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





pub(crate) mod tracked {









}







pub(crate) mod pending_speech {

















}

pub(crate) mod speech_callee {















}

pub(crate) mod object_loop {

















}

pub(crate) mod object_loop_callee {



}


// ---------------------------------------------------------------------------
// SSXAudioSystem_UpdateRaceLoopSfx (0x29d290)


















pub(crate) mod airborne_riders {







}

pub(crate) mod loop_sfx {









}

// ------------------------------------------- SSXAudioSystem_UpdateUberSpeech










// ---------------------------------------------------------------------------
// CrowdAudio_Update (0x2a6d18)






// ---------------------------------------------------------------------------
// SSXAudioSystem_CalcSurfaceLoopRemoteGroup0 (0x293b50)



// -------------------------------------------- SSXAudioSystem_PlayWallHitSound











pub(crate) mod rider_air_state {








}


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

/// One "store `value` into word table `queue + table` at the current queue
/// entry" step of the inlined push: `ri = count << shift; rt = table;
/// ri += rt; *(ri + extra) = value` (the original's register pair).
pub(crate) fn boost_empty_store_entry(
    c: &mut Cpu,
    (ri, rt): (usize, usize),
    table: u32,
    shift: u32,
    extra: u32,
    value: u64,
) {
    let monitor = c.g[S0][0] as u32;
    let queue = c.g[S1][0] as u32;
    c.g[ri][0] = Addr(monitor).off(MONITOR_PUSH_COUNT).lw(c);
    c.g[rt][0] = Addr(queue).off(table).lw(c);
    c.g[ri][0] = sx((c.g[ri][0] as u32) << shift);
    c.g[ri][0] = sx((c.g[ri][0] as u32).wrapping_add(c.g[rt][0] as u32));
    Addr(c.g[ri][0] as u32).off(extra).sw(c, value);
}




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

/// `jalr` to the scripting-object method at `slot` of the rider whose
/// object base (`rider + 0x6c0`) is `obj`, vtable `vt`: `a0 = obj + delta`.
pub(crate) fn rs207d_obj_call(
    c: &mut Cpu,
    obj: u64,
    vt: u64,
    slot: u32,
    ret_to: u32,
) -> crate::call::Flow {
    c.g[A0][0] = Addr((vt as u32).wrapping_add(slot)).lh(c);
    c.g[V0][0] = Addr((vt as u32).wrapping_add(slot + 4)).lw(c);
    let f = r32(c, V0);
    c.g[A0][0] = sx((obj as u32).wrapping_add(r32(c, A0)));
    call_ptr(c, f, ret_to)
}

/// `dot(sp[0..4], *v)` in vf4.x (VU0 macro ops, vf6.x = 1.0).
pub(crate) fn rs207d_dot(c: &mut Cpu, v: u32) {
    use ssx3_ee_rt::vu0::{Src, W, Y, Z};
    c.lqc2(3, sp(c));
    c.lqc2(5, v);
    c.vu0().add(0b1000, 6, 0, Src::Bc(0, W));
    c.vu0().mul(0b1111, 4, 3, Src::Vec(5));
    c.vu0().adda(0b1000, 4, Src::Bc(4, Y));
    c.vu0().madda(0b1000, 6, Src::Bc(4, Z));
    c.vu0().madd(0b1000, 4, 6, Src::Bc(4, W));
}

/// Post one speech event: register its context (`SetEventContext(speech,
/// 0, code, rider, Rider_GetCharacter(rider), 0, f20, 0)`, the rider in
/// s1/s0 as `rider_reg`) and, when accepted, call the post hook
/// (`gp+0x173c`) with `SPCH_MakeId(1, 0, code)` and the arguments
/// `hook_args` sets (`before_id` runs before `SPCH_MakeId`). Returns
/// whether the context was accepted.
pub(crate) fn rs207d_post(
    c: &mut Cpu,
    rider_reg: usize,
    code: u64,
    rets: [u32; 4],
    accept_cycles: u64,
    before_id: impl FnOnce(&mut Cpu),
    hook_args: impl FnOnce(&mut Cpu),
) -> Result<bool, crate::call::Unwound> {
    c.g[A0][0] = c.g[rider_reg][0];
    call_ptr(c, 0x0012_3128, rets[0])?; // Rider_GetCharacter
    c.g[A3][0] = c.g[rider_reg][0];
    c.g[T0][0] = c.g[V0][0];
    c.g[A0][0] = c.g[S4][0];
    c.g[A1][0] = 0;
    c.g[A2][0] = code;
    c.mov_s(12, 20);
    c.g[T1][0] = 0;
    c.g[T2][0] = 0;
    RS207D_SET_EVENT_CONTEXT.call(c, rets[1])?;
    let accepted = c.g[V0][0] != 0;
    c.g[A0][0] = 1;
    if !accepted {
        return Ok(false);
    }
    c.cycles += accept_cycles;
    c.g[A1][0] = 0;
    c.g[A2][0] = code;
    before_id(c);
    call_ptr(c, 0x003d_8008, rets[2])?; // SPCH_MakeId(1, 0, code)
    c.g[V1][0] = Addr(r32(c, GP).wrapping_add(rs207d::POST_HOOK_GP)).lw(c);
    c.g[A0][0] = c.g[V0][0];
    hook_args(c);
    let hook = r32(c, V1);
    call_ptr(c, hook, rets[3])?;
    Ok(true)
}

/// `void SSXAudioSystem_RiderSay207D(SSXAudioSystem* sys, Rider* a, Rider*
/// b)` (0x2a0560): the "passed you" speech when rider `a` overtakes `b`.
/// Only with speech on (mode 2), outside replays, both riders' character
/// info clear, at least 10 s (600 frames at 60 Hz, `tick`-scaled) since
/// the race-start stamp (`sys+0x582c`), both still behind the start line
/// (progress < 0), one of them the followed rider unless both are
/// human/local, the speech system ready, both heard by the same
/// listener view, and their gap along `b`'s heading between the near and
/// far limits. Then, by rivalry (2: rival lines 0x2081/0x207f; 0/1: pass
/// lines 0x2080/0x207d), posts a line for each rider with its speech mask
/// and the gap class (1, or 2 beyond the "far" limit).
pub fn ssx_audio_system_rider_say_207d(c: &mut Cpu) {
    let frame = Frame { size: 0xc0 };
    guest(c, |c| {
        c.cycles += 17;
        Frame::open(c, 0xc0);
        frame.save(c, S3, 0x70);
        frame.save(c, S0, 0xa0);
        c.g[S3][0] = c.g[A0][0];
        frame.save(c, S1, 0x90);
        c.g[S0][0] = c.g[A2][0];
        frame.save(c, S2, 0x80);
        c.g[S1][0] = c.g[A1][0];
        frame.save(c, S4, 0x60);
        frame.save(c, S5, 0x50);
        frame.save(c, S6, 0x40);
        frame.save(c, S7, 0x30);
        frame.save_ra(c, 0x20);
        frame.save_fpr(c, 20, 0xb0);
        RS207D_IS_SPEECH_VOLUME_ON.call(c, 0x002a_059c)?;
        // false: the plain exit; true: the exit through 0x2a09fc (+1 cycle).
        let late_exit = rs207d_body(c)?;
        if late_exit {
            c.cycles += 1;
        }
        frame.restore(c, S0, 0xa0);
        c.cycles += 11;
        frame.restore(c, S1, 0x90);
        frame.restore(c, S2, 0x80);
        frame.restore(c, S3, 0x70);
        frame.restore(c, S4, 0x60);
        frame.restore(c, S5, 0x50);
        frame.restore(c, S6, 0x40);
        frame.restore(c, S7, 0x30);
        frame.restore_ra(c, 0x20);
        frame.restore_fpr(c, 20, 0xb0);
        frame.close(c);
        Ok(())
    })
}

/// The body of [`ssx_audio_system_rider_say_207d`] after the volume check:
/// `Ok(true)` when it leaves through the 0x2a09fc exit block.
pub(crate) fn rs207d_body(c: &mut Cpu) -> Result<bool, crate::call::Unwound> {
    use rs207d::*;
    let gp = r32(c, GP);
    let volume_off = c.g[V0][0] == 0;
    c.g[V1][0] = Addr(gp.wrapping_sub(SPEECH_SETTINGS_GP)).lw(c);
    if volume_off {
        return Ok(true);
    }
    c.cycles += 4;
    c.g[V0][0] = Addr(r32(c, V1).wrapping_add(SPEECH_MODE)).lw(c) ^ 2;
    if c.g[V0][0] != 0 {
        return Ok(false);
    }
    c.cycles += 4;
    c.g[A0][0] = c.g[S3][0];
    call_ptr(c, 0x0028_8ae0, 0x002a_05bc)?; // SSXAudioSystem_IsReplayPlaying
    if c.g[V0][0] != 0 {
        return Ok(false);
    }
    c.cycles += 4;
    c.g[A0][0] = c.g[S1][0];
    call_ptr(c, 0x0012_3168, 0x002a_05cc)?; // Rider_GetPlayerCharacterInfo
    if c.g[V0][0] != 0 {
        return Ok(false);
    }
    c.cycles += 4;
    c.g[A0][0] = c.g[S0][0];
    call_ptr(c, 0x0012_3168, 0x002a_05dc)?;
    if c.g[V0][0] != 0 {
        return Ok(false);
    }
    c.cycles += 9;
    call_ptr(c, 0x0028_b1c8, 0x002a_05ec)?; // SSXAudioSystem_GetGameModule
    c.g[V1][0] = Addr(r32(c, V0).wrapping_add(0xc)).lw(c);
    c.g[A0][0] = Addr(r32(c, S3).wrapping_add(LAST_PASS)).lw(c);
    c.g[V0][0] = Addr(r32(c, V1).wrapping_add(RACE_TIME)).lw(c);
    c.g[V0][0] = sx(r32(c, V0).wrapping_sub(r32(c, A0)));
    // The game module's frame counter counts ticks; `+0x582c` is its value
    // when the race started (EnterGameInit / race start): no pass lines in
    // the first 600 60 Hz frames (10 s), the same wall time at any rate.
    let wait = crate::tick::ticks_from_frames60(c, 600) as i64;
    c.g[V0][0] = ((c.g[V0][0] as i64) < wait) as u64;
    if c.g[V0][0] != 0 {
        return Ok(false);
    }
    // Both riders still behind the line (0 <= progress: no speech).
    for (rider_reg, extra) in [(S1, 6u64), (S0, 5)] {
        c.cycles += extra;
        c.lwc1(0, r32(c, rider_reg).wrapping_add(PROGRESS));
        if extra == 6 {
            c.mtc1(0, 1);
        }
        c.c_le_s(1, 0);
        c.g[V0][0] = 1;
        if !c.fcc() {
            c.cycles += 1;
            c.g[V0][0] = 0;
        }
        c.cycles += 2;
        if c.g[V0][0] != 0 {
            return Ok(false);
        }
    }
    // a: "AI or not local" (s4); its object base in s6.
    c.cycles += 10;
    c.g[V1][0] = Addr(r32(c, S1).wrapping_add(OBJ)).lw(c);
    c.g[A1][0] = sx(r32(c, S1).wrapping_add(OBJ));
    c.g[S6][0] = c.g[A1][0];
    c.g[S4][0] = 0;
    let (obj, vt) = (c.g[A1][0], c.g[V1][0]);
    rs207d_obj_call(c, obj, vt, VT_IS_AI, 0x002a_066c)?;
    let mut set = c.g[V0][0] != 0;
    if !set {
        c.cycles += 3;
        c.g[V0][0] = Addr(r32(c, S1).wrapping_add(LOCAL)).lw(c);
        if c.g[V0][0] == 0 {
            c.cycles += 1;
            set = true;
        }
    }
    if set {
        c.g[S4][0] = 1;
        c.cycles += 1;
    }
    c.g[V1][0] = Addr(r32(c, S0).wrapping_add(OBJ)).lw(c);
    // b: the same (s2); its object base in s5.
    c.cycles += 9;
    c.g[A1][0] = sx(r32(c, S0).wrapping_add(OBJ));
    c.g[S5][0] = c.g[A1][0];
    c.g[S2][0] = 0;
    let (obj, vt) = (c.g[A1][0], c.g[V1][0]);
    rs207d_obj_call(c, obj, vt, VT_IS_AI, 0x002a_06a4)?;
    let mut set = c.g[V0][0] != 0;
    if !set {
        c.cycles += 3;
        c.g[V0][0] = Addr(r32(c, S0).wrapping_add(LOCAL)).lw(c);
        if c.g[V0][0] == 0 {
            c.cycles += 1;
            set = true;
        }
    }
    if set {
        c.g[S2][0] = 1;
        c.cycles += 1;
    }
    c.g[A0][0] = c.g[S3][0];
    // The followed rider must be a or b unless both are AI / not local.
    c.cycles += 4;
    c.g[A1][0] = u64::MAX;
    call_ptr(c, 0x0028_5d98, 0x002a_06c8)?; // SSXAudioSystem_FindRider(sys, -1)
    let a_flag = c.g[S4][0] != 0;
    c.g[S4][0] = sx(r32(c, S3).wrapping_add(SPEECH));
    let mut tail = true;
    if a_flag {
        c.cycles += 2;
        if c.g[S2][0] != 0 {
            c.cycles += 2;
            if c.g[S1][0] == c.g[V0][0] {
                tail = false;
            } else {
                c.cycles += 2;
                if c.g[S0][0] != c.g[V0][0] {
                    return Ok(false);
                }
                c.cycles += 1;
                c.g[S4][0] = sx(r32(c, S3).wrapping_add(SPEECH));
            }
        }
    }
    if tail {
        c.cycles += 1;
    }
    c.g[A1][0] = 0;
    c.cycles += 4;
    c.g[A0][0] = c.g[S4][0];
    RS207D_IS_INSTANCE_READY.call(c, 0x002a_06f8)?;
    if c.g[V0][0] == 0 {
        return Ok(false);
    }
    // Both riders must be heard by the same listener view.
    c.cycles += 12;
    c.g[V1][0] = Addr(r32(c, S1).wrapping_add(OBJ)).lw(c);
    let (obj, vt) = (c.g[S6][0], c.g[V1][0]);
    rs207d_obj_call(c, obj, vt, VT_POS, 0x002a_0714)?;
    c.lwc1(12, gp.wrapping_add(RADIUS_GP));
    c.g[A1][0] = c.g[V0][0];
    c.g[A0][0] = c.g[S3][0];
    call_ptr(c, 0x0028_8b40, 0x002a_0724)?; // SSXAudioSystem_FindViewInRange
    c.g[S2][0] = c.g[V0][0];
    if (c.g[S2][0] as i64) < 0 {
        return Ok(false);
    }
    c.cycles += 11;
    c.g[V1][0] = Addr(r32(c, S0).wrapping_add(OBJ)).lw(c);
    let (obj, vt) = (c.g[S5][0], c.g[V1][0]);
    rs207d_obj_call(c, obj, vt, VT_POS, 0x002a_0744)?;
    c.lwc1(12, gp.wrapping_add(RADIUS_GP));
    c.g[A1][0] = c.g[V0][0];
    c.g[A0][0] = c.g[S3][0];
    call_ptr(c, 0x0028_8b40, 0x002a_0754)?;
    if c.g[S2][0] != c.g[V0][0] {
        return Ok(false);
    }
    // The gap along b's heading: dot((cos, sin, 0, 0), dirA - dirB).
    c.cycles += 44;
    c.lwc1(12, r32(c, S0).wrapping_add(HEADING));
    c.g[A0][0] = sx(sp(c).wrapping_add(0x10));
    c.g[A1][0] = sx(sp(c).wrapping_add(0x14));
    call_ptr(c, 0x0031_be50, 0x002a_076c)?; // Math_SinCos(heading, &sin, &cos)
    let s = sp(c);
    c.lwc1(0, s.wrapping_add(0x14));
    c.lwc1(1, s.wrapping_add(0x10));
    c.swc1(0, s);
    c.swc1(1, s.wrapping_add(0x4));
    c.sw(s.wrapping_add(0x8), 0);
    c.sw(s.wrapping_add(0xc), 0);
    c.g[V1][0] = Addr(r32(c, S1).wrapping_add(OBJ)).lw(c);
    let (obj, vt) = (c.g[S6][0], c.g[V1][0]);
    rs207d_obj_call(c, obj, vt, VT_DIR, 0x002a_0798)?;
    c.g[V1][0] = Addr(r32(c, S0).wrapping_add(OBJ)).lw(c);
    let v = r32(c, V0);
    rs207d_dot(c, v);
    c.qmfc2(A0, 4);
    c.mtc1(A0, 20);
    let (obj, vt) = (c.g[S5][0], c.g[V1][0]);
    rs207d_obj_call(c, obj, vt, VT_DIR, 0x002a_07d0)?;
    let v = r32(c, V0);
    rs207d_dot(c, v);
    c.qmfc2(V1, 4);
    c.mtc1(V1, 0);
    c.lwc1(1, gp.wrapping_sub(MIN_GAP_GP));
    c.sub_s(20, 20, 0);
    c.c_lt_s(1, 20);
    if !c.fcc() {
        return Ok(false);
    }
    c.cycles += 5;
    c.lwc1(0, gp.wrapping_sub(MAX_GAP_GP));
    c.c_lt_s(20, 0);
    let too_far = !c.fcc();
    c.g[A0][0] = c.g[S1][0];
    if too_far {
        return Ok(true);
    }
    // Speech masks (s6: a, s7: b), b's voice mask (s2), gap class (s5).
    c.cycles += 14;
    c.g[S5][0] = 1;
    RS207D_GET_RIDER_SPEECH_MASK.call(c, 0x002a_0828)?;
    c.g[A0][0] = c.g[S3][0];
    c.g[A1][0] = c.g[S0][0];
    c.g[S6][0] = c.g[V0][0];
    RS207D_GET_RIDER_VOICE_MASK.call(c, 0x002a_0838)?;
    c.g[S2][0] = c.g[V0][0];
    c.g[A0][0] = c.g[S0][0];
    RS207D_GET_RIDER_SPEECH_MASK.call(c, 0x002a_0844)?;
    c.lwc1(0, gp.wrapping_sub(FAR_GAP_GP));
    c.c_le_s(0, 20);
    let near = !c.fcc();
    c.g[S7][0] = c.g[V0][0];
    if !near {
        c.cycles += 1;
        c.g[S5][0] = 2;
    }
    // Rivalry: 2 the rival lines, 0/1 the pass lines.
    c.cycles += 8;
    c.g[A0][0] = c.g[S3][0];
    c.g[A1][0] = c.g[S1][0];
    c.g[A2][0] = c.g[S0][0];
    RS207D_GET_RIDER_RIVALRY.call(c, 0x002a_086c)?;
    c.g[V1][0] = c.g[V0][0];
    c.g[V0][0] = 2;
    let rival = c.g[V1][0] == c.g[V0][0];
    c.g[V0][0] = (c.g[V1][0] < 2) as u64;
    if rival {
        // a: "rival passed" (0x2081), b: "passed by rival" (0x207f).
        c.cycles += 14;
        c.mtc1(0, 20);
        let rets = [0x002a_0888, 0x002a_08ac, 0x002a_08c0, 0x002a_08d8];
        rs207d_post(
            c,
            S1,
            0x2081,
            rets,
            9,
            |_| {},
            |c| {
                c.g[A2][0] = c.g[S6][0];
                c.g[A1][0] = 2;
                c.g[A3][0] = c.g[S5][0];
            },
        )?;
        c.cycles += 13;
        let rets = [0x002a_08e0, 0x002a_0904, 0x002a_0918, 0x002a_0930];
        let posted = rs207d_post(
            c,
            S0,
            0x207f,
            rets,
            11,
            |_| {},
            |c| {
                c.g[A2][0] = c.g[S7][0];
                c.g[A3][0] = c.g[S5][0];
                c.g[A1][0] = 2;
            },
        )?;
        return Ok(!posted);
    }
    c.cycles += 2;
    if c.g[V0][0] == 0 {
        return Ok(false);
    }
    // a: "passed" (0x2080, with b's voice mask | 0x1000), b: "got
    // passed" (0x207d).
    c.cycles += 14;
    c.mtc1(0, 20);
    let rets = [0x002a_094c, 0x002a_0970, 0x002a_0988, 0x002a_09a4];
    let before = |c: &mut Cpu| c.g[S2][0] |= 0x1000;
    rs207d_post(c, S1, 0x2080, rets, 11, before, |c| {
        c.g[A2][0] = c.g[S6][0];
        c.g[T0][0] = c.g[S2][0];
        c.g[A1][0] = 3;
        c.g[A3][0] = c.g[S5][0];
    })?;
    c.cycles += 13;
    let rets = [0x002a_09ac, 0x002a_09d0, 0x002a_09e4, 0x002a_09fc];
    rs207d_post(
        c,
        S0,
        0x207d,
        rets,
        9,
        |_| {},
        |c| {
            c.g[A2][0] = c.g[S7][0];
            c.g[A3][0] = c.g[S5][0];
            c.g[A1][0] = 2;
        },
    )?;
    Ok(true)
}

// ---------------------------------------------------------------------------
// 0x002a77a8 CrowdAudio_PitchBendCallback



// ---------------------------------------------------------------------------
// CrowdAudio_InstanceSetSourceParam (0x2a5cd8).





// ---------------------------------------------------------------------------
// SSXAudioSystem_StartBoardEdgeLoop (0x292508)























pub(crate) mod closer_view {




}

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


pub(crate) mod landing_rider {








}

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





pub(crate) fn s0_addr(c: &Cpu) -> u32 {
    c.g[S0][0] as u32
}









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




/// `int SSXAudioSystem_LoadTriggerBank(SSXAudioSystem* sys, const char* name, int* rec)` (0x29b818).
///
/// Makes sure the sound bank `name` is the one in the trigger-bank slot of
/// `sys` (`+0x5838`). Sets `*rec = 3` (bank record index); when the name
/// differs from the current one and the old bank's status is 0 or 1, unloads
/// it (`SndBankMan_UnloadBank`). Then, by the status word of record `*rec`
/// (0x60 bytes each) in the bank table: 1 returns 1 (already loaded); 0 copies
/// the name, formats the bank path with `sprintf` and starts
/// `SndBankMan_LoadBankAsync` (the function then returns -1 like every other
/// outcome).
pub fn ssx_audio_system_load_trigger_bank(c: &mut Cpu) {
    guest(c, |c| {
        'b_29b948: {
            'b_29b944: {
                'b_29b8b0: {
                    'b_29b8a8: {
                        c.cycles += 15;
                        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x110));
                        c.g[V0][0] = 0x3;
                        c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x100));
                        c.sq(17, (c.g[SP][0] as u32).wrapping_add(0xf0));
                        c.g[S0][0] = c.g[A0][0];
                        c.sq(18, (c.g[SP][0] as u32).wrapping_add(0xe0));
                        c.g[S1][0] = c.g[A2][0];
                        c.g[S2][0] = c.g[A1][0];
                        c.sd((c.g[SP][0] as u32).wrapping_add(0xd0), c.g[RA][0]);
                        c.sw(c.g[S1][0] as u32, c.g[V0][0]);
                        c.g[A0][0] = c.g[S2][0];
                        c.g[A1][0] = sx((c.g[S0][0] as u32).wrapping_add(0x5838));
                        call_ptr(c, 0x004165a8, 0x0029b84c)?;
                        let t = c.g[V0][0] == 0u64;
                        c.g[A1][0] = 0x60;
                        if t {
                            break 'b_29b8a8;
                        } else {
                            c.cycles += 9;
                            c.g[A2][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x118));
                            c.g[V0][0] = c.lw(c.g[S1][0] as u32);
                            c.g[A0][0] = c.lw(c.g[A2][0] as u32);
                            c.mult(0, 2, 2, 5);
                            c.g[V1][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0xacc));
                            c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[V1][0] as u32));
                            c.g[V1][0] = c.lw(c.g[V0][0] as u32);
                            let t = (c.g[V1][0] as i64) < 0;
                            c.g[V0][0] = ((c.g[V1][0] as i64) < 2i64) as u64;
                            if t {
                                break 'b_29b8a8;
                            } else {
                                'b_29b894: {
                                    c.cycles += 2;
                                    let t = c.g[V0][0] != 0u64;
                                    c.g[V0][0] = 0x4a0000;
                                    if t {
                                        break 'b_29b894;
                                    } else {
                                        c.cycles += 3;
                                        c.g[V0][0] = 0x2;
                                        let t = c.g[V1][0] == c.g[V0][0];
                                        c.g[V0][0] = 0xffffffffffffffff;
                                        if t {
                                            break 'b_29b944;
                                        } else {
                                            c.cycles += 2;
                                            let t = true;
                                            c.g[V1][0] =
                                                c.lw((c.g[S0][0] as u32).wrapping_add(0x118));
                                            if t {
                                                break 'b_29b8b0;
                                            } else {
                                                break 'b_29b894;
                                            }
                                        }
                                    }
                                }
                                c.cycles += 5;
                                c.g[V1][0] = c.lbu((c.g[V0][0] as u32).wrapping_add(0x35a8));
                                c.sb((c.g[S0][0] as u32).wrapping_add(0x5838), c.g[V1][0]);
                                c.g[A0][0] = c.lw(c.g[A2][0] as u32);
                                c.g[A1][0] = c.lw(c.g[S1][0] as u32);
                                call_ptr(c, 0x0028bce8, 0x0029b8a8)?;
                                break 'b_29b8a8;
                            }
                        }
                    }
                    c.cycles += 2;
                    c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x118));
                    c.g[A1][0] = 0x60;
                    break 'b_29b8b0;
                }
                'b_29b940: {
                    'b_29b8f4: {
                        'b_29b8ec: {
                            c.cycles += 9;
                            c.g[V0][0] = c.lw(c.g[S1][0] as u32);
                            c.g[A2][0] = 0x1;
                            c.g[A0][0] = c.lw(c.g[V1][0] as u32);
                            c.mult(0, 2, 2, 5);
                            c.g[V1][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0xacc));
                            c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[V1][0] as u32));
                            c.g[V1][0] = c.lw(c.g[V0][0] as u32);
                            let t = c.g[V1][0] == c.g[A2][0];
                            c.g[V0][0] = ((c.g[V1][0] as i64) < 2i64) as u64;
                            if t {
                                break 'b_29b8ec;
                            } else {
                                c.cycles += 2;
                                let t = c.g[V0][0] == 0u64;
                                c.g[V0][0] = 0x2;
                                if t {
                                    break 'b_29b940;
                                } else {
                                    c.cycles += 2;
                                    let t = c.g[V1][0] == 0u64;
                                    c.g[V0][0] = 0xffffffffffffffff;
                                    if t {
                                        break 'b_29b8f4;
                                    } else {
                                        c.cycles += 2;
                                        let t = true;
                                        c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x100));
                                        if t {
                                            break 'b_29b948;
                                        } else {
                                            break 'b_29b8ec;
                                        }
                                    }
                                }
                            }
                        }
                        c.cycles += 2;
                        let t = true;
                        c.g[V0][0] = 0x1;
                        if t {
                            break 'b_29b944;
                        } else {
                            break 'b_29b8f4;
                        }
                    }
                    c.cycles += 19;
                    c.g[A1][0] = c.g[S2][0];
                    c.g[A0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x5838));
                    call_ptr(c, 0x004166f4, 0x0029b900)?;
                    c.g[A1][0] = 0x480000;
                    c.g[A2][0] = 0x4a0000;
                    c.g[T1][0] = 0x4a0000;
                    c.g[A0][0] = c.g[SP][0];
                    c.g[T0][0] = c.g[S2][0];
                    c.g[T1][0] = sx((c.g[T1][0] as u32).wrapping_add(0x36c8));
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x2dc8));
                    c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_add(0x3590));
                    c.g[A3][0] = sx((c.g[S0][0] as u32).wrapping_add(0x587c));
                    call_ptr(c, 0x00417828, 0x0029b928)?;
                    c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x118));
                    c.g[A2][0] = c.g[SP][0];
                    c.g[A1][0] = c.lw(c.g[S1][0] as u32);
                    c.g[A3][0] = 0x100;
                    c.g[A0][0] = c.lw(c.g[V1][0] as u32);
                    call_ptr(c, 0x0028bd10, 0x0029b940)?;
                    break 'b_29b940;
                }
                c.cycles += 1;
                c.g[V0][0] = 0xffffffffffffffff;
                break 'b_29b944;
            }
            c.cycles += 1;
            c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x100));
            break 'b_29b948;
        }
        c.cycles += 5;
        c.lq(17, (c.g[SP][0] as u32).wrapping_add(0xf0));
        c.lq(18, (c.g[SP][0] as u32).wrapping_add(0xe0));
        c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0xd0));
        let t = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x110));
        c.pc = t;
        return Ok(());
    })
}




// ---------------------------------------------------------------------------
// SSXAudioSystem_PlayMultiplierSfx (0x29ced8)












/// `void SSXAudioSystem_LoadGruntBank(SSXAudioSystem* this)` (0x29f3f8,
/// frame 0x90): finds the rider's grunt voice (`SSXAudioSystem_GetGruntVoice`
/// on `AI.Riders[0]`'s speech id), picks the bank file name of the 10 grunt
/// voices through a jump table (0x482f60; default `GRNT_none.bnk`), formats it
/// as `%s%s` with the audio data path and loads it into slot 0xe of the music
/// stream system's bank manager (`SndBankMan_LoadBank`), then does the same for
/// the shared `GRNT_AI.bnk` into slot 0xf. The resume entries inside the jump
/// table fall back to the generated `__entries` twin.
pub fn ssx_audio_system_load_grunt_bank(c: &mut Cpu) {
    if c.pc != 0x0029_f3f8 {
        return ssx_audio_system_load_grunt_bank_resume(c);
    }
    guest(c, |c| {
        'b_29f57c: {
            'b_29f550: {
                c.cycles += 15;
                c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x90));
                c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x60));
                c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x80));
                c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x70));
                c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x50));
                c.sd((c.g[SP][0] as u32).wrapping_add(0x40), c.g[RA][0]);
                c.g[RA][0] = sx(0x0029f418);
                c.g[S2][0] = c.g[A0][0];
                call_ptr(c, 0x0028b1d8, 0x0029f418)?;
                c.g[A1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x28));
                c.g[RA][0] = sx(0x0029f424);
                c.g[A0][0] = c.g[S2][0];
                call_ptr(c, 0x0029f378, 0x0029f424)?;
                c.g[V1][0] = c.g[V0][0];
                c.g[V0][0] = (c.g[V1][0] < 0xau64) as u64;
                let t = c.g[V0][0] == 0u64;
                c.g[V0][0] = 0x480000;
                if t {
                    break 'b_29f550;
                } else {
                    'b_29f538: {
                        'b_29f524: {
                            'b_29f50c: {
                                'b_29f4f4: {
                                    'b_29f4dc: {
                                        'b_29f4c4: {
                                            'b_29f4ac: {
                                                'b_29f494: {
                                                    'b_29f47c: {
                                                        'b_29f464: {
                                                            c.cycles += 6;
                                                            c.g[V1][0] =
                                                                sx((c.g[V1][0] as u32) << 2);
                                                            c.g[V0][0] = sx((c.g[V0][0] as u32)
                                                                .wrapping_add(0x2f60));
                                                            c.g[V1][0] = sx((c.g[V1][0] as u32)
                                                                .wrapping_add(c.g[V0][0] as u32));
                                                            c.g[A0][0] = c.lw(c.g[V1][0] as u32);
                                                            let t = c.g[A0][0] as u32;
                                                            match t {
                                                                0x0029f44c => {
                                                                    c.cycles += 6;
                                                                    c.g[V0][0] = 0x4a0000;
                                                                    c.g[S0][0] = 0x480000;
                                                                    c.g[A3][0] = 0x480000;
                                                                    c.g[A0][0] = c.g[SP][0];
                                                                    let t = true;
                                                                    c.g[A3][0] = sx((c.g[A3][0]
                                                                        as u32)
                                                                        .wrapping_add(0x2e98));
                                                                    if t {
                                                                        break 'b_29f538;
                                                                    } else {
                                                                        break 'b_29f464;
                                                                    }
                                                                }
                                                                0x0029f464 => {
                                                                    break 'b_29f464;
                                                                }
                                                                0x0029f47c => {
                                                                    break 'b_29f47c;
                                                                }
                                                                0x0029f494 => {
                                                                    break 'b_29f494;
                                                                }
                                                                0x0029f4ac => {
                                                                    break 'b_29f4ac;
                                                                }
                                                                0x0029f4c4 => {
                                                                    break 'b_29f4c4;
                                                                }
                                                                0x0029f4dc => {
                                                                    break 'b_29f4dc;
                                                                }
                                                                0x0029f4f4 => {
                                                                    break 'b_29f4f4;
                                                                }
                                                                0x0029f50c => {
                                                                    break 'b_29f50c;
                                                                }
                                                                0x0029f524 => {
                                                                    break 'b_29f524;
                                                                }
                                                                _ => {
                                                                    c.jump_out(
                                                                        t, 0x0029f3f8, 0x0029f5dc,
                                                                    );
                                                                    return Ok(());
                                                                }
                                                            }
                                                        }
                                                        c.cycles += 6;
                                                        c.g[V0][0] = 0x4a0000;
                                                        c.g[S0][0] = 0x480000;
                                                        c.g[A3][0] = 0x480000;
                                                        c.g[A0][0] = c.g[SP][0];
                                                        let t = true;
                                                        c.g[A3][0] = sx((c.g[A3][0] as u32)
                                                            .wrapping_add(0x2ea8));
                                                        if t {
                                                            break 'b_29f538;
                                                        } else {
                                                            break 'b_29f47c;
                                                        }
                                                    }
                                                    c.cycles += 6;
                                                    c.g[V0][0] = 0x4a0000;
                                                    c.g[S0][0] = 0x480000;
                                                    c.g[A3][0] = 0x480000;
                                                    c.g[A0][0] = c.g[SP][0];
                                                    let t = true;
                                                    c.g[A3][0] =
                                                        sx((c.g[A3][0] as u32)
                                                            .wrapping_add(0x2eb8));
                                                    if t {
                                                        break 'b_29f538;
                                                    } else {
                                                        break 'b_29f494;
                                                    }
                                                }
                                                c.cycles += 6;
                                                c.g[V0][0] = 0x4a0000;
                                                c.g[S0][0] = 0x480000;
                                                c.g[A3][0] = 0x480000;
                                                c.g[A0][0] = c.g[SP][0];
                                                let t = true;
                                                c.g[A3][0] =
                                                    sx((c.g[A3][0] as u32).wrapping_add(0x2ec8));
                                                if t {
                                                    break 'b_29f538;
                                                } else {
                                                    break 'b_29f4ac;
                                                }
                                            }
                                            c.cycles += 6;
                                            c.g[V0][0] = 0x4a0000;
                                            c.g[S0][0] = 0x480000;
                                            c.g[A3][0] = 0x480000;
                                            c.g[A0][0] = c.g[SP][0];
                                            let t = true;
                                            c.g[A3][0] =
                                                sx((c.g[A3][0] as u32).wrapping_add(0x2ed8));
                                            if t {
                                                break 'b_29f538;
                                            } else {
                                                break 'b_29f4c4;
                                            }
                                        }
                                        c.cycles += 6;
                                        c.g[V0][0] = 0x4a0000;
                                        c.g[S0][0] = 0x480000;
                                        c.g[A3][0] = 0x480000;
                                        c.g[A0][0] = c.g[SP][0];
                                        let t = true;
                                        c.g[A3][0] = sx((c.g[A3][0] as u32).wrapping_add(0x2ee8));
                                        if t {
                                            break 'b_29f538;
                                        } else {
                                            break 'b_29f4dc;
                                        }
                                    }
                                    c.cycles += 6;
                                    c.g[V0][0] = 0x4a0000;
                                    c.g[S0][0] = 0x480000;
                                    c.g[A3][0] = 0x480000;
                                    c.g[A0][0] = c.g[SP][0];
                                    let t = true;
                                    c.g[A3][0] = sx((c.g[A3][0] as u32).wrapping_add(0x2ef8));
                                    if t {
                                        break 'b_29f538;
                                    } else {
                                        break 'b_29f4f4;
                                    }
                                }
                                c.cycles += 6;
                                c.g[V0][0] = 0x4a0000;
                                c.g[S0][0] = 0x480000;
                                c.g[A3][0] = 0x480000;
                                c.g[A0][0] = c.g[SP][0];
                                let t = true;
                                c.g[A3][0] = sx((c.g[A3][0] as u32).wrapping_add(0x2f08));
                                if t {
                                    break 'b_29f538;
                                } else {
                                    break 'b_29f50c;
                                }
                            }
                            c.cycles += 6;
                            c.g[V0][0] = 0x4a0000;
                            c.g[S0][0] = 0x480000;
                            c.g[A3][0] = 0x480000;
                            c.g[A0][0] = c.g[SP][0];
                            let t = true;
                            c.g[A3][0] = sx((c.g[A3][0] as u32).wrapping_add(0x2f18));
                            if t {
                                break 'b_29f538;
                            } else {
                                break 'b_29f524;
                            }
                        }
                        c.cycles += 5;
                        c.g[V0][0] = 0x4a0000;
                        c.g[S0][0] = 0x480000;
                        c.g[A3][0] = 0x480000;
                        c.g[A0][0] = c.g[SP][0];
                        c.g[A3][0] = sx((c.g[A3][0] as u32).wrapping_add(0x2f28));
                        break 'b_29f538;
                    }
                    c.cycles += 6;
                    c.g[A1][0] = sx((c.g[V0][0] as u32).wrapping_add(0x36e0));
                    c.g[A2][0] = sx((c.g[S0][0] as u32).wrapping_add(0x2e88));
                    c.g[RA][0] = sx(0x0029f548);
                    c.g[S3][0] = c.g[V0][0];
                    call_ptr(c, 0x00417828, 0x0029f548)?;
                    let t = true;
                    c.g[V0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x118));
                    if t {
                        break 'b_29f57c;
                    } else {
                        break 'b_29f550;
                    }
                }
            }
            c.cycles += 11;
            c.g[S0][0] = 0x4a0000;
            c.g[S1][0] = 0x480000;
            c.g[A3][0] = 0x480000;
            c.g[A1][0] = sx((c.g[S0][0] as u32).wrapping_add(0x36e0));
            c.g[A0][0] = c.g[SP][0];
            c.g[A3][0] = sx((c.g[A3][0] as u32).wrapping_add(0x2f38));
            c.g[A2][0] = sx((c.g[S1][0] as u32).wrapping_add(0x2e88));
            c.g[RA][0] = sx(0x0029f574);
            c.g[S3][0] = c.g[S0][0];
            call_ptr(c, 0x00417828, 0x0029f574)?;
            c.g[S0][0] = c.g[S1][0];
            c.g[V0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x118));
            break 'b_29f57c;
        }
        c.cycles += 24;
        c.g[A2][0] = c.g[SP][0];
        c.g[A3][0] = 0u64;
        c.g[A1][0] = 0xe;
        c.g[RA][0] = sx(0x0029f590);
        c.g[A0][0] = c.lw(c.g[V0][0] as u32);
        call_ptr(c, 0x0028bc58, 0x0029f590)?;
        c.g[A3][0] = 0x480000;
        c.g[A1][0] = sx((c.g[S3][0] as u32).wrapping_add(0x36e0));
        c.g[A2][0] = sx((c.g[S0][0] as u32).wrapping_add(0x2e88));
        c.g[A0][0] = c.g[SP][0];
        c.g[RA][0] = sx(0x0029f5a8);
        c.g[A3][0] = sx((c.g[A3][0] as u32).wrapping_add(0x2f48));
        call_ptr(c, 0x00417828, 0x0029f5a8)?;
        c.g[V1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x118));
        c.g[A1][0] = 0xf;
        c.g[A2][0] = c.g[SP][0];
        c.g[A3][0] = 0u64;
        c.g[RA][0] = sx(0x0029f5c0);
        c.g[A0][0] = c.lw(c.g[V1][0] as u32);
        call_ptr(c, 0x0028bc58, 0x0029f5c0)?;
        c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x80));
        c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x70));
        c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x60));
        c.lq(19, (c.g[SP][0] as u32).wrapping_add(0x50));
        c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x40));
        let t = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x90));
        c.pc = t;
        return Ok(());
    });
}

/// Native resume of `ssx_audio_system_load_grunt_bank` (converted from the `entries` body): any entry
/// other than 0x0029f3f8, after an unwound callee or event.
#[allow(
    unreachable_code,
    unused_assignments,
    unused_labels,
    unused_mut,
    unused_variables
)]
fn ssx_audio_system_load_grunt_bank_resume(c: &mut Cpu) {
    guest(c, |c| {
        let mut pc: u32 = c.pc;
        loop {
            match pc {
                0x0029f3f8 => {
                    c.cycles += 15;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x90));
                    c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x60));
                    c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x80));
                    c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x70));
                    c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x50));
                    c.sd((c.g[SP][0] as u32).wrapping_add(0x40), c.g[RA][0]);
                    c.g[RA][0] = sx(0x0029f418);
                    c.g[S2][0] = c.g[A0][0];
                    call_ptr(c, 0x0028b1d8, 0x0029f418)?;
                    c.g[A1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x28));
                    c.g[RA][0] = sx(0x0029f424);
                    c.g[A0][0] = c.g[S2][0];
                    Callee {
                        addr: 0x0029f378,
                        f: ee::s08::SSXAudioSystem_GetGruntVoice,
                    }
                    .call(c, 0x0029f424)?;
                    c.g[V1][0] = c.g[V0][0];
                    c.g[V0][0] = (c.g[V1][0] < 0xau64) as u64;
                    let t = c.g[V0][0] == 0u64;
                    c.g[V0][0] = 0x480000;
                    if t {
                        pc = 0x0029f550;
                        continue;
                    }
                    pc = 0x0029f434;
                    continue;
                }
                0x0029f434 => {
                    c.cycles += 6;
                    c.g[V1][0] = sx((c.g[V1][0] as u32) << 2);
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x2f60));
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    c.g[A0][0] = c.lw(c.g[V1][0] as u32);
                    let t = c.g[A0][0] as u32;

                    pc = t;
                    continue;
                }
                0x0029f44c => {
                    c.cycles += 6;
                    c.g[V0][0] = 0x4a0000;
                    c.g[S0][0] = 0x480000;
                    c.g[A3][0] = 0x480000;
                    c.g[A0][0] = c.g[SP][0];
                    let t = true;
                    c.g[A3][0] = sx((c.g[A3][0] as u32).wrapping_add(0x2e98));
                    if t {
                        pc = 0x0029f538;
                        continue;
                    }
                    pc = 0x0029f464;
                    continue;
                }
                0x0029f464 => {
                    c.cycles += 6;
                    c.g[V0][0] = 0x4a0000;
                    c.g[S0][0] = 0x480000;
                    c.g[A3][0] = 0x480000;
                    c.g[A0][0] = c.g[SP][0];
                    let t = true;
                    c.g[A3][0] = sx((c.g[A3][0] as u32).wrapping_add(0x2ea8));
                    if t {
                        pc = 0x0029f538;
                        continue;
                    }
                    pc = 0x0029f47c;
                    continue;
                }
                0x0029f47c => {
                    c.cycles += 6;
                    c.g[V0][0] = 0x4a0000;
                    c.g[S0][0] = 0x480000;
                    c.g[A3][0] = 0x480000;
                    c.g[A0][0] = c.g[SP][0];
                    let t = true;
                    c.g[A3][0] = sx((c.g[A3][0] as u32).wrapping_add(0x2eb8));
                    if t {
                        pc = 0x0029f538;
                        continue;
                    }
                    pc = 0x0029f494;
                    continue;
                }
                0x0029f494 => {
                    c.cycles += 6;
                    c.g[V0][0] = 0x4a0000;
                    c.g[S0][0] = 0x480000;
                    c.g[A3][0] = 0x480000;
                    c.g[A0][0] = c.g[SP][0];
                    let t = true;
                    c.g[A3][0] = sx((c.g[A3][0] as u32).wrapping_add(0x2ec8));
                    if t {
                        pc = 0x0029f538;
                        continue;
                    }
                    pc = 0x0029f4ac;
                    continue;
                }
                0x0029f4ac => {
                    c.cycles += 6;
                    c.g[V0][0] = 0x4a0000;
                    c.g[S0][0] = 0x480000;
                    c.g[A3][0] = 0x480000;
                    c.g[A0][0] = c.g[SP][0];
                    let t = true;
                    c.g[A3][0] = sx((c.g[A3][0] as u32).wrapping_add(0x2ed8));
                    if t {
                        pc = 0x0029f538;
                        continue;
                    }
                    pc = 0x0029f4c4;
                    continue;
                }
                0x0029f4c4 => {
                    c.cycles += 6;
                    c.g[V0][0] = 0x4a0000;
                    c.g[S0][0] = 0x480000;
                    c.g[A3][0] = 0x480000;
                    c.g[A0][0] = c.g[SP][0];
                    let t = true;
                    c.g[A3][0] = sx((c.g[A3][0] as u32).wrapping_add(0x2ee8));
                    if t {
                        pc = 0x0029f538;
                        continue;
                    }
                    pc = 0x0029f4dc;
                    continue;
                }
                0x0029f4dc => {
                    c.cycles += 6;
                    c.g[V0][0] = 0x4a0000;
                    c.g[S0][0] = 0x480000;
                    c.g[A3][0] = 0x480000;
                    c.g[A0][0] = c.g[SP][0];
                    let t = true;
                    c.g[A3][0] = sx((c.g[A3][0] as u32).wrapping_add(0x2ef8));
                    if t {
                        pc = 0x0029f538;
                        continue;
                    }
                    pc = 0x0029f4f4;
                    continue;
                }
                0x0029f4f4 => {
                    c.cycles += 6;
                    c.g[V0][0] = 0x4a0000;
                    c.g[S0][0] = 0x480000;
                    c.g[A3][0] = 0x480000;
                    c.g[A0][0] = c.g[SP][0];
                    let t = true;
                    c.g[A3][0] = sx((c.g[A3][0] as u32).wrapping_add(0x2f08));
                    if t {
                        pc = 0x0029f538;
                        continue;
                    }
                    pc = 0x0029f50c;
                    continue;
                }
                0x0029f50c => {
                    c.cycles += 6;
                    c.g[V0][0] = 0x4a0000;
                    c.g[S0][0] = 0x480000;
                    c.g[A3][0] = 0x480000;
                    c.g[A0][0] = c.g[SP][0];
                    let t = true;
                    c.g[A3][0] = sx((c.g[A3][0] as u32).wrapping_add(0x2f18));
                    if t {
                        pc = 0x0029f538;
                        continue;
                    }
                    pc = 0x0029f524;
                    continue;
                }
                0x0029f524 => {
                    c.cycles += 5;
                    c.g[V0][0] = 0x4a0000;
                    c.g[S0][0] = 0x480000;
                    c.g[A3][0] = 0x480000;
                    c.g[A0][0] = c.g[SP][0];
                    c.g[A3][0] = sx((c.g[A3][0] as u32).wrapping_add(0x2f28));
                    pc = 0x0029f538;
                    continue;
                }
                0x0029f538 => {
                    c.cycles += 6;
                    c.g[A1][0] = sx((c.g[V0][0] as u32).wrapping_add(0x36e0));
                    c.g[A2][0] = sx((c.g[S0][0] as u32).wrapping_add(0x2e88));
                    c.g[RA][0] = sx(0x0029f548);
                    c.g[S3][0] = c.g[V0][0];
                    call_ptr(c, 0x00417828, 0x0029f548)?;
                    let t = true;
                    c.g[V0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x118));
                    if t {
                        pc = 0x0029f57c;
                        continue;
                    }
                    pc = 0x0029f550;
                    continue;
                }
                0x0029f550 => {
                    c.cycles += 11;
                    c.g[S0][0] = 0x4a0000;
                    c.g[S1][0] = 0x480000;
                    c.g[A3][0] = 0x480000;
                    c.g[A1][0] = sx((c.g[S0][0] as u32).wrapping_add(0x36e0));
                    c.g[A0][0] = c.g[SP][0];
                    c.g[A3][0] = sx((c.g[A3][0] as u32).wrapping_add(0x2f38));
                    c.g[A2][0] = sx((c.g[S1][0] as u32).wrapping_add(0x2e88));
                    c.g[RA][0] = sx(0x0029f574);
                    c.g[S3][0] = c.g[S0][0];
                    call_ptr(c, 0x00417828, 0x0029f574)?;
                    c.g[S0][0] = c.g[S1][0];
                    c.g[V0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x118));
                    pc = 0x0029f57c;
                    continue;
                }
                0x0029f57c => {
                    c.cycles += 24;
                    c.g[A2][0] = c.g[SP][0];
                    c.g[A3][0] = 0u64;
                    c.g[A1][0] = 0xe;
                    c.g[RA][0] = sx(0x0029f590);
                    c.g[A0][0] = c.lw(c.g[V0][0] as u32);
                    call_ptr(c, 0x0028bc58, 0x0029f590)?;
                    c.g[A3][0] = 0x480000;
                    c.g[A1][0] = sx((c.g[S3][0] as u32).wrapping_add(0x36e0));
                    c.g[A2][0] = sx((c.g[S0][0] as u32).wrapping_add(0x2e88));
                    c.g[A0][0] = c.g[SP][0];
                    c.g[RA][0] = sx(0x0029f5a8);
                    c.g[A3][0] = sx((c.g[A3][0] as u32).wrapping_add(0x2f48));
                    call_ptr(c, 0x00417828, 0x0029f5a8)?;
                    c.g[V1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x118));
                    c.g[A1][0] = 0xf;
                    c.g[A2][0] = c.g[SP][0];
                    c.g[A3][0] = 0u64;
                    c.g[RA][0] = sx(0x0029f5c0);
                    c.g[A0][0] = c.lw(c.g[V1][0] as u32);
                    call_ptr(c, 0x0028bc58, 0x0029f5c0)?;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x80));
                    c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x70));
                    c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x60));
                    c.lq(19, (c.g[SP][0] as u32).wrapping_add(0x50));
                    c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x40));
                    let t = c.g[RA][0] as u32;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x90));
                    c.pc = t;
                    return Ok(());
                }
                _ => {
                    c.jump_out(pc, 0x0029f3f8, 0x0029f5dc);
                    return Ok(());
                }
            }
        }
    });
}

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


/// `SSXAudioSystem_SetAvalancheSound(self, on)`: reference-counted avalanche
/// rumble. `on != 0` raises the user count at `self+0x6040`; the first user
/// allocates a voice (slot `count` of the bank's sub-player arrays), places it
/// at the listener position, sets its volume and radius, and remembers the
/// playing handle in `self+0x5ff4`. `on == 0` lowers the count; the last user
/// stops the handle and clears the three slot ids at `self+0x6038`.
///
/// Registers, cycles and call order follow the generated body block by block.
pub fn ssx_audio_system_set_avalanche_sound(c: &mut Cpu) {
    guest(c, |c| {
        // Block charges as in the generated body (13 + the arms + 12 on exit).
        {
            c.cycles += 13;
            c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0xd0));
            c.sq(22, (c.g[SP][0] as u32).wrapping_add(0x60));
            c.sq(16, (c.g[SP][0] as u32).wrapping_add(0xc0));
            c.g[S6][0] = c.g[A0][0];
            c.sq(17, (c.g[SP][0] as u32).wrapping_add(0xb0));
            c.sq(18, (c.g[SP][0] as u32).wrapping_add(0xa0));
            c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x90));
            c.sq(20, (c.g[SP][0] as u32).wrapping_add(0x80));
            c.sq(21, (c.g[SP][0] as u32).wrapping_add(0x70));
            c.sq(23, (c.g[SP][0] as u32).wrapping_add(0x50));
            c.sq(30, (c.g[SP][0] as u32).wrapping_add(0x40));
            let skip_arg = c.g[A1][0] == 0u64;
            c.sd((c.g[SP][0] as u32).wrapping_add(0x30), c.g[RA][0]);
            if !skip_arg {
                c.cycles += 5;
                c.g[V0][0] = c.lw((c.g[S6][0] as u32).wrapping_add(0x6040));
                c.g[V1][0] = 0x1;
                c.g[S7][0] = sx((c.g[V0][0] as u32).wrapping_add(0x1));
                let reuse = c.g[S7][0] != c.g[V1][0];
                c.sw((c.g[S6][0] as u32).wrapping_add(0x6040), c.g[S7][0]);
                if !reuse {
                    c.cycles += 192;
                    c.g[S0][0] = 0xffffffffffffffff;
                    call_ptr(c, 0x00288ae0, 0x0029df40)?;
                    c.g[S2][0] = 0x18;
                    c.g[A1][0] = 0u64;
                    c.g[A0][0] = c.g[S6][0];
                    if c.g[V0][0] == 0 {
                        c.g[A1][0] = c.g[S0][0];
                    }
                    c.g[S4][0] = 0x8;
                    call_ptr(c, 0x00285d98, 0x0029df58)?;
                    c.g[S3][0] = sx((c.g[S6][0] as u32).wrapping_add(0x6050));
                    c.g[FP][0] = c.g[V0][0];
                    c.g[S5][0] = c.g[S3][0];
                    c.g[V1][0] = c.lw((c.g[FP][0] as u32).wrapping_add(0x6c0));
                    c.g[S0][0] = sx((c.g[FP][0] as u32).wrapping_add(0x6c0));
                    c.g[A0][0] = c.lh((c.g[V1][0] as u32).wrapping_add(0x38));
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x3c));
                    let t = c.g[V0][0] as u32;
                    c.g[A0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    call_ptr(c, t, 0x0029df7c)?;
                    c.sw((c.g[S6][0] as u32).wrapping_add(0x6070), c.g[V0][0]);
                    c.g[V1][0] = c.lw((c.g[FP][0] as u32).wrapping_add(0x6c0));
                    c.g[A0][0] = c.lh((c.g[V1][0] as u32).wrapping_add(0x28));
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x2c));
                    let t = c.g[V0][0] as u32;
                    c.g[A0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    call_ptr(c, t, 0x0029df94)?;
                    c.lwc1(1, c.g[V0][0] as u32);
                    c.g[A0][0] = c.g[SP][0];
                    c.g[A1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x20));
                    c.swc1(1, (c.g[SP][0] as u32).wrapping_add(0x20));
                    c.lwc1(0, (c.g[V0][0] as u32).wrapping_add(0x4));
                    c.swc1(0, (c.g[SP][0] as u32).wrapping_add(0x24));
                    c.lwc1(1, (c.g[V0][0] as u32).wrapping_add(0x8));
                    c.swc1(1, (c.g[SP][0] as u32).wrapping_add(0x28));
                    call_ptr(c, 0x002da1c0, 0x0029dfb8)?;
                    c.lq(3, c.g[SP][0] as u32);
                    c.g[A2][0] = 0x8;
                    c.lq(2, (c.g[SP][0] as u32).wrapping_add(0x10));
                    c.g[A1][0] = 0u64;
                    c.g[S0][0] = c.lw(c.g[S6][0] as u32);
                    c.sq(3, (c.g[S6][0] as u32).wrapping_add(0x6050));
                    c.sq(2, (c.g[S6][0] as u32).wrapping_add(0x6060));
                    c.g[S1][0] = sx((c.g[S0][0] as u32).wrapping_add(0x1d8));
                    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x1f4));
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x1));
                    c.sw((c.g[S0][0] as u32).wrapping_add(0x1f4), c.g[V0][0]);
                    c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x1f4));
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x20));
                    c.mult(0, 3, 3, 18);
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    c.ldl(2, (c.g[S0][0] as u32).wrapping_add(0x1e3));
                    c.ldr(2, (c.g[S0][0] as u32).wrapping_add(0x1dc));
                    c.ldl(4, (c.g[S0][0] as u32).wrapping_add(0x1eb));
                    c.ldr(4, (c.g[S0][0] as u32).wrapping_add(0x1e4));
                    c.ldl(7, (c.g[S0][0] as u32).wrapping_add(0x1f3));
                    c.ldr(7, (c.g[S0][0] as u32).wrapping_add(0x1ec));
                    c.sdl(2, (c.g[V1][0] as u32).wrapping_add(0x7));
                    c.sdr(2, c.g[V1][0] as u32);
                    c.sdl(4, (c.g[V1][0] as u32).wrapping_add(0xf));
                    c.sdr(4, (c.g[V1][0] as u32).wrapping_add(0x8));
                    c.sdl(7, (c.g[V1][0] as u32).wrapping_add(0x17));
                    c.sdr(7, (c.g[V1][0] as u32).wrapping_add(0x10));
                    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x1f4));
                    c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
                    c.g[V0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    c.sw((c.g[V0][0] as u32).wrapping_add(0x1fc), 0u64);
                    c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x1f4));
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x34));
                    c.g[V1][0] = sx((c.g[V1][0] as u32) << 2);
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    c.sw(c.g[V1][0] as u32, 0u64);
                    c.g[A3][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x1f4));
                    c.g[A0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x1f4));
                    c.g[T0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x20));
                    c.g[A3][0] = sx((c.g[A3][0] as u32) << 2);
                    c.mult(0, 4, 4, 18);
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x38));
                    c.g[A3][0] = sx((c.g[A3][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(c.g[T0][0] as u32));
                    c.g[V1][0] = c.lb(c.g[A0][0] as u32);
                    c.sw(c.g[A3][0] as u32, c.g[V1][0]);
                    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x1f4));
                    c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x3c));
                    c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[V1][0] as u32));
                    c.sw(c.g[V0][0] as u32, 0u64);
                    c.g[A0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x1f4));
                    c.g[A0][0] = sx((c.g[A0][0] as u32) << 3);
                    c.g[A0][0] = sx((c.g[S1][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x40));
                    call_ptr(c, 0x00416210, 0x0029e098)?;
                    c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x1f4));
                    c.g[A2][0] = 0x64;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x60));
                    c.g[A3][0] = 0x5a;
                    c.g[V1][0] = sx((c.g[V1][0] as u32) << 2);
                    c.g[T0][0] = 0x32;
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    c.g[T1][0] = 0x7f;
                    c.sw(c.g[V1][0] as u32, 0u64);
                    c.g[A0][0] = c.g[S6][0];
                    c.g[A1][0] = c.g[S3][0];
                    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x1f4));
                    c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x64));
                    c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[V1][0] as u32));
                    c.sw(c.g[V0][0] as u32, 0u64);
                    c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x1f4));
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x68));
                    c.g[V1][0] = sx((c.g[V1][0] as u32) << 2);
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    c.sw(c.g[V1][0] as u32, 0u64);
                    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x1f4));
                    c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x6c));
                    c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[V1][0] as u32));
                    c.sw(c.g[V0][0] as u32, 0u64);
                    c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x1f4));
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x70));
                    c.g[V1][0] = sx((c.g[V1][0] as u32) << 4);
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    c.sw((c.g[V1][0] as u32).wrapping_add(0x4), 0u64);
                    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x1f4));
                    c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x70));
                    c.g[V0][0] = sx((c.g[V0][0] as u32) << 4);
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[V1][0] as u32));
                    c.sw(c.g[V0][0] as u32, c.g[A2][0]);
                    c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x1f4));
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x70));
                    c.g[V1][0] = sx((c.g[V1][0] as u32) << 4);
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    c.sw((c.g[V1][0] as u32).wrapping_add(0x8), c.g[A3][0]);
                    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x1f4));
                    c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x70));
                    c.g[V0][0] = sx((c.g[V0][0] as u32) << 4);
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[V1][0] as u32));
                    c.sw((c.g[V0][0] as u32).wrapping_add(0xc), c.g[T0][0]);
                    c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x1f4));
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x74));
                    c.g[V1][0] = sx((c.g[V1][0] as u32) << 2);
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    c.sw(c.g[V1][0] as u32, 0u64);
                    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x1f4));
                    c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x80));
                    c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[V1][0] as u32));
                    c.sw(c.g[V0][0] as u32, 0u64);
                    c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x1f4));
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x84));
                    c.g[V1][0] = sx((c.g[V1][0] as u32) << 2);
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    c.sw(c.g[V1][0] as u32, 0u64);
                    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x1f4));
                    c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x78));
                    c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[V1][0] as u32));
                    c.sw(c.g[V0][0] as u32, c.g[T1][0]);
                    c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x1f4));
                    c.g[T1][0] = 0x2;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x7c));
                    c.g[V1][0] = sx((c.g[V1][0] as u32) << 2);
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    c.sw(c.g[V1][0] as u32, c.g[S7][0]);
                    c.g[A2][0] = c.lw(c.g[S6][0] as u32);
                    c.g[V1][0] = c.lw((c.g[S6][0] as u32).wrapping_add(0x4));
                    c.g[V0][0] = c.lw((c.g[A2][0] as u32).wrapping_add(0x1f4));
                    c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[V1][0] as u32));
                    c.sw(c.g[V0][0] as u32, c.g[S4][0]);
                    c.g[V1][0] = c.lw(c.g[S6][0] as u32);
                    c.g[A2][0] = c.lw((c.g[S6][0] as u32).wrapping_add(0x8));
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x1f4));
                    c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[A2][0] as u32));
                    c.sw(c.g[V0][0] as u32, c.g[T1][0]);
                    c.g[S0][0] = c.lw((c.g[S6][0] as u32).wrapping_add(0x118));
                    call_ptr(c, 0x0029e438, 0x0029e1f0)?;
                    c.g[A1][0] = c.lw(c.g[S0][0] as u32);
                    c.g[V1][0] = c.lw((c.g[A1][0] as u32).wrapping_add(0x1f4));
                    c.g[A2][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1d8));
                    c.g[A0][0] = c.lw((c.g[A2][0] as u32).wrapping_add(0x38));
                    c.g[V1][0] = sx((c.g[V1][0] as u32) << 2);
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    c.sw(c.g[V1][0] as u32, c.g[V0][0]);
                    c.g[A0][0] = c.lw((c.g[A1][0] as u32).wrapping_add(0x1f4));
                    c.g[V1][0] = c.lw((c.g[A2][0] as u32).wrapping_add(0x1c));
                    c.g[A3][0] = c.lw((c.g[A2][0] as u32).wrapping_add(0x38));
                    c.mult(0, 4, 4, 18);
                    c.g[V1][0] = sx((c.g[V1][0] as u32) << 2);
                    c.g[A1][0] = c.lw((c.g[A2][0] as u32).wrapping_add(0x20));
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[A3][0] as u32));
                    c.g[V0][0] = c.lw(c.g[V1][0] as u32);
                    c.g[V0][0] = ((c.g[V0][0] as i64) < 127i64) as u64;
                    let ge127 = c.g[V0][0] == 0u64;
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(c.g[A1][0] as u32));
                    let second_read = if ge127 {
                        true
                    } else {
                        c.cycles += 6;
                        c.g[V0][0] = c.lw((c.g[A2][0] as u32).wrapping_add(0x1c));
                        c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
                        c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[A3][0] as u32));
                        c.g[V1][0] = c.lw(c.g[V0][0] as u32);
                        let neg = (c.g[V1][0] as i64) < 0;
                        c.g[V0][0] = 0u64;
                        !neg
                    };
                    if second_read {
                        c.cycles += 7;
                        c.g[V0][0] = c.lw((c.g[A2][0] as u32).wrapping_add(0x1c));
                        c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
                        c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[A3][0] as u32));
                        c.g[V1][0] = c.lw(c.g[V0][0] as u32);
                        c.g[V1][0] = ((c.g[V1][0] as i64) < 127i64) as u64;
                        if c.g[V1][0] == 0u64 {
                            c.g[V0][0] = 0x7f;
                        } else {
                            c.cycles += 4;
                            c.g[V0][0] = c.lw((c.g[A2][0] as u32).wrapping_add(0x1c));
                            c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
                            c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[A3][0] as u32));
                            c.g[V0][0] = c.lbu(c.g[V0][0] as u32);
                        }
                    }
                    c.cycles += 64;
                    c.sb(c.g[A0][0] as u32, c.g[V0][0]);
                    c.g[A2][0] = 0u64;
                    c.g[A1][0] = 0x5;
                    c.g[A0][0] = c.g[S6][0];
                    c.g[S0][0] = c.lw((c.g[S6][0] as u32).wrapping_add(0x118));
                    call_ptr(c, 0x00287968, 0x0029e294)?;
                    c.g[A0][0] = c.lw(c.g[S0][0] as u32);
                    c.g[AT][0] = 0xffffffffbf800000;
                    c.mtc1(1, 13);
                    c.g[V1][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x1f4));
                    c.g[A1][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x214));
                    c.g[V1][0] = sx((c.g[V1][0] as u32) << 2);
                    c.g[AT][0] = 0x42c80000;
                    c.mtc1(1, 12);
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[A1][0] as u32));
                    c.sw(c.g[V1][0] as u32, c.g[V0][0]);
                    c.g[A0][0] = c.lw((c.g[S6][0] as u32).wrapping_add(0x118));
                    c.g[V1][0] = c.lw(c.g[A0][0] as u32);
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x1f4));
                    c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    c.sw((c.g[V1][0] as u32).wrapping_add(0x1fc), c.g[S5][0]);
                    c.g[V0][0] = c.lw((c.g[S6][0] as u32).wrapping_add(0x118));
                    c.g[A0][0] = c.lw(c.g[V0][0] as u32);
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x1d8));
                    call_ptr(c, 0x002a9988, 0x0029e2e4)?;
                    c.g[V0][0] = c.lw((c.g[S6][0] as u32).wrapping_add(0x118));
                    c.g[A3][0] = 0x4a0000;
                    c.g[A1][0] = c.g[FP][0];
                    c.g[A0][0] = c.g[S6][0];
                    c.g[A2][0] = c.lw(c.g[V0][0] as u32);
                    c.g[T1][0] = sx((c.g[A3][0] as u32).wrapping_add(0x36d0));
                    c.ldl(2, (c.g[T1][0] as u32).wrapping_add(0x7));
                    c.ldr(2, c.g[T1][0] as u32);
                    c.sdl(2, (c.g[SP][0] as u32).wrapping_add(0x7));
                    c.sdr(2, c.g[SP][0] as u32);
                    c.g[V1][0] = sx((c.g[A2][0] as u32).wrapping_add(0x1d8));
                    c.g[V0][0] = c.lw((c.g[A2][0] as u32).wrapping_add(0x1f4));
                    c.g[V0][0] = sx((c.g[V0][0] as u32) << 3);
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    c.ldl(2, (c.g[SP][0] as u32).wrapping_add(0x7));
                    c.ldr(2, c.g[SP][0] as u32);
                    c.sdl(2, (c.g[V1][0] as u32).wrapping_add(0x47));
                    c.sdr(2, (c.g[V1][0] as u32).wrapping_add(0x40));
                    c.g[S0][0] = c.lw((c.g[S6][0] as u32).wrapping_add(0x118));
                    call_ptr(c, 0x00288a20, 0x0029e334)?;
                    c.g[A2][0] = c.lw(c.g[S0][0] as u32);
                    c.g[A3][0] = 0x1;
                    c.g[A0][0] = c.g[S6][0];
                    c.g[V1][0] = c.lw((c.g[A2][0] as u32).wrapping_add(0x1f4));
                    c.g[A1][0] = c.lw((c.g[A2][0] as u32).wrapping_add(0x23c));
                    c.g[V1][0] = sx((c.g[V1][0] as u32) << 2);
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[A1][0] as u32));
                    c.sw(c.g[V1][0] as u32, c.g[V0][0]);
                    c.g[A1][0] = c.lw((c.g[S6][0] as u32).wrapping_add(0x118));
                    c.g[V1][0] = c.lw(c.g[A1][0] as u32);
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x1f4));
                    c.g[A1][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x24c));
                    c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[A1][0] as u32));
                    c.sw(c.g[V0][0] as u32, c.g[A3][0]);
                    call_ptr(c, 0x002906b8, 0x0029e374)?;
                    c.sw((c.g[S6][0] as u32).wrapping_add(0x5ff4), c.g[V0][0]);
                }
            } else {
                c.cycles += 4;
                c.g[V0][0] = c.lw((c.g[S6][0] as u32).wrapping_add(0x6040));
                c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x1));
                c.sw((c.g[S6][0] as u32).wrapping_add(0x6040), c.g[V0][0]);
                if c.g[V0][0] == 0u64 {
                    c.cycles += 23;
                    c.g[V0][0] = c.lw((c.g[S6][0] as u32).wrapping_add(0x118));
                    c.g[A2][0] = 0x1;
                    c.g[A1][0] = c.lw((c.g[S6][0] as u32).wrapping_add(0x5ff4));
                    c.g[A0][0] = c.lw(c.g[V0][0] as u32);
                    c.g[AT][0] = 0x40000000;
                    c.mtc1(1, 12);
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x1d8));
                    call_ptr(c, 0x002ad5f0, 0x0029e3ac)?;
                    c.g[V1][0] = c.lw((c.g[S6][0] as u32).wrapping_add(0x118));
                    c.g[V0][0] = 0x4a0000;
                    c.ldl(5, (c.g[V0][0] as u32).wrapping_add(0x36d7));
                    c.ldr(5, (c.g[V0][0] as u32).wrapping_add(0x36d0));
                    c.g[A0][0] = c.lw(c.g[V1][0] as u32);
                    c.g[V0][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0xab0));
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x1d8));
                    c.g[V1][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x18));
                    c.g[A2][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x1c));
                    let t = c.g[A2][0] as u32;
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(c.g[V1][0] as u32));
                    call_ptr(c, t, 0x0029e3d8)?;
                    c.g[A0][0] = 0xffffffffffffffff;
                    c.g[V1][0] = sx((c.g[S6][0] as u32).wrapping_add(0x6038));
                    c.g[V0][0] = 0x2;
                    loop {
                        c.cycles += 7;
                        c.sw(c.g[V1][0] as u32, c.g[A0][0]);
                        c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x1));
                        let t = (c.g[V0][0] as i64) >= 0;
                        c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_sub(0x4));
                        if !t {
                            break;
                        }
                        if event_due(c) {
                            deliver_event_here(c, 0x0029_e3e8);
                        }
                    }
                }
            }
            c.cycles += 12;
            c.lq(16, (c.g[SP][0] as u32).wrapping_add(0xc0));
            c.lq(17, (c.g[SP][0] as u32).wrapping_add(0xb0));
            c.lq(18, (c.g[SP][0] as u32).wrapping_add(0xa0));
            c.lq(19, (c.g[SP][0] as u32).wrapping_add(0x90));
            c.lq(20, (c.g[SP][0] as u32).wrapping_add(0x80));
            c.lq(21, (c.g[SP][0] as u32).wrapping_add(0x70));
            c.lq(22, (c.g[SP][0] as u32).wrapping_add(0x60));
            c.lq(23, (c.g[SP][0] as u32).wrapping_add(0x50));
            c.lq(30, (c.g[SP][0] as u32).wrapping_add(0x40));
            c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x30));
            let t = c.g[RA][0] as u32;
            c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0xd0));
            c.pc = t;
            Ok(())
        }
    })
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



















/// `void SSXAudioSystem_AvalancheSoundCallback(void* self, Avalanche* a)`
/// (0x29e4a0): the avalanche's sound update. When the race-manager count
/// (`self+0x6070`) is below the count at `race+0x78`, it looks up the sound
/// record at `race + 4 * count` and plays it through its table, then stores
/// the volume the calc returns at `a+0x64`.
pub fn ssxaudio_avalanche_sound_callback(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 13;
        let frame = Frame::open(c, 0x70);
        frame.save(c, S1, 0x50);
        frame.save(c, S2, 0x40);
        c.g[S1][0] = c.g[A0][0];
        frame.save(c, S0, 0x60);
        frame.save_ra(c, 0x30);
        c.g[S2][0] = c.g[A1][0];
        call_ptr(c, 0x0028_b1d8, 0x0029_e4c0)?; // GET_RACE_MAN
        c.g[V1][0] = Addr((c.g[V0][0] as u32).wrapping_add(0x78)).lw(c);
        c.g[V0][0] = Addr((c.g[S1][0] as u32).wrapping_add(0x6070)).lw(c);
        c.g[V0][0] = ((c.g[V0][0] as i64) < (c.g[V1][0] as i64)) as u64;
        let nothing_due = c.g[V0][0] == 0;
        frame.restore(c, S0, 0x60);
        if !nothing_due {
            c.cycles += 30;
            c.g[S0][0] = sx((c.g[S1][0] as u32).wrapping_add(0x6050));
            call_ptr(c, 0x0028_b1d8, 0x0029_e4dc)?;
            c.g[V1][0] = Addr((c.g[S1][0] as u32).wrapping_add(0x6070)).lw(c);
            c.g[V1][0] = sx((c.g[V1][0] as u32) << 2);
            c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[V1][0] as u32));
            c.g[A0][0] = Addr((c.g[V0][0] as u32).wrapping_add(0x28)).lw(c);
            c.g[V1][0] = Addr((c.g[A0][0] as u32).wrapping_add(0x6c0)).lw(c);
            c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x6c0));
            c.g[A1][0] = Addr((c.g[V1][0] as u32).wrapping_add(0x28)).lh(c);
            c.g[V0][0] = Addr((c.g[V1][0] as u32).wrapping_add(0x2c)).lw(c);
            let play = c.g[V0][0] as u32;
            c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(c.g[A1][0] as u32));
            call_ptr(c, play, 0x0029_e504)?;
            // Copy the record's three floats (+0, +4, +8) into a 3-float
            // vector on the stack, then pass it to the volume calc.
            c.lwc1(1, c.g[V0][0] as u32);
            c.g[A0][0] = c.g[SP][0];
            let (x_slot, y_slot, z_slot) =
                (frame.at(c, 0x20), frame.at(c, 0x24), frame.at(c, 0x28));
            c.g[A1][0] = sx(x_slot);
            c.swc1(1, x_slot);
            c.lwc1(0, (c.g[V0][0] as u32).wrapping_add(0x4));
            c.swc1(0, y_slot);
            c.lwc1(1, (c.g[V0][0] as u32).wrapping_add(0x8));
            c.swc1(1, z_slot);
            call_ptr(c, 0x002d_a1c0, 0x0029_e528)?;
            frame.restore(c, V1, 0x0);
            c.g[A0][0] = c.g[S1][0];
            frame.restore(c, V0, 0x10);
            c.g[A1][0] = c.g[S0][0];
            c.sq(V1, (c.g[S1][0] as u32).wrapping_add(0x6050));
            c.sq(V0, (c.g[S1][0] as u32).wrapping_add(0x6060));
            call_ptr(c, 0x0029_e438, 0x0029_e544)?;
            c.sw((c.g[S2][0] as u32).wrapping_add(0x64), c.g[V0][0]);
            frame.restore(c, S0, 0x60);
        }
        c.cycles += 5;
        frame.restore(c, S1, 0x50);
        frame.restore(c, S2, 0x40);
        frame.restore_ra(c, 0x30);
        frame.close(c);
        Ok(())
    })
}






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




/// `CrowdAudio_PlayTrick(self, arg, voice)` (0x2a73a8).
pub(crate) const CROWD_PLAY_TRICK: Callee = Callee {
    addr: 0x002a_73a8,
    f: ee::s08::CrowdAudio_PlayTrick,
};










// ---------------------------------------------------------------------------
// SSXAudioSystem_CrowdStreamDoneCallback

/// `bool SSXAudioSystem_CrowdStreamDoneCallback(CrowdAudio *self, Monitor *m)`
/// (0x2a3aa0): the crowd stream's done callback. Enter the sound critical
/// section, ask the monitor's stream (`m->mData1`, `+0x1c`) for its request
/// status, leave the section; when the request reports done (`kSNDREQUEST_Done`
/// = 3), play the crowd trick sample of voice 0 and return 1. Otherwise return 0.
/// A negative status returns 0 without touching the sample.
pub fn ssx_audio_system_crowd_stream_done_callback(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 14;
        let frame = Frame::open(c, 0x40);
        frame.save(c, S0, 0x30);
        frame.save(c, S1, 0x20);
        c.g[S0][0] = c.g[A1][0];
        frame.save_ra(c, 0x10);
        c.g[S1][0] = c.g[A0][0];
        // SNDSYS_entercritical()
        call_ptr(c, 0x003b_58a0, 0x002a_3abc)?;
        // SNDSTRM_requeststatus(m->mData1, st)
        c.g[A0][0] = Addr((c.g[S0][0] as u32).wrapping_add(0x1c)).lw(c);
        c.g[A1][0] = c.g[SP][0];
        call_ptr(c, 0x003b_7c40, 0x002a_3ac8)?;
        c.g[S0][0] = c.g[V0][0];
        // SNDSYS_leavecritical()
        call_ptr(c, 0x003b_58d8, 0x002a_3ad0)?;
        let failed = (c.g[S0][0] as i64) < 0;
        c.g[V1][0] = Addr(sp(c)).lw(c); // st[0]
        if failed {
            c.cycles += 1;
            c.g[V0][0] = 0;
        } else {
            c.cycles += 3;
            c.g[V0][0] = 3; // kSNDREQUEST_Done
            let not_done = c.g[V1][0] != c.g[V0][0];
            c.g[V0][0] = 0;
            if !not_done {
                c.cycles += 6;
                c.g[A0][0] = c.g[S1][0];
                c.g[A1][0] = 0;
                c.g[A2][0] = 0;
                CROWD_PLAY_TRICK.call(c, 0x002a_3af4)?;
                c.g[V0][0] = 1;
            }
        }
        c.cycles += 5;
        frame.restore(c, S0, 0x30);
        frame.restore(c, S1, 0x20);
        frame.restore_ra(c, 0x10);
        frame.close(c);
        Ok(())
    })
}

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

    pub(crate) use crate::game::worldpainter::quadtree::tests::oc769_install_plain_fakes;

    use crate::difftest::elf_image;



    use crate::difftest::fakes;

    use crate::difftest::fakes::machine;

    use crate::difftest::fakes::FAKE;
    use crate::difftest::fakes::LOG_RESULTS;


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


    /// `SSXAudioSystem_RiderSay207D`: every early out (speech volume, mode,
    /// replay, character info, pass interval, progress, followed rider,
    /// speech instance, listener views, gap limits), the rival and pass
    /// lines with accepted and rejected contexts; the post hook and the BE
    /// interface method are fakes (some unwind).
    #[test]
    fn ssx_audio_system_rider_say_207d_matches() {
        check(
            ee::s08::f_002a0560__generated,
            ssx_audio_system_rider_say_207d,
            300,
            &|c, seed| {
                rs207d_world(c, seed);
            },
        );
    }

    /// Tick rate: RiderSay207D's "no pass lines yet" wait (race frame
    /// counter minus the race-start stamp at `sys+0x582c`) is 600 ticks at
    /// 60 Hz, 1200 at 120 and 2400 at 240: the same 10 s. Seed 1 passes
    /// every check before the wait and leaves at rider a's progress check
    /// right after it, so a run that passes the wait costs more cycles.
    #[test]
    fn ssx_audio_system_rider_say_207d_pass_wait_follows_the_rate() {
        const SYS: u32 = DATA + 0x20_0000;
        const RACE_MAN: u32 = DATA + 0x21_9000;
        let run = |hz: u32, elapsed: u32| -> u64 {
            let mut c = crate::difftest::fresh();
            rs207d_world(&mut c, 1);
            crate::tick::set_for_test(&mut c, hz);
            c.bus.write32(RACE_MAN + 8, 5000 + elapsed);
            c.bus.write32(SYS + 0x582c, 5000);
            let start = c.cycles;
            ssx_audio_system_rider_say_207d(&mut c);
            c.cycles - start
        };
        let blocked = run(60, 599);
        let passed = run(60, 600);
        assert_ne!(blocked, passed);
        for (hz, wait) in [(120, 1200), (240, 2400)] {
            assert_eq!(run(hz, 600), blocked, "{hz} Hz, 600 ticks");
            assert_eq!(run(hz, wait - 1), blocked, "{hz} Hz, {} ticks", wait - 1);
            assert_eq!(run(hz, wait), passed, "{hz} Hz, {wait} ticks");
        }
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




































    /// The gate of this module's fakes (in each test machine's RAM).
    pub(crate) const OC371_CTRL: u32 = DATA + 0xf_f000;

    pub(crate) const OC371_MAGIC: u32 = 0x0c37_1a7e;

    /// Scripted results: up to 16 `(target, v0)` pairs (v0 sign-extended).
    pub(crate) const OC371_TAB: u32 = OC371_CTRL + 0x10;

    /// One scripted sequence: target, cursor, then up to 8 values at +0x10.
    pub(crate) const OC371_SEQ: u32 = OC371_CTRL + 0x100;

    /// Scripted voice range: on, lo, hi.
    pub(crate) const OC371_RANGE: u32 = OC371_CTRL + 0x200;

    /// A logged fake (may unwind) whose `v0` comes from the script.
    pub(crate) fn oc371_fake(c: &mut Cpu, target: u32) {
        let ra = c.g[RA][0] as u32;
        let (a1, a2) = (c.g[A1][0] as u32, c.g[A2][0] as u32);
        fakes::fake(c, target, ra);
        if c.pc != ra {
            return;
        }
        for i in 0..16 {
            if c.bus.read32(OC371_TAB + 8 * i) == target {
                c.g[V0][0] = sx(c.bus.read32(OC371_TAB + 8 * i + 4));
            }
        }
        for k in 0..2 {
            let seq = OC371_SEQ + 0x40 * k;
            if c.bus.read32(seq) == target {
                let n = c.bus.read32(seq + 4);
                c.bus.write32(seq + 4, n + 1);
                let last = c.bus.read32(seq + 8).saturating_sub(1);
                c.g[V0][0] = sx(c.bus.read32(seq + 0x10 + 4 * n.min(last)));
            }
        }
        // `SND_GetGroupVoiceRange(group, &lo, &hi)` answers when scripted.
        if target == 0x003c_0c18 && c.bus.read32(OC371_RANGE) != 0 {
            let (lo, hi) = (c.bus.read32(OC371_RANGE + 4), c.bus.read32(OC371_RANGE + 8));
            c.bus.write32(a1, lo);
            c.bus.write32(a2, hi);
        }
    }

    /// Script `v0` for calls to `target`.
    pub(crate) fn oc371_script(c: &mut Cpu, target: u32, v0: u32) {
        for i in 0..16 {
            let t = c.bus.read32(OC371_TAB + 8 * i);
            if t == 0 || t == target {
                c.bus.write32(OC371_TAB + 8 * i, target);
                c.bus.write32(OC371_TAB + 8 * i + 4, v0);
                return;
            }
        }
        panic!("oc371 script full");
    }

    /// Fake machine: the gate on, the fakes hooked.
    pub(crate) fn oc371_machine(c: &mut Cpu, seed: u32, salt: u64, calls: u32) -> Rng {
        oc371_install_fakes();
        let r = machine(c, seed, salt, calls);
        c.bus.write32(OC371_CTRL, OC371_MAGIC);
        // Calls to fake addresses (vtables, hooks) answer from the script too.
        c.hooks.miss = oc371_fake;
        r
    }

    macro_rules! oc371_gated {
        ($name:ident, $prev:ident, $addr:expr, $gen:path) => {
            static $prev: AtomicUsize = AtomicUsize::new(0);
            fn $name(c: &mut Cpu) {
                if c.bus.read32(OC371_CTRL) == OC371_MAGIC {
                    return oc371_fake(c, $addr);
                }
                fakes::fall_back(c, &$prev, $gen)
            }
        };
    }

    oc371_gated!(
        oc371_fake_check_reset,
        OC371_PREV_CHECK_RESET,
        0x0011_6120,
        ee::s00::f_00116120__generated
    );

    oc371_gated!(
        oc371_fake_tweak_layer,
        OC371_PREV_TWEAK_LAYER,
        0x0011_63b0,
        ee::s00::f_001163b0__generated
    );

    oc371_gated!(
        oc371_fake_handplant,
        OC371_PREV_HANDPLANT,
        0x0010_7578,
        ee::s00::f_00107578__generated
    );

    oc371_gated!(
        oc371_fake_railslide,
        OC371_PREV_RAILSLIDE,
        0x0010_6848,
        ee::s00::f_00106848__generated
    );

    oc371_gated!(
        oc371_fake_boost,
        OC371_PREV_BOOST,
        0x0011_4130,
        ee::s00::f_00114130__generated
    );

    oc371_gated!(
        oc371_fake_set_sub_state,
        OC371_PREV_SET_SUB_STATE,
        0x0011_fec8,
        ee::s00::f_0011fec8__generated
    );

    oc371_gated!(
        oc371_fake_atan,
        OC371_PREV_ATAN,
        0x0031_c228,
        ee::s10::f_0031c228__generated
    );

    oc371_gated!(
        oc371_fake_anim_id,
        OC371_PREV_ANIM_ID,
        0x0031_2aa0,
        ee::s10::f_00312aa0__generated
    );

    oc371_gated!(
        oc371_fake_anim_entry,
        OC371_PREV_ANIM_ENTRY,
        0x0031_1ae8,
        ee::s10::f_00311ae8__generated
    );

    oc371_gated!(
        oc371_fake_anim_play,
        OC371_PREV_ANIM_PLAY,
        0x0031_28e8,
        ee::s10::f_003128e8__generated
    );

    oc371_gated!(
        oc371_fake_mutex_lock,
        OC371_PREV_MUTEX_LOCK,
        0x003e_5700,
        ee::s14::f_003e5700__generated
    );

    oc371_gated!(
        oc371_fake_mutex_unlock,
        OC371_PREV_MUTEX_UNLOCK,
        0x003e_5760,
        ee::s14::f_003e5760__generated
    );

    oc371_gated!(
        oc371_fake_complete_request,
        OC371_PREV_COMPLETE_REQUEST,
        0x003d_e420,
        ee::s14::f_003de420__generated
    );

    oc371_gated!(
        oc371_fake_platform_open,
        OC371_PREV_PLATFORM_OPEN,
        0x003e_3208,
        ee::s14::f_003e3208__generated
    );

    oc371_gated!(
        oc371_fake_platform_close,
        OC371_PREV_PLATFORM_CLOSE,
        0x003e_32f8,
        ee::s14::f_003e32f8__generated
    );

    oc371_gated!(
        oc371_fake_platform_get_size,
        OC371_PREV_PLATFORM_GET_SIZE,
        0x003e_34e8,
        ee::s14::f_003e34e8__generated
    );

    oc371_gated!(
        oc371_fake_big_find_entry,
        OC371_PREV_BIG_FIND_ENTRY,
        0x003e_2768,
        ee::s14::f_003e2768__generated
    );

    oc371_gated!(
        oc371_fake_free_file_handle,
        OC371_PREV_FREE_FILE_HANDLE,
        0x003d_e8c0,
        ee::s14::f_003de8c0__generated
    );

    oc371_gated!(
        oc371_fake_platform_read,
        OC371_PREV_PLATFORM_READ,
        0x003e_3350,
        ee::s14::f_003e3350__generated
    );

    oc371_gated!(
        oc371_fake_snd_stop,
        OC371_PREV_SND_STOP,
        0x003b_89e0,
        ee::s13::f_003b89e0__generated
    );

    oc371_gated!(
        oc371_fake_next_voice_group,
        OC371_PREV_NEXT_VOICE_GROUP,
        0x003c_6158,
        ee::s13::f_003c6158__generated
    );

    oc371_gated!(
        oc371_fake_group_voice_range,
        OC371_PREV_GROUP_VOICE_RANGE,
        0x003c_0c18,
        ee::s13::f_003c0c18__generated
    );

    oc371_gated!(
        oc371_fake_random_range,
        OC371_PREV_RANDOM_RANGE,
        0x003c_72a0,
        ee::s13::f_003c72a0__generated
    );

    oc371_gated!(
        oc371_fake_midi_to_volume,
        OC371_PREV_MIDI_TO_VOLUME,
        0x003b_c570,
        ee::s13::f_003bc570__generated
    );

    oc371_gated!(
        oc371_fake_snd_random,
        OC371_PREV_SND_RANDOM,
        0x003b_c5c8,
        ee::s13::f_003bc5c8__generated
    );

    oc371_gated!(
        oc371_fake_calc_pitch,
        OC371_PREV_CALC_PITCH,
        0x003b_a938,
        ee::s13::f_003ba938__generated
    );

    oc371_gated!(
        oc371_fake_calc_send,
        OC371_PREV_CALC_SEND,
        0x003b_a740,
        ee::s13::f_003ba740__generated
    );

    oc371_gated!(
        oc371_fake_calc_volume,
        OC371_PREV_CALC_VOLUME,
        0x003b_a7b0,
        ee::s13::f_003ba7b0__generated
    );

    oc371_gated!(
        oc371_fake_start_voices,
        OC371_PREV_START_VOICES,
        0x003c_3ee0,
        ee::s13::f_003c3ee0__generated
    );

    oc371_gated!(
        oc371_fake_channel_release,
        OC371_PREV_CHANNEL_RELEASE,
        0x003b_a550,
        ee::s13::f_003ba550__generated
    );

    oc371_gated!(
        oc371_fake_snd_lock,
        OC371_PREV_SND_LOCK,
        0x003b_58a0,
        ee::s13::f_003b58a0__generated
    );

    oc371_gated!(
        oc371_fake_snd_play,
        OC371_PREV_SND_PLAY,
        0x003b_6820,
        ee::s13::f_003b6820__generated
    );

    oc371_gated!(
        oc371_fake_snd_unlock,
        OC371_PREV_SND_UNLOCK,
        0x003b_58d8,
        ee::s13::f_003b58d8__generated
    );

    oc371_gated!(
        oc371_fake_add_instance,
        OC371_PREV_ADD_INSTANCE,
        0x002a_cfe0,
        ee::s08::f_002acfe0__generated
    );

    oc371_gated!(
        oc371_fake_set_bank_sample,
        OC371_PREV_SET_BANK_SAMPLE,
        0x002a_bce8,
        ee::s08::f_002abce8__generated
    );

    oc371_gated!(
        oc371_fake_add_timer,
        OC371_PREV_ADD_TIMER,
        0x002a_dca0,
        ee::s08::f_002adca0__generated
    );

    oc371_gated!(
        oc371_fake_ring_in_range,
        OC371_PREV_RING_IN_RANGE,
        0x003d_fc08,
        ee::s14::f_003dfc08__generated
    );

    oc371_gated!(
        oc371_fake_free_request,
        OC371_PREV_FREE_REQUEST,
        0x003d_fe18,
        ee::s14::f_003dfe18__generated
    );

    oc371_gated!(
        oc371_fake_on_read,
        OC371_PREV_ON_READ,
        0x003e_0170,
        ee::s14::f_003e0170__generated
    );

    oc371_gated!(
        oc371_fake_queue_read,
        OC371_PREV_QUEUE_READ,
        0x003d_d648,
        ee::s14::f_003dd648__generated
    );

    oc371_gated!(
        oc371_fake_set_request_callback,
        OC371_PREV_SET_REQUEST_CALLBACK,
        0x003d_cf70,
        ee::s14::f_003dcf70__generated
    );

    oc371_gated!(
        oc371_fake_next_handle_serial,
        OC371_PREV_NEXT_HANDLE_SERIAL,
        0x003b_b0c8,
        ee::s13::f_003bb0c8__generated
    );

    oc371_gated!(
        oc371_fake_parse_next_tag,
        OC371_PREV_PARSE_NEXT_TAG,
        0x003c_7388,
        ee::s13::f_003c7388__generated
    );

    oc371_gated!(
        oc371_fake_fire_events,
        OC371_PREV_FIRE_EVENTS,
        0x003b_5f98,
        ee::s13::f_003b5f98__generated
    );

    oc371_gated!(
        oc371_fake_is_handle_done,
        OC371_PREV_IS_HANDLE_DONE,
        0x003b_8ab8,
        ee::s13::f_003b8ab8__generated
    );

    oc371_gated!(
        oc371_fake_handle_to_channel,
        OC371_PREV_HANDLE_TO_CHANNEL,
        0x003b_a6e8,
        ee::s13::f_003ba6e8__generated
    );

    oc371_gated!(
        oc371_fake_is_replay_playing,
        OC371_PREV_IS_REPLAY_PLAYING,
        0x0028_8ae0,
        ee::s07::f_00288ae0__generated
    );

    oc371_gated!(
        oc371_fake_find_rider,
        OC371_PREV_FIND_RIDER,
        0x0028_5d98,
        ee::s07::f_00285d98__generated
    );

    oc371_gated!(
        oc371_fake_stop_handle,
        OC371_PREV_STOP_HANDLE,
        0x002a_d5f0,
        ee::s08::f_002ad5f0__generated
    );

    oc371_gated!(
        oc371_fake_get_be,
        OC371_PREV_GET_BE,
        0x0014_dc80,
        ee::s01::f_0014dc80__generated
    );

    oc371_gated!(
        oc371_fake_get_interface,
        OC371_PREV_GET_INTERFACE,
        0x0014_dd58,
        ee::s01::f_0014dd58__generated
    );

    oc371_gated!(
        oc371_fake_surface_sound_type,
        OC371_PREV_SURFACE_SOUND_TYPE,
        0x0029_1710,
        ee::s07::f_00291710__generated
    );

    oc371_gated!(
        oc371_fake_channel_gain_ptr,
        OC371_PREV_CHANNEL_GAIN_PTR,
        0x0028_7968,
        ee::s07::f_00287968__generated
    );

    oc371_gated!(
        oc371_fake_listener_index,
        OC371_PREV_LISTENER_INDEX,
        0x0028_8a20,
        ee::s07::f_00288a20__generated
    );

    oc371_gated!(
        oc371_fake_update_air_state,
        OC371_PREV_UPDATE_AIR_STATE,
        0x0029_4678,
        ee::s07::f_00294678__generated
    );

    oc371_gated!(
        oc371_fake_alloc_resource,
        OC371_PREV_ALLOC_RESOURCE,
        0x003a_8a90,
        ee::s13::f_003a8a90__generated
    );

    oc371_gated!(
        oc371_fake_resolve_resource,
        OC371_PREV_RESOLVE_RESOURCE,
        0x003a_8cd0,
        ee::s13::f_003a8cd0__generated
    );

    oc371_gated!(
        oc371_fake_speech_volume_on,
        OC371_PREV_SPEECH_VOLUME_ON,
        0x0029_f0a0,
        ee::s08::f_0029f0a0__generated
    );

    oc371_gated!(
        oc371_fake_track_group4,
        OC371_PREV_TRACK_GROUP4,
        0x002a_3fe8,
        ee::s08::f_002a3fe8__generated
    );

    oc371_gated!(
        oc371_fake_instance_ready,
        OC371_PREV_INSTANCE_READY,
        0x002b_0e28,
        ee::s08::f_002b0e28__generated
    );

    oc371_gated!(
        oc371_fake_speech_mask,
        OC371_PREV_SPEECH_MASK,
        0x0029_f330,
        ee::s08::f_0029f330__generated
    );

    oc371_gated!(
        oc371_fake_find_view,
        OC371_PREV_FIND_VIEW,
        0x0028_8b40,
        ee::s07::f_00288b40__generated
    );

    oc371_gated!(
        oc371_fake_get_be_library,
        OC371_PREV_GET_BE_LIBRARY,
        0x0028_b1e8,
        ee::s07::f_0028b1e8__generated
    );

    oc371_gated!(
        oc371_fake_track_info,
        OC371_PREV_TRACK_INFO,
        0x0014_4bc0,
        ee::s01::f_00144bc0__generated
    );

    oc371_gated!(
        oc371_fake_get_character,
        OC371_PREV_GET_CHARACTER,
        0x0012_3128,
        ee::s00::f_00123128__generated
    );

    oc371_gated!(
        oc371_fake_set_event_context,
        OC371_PREV_SET_EVENT_CONTEXT,
        0x002b_1458,
        ee::s08::f_002b1458__generated
    );

    oc371_gated!(
        oc371_fake_make_id,
        OC371_PREV_MAKE_ID,
        0x003d_8008,
        ee::s14::f_003d8008__generated
    );

    //@FAKES@

    pub(crate) fn oc371_install_fakes() {
        use std::ptr::addr_of_mut;
        // SAFETY: override slots are plain fn pointers; `hook` serialises.
        {
            fakes::hook(
                addr_of_mut!(ee::s00::OVERRIDE_00116120),
                oc371_fake_check_reset,
                &OC371_PREV_CHECK_RESET,
            );
            fakes::hook(
                addr_of_mut!(ee::s00::OVERRIDE_001163B0),
                oc371_fake_tweak_layer,
                &OC371_PREV_TWEAK_LAYER,
            );
            fakes::hook(
                addr_of_mut!(ee::s00::OVERRIDE_00107578),
                oc371_fake_handplant,
                &OC371_PREV_HANDPLANT,
            );
            fakes::hook(
                addr_of_mut!(ee::s00::OVERRIDE_00106848),
                oc371_fake_railslide,
                &OC371_PREV_RAILSLIDE,
            );
            fakes::hook(
                addr_of_mut!(ee::s00::OVERRIDE_00114130),
                oc371_fake_boost,
                &OC371_PREV_BOOST,
            );
            fakes::hook(
                addr_of_mut!(ee::s00::OVERRIDE_0011FEC8),
                oc371_fake_set_sub_state,
                &OC371_PREV_SET_SUB_STATE,
            );
            fakes::hook(
                addr_of_mut!(ee::s10::OVERRIDE_0031C228),
                oc371_fake_atan,
                &OC371_PREV_ATAN,
            );
            fakes::hook(
                addr_of_mut!(ee::s10::OVERRIDE_00312AA0),
                oc371_fake_anim_id,
                &OC371_PREV_ANIM_ID,
            );
            fakes::hook(
                addr_of_mut!(ee::s10::OVERRIDE_00311AE8),
                oc371_fake_anim_entry,
                &OC371_PREV_ANIM_ENTRY,
            );
            fakes::hook(
                addr_of_mut!(ee::s10::OVERRIDE_003128E8),
                oc371_fake_anim_play,
                &OC371_PREV_ANIM_PLAY,
            );
            fakes::hook(
                addr_of_mut!(ee::s14::OVERRIDE_003E5700),
                oc371_fake_mutex_lock,
                &OC371_PREV_MUTEX_LOCK,
            );
            fakes::hook(
                addr_of_mut!(ee::s14::OVERRIDE_003E5760),
                oc371_fake_mutex_unlock,
                &OC371_PREV_MUTEX_UNLOCK,
            );
            fakes::hook(
                addr_of_mut!(ee::s14::OVERRIDE_003DE420),
                oc371_fake_complete_request,
                &OC371_PREV_COMPLETE_REQUEST,
            );
            fakes::hook(
                addr_of_mut!(ee::s14::OVERRIDE_003E3208),
                oc371_fake_platform_open,
                &OC371_PREV_PLATFORM_OPEN,
            );
            fakes::hook(
                addr_of_mut!(ee::s14::OVERRIDE_003E32F8),
                oc371_fake_platform_close,
                &OC371_PREV_PLATFORM_CLOSE,
            );
            fakes::hook(
                addr_of_mut!(ee::s14::OVERRIDE_003E34E8),
                oc371_fake_platform_get_size,
                &OC371_PREV_PLATFORM_GET_SIZE,
            );
            fakes::hook(
                addr_of_mut!(ee::s14::OVERRIDE_003E2768),
                oc371_fake_big_find_entry,
                &OC371_PREV_BIG_FIND_ENTRY,
            );
            fakes::hook(
                addr_of_mut!(ee::s14::OVERRIDE_003DE8C0),
                oc371_fake_free_file_handle,
                &OC371_PREV_FREE_FILE_HANDLE,
            );
            fakes::hook(
                addr_of_mut!(ee::s14::OVERRIDE_003E3350),
                oc371_fake_platform_read,
                &OC371_PREV_PLATFORM_READ,
            );
            fakes::hook(
                addr_of_mut!(ee::s13::OVERRIDE_003B89E0),
                oc371_fake_snd_stop,
                &OC371_PREV_SND_STOP,
            );
            fakes::hook(
                addr_of_mut!(ee::s13::OVERRIDE_003C6158),
                oc371_fake_next_voice_group,
                &OC371_PREV_NEXT_VOICE_GROUP,
            );
            fakes::hook(
                addr_of_mut!(ee::s13::OVERRIDE_003C0C18),
                oc371_fake_group_voice_range,
                &OC371_PREV_GROUP_VOICE_RANGE,
            );
            fakes::hook(
                addr_of_mut!(ee::s13::OVERRIDE_003C72A0),
                oc371_fake_random_range,
                &OC371_PREV_RANDOM_RANGE,
            );
            fakes::hook(
                addr_of_mut!(ee::s13::OVERRIDE_003BC570),
                oc371_fake_midi_to_volume,
                &OC371_PREV_MIDI_TO_VOLUME,
            );
            fakes::hook(
                addr_of_mut!(ee::s13::OVERRIDE_003BC5C8),
                oc371_fake_snd_random,
                &OC371_PREV_SND_RANDOM,
            );
            fakes::hook(
                addr_of_mut!(ee::s13::OVERRIDE_003BA938),
                oc371_fake_calc_pitch,
                &OC371_PREV_CALC_PITCH,
            );
            fakes::hook(
                addr_of_mut!(ee::s13::OVERRIDE_003BA740),
                oc371_fake_calc_send,
                &OC371_PREV_CALC_SEND,
            );
            fakes::hook(
                addr_of_mut!(ee::s13::OVERRIDE_003BA7B0),
                oc371_fake_calc_volume,
                &OC371_PREV_CALC_VOLUME,
            );
            fakes::hook(
                addr_of_mut!(ee::s13::OVERRIDE_003C3EE0),
                oc371_fake_start_voices,
                &OC371_PREV_START_VOICES,
            );
            fakes::hook(
                addr_of_mut!(ee::s13::OVERRIDE_003BA550),
                oc371_fake_channel_release,
                &OC371_PREV_CHANNEL_RELEASE,
            );
            fakes::hook(
                addr_of_mut!(ee::s13::OVERRIDE_003B58A0),
                oc371_fake_snd_lock,
                &OC371_PREV_SND_LOCK,
            );
            fakes::hook(
                addr_of_mut!(ee::s13::OVERRIDE_003B6820),
                oc371_fake_snd_play,
                &OC371_PREV_SND_PLAY,
            );
            fakes::hook(
                addr_of_mut!(ee::s13::OVERRIDE_003B58D8),
                oc371_fake_snd_unlock,
                &OC371_PREV_SND_UNLOCK,
            );
            fakes::hook(
                addr_of_mut!(ee::s08::OVERRIDE_002ACFE0),
                oc371_fake_add_instance,
                &OC371_PREV_ADD_INSTANCE,
            );
            fakes::hook(
                addr_of_mut!(ee::s08::OVERRIDE_002ABCE8),
                oc371_fake_set_bank_sample,
                &OC371_PREV_SET_BANK_SAMPLE,
            );
            fakes::hook(
                addr_of_mut!(ee::s08::OVERRIDE_002ADCA0),
                oc371_fake_add_timer,
                &OC371_PREV_ADD_TIMER,
            );
            fakes::hook(
                addr_of_mut!(ee::s14::OVERRIDE_003DFC08),
                oc371_fake_ring_in_range,
                &OC371_PREV_RING_IN_RANGE,
            );
            fakes::hook(
                addr_of_mut!(ee::s14::OVERRIDE_003DFE18),
                oc371_fake_free_request,
                &OC371_PREV_FREE_REQUEST,
            );
            fakes::hook(
                addr_of_mut!(ee::s14::OVERRIDE_003E0170),
                oc371_fake_on_read,
                &OC371_PREV_ON_READ,
            );
            fakes::hook(
                addr_of_mut!(ee::s14::OVERRIDE_003DD648),
                oc371_fake_queue_read,
                &OC371_PREV_QUEUE_READ,
            );
            fakes::hook(
                addr_of_mut!(ee::s14::OVERRIDE_003DCF70),
                oc371_fake_set_request_callback,
                &OC371_PREV_SET_REQUEST_CALLBACK,
            );
            fakes::hook(
                addr_of_mut!(ee::s13::OVERRIDE_003BB0C8),
                oc371_fake_next_handle_serial,
                &OC371_PREV_NEXT_HANDLE_SERIAL,
            );
            fakes::hook(
                addr_of_mut!(ee::s13::OVERRIDE_003C7388),
                oc371_fake_parse_next_tag,
                &OC371_PREV_PARSE_NEXT_TAG,
            );
            fakes::hook(
                addr_of_mut!(ee::s13::OVERRIDE_003B5F98),
                oc371_fake_fire_events,
                &OC371_PREV_FIRE_EVENTS,
            );
            fakes::hook(
                addr_of_mut!(ee::s13::OVERRIDE_003B8AB8),
                oc371_fake_is_handle_done,
                &OC371_PREV_IS_HANDLE_DONE,
            );
            fakes::hook(
                addr_of_mut!(ee::s13::OVERRIDE_003BA6E8),
                oc371_fake_handle_to_channel,
                &OC371_PREV_HANDLE_TO_CHANNEL,
            );
            fakes::hook(
                addr_of_mut!(ee::s07::OVERRIDE_00288AE0),
                oc371_fake_is_replay_playing,
                &OC371_PREV_IS_REPLAY_PLAYING,
            );
            fakes::hook(
                addr_of_mut!(ee::s07::OVERRIDE_00285D98),
                oc371_fake_find_rider,
                &OC371_PREV_FIND_RIDER,
            );
            fakes::hook(
                addr_of_mut!(ee::s08::OVERRIDE_002AD5F0),
                oc371_fake_stop_handle,
                &OC371_PREV_STOP_HANDLE,
            );
            fakes::hook(
                addr_of_mut!(ee::s01::OVERRIDE_0014DC80),
                oc371_fake_get_be,
                &OC371_PREV_GET_BE,
            );
            fakes::hook(
                addr_of_mut!(ee::s01::OVERRIDE_0014DD58),
                oc371_fake_get_interface,
                &OC371_PREV_GET_INTERFACE,
            );
            fakes::hook(
                addr_of_mut!(ee::s07::OVERRIDE_00291710),
                oc371_fake_surface_sound_type,
                &OC371_PREV_SURFACE_SOUND_TYPE,
            );
            fakes::hook(
                addr_of_mut!(ee::s07::OVERRIDE_00287968),
                oc371_fake_channel_gain_ptr,
                &OC371_PREV_CHANNEL_GAIN_PTR,
            );
            fakes::hook(
                addr_of_mut!(ee::s07::OVERRIDE_00288A20),
                oc371_fake_listener_index,
                &OC371_PREV_LISTENER_INDEX,
            );
            fakes::hook(
                addr_of_mut!(ee::s07::OVERRIDE_00294678),
                oc371_fake_update_air_state,
                &OC371_PREV_UPDATE_AIR_STATE,
            );
            fakes::hook(
                addr_of_mut!(ee::s13::OVERRIDE_003A8A90),
                oc371_fake_alloc_resource,
                &OC371_PREV_ALLOC_RESOURCE,
            );
            fakes::hook(
                addr_of_mut!(ee::s13::OVERRIDE_003A8CD0),
                oc371_fake_resolve_resource,
                &OC371_PREV_RESOLVE_RESOURCE,
            );
            fakes::hook(
                addr_of_mut!(ee::s08::OVERRIDE_0029F0A0),
                oc371_fake_speech_volume_on,
                &OC371_PREV_SPEECH_VOLUME_ON,
            );
            fakes::hook(
                addr_of_mut!(ee::s08::OVERRIDE_002A3FE8),
                oc371_fake_track_group4,
                &OC371_PREV_TRACK_GROUP4,
            );
            fakes::hook(
                addr_of_mut!(ee::s08::OVERRIDE_002B0E28),
                oc371_fake_instance_ready,
                &OC371_PREV_INSTANCE_READY,
            );
            fakes::hook(
                addr_of_mut!(ee::s08::OVERRIDE_0029F330),
                oc371_fake_speech_mask,
                &OC371_PREV_SPEECH_MASK,
            );
            fakes::hook(
                addr_of_mut!(ee::s07::OVERRIDE_00288B40),
                oc371_fake_find_view,
                &OC371_PREV_FIND_VIEW,
            );
            fakes::hook(
                addr_of_mut!(ee::s07::OVERRIDE_0028B1E8),
                oc371_fake_get_be_library,
                &OC371_PREV_GET_BE_LIBRARY,
            );
            fakes::hook(
                addr_of_mut!(ee::s01::OVERRIDE_00144BC0),
                oc371_fake_track_info,
                &OC371_PREV_TRACK_INFO,
            );
            fakes::hook(
                addr_of_mut!(ee::s00::OVERRIDE_00123128),
                oc371_fake_get_character,
                &OC371_PREV_GET_CHARACTER,
            );
            fakes::hook(
                addr_of_mut!(ee::s08::OVERRIDE_002B1458),
                oc371_fake_set_event_context,
                &OC371_PREV_SET_EVENT_CONTEXT,
            );
            fakes::hook(
                addr_of_mut!(ee::s14::OVERRIDE_003D8008),
                oc371_fake_make_id,
                &OC371_PREV_MAKE_ID,
            );
            //@HOOKS@
        }
    }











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





    /// Control block of this module's gated callee fakes (in the machine's
    /// own RAM, away from the pool and the fakes' call log at DATA+0x100000).
    pub(crate) const OC739_CTRL: u32 = DATA + 0x20_0000;

    pub(crate) const OC739_MAGIC: u32 = 0x0739_0739;

    /// Gated fakes for callees with override slots: with the magic word at
    /// `OC739_CTRL` they return the word at `OC739_CTRL + off` in v0; with the
    /// gate off they run what the slot held before.
    macro_rules! oc739_fakes {
        ($($fake:ident = $off:expr, $shard:ident :: $slot:ident / $gen:ident;)*) => {
            $(
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(OC739_CTRL) != OC739_MAGIC {
                        return fakes::fall_back(c, fakes::prev_cell($fake), ee::$shard::$gen);
                    }
                    let v = c.bus.read32(OC739_CTRL + $off);
                    c.g[V0][0] = sx(v);
                    ret(c);
                }
            )*
            pub(crate) fn oc739_install() {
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

    oc739_fakes! {
        oc739_fake_find_rider = 0x04, s07::OVERRIDE_00285D98 / f_00285d98__generated;
        oc739_fake_main_state = 0x08, s00::OVERRIDE_0011FE98 / f_0011fe98__generated;
        oc739_fake_alloc = 0x10, s10::OVERRIDE_00317D70 / f_00317d70__generated;
        oc739_fake_delta_ctor = 0x14, s11::OVERRIDE_00359228 / f_00359228__generated;
        oc739_fake_attach = 0x18, s10::OVERRIDE_002FAE38 / f_002fae38__generated;
        oc739_fake_async_cancel = 0x20, s14::OVERRIDE_003DFAF0 / f_003dfaf0__generated;
        oc739_fake_async_result = 0x24, s14::OVERRIDE_003DF9D8 / f_003df9d8__generated;
        oc739_fake_async_load_into = 0x28, s14::OVERRIDE_003DF748 / f_003df748__generated;
        oc739_fake_async_load = 0x2c, s14::OVERRIDE_003DF690 / f_003df690__generated;
        oc739_fake_strcpy = 0x30, s15::OVERRIDE_004166F4 / f_004166f4__generated;
    }

    pub(crate) fn oc739_gate(c: &mut Cpu) {
        c.bus.write32(OC739_CTRL, OC739_MAGIC);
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











    /// Control word of this module's gated fakes (the fakes only act when
    /// the machine's RAM holds the magic here).
    pub(crate) const OC752_CTRL: u32 = DATA + 0x20_0000;

    pub(crate) const OC752_MAGIC: u32 = 0x4f43_3752;

    /// Per-callee forced results: one word per fake.
    pub(crate) const OC752_FORCE: u32 = DATA + 0x30_0000;

    pub(crate) fn oc752_mail(addr: u32) -> u32 {
        OC752_FORCE + (addr & 0xf_fffc)
    }


    /// The fake callee: logs the call like `fakes::fake_call`, then returns
    /// the forced result of its mailbox (0 = the fake's own pointer) unless
    /// it unwound.
    pub(crate) fn oc752_fake_call(c: &mut Cpu, addr: u32) {
        let ra = c.g[RA][0] as u32;
        let mail = c.bus.read32(oc752_mail(addr));
        fakes::fake_call(c, addr);
        if c.pc == ra && mail != 0 {
            c.g[V0][0] = (mail - 3) as u64;
        }
    }

    macro_rules! oc752_fakes {
        ($(($fake:ident, $prev:ident, $slot:expr, $gen:expr, $addr:expr)),* $(,)?) => {
            $(
                static $prev: AtomicUsize = AtomicUsize::new(0);
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(OC752_CTRL) != OC752_MAGIC {
                        return fakes::fall_back(c, &$prev, $gen);
                    }
                    oc752_fake_call(c, $addr);
                }
            )*
            pub(crate) fn oc752_install_fakes() {
                use std::ptr::addr_of_mut;
                $( fakes::hook(addr_of_mut!($slot), $fake, &$prev); )*
            }
        };
    }

    oc752_fakes!(
        (
            oc752_fake_39fe00,
            OC752_PREV_39FE00,
            ee::s13::OVERRIDE_0039FE00,
            ee::s13::f_0039fe00__generated,
            0x0039_fe00
        ),
        (
            oc752_fake_14dc80,
            OC752_PREV_14DC80,
            ee::s01::OVERRIDE_0014DC80,
            ee::s01::f_0014dc80__generated,
            0x0014_dc80
        ),
        (
            oc752_fake_14dd58,
            OC752_PREV_14DD58,
            ee::s01::OVERRIDE_0014DD58,
            ee::s01::f_0014dd58__generated,
            0x0014_dd58
        ),
        (
            oc752_fake_288ae0,
            OC752_PREV_288AE0,
            ee::s07::OVERRIDE_00288AE0,
            ee::s07::f_00288ae0__generated,
            0x0028_8ae0
        ),
        (
            oc752_fake_287968,
            OC752_PREV_287968,
            ee::s07::OVERRIDE_00287968,
            ee::s07::f_00287968__generated,
            0x0028_7968
        ),
        (
            oc752_fake_2906b8,
            OC752_PREV_2906B8,
            ee::s07::OVERRIDE_002906B8,
            ee::s07::f_002906b8__generated,
            0x0029_06b8
        ),
        (
            oc752_fake_2b49e0,
            OC752_PREV_2B49E0,
            ee::s08::OVERRIDE_002B49E0,
            ee::s08::f_002b49e0__generated,
            0x002b_49e0
        ),
        (
            oc752_fake_2b3d48,
            OC752_PREV_2B3D48,
            ee::s08::OVERRIDE_002B3D48,
            ee::s08::f_002b3d48__generated,
            0x002b_3d48
        ),
        (
            oc752_fake_416210,
            OC752_PREV_416210,
            ee::s15::OVERRIDE_00416210,
            ee::s15::f_00416210__generated,
            0x0041_6210
        ),
    );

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

    /// `SSXAudioSystem_LoadTriggerBank`: the bank record's status (-1, 0, 1,
    /// 2, 7), whether the name equals the current one (strcmp), the old
    /// status paths and the unwinds of its five calls.
    #[test]
    fn ssx_audio_system_load_trigger_bank_matches() {
        oc754_install_fakes();
        fakes::covered(
            ee::s08::f_0029b818__generated,
            ssx_audio_system_load_trigger_bank,
            250,
            &|c, seed| {
                let mut r = machine(c, seed, 0x754a, 4);
                oc754_arm(c);
                c.g[A0][0] = sx(OC754_SYS);
                c.g[A1][0] = sx(OC754_NAME);
                c.g[A2][0] = sx(OC754_REC);
                c.bus.write32(OC754_SYS + 0x118, OC754_MGR);
                c.bus.write32(OC754_MGR, OC754_BANKS_OWNER);
                c.bus.write32(OC754_BANKS_OWNER + 0xacc, OC754_BANK_TABLE);
                let status = [-1i32, 0, 1, 2, 7][(seed % 5) as usize] as u32;
                // `*rec` is set to 3: the record is the fourth, 0x60 bytes each.
                c.bus.write32(OC754_BANK_TABLE + 3 * 0x60, status);
                if (seed / 5) % 2 == 0 {
                    oc754_force_zero(c, 0x0041_65a8);
                }
                c.bus.write8(0x004a_35a8, r.next_u32() as u8);
            },
        );
    }

    /// The gate word of this module's fakes (in each machine's own RAM).
    pub(crate) const OC756_CTRL: u32 = DATA + 0x2f_0000;

    pub(crate) const OC756_MAGIC: u32 = 0x0756_0756;

    /// Base of the fixtures' data (clear of the fakes' call log at DATA+0x100000).
    pub(crate) const OC756_BASE: u32 = DATA + 0x21_0000;

    /// The fake callee: logs the call like `fakes::fake_call`, then, unless it
    /// unwound, returns `mail - 1` when the fixture put `mail` (non-zero) in
    /// the mailbox of this fake (so a fake can return 0).
    pub(crate) fn oc756_fake_call(c: &mut Cpu, addr: u32, idx: u32) {
        let ra = c.g[RA][0] as u32;
        let mail = c.bus.read32(OC756_CTRL + 0x10 + 4 * idx);
        fakes::fake(c, addr, ra);
        if c.pc == ra && mail != 0 {
            c.g[V0][0] = (mail - 1) as u64;
        }
    }

    macro_rules! oc756_fakes {
        ($(($fake:ident, $prev:ident, $slot:expr, $gen:expr, $addr:expr, $idx:expr)),* $(,)?) => {
            $(
                static $prev: AtomicUsize = AtomicUsize::new(0);
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(OC756_CTRL) != OC756_MAGIC {
                        return fakes::fall_back(c, &$prev, $gen);
                    }
                    oc756_fake_call(c, $addr, $idx);
                }
            )*
            pub(crate) fn oc756_install_fakes() {
                use std::ptr::addr_of_mut;
                $( fakes::hook(addr_of_mut!($slot), $fake, &$prev); )*
            }
        };
    }

    oc756_fakes!(
        (
            oc756_fake_set_ascii,
            OC756_PREV_SET_ASCII,
            ee::s13::OVERRIDE_003A0C70,
            ee::s13::f_003a0c70__generated,
            0x003a_0c70,
            0
        ),
        (
            oc756_fake_is_tracked,
            OC756_PREV_IS_TRACKED,
            ee::s08::OVERRIDE_00295028,
            ee::s08::f_00295028__generated,
            0x0029_5028,
            0
        ),
        (
            oc756_fake_memset,
            OC756_PREV_MEMSET,
            ee::s15::OVERRIDE_00416210,
            ee::s15::f_00416210__generated,
            0x0041_6210,
            1
        ),
        (
            oc756_fake_gain_ptr,
            OC756_PREV_GAIN_PTR,
            ee::s07::OVERRIDE_00287968,
            ee::s07::f_00287968__generated,
            0x0028_7968,
            2
        ),
        (
            oc756_fake_listener,
            OC756_PREV_LISTENER,
            ee::s07::OVERRIDE_00288A20,
            ee::s07::f_00288a20__generated,
            0x0028_8a20,
            3
        ),
        (
            oc756_fake_pushed,
            OC756_PREV_PUSHED,
            ee::s07::OVERRIDE_002906B8,
            ee::s07::f_002906b8__generated,
            0x0029_06b8,
            4
        ),
        (
            oc756_fake_track,
            OC756_PREV_TRACK,
            ee::s08::OVERRIDE_00295628,
            ee::s08::f_00295628__generated,
            0x0029_5628,
            5
        ),
        (
            oc756_fake_rider_ctor,
            OC756_PREV_RIDER_CTOR,
            ee::s00::OVERRIDE_0011B698,
            ee::s00::f_0011b698__generated,
            0x0011_b698,
            6
        ),
        (
            oc756_fake_new_named,
            OC756_PREV_NEW_NAMED,
            ee::s10::OVERRIDE_00317E30,
            ee::s10::f_00317e30__generated,
            0x0031_7e30,
            7
        ),
        (
            oc756_fake_reset,
            OC756_PREV_RESET,
            ee::s09::OVERRIDE_002E6640,
            ee::s09::f_002e6640__generated,
            0x002e_6640,
            8
        ),
    );



    // -- SSXAudioSystem_OnStartGateOpen ---------------------------------------




    /// The fakes' gate word (+4: make `EAFile_LoadFile` return 0; +8: `v1`
    /// after the `EAFile_LoadFileEx` fake) and the fixture objects, clear of
    /// the fakes' call log (`DATA + 0x10_0000`) and pointer range
    /// (`0x80_0000..0x84_0000`).
    pub(crate) const OC769_CTRL: u32 = DATA + 0x2f_0000;

    pub(crate) const OC769_MAGIC: u32 = 0x4f43_3736 + 9;

    pub(crate) const OC769_THIS: u32 = DATA + 0x20_0000;

    /// `EAFile_LoadFile` (0x3e1908): the plain fake, but with the control word
    /// at +4 set the file does not load and returns 0.
    pub(crate) static OC769_PREV_3E1908: AtomicUsize = AtomicUsize::new(0);

    pub(crate) fn oc769_fake_3e1908(c: &mut Cpu) {
        if c.bus.read32(OC769_CTRL) != OC769_MAGIC {
            return fakes::fall_back(c, &OC769_PREV_3E1908, ee::s14::f_003e1908__generated);
        }
        let ret = c.g[RA][0] as u32;
        fakes::fake_call(c, 0x003e_1908);
        if c.pc == ret && c.bus.read32(OC769_CTRL + 4) != 0 {
            c.g[V0][0] = 0;
        }
    }

    /// `EAFile_LoadFileEx` (0x3e18c8): the plain fake (its v0 is forced to
    /// the fixture file by the first `LOG_RESULTS` word), with `v1` set to
    /// the control word at +8: `LocStringTable_GetInfo` returns it as the
    /// string count (it reads v1 without setting it).
    pub(crate) static OC769_PREV_3E18C8: AtomicUsize = AtomicUsize::new(0);

    pub(crate) fn oc769_fake_3e18c8(c: &mut Cpu) {
        if c.bus.read32(OC769_CTRL) != OC769_MAGIC {
            return fakes::fall_back(c, &OC769_PREV_3E18C8, ee::s14::f_003e18c8__generated);
        }
        let ret = c.g[RA][0] as u32;
        fakes::fake_call(c, 0x003e_18c8);
        if c.pc == ret {
            c.g[V1][0] = c.bus.read32(OC769_CTRL + 8) as u64;
        }
    }

    pub(crate) fn oc769_install_fakes() {
        use std::ptr::addr_of_mut;
        oc769_install_plain_fakes();
        fakes::hook(
            addr_of_mut!(ee::s14::OVERRIDE_003E1908),
            oc769_fake_3e1908,
            &OC769_PREV_3E1908,
        );
        fakes::hook(
            addr_of_mut!(ee::s14::OVERRIDE_003E18C8),
            oc769_fake_3e18c8,
            &OC769_PREV_3E18C8,
        );
    }

    /// Common start of a fixture: scrambled registers, the fake hooks, the
    /// gate word and the game's gp.
    pub(crate) fn oc769_machine(c: &mut Cpu, seed: u32, calls: u32) -> crate::difftest::Rng {
        let r = machine(c, seed, 0x769, calls);
        c.bus.write32(OC769_CTRL, OC769_MAGIC);
        c.g[GP][0] = GAME_GP as u64;
        r
    }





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

    /// `SSXAudioSystem_LoadGruntBank`: the grunt voice (`0x29f378`, scripted
    /// to 0..11 so the jump table's ten cases and the default are all taken),
    /// `sprintf`, and the real `SndBankMan_LoadBank` (twice) over its gated
    /// callees.
    #[test]
    fn ssx_audio_system_load_grunt_bank_matches() {
        oc777_install_fakes();
        check(
            ee::s08::f_0029f3f8__generated,
            ssx_audio_system_load_grunt_bank,
            72,
            &|c, seed| {
                let mut r = machine(c, seed, 0x777c, 10);
                c.pc = 0x0029_f3f8;
                oc777_gate(c);
                oc777_tables(c);
                let this = OC777_OBJ;
                let music = OC777_OBJ + 0x1000;
                let bank_man = OC777_OBJ + 0x1100;
                c.bus.write32(this + 0x118, music);
                c.bus.write32(music, bank_man);
                c.bus.write32(bank_man + 0xacc, r.next_u32());
                oc777_pat(c, 0x0029_f378, 0xffff_ffff, seed % 12);
                oc777_pat(c, 0x0028_b1d8, 0xffff_ffff, OC777_OBJ + 0x1200);
                oc777_pat(c, 0x0028_b830, r.next_u32() & 3, 0);
                c.bus.write32(OC777_OBJ + 0x1200 + 0x28, r.next_u32());
                c.g[A0][0] = sx(this);
            },
        );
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






    /// The word that arms oc780's callee fakes in a machine's RAM.
    pub(crate) const OC780_CTRL: u32 = DATA + 0x40_0000;

    pub(crate) const OC780_MAGIC: u32 = 0x0780_f4ce;

    /// Arm the gated fakes in this machine.
    pub(crate) fn oc780_arm(c: &mut Cpu) {
        c.bus.write32(OC780_CTRL, OC780_MAGIC);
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


    use crate::difftest::fakes::machine_rt;

    use crate::difftest::SP as STACK;





    pub(crate) const OC1026_CTRL: u32 = DATA + 0xf_0000;

    pub(crate) const OC1026_MAGIC: u32 = 0x1026_c0de;

    /// Nonzero: the `0x288ae0` fake returns 0.
    pub(crate) const OC1026_ZERO_288AE0: u32 = OC1026_CTRL + 4;

    /// A gated fake for one callee slot: logs the call like a missing function.
    macro_rules! oc1026_fake {
        ($fake:ident, $prev:ident, $gen:path, $addr:expr) => {
            static $prev: AtomicUsize = AtomicUsize::new(0);
            fn $fake(c: &mut Cpu) {
                if c.bus.read32(OC1026_CTRL) != OC1026_MAGIC {
                    return fakes::fall_back(c, &$prev, $gen);
                }
                fakes::fake_call(c, $addr);
                if $addr == 0x0028_8ae0 && c.bus.read32(OC1026_ZERO_288AE0) != 0 {
                    c.g[V0][0] = 0;
                }
            }
        };
    }

    oc1026_fake!(
        oc1026_f_288ae0,
        OC1026_P_288AE0,
        ee::s07::f_00288ae0__generated,
        0x0028_8ae0
    );

    oc1026_fake!(
        oc1026_f_285d98,
        OC1026_P_285D98,
        ee::s07::f_00285d98__generated,
        0x0028_5d98
    );

    oc1026_fake!(
        oc1026_f_2da1c0,
        OC1026_P_2DA1C0,
        ee::s09::f_002da1c0__generated,
        0x002d_a1c0
    );

    oc1026_fake!(
        oc1026_f_29e438,
        OC1026_P_29E438,
        ee::s08::f_0029e438__generated,
        0x0029_e438
    );

    oc1026_fake!(
        oc1026_f_287968,
        OC1026_P_287968,
        ee::s07::f_00287968__generated,
        0x0028_7968
    );

    oc1026_fake!(
        oc1026_f_2a9988,
        OC1026_P_2A9988,
        ee::s08::f_002a9988__generated,
        0x002a_9988
    );

    oc1026_fake!(
        oc1026_f_288a20,
        OC1026_P_288A20,
        ee::s07::f_00288a20__generated,
        0x0028_8a20
    );

    oc1026_fake!(
        oc1026_f_2906b8,
        OC1026_P_2906B8,
        ee::s07::f_002906b8__generated,
        0x0029_06b8
    );

    oc1026_fake!(
        oc1026_f_2ad5f0,
        OC1026_P_2AD5F0,
        ee::s08::f_002ad5f0__generated,
        0x002a_d5f0
    );

    pub(crate) fn oc1026_gate(c: &mut Cpu) {
        use std::ptr::addr_of_mut;
        fakes::hook(
            addr_of_mut!(ee::s07::OVERRIDE_00288AE0),
            oc1026_f_288ae0,
            &OC1026_P_288AE0,
        );
        fakes::hook(
            addr_of_mut!(ee::s07::OVERRIDE_00285D98),
            oc1026_f_285d98,
            &OC1026_P_285D98,
        );
        fakes::hook(
            addr_of_mut!(ee::s09::OVERRIDE_002DA1C0),
            oc1026_f_2da1c0,
            &OC1026_P_2DA1C0,
        );
        fakes::hook(
            addr_of_mut!(ee::s08::OVERRIDE_0029E438),
            oc1026_f_29e438,
            &OC1026_P_29E438,
        );
        fakes::hook(
            addr_of_mut!(ee::s07::OVERRIDE_00287968),
            oc1026_f_287968,
            &OC1026_P_287968,
        );
        fakes::hook(
            addr_of_mut!(ee::s08::OVERRIDE_002A9988),
            oc1026_f_2a9988,
            &OC1026_P_2A9988,
        );
        fakes::hook(
            addr_of_mut!(ee::s07::OVERRIDE_00288A20),
            oc1026_f_288a20,
            &OC1026_P_288A20,
        );
        fakes::hook(
            addr_of_mut!(ee::s07::OVERRIDE_002906B8),
            oc1026_f_2906b8,
            &OC1026_P_2906B8,
        );
        fakes::hook(
            addr_of_mut!(ee::s08::OVERRIDE_002AD5F0),
            oc1026_f_2ad5f0,
            &OC1026_P_2AD5F0,
        );
        c.bus.write32(OC1026_CTRL, OC1026_MAGIC);
    }

    /// Avalanche audio instance with its bank, in all arms: first user (4
    /// volume-byte cases, `0x288ae0` zero or not, 0..2 earlier voices), a
    /// later user (count only), the last user stopping (vtable call + clearing
    /// loop) and a non-last release.
    #[test]
    fn ssx_audio_system_set_avalanche_sound_matches() {
        const SELF: u32 = DATA + 0x1000;
        const BANK: u32 = DATA + 0x9000;
        const P118: u32 = DATA + 0x8f00;
        const FP: u32 = DATA + 0xc000;
        const VT: u32 = DATA + 0xd000;
        const VT2: u32 = DATA + 0xd800;
        const VEC: u32 = DATA + 0xe000;
        fakes::covered(
            ee::s08::f_0029def0__generated,
            ssx_audio_system_set_avalanche_sound,
            300,
            &|c, seed| {
                let mut r = machine(c, seed, 0x29def0, 10);
                oc1026_gate(c);
                c.bus.write32(OC1026_ZERO_288AE0, (seed / 2) % 2);
                // The self object: bank, sub-player arrays, bank-pointer cell.
                c.bus.write32(SELF, BANK);
                c.bus.write32(SELF + 4, DATA + 0xa000);
                c.bus.write32(SELF + 8, DATA + 0xa100);
                c.bus.write32(SELF + 0x118, P118);
                c.bus.write32(P118, BANK);
                c.bus.write32(SELF + 0x6038, r.next_u32());
                c.bus.write32(SELF + 0x5ff4, r.next_u32());
                // Bank: voice count and the per-voice arrays.
                let count = seed % 3;
                c.bus.write32(BANK + 0x1f4, count);
                let s1 = BANK + 0x1d8;
                let tables = [
                    (0x20, 0xb000),
                    (0x34, 0xb100),
                    (0x38, 0xb200),
                    (0x3c, 0xb300),
                    (0x40, 0xb400),
                    (0x60, 0xb500),
                    (0x64, 0xb600),
                    (0x68, 0xb700),
                    (0x6c, 0xb800),
                    (0x70, 0xb900),
                    (0x74, 0xba00),
                    (0x78, 0xbb00),
                    (0x7c, 0xbc00),
                    (0x80, 0xbd00),
                    (0x84, 0xbe00),
                ];
                for (off, at) in tables {
                    c.bus.write32(s1 + off, DATA + at);
                }
                // Voice parameters template at bank+0x1dc.. and the volume byte.
                for k in 0..6 {
                    c.bus.write32(BANK + 0x1dc + 4 * k, r.next_u32());
                }
                let volume = [0x7fu8, 0xfb, 40, 0][((seed / 3) % 4) as usize];
                c.bus.write8(DATA + 0xb000 + 0x18 * (count + 1), volume);
                c.bus.write32(DATA + 0xa000 + 4 * (count + 1), r.next_u32());
                // The listener object: vtable slots 0x28 (position) and 0x38.
                c.bus.write32(FP + 0x6c0, VT);
                for (i, off) in [0x28u32, 0x38].into_iter().enumerate() {
                    let delta = (r.next_u32() as i16 as i32 & !3) as u32;
                    c.bus.write16(VT + off, delta as u16);
                    c.bus.write32(VT + off + 4, FAKE + 0x10 * i as u32);
                }
                for k in 0..3 {
                    c.bus.write32(VEC + 4 * k, r.f32(100.0));
                }
                c.bus.write32(LOG_RESULTS + 4, FP);
                c.bus.write32(LOG_RESULTS + 12, VEC);
                // Stop path: the bank's callback table.
                c.bus.write32(BANK + 0xab0, VT2);
                c.bus
                    .write16(VT2 + 0x18, (r.next_u32() as i16 as i32 & !3) as u16);
                c.bus.write32(VT2 + 0x1c, FAKE + 0x20);
                // D_004A36D0: the 8-byte constant copied into the voice.
                c.bus.write32(0x004a_36d0, r.next_u32());
                c.bus.write32(0x004a_36d4, r.next_u32());
                let (on, users) = match seed % 6 {
                    0 | 1 | 5 => (1 + r.next_u32() % 3, 0),
                    2 => (1, 3),
                    3 => (0, 1),
                    _ => (0, 5),
                };
                c.bus.write32(SELF + 0x6040, users);
                c.g[A0][0] = SELF as u64;
                c.g[A1][0] = on as u64;
                c.pc = 0x0029_def0;
            },
        );
    }

    // ------------------------------------------------ OnDelayedSound






















    macro_rules! oc1029_hooks {
        ($($slot:path => $addr:literal),* $(,)?) => {

        };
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
































    #[test]
    fn ssxaudio_avalanche_sound_callback_matches() {
        check(
            ssx3_ee::s08::f_0029e4a0__generated,
            ssxaudio_avalanche_sound_callback,
            200,
            &|c, seed| {
                let mut r = machine_rt(c, seed, 0x29e4_a0, 0);
                elf_image(c);
                let avalanche = DATA + 0x2000;
                let inst = DATA + 0x3000;
                c.g[A0][0] = avalanche as u64;
                c.g[A1][0] = inst as u64;
                c.bus.write32(avalanche + 0x6070, r.next_u32() % 4);
                c.bus.write32(avalanche + 0x6050, r.next_u32());
                c.bus.write32(avalanche + 0x6060, r.next_u32());
                let rec = DATA + 0x3800;
                c.bus.write32(rec + 0x78, r.next_u32() % 4);
                c.bus.write16(rec + 0x28, (r.next_u32() & 0xf) as u16);
                c.bus.write32(rec + 0x2c, FAKE + 0x30);
                c.bus.write32(avalanche + 0x6c0, rec);
                c.bus.write32(GAME_GP + 0x173c, FAKE + 0x20);
            },
        );
    }












    /// The crowd object (`self`) of the stream callback and the monitor.
    pub(crate) const CROWD: u32 = DATA + 0x1000;

    pub(crate) const MONITOR: u32 = DATA + 0x2000;











    /// The stream callback: the status array is at the callee's `sp`
    /// (`SP - 0x40`). `requeststatus` is the fake's second call (index 1) and
    /// its forced result is a non-negative status (0 keeps the fake's hash).
    pub(crate) fn stream_setup(c: &mut Cpu, seed: u32, salt: u64) {
        let _ = machine(c, seed, salt, 4);
        c.g[A0][0] = sx(CROWD);
        c.g[A1][0] = sx(MONITOR);
        c.bus.write32(MONITOR + 0x1c, DATA + 0x3000);
        // No voices: the play call returns at once.
        c.bus.write32(CROWD + 0x18, 0);
        c.bus
            .write32(STACK - 0x40, [3u32, 2, 0, 3][seed as usize % 4]);
        c.bus
            .write32(LOG_RESULTS + 4, [0u32, 1, 0x7fff_0000][seed as usize % 3]);
    }




    #[test]
    fn ssx_audio_system_crowd_stream_done_callback_matches() {
        check(
            ee::s08::f_002a3aa0__generated,
            ssx_audio_system_crowd_stream_done_callback,
            120,
            &|c, seed| stream_setup(c, seed, 0x2a3aa0),
        );
    }


    pub(crate) const OC1075_THIS: u32 = DATA + 0x1000;

    pub(crate) const OC1075_BASE: u32 = DATA + 0x2000;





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
