//! `src/sound/ssxaudio.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).



use crate::call::call_ptr;
use crate::call::guest;

use crate::call::Callee;


use crate::events::back_edge_unwinds;
use crate::events::deliver_event_here;
use crate::events::event_due;

use ssx3_ee as ee;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;

use ssx3_ee_rt::funcs::GuestFn;





use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    (
        0x0028_5fb0,
        ssx_audio_system_load_front_end_audio,
        "SSXAudioSystem_LoadFrontEndAudio",
    ),
    
    
    
    (
        0x0028_9520,
        ssx_audio_system_load_playlist,
        "SSXAudioSystem_LoadPlaylist",
    ),
    
    
    (
        0x0028_62a8,
        ssx_audio_system_load_world_audio,
        "SSXAudioSystem_LoadWorldAudio",
    ),
    (
        0x0028_7fc8,
        ssx_audio_system_load_volume_config,
        "SSXAudioSystem_LoadVolumeConfig",
    ),
    
    (
        0x0028_9470,
        ssx_audio_system_read_playlist_names,
        "SSXAudioSystem_ReadPlaylistNames",
    ),
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
    
];

/// gp-relative `.lit4` constants.
pub(crate) mod pan_k {











}

// ---------------------------------------------------------------------------
// Callees.

pub(crate) mod callee {


















}

/// The audio app / view objects: `world + 0x84` is the audio system, its
/// `+0x84` the app, and the app's `+0x10` the view count.
pub(crate) mod audio {

}

// ---------------------------------------------------------------------------
// SSXAudioSystem_UpdateFade (0x287c48).

/// The fade state of an `sSaMix7C48` (offsets from the object).
pub(crate) mod fade {}

/// Cross-shard direct calls the generator emitted as `call_indirect`.
pub(crate) mod addr {


}

/// `GetHashValue32` (0x317670) and the UI object lookups, which the generator
/// emitted as cross-shard `call_indirect`s.
pub(crate) mod table_callee {



}

/// Cross-shard direct calls the generator emitted as `call_indirect`.
pub(crate) mod table {


}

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











pub(crate) mod audio_fade {















}



// ---------------------------------------- SSXAudioSystem_UpdateSpeechDucking




pub(crate) mod mix_ramp {







}







// ---------------------------------------------------------------------------
// 0x00288a20 SSXAudioSystem_GetRiderListenerIndex






// ---------------------------------------------------------------------------
// SSXAudioSystem_IsAnyViewInRange (0x288c08)








// ------------------------------------------------ SSXAudioSystem_GetViewPos




// ------------------------------------------ SSXAudioSystem_StopByCallback




// ---------------------------------------------------------------------------
// SSXAudioSystem_PlayStream
// ---------------------------------------------------------------------------








/// `void SSXAudioSystem_LoadFrontEndAudio(SSXAudioSystem* this)` (0x285fb0,
/// frame 0xa20; the reference's `cSSXAudio_FrontEndLoad`): sets up the channel
/// gains and audio mode 1, opens the audio ini (`IniParser_ctor`, 0x2a77f8,
/// path from `gp+0x464`). It scans the `GLOBAL` section for its `BASEPATH`
/// (loop 1, `strcpy` of it), then the `FE` section: for each key equal to
/// `MAIN` (`strcasecmp`) it formats `%s%s%s.b` and loads that bank
/// synchronously (`SndBankMan_LoadBank`, slot 0). Then it ducks to the stream
/// (`SetFadeMode(3, 0.5, 1.0)`), sets the channel gain through the music
/// system's vtable entry 2 (`charsel`), sends message 301 (`0x2b49c0`), stores
/// 10 at +0x6290 and the radio mode at +0x6090, resumes the audio and
/// destroys the parser. Both key loops are native loops with the event check
/// at the back edge; a resume at a block head (`c.pc != entry`) falls back to
/// the generated dispatcher.
pub fn ssx_audio_system_load_front_end_audio(c: &mut Cpu) {
    if c.pc != 0x0028_5fb0 {
        return ssx_audio_system_load_front_end_audio_resume(c);
    }
    guest(c, |c| {
        c.cycles += 28;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0xa20));
        c.g[A1][0] = 0u64;
        c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x9e0));
        c.g[S3][0] = c.g[A0][0];
        c.sq(16, (c.g[SP][0] as u32).wrapping_add(0xa10));
        c.sq(21, (c.g[SP][0] as u32).wrapping_add(0x9c0));
        c.sq(17, (c.g[SP][0] as u32).wrapping_add(0xa00));
        c.g[S0][0] = 0x4a0000;
        c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x9f0));
        c.sq(20, (c.g[SP][0] as u32).wrapping_add(0x9d0));
        c.sd((c.g[SP][0] as u32).wrapping_add(0x9b0), c.g[RA][0]);
        c.g[RA][0] = sx(0x00285fe4);
        c.g[S5][0] = 0x4a0000;
        call_ptr(c, 0x00288d18, 0x00285fe4)?;
        c.g[A0][0] = c.g[S3][0];
        c.g[RA][0] = sx(0x00285ff0);
        c.g[A1][0] = 0x1;
        call_ptr(c, 0x00285be0, 0x00285ff0)?;
        c.g[A1][0] = c.lw((c.g[GP][0] as u32).wrapping_add(0x464));
        c.g[A0][0] = c.g[SP][0];
        c.g[RA][0] = sx(0x00286000);
        c.g[A2][0] = 0x100;
        call_ptr(c, 0x002a77f8, 0x00286000)?;
        c.g[V1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x4));
        c.g[A1][0] = 0x4a0000;
        c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x3570));
        c.g[A0][0] = c.g[SP][0];
        c.g[RA][0] = sx(0x00286018);
        c.sw((c.g[SP][0] as u32).wrapping_add(0x8), c.g[V1][0]);
        call_ptr(c, 0x002a7bf8, 0x00286018)?;
        let t = c.g[V0][0] == 0u64;
        c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x4));
        'b_286054: {
            if t {
                break 'b_286054;
            }
            c.cycles += 2;
            'l_286044: loop {
                c.cycles += 4;
                c.g[RA][0] = sx(0x0028604c);
                c.g[A0][0] = c.g[SP][0];
                call_ptr(c, 0x002a7f90, 0x0028604c)?;
                let t = c.g[V0][0] == 0u64;
                c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x4));
                if !t {
                    break 'l_286044;
                }
                if event_due(c) {
                    deliver_event_here(c, 0x00286028);
                }
                c.cycles += 7;
                c.g[RA][0] = sx(0x00286030);
                c.g[A0][0] = c.g[SP][0];
                call_ptr(c, 0x002a7da0, 0x00286030)?;
                c.g[A1][0] = 0x480000;
                c.g[A0][0] = c.g[SP][0];
                c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x28c0));
                c.g[RA][0] = sx(0x00286044);
                c.g[A2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x810));
                call_ptr(c, 0x002a7ff8, 0x00286044)?;
            }
        }
        c.cycles += 7;
        c.g[A1][0] = sx((c.g[S0][0] as u32).wrapping_add(0x3578));
        c.g[A0][0] = c.g[SP][0];
        c.g[S4][0] = sx((c.g[S3][0] as u32).wrapping_add(0x118));
        c.g[RA][0] = sx(0x00286068);
        c.sw((c.g[SP][0] as u32).wrapping_add(0x8), c.g[V0][0]);
        call_ptr(c, 0x002a7bf8, 0x00286068)?;
        let t = c.g[V0][0] == 0u64;
        'b_286120: {
            if t {
                break 'b_286120;
            }
            c.cycles += 6;
            c.g[S0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x890));
            c.g[A1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x810));
            c.g[RA][0] = sx(0x00286080);
            c.g[A0][0] = c.g[S0][0];
            call_ptr(c, 0x004166f4, 0x00286080)?;
            c.g[S2][0] = c.g[S0][0];
            'l_286110: loop {
                c.cycles += 4;
                c.g[RA][0] = sx(0x00286118);
                c.g[A0][0] = c.g[SP][0];
                call_ptr(c, 0x002a7f90, 0x00286118)?;
                let t = c.g[V0][0] == 0u64;
                if !t {
                    break 'l_286110;
                }
                if event_due(c) {
                    deliver_event_here(c, 0x00286088);
                }
                c.cycles += 15;
                c.g[RA][0] = sx(0x00286090);
                c.g[A0][0] = c.g[SP][0];
                call_ptr(c, 0x002a7da0, 0x00286090)?;
                c.g[A1][0] = 0x480000;
                c.g[S0][0] = c.g[V0][0];
                c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x28c0));
                c.g[A0][0] = c.g[SP][0];
                c.g[RA][0] = sx(0x002860a8);
                c.g[A2][0] = c.g[S2][0];
                call_ptr(c, 0x002a7ff8, 0x002860a8)?;
                c.g[V1][0] = 0x4a0000;
                c.g[A0][0] = c.g[S0][0];
                c.g[S1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x3580));
                c.g[RA][0] = sx(0x002860bc);
                c.g[A1][0] = c.g[S1][0];
                call_ptr(c, 0x0041aa88, 0x002860bc)?;
                let t = c.g[V0][0] != 0u64;
                c.g[A1][0] = c.g[S1][0];
                if !t {
                    c.cycles += 19;
                    c.g[S0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x910));
                    c.g[A0][0] = c.g[SP][0];
                    c.g[RA][0] = sx(0x002860d4);
                    c.g[A2][0] = c.g[S0][0];
                    call_ptr(c, 0x002a7ff8, 0x002860d4)?;
                    c.g[S1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x970));
                    c.g[A1][0] = 0x4a0000;
                    c.g[A2][0] = 0x4a0000;
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x3588));
                    c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_add(0x3590));
                    c.g[A0][0] = c.g[S1][0];
                    c.g[A3][0] = c.g[S2][0];
                    c.g[RA][0] = sx(0x002860f8);
                    c.g[T0][0] = c.g[S0][0];
                    call_ptr(c, 0x00417828, 0x002860f8)?;
                    c.g[V1][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0x118));
                    c.g[A2][0] = c.g[S1][0];
                    c.g[A1][0] = 0u64;
                    c.g[A3][0] = 0u64;
                    c.g[RA][0] = sx(0x00286110);
                    c.g[A0][0] = c.lw(c.g[V1][0] as u32);
                    call_ptr(c, 0x0028bc58, 0x00286110)?;
                }
            }
        }
        c.cycles += 43;
        c.g[AT][0] = 0x3f000000;
        c.mtc1(1, 12);
        c.g[A0][0] = c.g[S3][0];
        c.g[AT][0] = 0x3f800000;
        c.mtc1(1, 13);
        c.g[A1][0] = 0x3;
        c.g[RA][0] = sx(0x00286140);
        c.g[S2][0] = sx((c.g[S5][0] as u32).wrapping_add(0x3598));
        call_ptr(c, 0x00287f00, 0x00286140)?;
        c.g[S1][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0x5558));
        c.g[A0][0] = c.g[S3][0];
        c.g[A1][0] = 0x1;
        c.g[A2][0] = 0u64;
        c.g[S0][0] = c.lh((c.g[S1][0] as u32).wrapping_add(0x10));
        c.g[RA][0] = sx(0x0028615c);
        c.g[S0][0] = sx((c.g[S4][0] as u32).wrapping_add(c.g[S0][0] as u32));
        call_ptr(c, 0x00287968, 0x0028615c)?;
        c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x14));
        c.g[A3][0] = c.g[V0][0];
        c.g[A2][0] = 0xc;
        c.g[T0][0] = 0x1;
        c.g[A0][0] = c.g[S0][0];
        let t = c.g[V1][0] as u32;
        c.g[RA][0] = sx(0x00286178);
        c.g[A1][0] = c.g[S2][0];
        call_ptr(c, t, 0x00286178)?;
        c.g[A0][0] = c.g[S4][0];
        c.g[RA][0] = sx(0x00286184);
        c.g[A1][0] = 0x12d;
        call_ptr(c, 0x002b49c0, 0x00286184)?;
        c.g[V1][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0x608c));
        c.g[V0][0] = 0xa;
        c.g[A0][0] = c.g[S3][0];
        c.sw((c.g[S3][0] as u32).wrapping_add(0x6290), c.g[V0][0]);
        c.g[RA][0] = sx(0x0028619c);
        c.sw((c.g[S3][0] as u32).wrapping_add(0x6090), c.g[V1][0]);
        call_ptr(c, 0x00289bb8, 0x0028619c)?;
        c.g[A0][0] = c.g[SP][0];
        c.g[RA][0] = sx(0x002861a8);
        c.g[A1][0] = 0x2;
        call_ptr(c, 0x002a7890, 0x002861a8)?;
        c.lq(16, (c.g[SP][0] as u32).wrapping_add(0xa10));
        c.lq(17, (c.g[SP][0] as u32).wrapping_add(0xa00));
        c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x9f0));
        c.lq(19, (c.g[SP][0] as u32).wrapping_add(0x9e0));
        c.lq(20, (c.g[SP][0] as u32).wrapping_add(0x9d0));
        c.lq(21, (c.g[SP][0] as u32).wrapping_add(0x9c0));
        c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x9b0));
        let t = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0xa20));
        c.pc = t;
        return Ok(());
    });
}

/// Native resume of `ssx_audio_system_load_front_end_audio` (converted from the `generated` body): any entry
/// other than 0x00285fb0, after an unwound callee or event.
#[allow(
    unreachable_code,
    unused_assignments,
    unused_labels,
    unused_mut,
    unused_variables
)]
fn ssx_audio_system_load_front_end_audio_resume(c: &mut Cpu) {
    guest(c, |c| {
        let mut pc: u32 = c.pc;
        loop {
            match pc {
                0x00285fb0 => {
                    c.cycles += 28;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0xa20));
                    c.g[A1][0] = 0u64;
                    c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x9e0));
                    c.g[S3][0] = c.g[A0][0];
                    c.sq(16, (c.g[SP][0] as u32).wrapping_add(0xa10));
                    c.sq(21, (c.g[SP][0] as u32).wrapping_add(0x9c0));
                    c.sq(17, (c.g[SP][0] as u32).wrapping_add(0xa00));
                    c.g[S0][0] = 0x4a0000;
                    c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x9f0));
                    c.sq(20, (c.g[SP][0] as u32).wrapping_add(0x9d0));
                    c.sd((c.g[SP][0] as u32).wrapping_add(0x9b0), c.g[RA][0]);
                    c.g[RA][0] = sx(0x00285fe4);
                    c.g[S5][0] = 0x4a0000;
                    Callee {
                        addr: 0x00288d18,
                        f: ee::s07::SSXAudioSystem_SetupChannelGains,
                    }
                    .call(c, 0x00285fe4)?;
                    c.g[A0][0] = c.g[S3][0];
                    c.g[RA][0] = sx(0x00285ff0);
                    c.g[A1][0] = 0x1;
                    Callee {
                        addr: 0x00285be0,
                        f: ee::s07::SSXAudioSystem_SetMode,
                    }
                    .call(c, 0x00285ff0)?;
                    c.g[A1][0] = c.lw((c.g[GP][0] as u32).wrapping_add(0x464));
                    c.g[A0][0] = c.g[SP][0];
                    c.g[RA][0] = sx(0x00286000);
                    c.g[A2][0] = 0x100;
                    call_ptr(c, 0x002a77f8, 0x00286000)?;
                    c.g[V1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x4));
                    c.g[A1][0] = 0x4a0000;
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x3570));
                    c.g[A0][0] = c.g[SP][0];
                    c.g[RA][0] = sx(0x00286018);
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x8), c.g[V1][0]);
                    call_ptr(c, 0x002a7bf8, 0x00286018)?;
                    let t = c.g[V0][0] == 0u64;
                    c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x4));
                    if t {
                        pc = 0x00286054;
                        continue;
                    }
                    pc = 0x00286020;
                    continue;
                }
                0x00286020 => {
                    c.cycles += 2;
                    let t = true;

                    if t {
                        pc = 0x00286044;
                        continue;
                    }
                    pc = 0x00286028;
                    continue;
                }
                0x00286028 => {
                    c.cycles += 7;
                    c.g[RA][0] = sx(0x00286030);
                    c.g[A0][0] = c.g[SP][0];
                    call_ptr(c, 0x002a7da0, 0x00286030)?;
                    c.g[A1][0] = 0x480000;
                    c.g[A0][0] = c.g[SP][0];
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x28c0));
                    c.g[RA][0] = sx(0x00286044);
                    c.g[A2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x810));
                    call_ptr(c, 0x002a7ff8, 0x00286044)?;
                    pc = 0x00286044;
                    continue;
                }
                0x00286044 => {
                    c.cycles += 4;
                    c.g[RA][0] = sx(0x0028604c);
                    c.g[A0][0] = c.g[SP][0];
                    call_ptr(c, 0x002a7f90, 0x0028604c)?;
                    let t = c.g[V0][0] == 0u64;
                    c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x4));
                    if t {
                        if back_edge_unwinds(c, 0x00286028) {
                            return Ok(());
                        }
                        pc = 0x00286028;
                        continue;
                    }
                    pc = 0x00286054;
                    continue;
                }
                0x00286054 => {
                    c.cycles += 7;
                    c.g[A1][0] = sx((c.g[S0][0] as u32).wrapping_add(0x3578));
                    c.g[A0][0] = c.g[SP][0];
                    c.g[S4][0] = sx((c.g[S3][0] as u32).wrapping_add(0x118));
                    c.g[RA][0] = sx(0x00286068);
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x8), c.g[V0][0]);
                    call_ptr(c, 0x002a7bf8, 0x00286068)?;
                    let t = c.g[V0][0] == 0u64;

                    if t {
                        pc = 0x00286120;
                        continue;
                    }
                    pc = 0x00286070;
                    continue;
                }
                0x00286070 => {
                    c.cycles += 6;
                    c.g[S0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x890));
                    c.g[A1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x810));
                    c.g[RA][0] = sx(0x00286080);
                    c.g[A0][0] = c.g[S0][0];
                    call_ptr(c, 0x004166f4, 0x00286080)?;
                    let t = true;
                    c.g[S2][0] = c.g[S0][0];
                    if t {
                        pc = 0x00286110;
                        continue;
                    }
                    pc = 0x00286088;
                    continue;
                }
                0x00286088 => {
                    c.cycles += 15;
                    c.g[RA][0] = sx(0x00286090);
                    c.g[A0][0] = c.g[SP][0];
                    call_ptr(c, 0x002a7da0, 0x00286090)?;
                    c.g[A1][0] = 0x480000;
                    c.g[S0][0] = c.g[V0][0];
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x28c0));
                    c.g[A0][0] = c.g[SP][0];
                    c.g[RA][0] = sx(0x002860a8);
                    c.g[A2][0] = c.g[S2][0];
                    call_ptr(c, 0x002a7ff8, 0x002860a8)?;
                    c.g[V1][0] = 0x4a0000;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[S1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x3580));
                    c.g[RA][0] = sx(0x002860bc);
                    c.g[A1][0] = c.g[S1][0];
                    call_ptr(c, 0x0041aa88, 0x002860bc)?;
                    let t = c.g[V0][0] != 0u64;
                    c.g[A1][0] = c.g[S1][0];
                    if t {
                        pc = 0x00286110;
                        continue;
                    }
                    pc = 0x002860c4;
                    continue;
                }
                0x002860c4 => {
                    c.cycles += 19;
                    c.g[S0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x910));
                    c.g[A0][0] = c.g[SP][0];
                    c.g[RA][0] = sx(0x002860d4);
                    c.g[A2][0] = c.g[S0][0];
                    call_ptr(c, 0x002a7ff8, 0x002860d4)?;
                    c.g[S1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x970));
                    c.g[A1][0] = 0x4a0000;
                    c.g[A2][0] = 0x4a0000;
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x3588));
                    c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_add(0x3590));
                    c.g[A0][0] = c.g[S1][0];
                    c.g[A3][0] = c.g[S2][0];
                    c.g[RA][0] = sx(0x002860f8);
                    c.g[T0][0] = c.g[S0][0];
                    call_ptr(c, 0x00417828, 0x002860f8)?;
                    c.g[V1][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0x118));
                    c.g[A2][0] = c.g[S1][0];
                    c.g[A1][0] = 0u64;
                    c.g[A3][0] = 0u64;
                    c.g[RA][0] = sx(0x00286110);
                    c.g[A0][0] = c.lw(c.g[V1][0] as u32);
                    Callee {
                        addr: 0x0028bc58,
                        f: ee::s07::SndBankMan_LoadBank,
                    }
                    .call(c, 0x00286110)?;
                    pc = 0x00286110;
                    continue;
                }
                0x00286110 => {
                    c.cycles += 4;
                    c.g[RA][0] = sx(0x00286118);
                    c.g[A0][0] = c.g[SP][0];
                    call_ptr(c, 0x002a7f90, 0x00286118)?;
                    let t = c.g[V0][0] == 0u64;

                    if t {
                        if back_edge_unwinds(c, 0x00286088) {
                            return Ok(());
                        }
                        pc = 0x00286088;
                        continue;
                    }
                    pc = 0x00286120;
                    continue;
                }
                0x00286120 => {
                    c.cycles += 43;
                    c.g[AT][0] = 0x3f000000;
                    c.mtc1(1, 12);
                    c.g[A0][0] = c.g[S3][0];
                    c.g[AT][0] = 0x3f800000;
                    c.mtc1(1, 13);
                    c.g[A1][0] = 0x3;
                    c.g[RA][0] = sx(0x00286140);
                    c.g[S2][0] = sx((c.g[S5][0] as u32).wrapping_add(0x3598));
                    Callee {
                        addr: 0x00287f00,
                        f: ee::s07::SSXAudioSystem_SetFadeMode,
                    }
                    .call(c, 0x00286140)?;
                    c.g[S1][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0x5558));
                    c.g[A0][0] = c.g[S3][0];
                    c.g[A1][0] = 0x1;
                    c.g[A2][0] = 0u64;
                    c.g[S0][0] = c.lh((c.g[S1][0] as u32).wrapping_add(0x10));
                    c.g[RA][0] = sx(0x0028615c);
                    c.g[S0][0] = sx((c.g[S4][0] as u32).wrapping_add(c.g[S0][0] as u32));
                    Callee {
                        addr: 0x00287968,
                        f: ee::s07::SSXAudioSystem_GetChannelGainPtr,
                    }
                    .call(c, 0x0028615c)?;
                    c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x14));
                    c.g[A3][0] = c.g[V0][0];
                    c.g[A2][0] = 0xc;
                    c.g[T0][0] = 0x1;
                    c.g[A0][0] = c.g[S0][0];
                    let t = c.g[V1][0] as u32;
                    c.g[RA][0] = sx(0x00286178);
                    c.g[A1][0] = c.g[S2][0];
                    call_ptr(c, t, 0x00286178)?;
                    c.g[A0][0] = c.g[S4][0];
                    c.g[RA][0] = sx(0x00286184);
                    c.g[A1][0] = 0x12d;
                    call_ptr(c, 0x002b49c0, 0x00286184)?;
                    c.g[V1][0] = c.lw((c.g[S3][0] as u32).wrapping_add(0x608c));
                    c.g[V0][0] = 0xa;
                    c.g[A0][0] = c.g[S3][0];
                    c.sw((c.g[S3][0] as u32).wrapping_add(0x6290), c.g[V0][0]);
                    c.g[RA][0] = sx(0x0028619c);
                    c.sw((c.g[S3][0] as u32).wrapping_add(0x6090), c.g[V1][0]);
                    Callee {
                        addr: 0x00289bb8,
                        f: ee::s07::SSXAudioSystem_ResumeGameAudio,
                    }
                    .call(c, 0x0028619c)?;
                    c.g[A0][0] = c.g[SP][0];
                    c.g[RA][0] = sx(0x002861a8);
                    c.g[A1][0] = 0x2;
                    call_ptr(c, 0x002a7890, 0x002861a8)?;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0xa10));
                    c.lq(17, (c.g[SP][0] as u32).wrapping_add(0xa00));
                    c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x9f0));
                    c.lq(19, (c.g[SP][0] as u32).wrapping_add(0x9e0));
                    c.lq(20, (c.g[SP][0] as u32).wrapping_add(0x9d0));
                    c.lq(21, (c.g[SP][0] as u32).wrapping_add(0x9c0));
                    c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x9b0));
                    let t = c.g[RA][0] as u32;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0xa20));
                    c.pc = t;
                    return Ok(());
                }
                _ => {
                    c.jump_out(pc, 0x00285fb0, 0x002861cc);
                    return Ok(());
                }
            }
        }
    });
}

/// `void SSXAudioSystem_LoadPlaylist(SSXAudioSystem* this, const char* name)` (0x289520).
///
/// Clears the music system (`this + 0x118`), parses the playlist file's
/// section `name` and adds every `SONG` key to it (`func_002B3EE8`), then
/// stores the playlist's index among the 20 names (`+0x60a4`, 16 bytes each;
/// 20 when not found) at `+0x6238`, finishes the music system, copies its
/// active map (`+0x510 -> +0x518`) and destroys the parser.
pub fn ssx_audio_system_load_playlist(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 21;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x8b0));
        c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x880));
        c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x8a0));
        c.g[S2][0] = c.g[A0][0];
        c.sq(20, (c.g[SP][0] as u32).wrapping_add(0x860));
        c.g[S0][0] = sx((c.g[S2][0] as u32).wrapping_add(0x118));
        c.g[S4][0] = c.g[A1][0];
        c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x890));
        c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x870));
        c.sd((c.g[SP][0] as u32).wrapping_add(0x850), c.g[RA][0]);
        c.g[A0][0] = c.g[S0][0];
        call_ptr(c, 0x002b3eb0, 0x00289550)?;
        c.g[A1][0] = c.lw((c.g[GP][0] as u32).wrapping_add(0x46c));
        c.g[A0][0] = c.g[SP][0];
        c.g[A2][0] = 0x100;
        call_ptr(c, 0x002a77f8, 0x00289560)?;
        c.g[A0][0] = c.g[SP][0];
        c.g[A1][0] = c.g[S4][0];
        call_ptr(c, 0x002a7c68, 0x0028956c)?;
        let not_found = c.g[V0][0] == 0u64;
        c.g[V0][0] = 0x14;
        // 0x2895d8 is the "name search" stage; the song scan runs only when
        // the section was found.
        if !not_found {
            // 0x289574
            c.cycles += 4;
            c.g[A0][0] = c.g[SP][0];
            call_ptr(c, 0x002a7a20, 0x0028957c)?;
            c.g[S3][0] = c.g[S0][0];
            // 0x2895c8: loop head; the body (0x289588) runs while !IsEOF.
            loop {
                c.cycles += 4;
                c.g[A0][0] = c.g[SP][0];
                call_ptr(c, 0x002a7f90, 0x002895d0)?;
                let eof = c.g[V0][0] != 0u64;
                c.g[V0][0] = 0x14;
                if eof {
                    break;
                }
                if event_due(c) {
                    deliver_event_here(c, 0x00289588);
                }
                // 0x289588: next key name; `SONG` keys assign the song.
                c.cycles += 9;
                c.g[A0][0] = c.g[SP][0];
                call_ptr(c, 0x002a7da0, 0x00289590)?;
                c.g[V1][0] = 0x4a0000;
                c.g[A1][0] = c.g[V0][0];
                c.g[S1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x3608));
                c.g[A0][0] = c.g[S1][0];
                call_ptr(c, 0x0041aa88, 0x002895a4)?;
                let not_song = c.g[V0][0] != 0u64;
                c.g[S0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x810));
                if !not_song {
                    // 0x2895ac
                    c.cycles += 7;
                    c.g[A1][0] = c.g[S1][0];
                    c.g[A0][0] = c.g[SP][0];
                    c.g[A2][0] = c.g[S0][0];
                    call_ptr(c, 0x002a7ff8, 0x002895bc)?;
                    c.g[A1][0] = c.g[S0][0];
                    c.g[A0][0] = c.g[S3][0];
                    call_ptr(c, 0x002b3ee8, 0x002895c8)?;
                }
            }
        }
        // 0x2895d8: playlist index = 20 ("not found"), then search the names.
        c.cycles += 4;
        c.g[S0][0] = 0u64;
        c.sw((c.g[S2][0] as u32).wrapping_add(0x6238), c.g[V0][0]);
        c.g[S3][0] = sx((c.g[S2][0] as u32).wrapping_add(0x118));
        loop {
            // 0x2895e8
            c.cycles += 3;
            c.g[V0][0] = ((c.g[S0][0] as i64) < 20i64) as u64;
            let done = c.g[V0][0] == 0u64;
            c.g[A0][0] = 0x14;
            if done {
                break;
            }
            // 0x2895f4
            c.cycles += 7;
            c.g[A1][0] = c.g[S4][0];
            c.mult(0, 4, 16, 4);
            c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x60a4));
            c.g[A0][0] = sx((c.g[S2][0] as u32).wrapping_add(c.g[A0][0] as u32));
            call_ptr(c, 0x004165a8, 0x00289608)?;
            if c.g[V0][0] != 0u64 {
                c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x1));
                if event_due(c) {
                    deliver_event_here(c, 0x002895e8);
                }
                continue;
            }
            // 0x289610: match: remember the index.
            c.cycles += 1;
            c.sw((c.g[S2][0] as u32).wrapping_add(0x6238), c.g[S0][0]);
            break;
        }
        // 0x289614
        c.cycles += 15;
        c.g[A0][0] = c.g[S3][0];
        call_ptr(c, 0x002b4060, 0x0028961c)?;
        c.g[V0][0] = c.ld((c.g[S2][0] as u32).wrapping_add(0x510));
        c.g[A0][0] = c.g[SP][0];
        c.g[A1][0] = 0x2;
        c.sd((c.g[S2][0] as u32).wrapping_add(0x518), c.g[V0][0]);
        call_ptr(c, 0x002a7890, 0x00289630)?;
        c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x8a0));
        c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x890));
        c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x880));
        c.lq(19, (c.g[SP][0] as u32).wrapping_add(0x870));
        c.lq(20, (c.g[SP][0] as u32).wrapping_add(0x860));
        c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x850));
        let t = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x8b0));
        c.pc = t;
        return Ok(());
    })
}




/// `void SSXAudioSystem_LoadWorldAudio(SSXAudioSystem* self)`: parses the audio ini (GLOBAL basepath, then the section named like the world extension) and loads the MAIN, BOARD, SPUBOARD, CROWD, AUX, TRICKY, MOUNTAIN, TRANSPORT and LAND banks, then sets the bank memory, loads the crowd audio and the grunt bank.
/// Hand port of the generated body (SSXAudioSystem_LoadWorldAudio, 0x002862a8), every register, cycle and
/// call kept; any other `pc` (a resume after an unwound callee) runs the generated body.
pub fn ssx_audio_system_load_world_audio(c: &mut Cpu) {
    if c.pc != 0x002862a8 {
        return ssx_audio_system_load_world_audio_resume(c);
    }
    guest(c, |c| {
        let mut pc: u32 = 0x002862a8;
        loop {
            match pc {
                0x002862a8 => {
                    c.cycles += 43;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0xad0));
                    c.g[V0][0] = 0x4a0000;
                    c.sq(16, (c.g[SP][0] as u32).wrapping_add(0xac0));
                    c.g[V1][0] = sx((c.g[V0][0] as u32).wrapping_add(0x35a0));
                    c.sq(20, (c.g[SP][0] as u32).wrapping_add(0xa80));
                    c.sq(22, (c.g[SP][0] as u32).wrapping_add(0xa60));
                    c.g[S4][0] = c.g[A0][0];
                    c.sq(17, (c.g[SP][0] as u32).wrapping_add(0xab0));
                    c.sq(18, (c.g[SP][0] as u32).wrapping_add(0xaa0));
                    c.sq(19, (c.g[SP][0] as u32).wrapping_add(0xa90));
                    c.sq(21, (c.g[SP][0] as u32).wrapping_add(0xa70));
                    c.sq(23, (c.g[SP][0] as u32).wrapping_add(0xa50));
                    c.sq(30, (c.g[SP][0] as u32).wrapping_add(0xa40));
                    c.sd((c.g[SP][0] as u32).wrapping_add(0xa30), c.g[RA][0]);
                    c.g[A1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x35a0));
                    c.g[A2][0] = c.lhu((c.g[V1][0] as u32).wrapping_add(0x4));
                    c.sw(c.g[SP][0] as u32, c.g[A1][0]);
                    c.sh((c.g[SP][0] as u32).wrapping_add(0x4), c.g[A2][0]);
                    c.g[RA][0] = sx(0x002862f8);
                    c.g[A1][0] = 0x1;
                    Callee {
                        addr: 0x00288d18,
                        f: ee::s07::SSXAudioSystem_SetupChannelGains,
                    }
                    .call(c, 0x002862f8)?;
                    c.g[V0][0] = c.lw((c.g[S4][0] as u32).wrapping_add(0x118));
                    c.g[A1][0] = 0u64;
                    c.g[A2][0] = 0u64;
                    c.g[RA][0] = sx(0x0028630c);
                    c.g[A0][0] = c.lw(c.g[V0][0] as u32);
                    Callee {
                        addr: 0x0028a1e8,
                        f: ee::s07::SndLoadQueue_AllocAsyncBuffer,
                    }
                    .call(c, 0x0028630c)?;
                    c.g[V0][0] = 0x4a0000;
                    c.g[S0][0] = sx((c.g[SP][0] as u32).wrapping_add(0xc0));
                    c.g[V1][0] = c.lbu((c.g[V0][0] as u32).wrapping_add(0x35a8));
                    c.g[A0][0] = c.g[S0][0];
                    c.sw((c.g[S4][0] as u32).wrapping_add(0x5878), 0u64);
                    c.g[A2][0] = 0x100;
                    c.sb((c.g[S4][0] as u32).wrapping_add(0x5838), c.g[V1][0]);
                    c.g[S6][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x00286334);
                    c.g[A1][0] = c.lw((c.g[GP][0] as u32).wrapping_add(0x464));
                    call_ptr(c, 0x002a77f8, 0x00286334)?;
                    c.g[V1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0xc4));
                    c.g[A1][0] = 0x4a0000;
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x3570));
                    c.g[A0][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x0028634c);
                    c.sw((c.g[SP][0] as u32).wrapping_add(0xc8), c.g[V1][0]);
                    call_ptr(c, 0x002a7bf8, 0x0028634c)?;
                    let t = c.g[V0][0] == 0u64;
                    c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0xc4));
                    if t {
                        pc = 0x002863a0;
                        continue;
                    }
                    pc = 0x00286354;
                    continue;
                }
                0x00286354 => {
                    c.cycles += 2;
                    let t = true;

                    if t {
                        pc = 0x00286390;
                        continue;
                    }
                    pc = 0x0028635c;
                    continue;
                }
                0x0028635c => {
                    c.cycles += 1;
                    pc = 0x00286360;
                    continue;
                }
                0x00286360 => {
                    c.cycles += 9;
                    c.g[RA][0] = sx(0x00286368);
                    c.g[A0][0] = c.g[S6][0];
                    call_ptr(c, 0x002a7da0, 0x00286368)?;
                    c.g[V1][0] = 0x480000;
                    c.g[A0][0] = c.g[V0][0];
                    c.g[S0][0] = sx((c.g[V1][0] as u32).wrapping_add(0x28c0));
                    c.g[RA][0] = sx(0x0028637c);
                    c.g[A1][0] = c.g[S0][0];
                    call_ptr(c, 0x0041aa88, 0x0028637c)?;
                    let t = c.g[V0][0] != 0u64;
                    c.g[A1][0] = c.g[S0][0];
                    if t {
                        pc = 0x00286390;
                        continue;
                    }
                    pc = 0x00286384;
                    continue;
                }
                0x00286384 => {
                    c.cycles += 3;
                    c.g[A0][0] = c.g[S6][0];
                    c.g[RA][0] = sx(0x00286390);
                    c.g[A2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x40));
                    call_ptr(c, 0x002a7ff8, 0x00286390)?;
                    pc = 0x00286390;
                    continue;
                }
                0x00286390 => {
                    c.cycles += 4;
                    c.g[RA][0] = sx(0x00286398);
                    c.g[A0][0] = c.g[S6][0];
                    call_ptr(c, 0x002a7f90, 0x00286398)?;
                    let t = c.g[V0][0] == 0u64;
                    c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0xc4));
                    if t {
                        if back_edge_unwinds(c, 0x00286360) {
                            return Ok(());
                        }
                        pc = 0x00286360;
                        continue;
                    }
                    pc = 0x002863a0;
                    continue;
                }
                0x002863a0 => {
                    c.cycles += 8;
                    c.g[V1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x8d0));
                    c.sw((c.g[SP][0] as u32).wrapping_add(0xa20), c.g[V1][0]);
                    c.g[S3][0] = sx((c.g[SP][0] as u32).wrapping_add(0x950));
                    c.g[S2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x9b0));
                    c.sw((c.g[SP][0] as u32).wrapping_add(0xc8), c.g[V0][0]);
                    c.g[FP][0] = 0x4a0000;
                    let t = true;
                    c.g[S7][0] = 0x4a0000;
                    if t {
                        pc = 0x002866ec;
                        continue;
                    }
                    pc = 0x002863c0;
                    continue;
                }
                0x002863c0 => {
                    c.cycles += 4;
                    c.g[RA][0] = sx(0x002863c8);
                    c.g[A1][0] = c.g[SP][0];
                    call_ptr(c, 0x004165a8, 0x002863c8)?;
                    let t = c.g[V0][0] != 0u64;
                    c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0xa20));
                    if t {
                        pc = 0x002866ec;
                        continue;
                    }
                    pc = 0x002863d0;
                    continue;
                }
                0x002863d0 => {
                    c.cycles += 7;
                    c.g[RA][0] = sx(0x002863d8);
                    c.g[A1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x40));
                    call_ptr(c, 0x004166f4, 0x002863d8)?;
                    c.g[A1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0xa20));
                    c.g[RA][0] = sx(0x002863e4);
                    c.g[A0][0] = sx((c.g[S4][0] as u32).wrapping_add(0x587c));
                    call_ptr(c, 0x004166f4, 0x002863e4)?;
                    let t = true;
                    c.g[S5][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0xa20));
                    if t {
                        pc = 0x002866dc;
                        continue;
                    }
                    pc = 0x002863ec;
                    continue;
                }
                0x002863ec => {
                    c.cycles += 1;
                    pc = 0x002863f0;
                    continue;
                }
                0x002863f0 => {
                    c.cycles += 15;
                    c.g[RA][0] = sx(0x002863f8);
                    c.g[A0][0] = c.g[S6][0];
                    call_ptr(c, 0x002a7da0, 0x002863f8)?;
                    c.g[S1][0] = c.g[V0][0];
                    c.g[A0][0] = c.g[S6][0];
                    c.g[V0][0] = 0x480000;
                    c.g[A2][0] = c.g[S5][0];
                    c.g[RA][0] = sx(0x00286410);
                    c.g[A1][0] = sx((c.g[V0][0] as u32).wrapping_add(0x28c0));
                    call_ptr(c, 0x002a7ff8, 0x00286410)?;
                    c.g[V1][0] = 0x4a0000;
                    c.g[A0][0] = c.g[S1][0];
                    c.g[S0][0] = sx((c.g[V1][0] as u32).wrapping_add(0x3580));
                    c.g[RA][0] = sx(0x00286424);
                    c.g[A1][0] = c.g[S0][0];
                    call_ptr(c, 0x0041aa88, 0x00286424)?;
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = 0x4a0000;
                    if t {
                        pc = 0x00286460;
                        continue;
                    }
                    pc = 0x0028642c;
                    continue;
                }
                0x0028642c => {
                    c.cycles += 13;
                    c.g[A1][0] = c.g[S0][0];
                    c.g[A0][0] = c.g[S6][0];
                    c.g[RA][0] = sx(0x0028643c);
                    c.g[A2][0] = c.g[S3][0];
                    call_ptr(c, 0x002a7ff8, 0x0028643c)?;
                    c.g[A0][0] = c.g[S2][0];
                    c.g[A1][0] = sx((c.g[FP][0] as u32).wrapping_add(0x3588));
                    c.g[A2][0] = sx((c.g[S7][0] as u32).wrapping_add(0x3590));
                    c.g[A3][0] = c.g[S5][0];
                    c.g[RA][0] = sx(0x00286454);
                    c.g[T0][0] = c.g[S3][0];
                    call_ptr(c, 0x00417828, 0x00286454)?;
                    c.g[V1][0] = c.lw((c.g[S4][0] as u32).wrapping_add(0x118));
                    let t = true;
                    c.g[A1][0] = 0u64;
                    if t {
                        pc = 0x00286670;
                        continue;
                    }
                    pc = 0x00286460;
                    continue;
                }
                0x00286460 => {
                    c.cycles += 6;
                    c.g[A0][0] = c.g[S1][0];
                    c.g[S0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x35b0));
                    c.g[RA][0] = sx(0x00286470);
                    c.g[A1][0] = c.g[S0][0];
                    call_ptr(c, 0x0041aa88, 0x00286470)?;
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = 0x480000;
                    if t {
                        pc = 0x002864ac;
                        continue;
                    }
                    pc = 0x00286478;
                    continue;
                }
                0x00286478 => {
                    c.cycles += 13;
                    c.g[A1][0] = c.g[S0][0];
                    c.g[A0][0] = c.g[S6][0];
                    c.g[RA][0] = sx(0x00286488);
                    c.g[A2][0] = c.g[S3][0];
                    call_ptr(c, 0x002a7ff8, 0x00286488)?;
                    c.g[A0][0] = c.g[S2][0];
                    c.g[A1][0] = sx((c.g[FP][0] as u32).wrapping_add(0x3588));
                    c.g[A2][0] = sx((c.g[S7][0] as u32).wrapping_add(0x3590));
                    c.g[A3][0] = c.g[S5][0];
                    c.g[RA][0] = sx(0x002864a0);
                    c.g[T0][0] = c.g[S3][0];
                    call_ptr(c, 0x00417828, 0x002864a0)?;
                    c.g[V1][0] = c.lw((c.g[S4][0] as u32).wrapping_add(0x118));
                    let t = true;
                    c.g[A1][0] = 0x1;
                    if t {
                        pc = 0x00286670;
                        continue;
                    }
                    pc = 0x002864ac;
                    continue;
                }
                0x002864ac => {
                    c.cycles += 6;
                    c.g[A0][0] = c.g[S1][0];
                    c.g[S0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x28d0));
                    c.g[RA][0] = sx(0x002864bc);
                    c.g[A1][0] = c.g[S0][0];
                    call_ptr(c, 0x0041aa88, 0x002864bc)?;
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = 0x4a0000;
                    if t {
                        pc = 0x002864f8;
                        continue;
                    }
                    pc = 0x002864c4;
                    continue;
                }
                0x002864c4 => {
                    c.cycles += 13;
                    c.g[A1][0] = c.g[S0][0];
                    c.g[A0][0] = c.g[S6][0];
                    c.g[RA][0] = sx(0x002864d4);
                    c.g[A2][0] = c.g[S3][0];
                    call_ptr(c, 0x002a7ff8, 0x002864d4)?;
                    c.g[A0][0] = c.g[S2][0];
                    c.g[A1][0] = sx((c.g[FP][0] as u32).wrapping_add(0x3588));
                    c.g[A2][0] = sx((c.g[S7][0] as u32).wrapping_add(0x3590));
                    c.g[A3][0] = c.g[S5][0];
                    c.g[RA][0] = sx(0x002864ec);
                    c.g[T0][0] = c.g[S3][0];
                    call_ptr(c, 0x00417828, 0x002864ec)?;
                    c.g[V1][0] = c.lw((c.g[S4][0] as u32).wrapping_add(0x118));
                    let t = true;
                    c.g[A1][0] = 0x10;
                    if t {
                        pc = 0x00286670;
                        continue;
                    }
                    pc = 0x002864f8;
                    continue;
                }
                0x002864f8 => {
                    c.cycles += 6;
                    c.g[A0][0] = c.g[S1][0];
                    c.g[S0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x35b8));
                    c.g[RA][0] = sx(0x00286508);
                    c.g[A1][0] = c.g[S0][0];
                    call_ptr(c, 0x0041aa88, 0x00286508)?;
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = 0x4a0000;
                    if t {
                        pc = 0x00286544;
                        continue;
                    }
                    pc = 0x00286510;
                    continue;
                }
                0x00286510 => {
                    c.cycles += 13;
                    c.g[A1][0] = c.g[S0][0];
                    c.g[A0][0] = c.g[S6][0];
                    c.g[RA][0] = sx(0x00286520);
                    c.g[A2][0] = c.g[S3][0];
                    call_ptr(c, 0x002a7ff8, 0x00286520)?;
                    c.g[A0][0] = c.g[S2][0];
                    c.g[A1][0] = sx((c.g[FP][0] as u32).wrapping_add(0x3588));
                    c.g[A2][0] = sx((c.g[S7][0] as u32).wrapping_add(0x3590));
                    c.g[A3][0] = c.g[S5][0];
                    c.g[RA][0] = sx(0x00286538);
                    c.g[T0][0] = c.g[S3][0];
                    call_ptr(c, 0x00417828, 0x00286538)?;
                    c.g[V1][0] = c.lw((c.g[S4][0] as u32).wrapping_add(0x118));
                    let t = true;
                    c.g[A1][0] = 0x5;
                    if t {
                        pc = 0x00286670;
                        continue;
                    }
                    pc = 0x00286544;
                    continue;
                }
                0x00286544 => {
                    c.cycles += 6;
                    c.g[A0][0] = c.g[S1][0];
                    c.g[S0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x35c0));
                    c.g[RA][0] = sx(0x00286554);
                    c.g[A1][0] = c.g[S0][0];
                    call_ptr(c, 0x0041aa88, 0x00286554)?;
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = 0x4a0000;
                    if t {
                        pc = 0x00286590;
                        continue;
                    }
                    pc = 0x0028655c;
                    continue;
                }
                0x0028655c => {
                    c.cycles += 13;
                    c.g[A1][0] = c.g[S0][0];
                    c.g[A0][0] = c.g[S6][0];
                    c.g[RA][0] = sx(0x0028656c);
                    c.g[A2][0] = c.g[S3][0];
                    call_ptr(c, 0x002a7ff8, 0x0028656c)?;
                    c.g[A0][0] = c.g[S2][0];
                    c.g[A1][0] = sx((c.g[FP][0] as u32).wrapping_add(0x3588));
                    c.g[A2][0] = sx((c.g[S7][0] as u32).wrapping_add(0x3590));
                    c.g[A3][0] = c.g[S5][0];
                    c.g[RA][0] = sx(0x00286584);
                    c.g[T0][0] = c.g[S3][0];
                    call_ptr(c, 0x00417828, 0x00286584)?;
                    c.g[V1][0] = c.lw((c.g[S4][0] as u32).wrapping_add(0x118));
                    let t = true;
                    c.g[A1][0] = 0x6;
                    if t {
                        pc = 0x00286670;
                        continue;
                    }
                    pc = 0x00286590;
                    continue;
                }
                0x00286590 => {
                    c.cycles += 6;
                    c.g[A0][0] = c.g[S1][0];
                    c.g[S0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x35c8));
                    c.g[RA][0] = sx(0x002865a0);
                    c.g[A1][0] = c.g[S0][0];
                    call_ptr(c, 0x0041aa88, 0x002865a0)?;
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = 0x480000;
                    if t {
                        pc = 0x002865dc;
                        continue;
                    }
                    pc = 0x002865a8;
                    continue;
                }
                0x002865a8 => {
                    c.cycles += 13;
                    c.g[A1][0] = c.g[S0][0];
                    c.g[A0][0] = c.g[S6][0];
                    c.g[RA][0] = sx(0x002865b8);
                    c.g[A2][0] = c.g[S3][0];
                    call_ptr(c, 0x002a7ff8, 0x002865b8)?;
                    c.g[A0][0] = c.g[S2][0];
                    c.g[A1][0] = sx((c.g[FP][0] as u32).wrapping_add(0x3588));
                    c.g[A2][0] = sx((c.g[S7][0] as u32).wrapping_add(0x3590));
                    c.g[A3][0] = c.g[S5][0];
                    c.g[RA][0] = sx(0x002865d0);
                    c.g[T0][0] = c.g[S3][0];
                    call_ptr(c, 0x00417828, 0x002865d0)?;
                    c.g[V1][0] = c.lw((c.g[S4][0] as u32).wrapping_add(0x118));
                    let t = true;
                    c.g[A1][0] = 0x7;
                    if t {
                        pc = 0x00286670;
                        continue;
                    }
                    pc = 0x002865dc;
                    continue;
                }
                0x002865dc => {
                    c.cycles += 6;
                    c.g[A0][0] = c.g[S1][0];
                    c.g[S0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x28e0));
                    c.g[RA][0] = sx(0x002865ec);
                    c.g[A1][0] = c.g[S0][0];
                    call_ptr(c, 0x0041aa88, 0x002865ec)?;
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = 0x480000;
                    if t {
                        pc = 0x00286628;
                        continue;
                    }
                    pc = 0x002865f4;
                    continue;
                }
                0x002865f4 => {
                    c.cycles += 13;
                    c.g[A1][0] = c.g[S0][0];
                    c.g[A0][0] = c.g[S6][0];
                    c.g[RA][0] = sx(0x00286604);
                    c.g[A2][0] = c.g[S3][0];
                    call_ptr(c, 0x002a7ff8, 0x00286604)?;
                    c.g[A0][0] = c.g[S2][0];
                    c.g[A1][0] = sx((c.g[FP][0] as u32).wrapping_add(0x3588));
                    c.g[A2][0] = sx((c.g[S7][0] as u32).wrapping_add(0x3590));
                    c.g[A3][0] = c.g[S5][0];
                    c.g[RA][0] = sx(0x0028661c);
                    c.g[T0][0] = c.g[S3][0];
                    call_ptr(c, 0x00417828, 0x0028661c)?;
                    c.g[V1][0] = c.lw((c.g[S4][0] as u32).wrapping_add(0x118));
                    let t = true;
                    c.g[A1][0] = 0x2;
                    if t {
                        pc = 0x00286670;
                        continue;
                    }
                    pc = 0x00286628;
                    continue;
                }
                0x00286628 => {
                    c.cycles += 6;
                    c.g[A0][0] = c.g[S1][0];
                    c.g[S0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x28f0));
                    c.g[RA][0] = sx(0x00286638);
                    c.g[A1][0] = c.g[S0][0];
                    call_ptr(c, 0x0041aa88, 0x00286638)?;
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = 0x4a0000;
                    if t {
                        pc = 0x00286688;
                        continue;
                    }
                    pc = 0x00286640;
                    continue;
                }
                0x00286640 => {
                    c.cycles += 12;
                    c.g[A1][0] = c.g[S0][0];
                    c.g[A0][0] = c.g[S6][0];
                    c.g[RA][0] = sx(0x00286650);
                    c.g[A2][0] = c.g[S3][0];
                    call_ptr(c, 0x002a7ff8, 0x00286650)?;
                    c.g[A0][0] = c.g[S2][0];
                    c.g[A1][0] = sx((c.g[FP][0] as u32).wrapping_add(0x3588));
                    c.g[A2][0] = sx((c.g[S7][0] as u32).wrapping_add(0x3590));
                    c.g[A3][0] = c.g[S5][0];
                    c.g[RA][0] = sx(0x00286668);
                    c.g[T0][0] = c.g[S3][0];
                    call_ptr(c, 0x00417828, 0x00286668)?;
                    c.g[V1][0] = c.lw((c.g[S4][0] as u32).wrapping_add(0x118));
                    c.g[A1][0] = 0x4;
                    pc = 0x00286670;
                    continue;
                }
                0x00286670 => {
                    c.cycles += 6;
                    c.g[A2][0] = c.g[S2][0];
                    c.g[A3][0] = 0u64;
                    c.g[RA][0] = sx(0x00286680);
                    c.g[A0][0] = c.lw(c.g[V1][0] as u32);
                    Callee {
                        addr: 0x0028bc58,
                        f: ee::s07::SndBankMan_LoadBank,
                    }
                    .call(c, 0x00286680)?;
                    let t = true;

                    if t {
                        pc = 0x002866dc;
                        continue;
                    }
                    pc = 0x00286688;
                    continue;
                }
                0x00286688 => {
                    c.cycles += 6;
                    c.g[A0][0] = c.g[S1][0];
                    c.g[S0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x35d0));
                    c.g[RA][0] = sx(0x00286698);
                    c.g[A1][0] = c.g[S0][0];
                    call_ptr(c, 0x0041aa88, 0x00286698)?;
                    let t = c.g[V0][0] != 0u64;
                    c.g[A1][0] = c.g[S0][0];
                    if t {
                        pc = 0x002866dc;
                        continue;
                    }
                    pc = 0x002866a0;
                    continue;
                }
                0x002866a0 => {
                    c.cycles += 15;
                    c.g[A0][0] = c.g[S6][0];
                    c.g[RA][0] = sx(0x002866ac);
                    c.g[A2][0] = c.g[S3][0];
                    call_ptr(c, 0x002a7ff8, 0x002866ac)?;
                    c.g[A0][0] = c.g[S2][0];
                    c.g[A1][0] = sx((c.g[FP][0] as u32).wrapping_add(0x3588));
                    c.g[A2][0] = sx((c.g[S7][0] as u32).wrapping_add(0x3590));
                    c.g[A3][0] = c.g[S5][0];
                    c.g[RA][0] = sx(0x002866c4);
                    c.g[T0][0] = c.g[S3][0];
                    call_ptr(c, 0x00417828, 0x002866c4)?;
                    c.g[V1][0] = c.lw((c.g[S4][0] as u32).wrapping_add(0x118));
                    c.g[A1][0] = 0xa;
                    c.g[A2][0] = c.g[S2][0];
                    c.g[A3][0] = 0u64;
                    c.g[RA][0] = sx(0x002866dc);
                    c.g[A0][0] = c.lw(c.g[V1][0] as u32);
                    Callee {
                        addr: 0x0028bc58,
                        f: ee::s07::SndBankMan_LoadBank,
                    }
                    .call(c, 0x002866dc)?;
                    pc = 0x002866dc;
                    continue;
                }
                0x002866dc => {
                    c.cycles += 4;
                    c.g[RA][0] = sx(0x002866e4);
                    c.g[A0][0] = c.g[S6][0];
                    call_ptr(c, 0x002a7f90, 0x002866e4)?;
                    let t = c.g[V0][0] == 0u64;

                    if t {
                        if back_edge_unwinds(c, 0x002863f0) {
                            return Ok(());
                        }
                        pc = 0x002863f0;
                        continue;
                    }
                    pc = 0x002866ec;
                    continue;
                }
                0x002866ec => {
                    c.cycles += 4;
                    c.g[RA][0] = sx(0x002866f4);
                    c.g[A0][0] = c.g[S6][0];
                    call_ptr(c, 0x002a7b08, 0x002866f4)?;
                    let t = c.g[V0][0] != 0u64;
                    c.g[A0][0] = c.g[V0][0];
                    if t {
                        if back_edge_unwinds(c, 0x002863c0) {
                            return Ok(());
                        }
                        pc = 0x002863c0;
                        continue;
                    }
                    pc = 0x002866fc;
                    continue;
                }
                0x002866fc => {
                    c.cycles += 27;
                    c.g[V0][0] = c.lw((c.g[S4][0] as u32).wrapping_add(0x118));
                    c.g[A2][0] = 0x10000;
                    c.g[A1][0] = 0x3;
                    c.g[A2][0] = c.g[A2][0] | 0x9000;
                    c.g[A0][0] = c.lw(c.g[V0][0] as u32);
                    c.g[A3][0] = 0u64;
                    c.g[RA][0] = sx(0x0028671c);
                    c.g[T0][0] = 0u64;
                    Callee {
                        addr: 0x0028bda8,
                        f: ee::s07::SndBankMan_SetBankMemory,
                    }
                    .call(c, 0x0028671c)?;
                    c.g[V0][0] = c.lw((c.g[S4][0] as u32).wrapping_add(0x118));
                    c.g[A2][0] = 0x60000;
                    c.g[A1][0] = 0xc;
                    c.g[A2][0] = c.g[A2][0] | 0xa400;
                    c.g[A0][0] = c.lw(c.g[V0][0] as u32);
                    c.g[A3][0] = 0u64;
                    c.g[RA][0] = sx(0x0028673c);
                    c.g[T0][0] = 0u64;
                    Callee {
                        addr: 0x0028bda8,
                        f: ee::s07::SndBankMan_SetBankMemory,
                    }
                    .call(c, 0x0028673c)?;
                    c.g[RA][0] = sx(0x00286744);
                    call_ptr(c, 0x0014dc80, 0x00286744)?;
                    c.g[A0][0] = c.g[V0][0];
                    c.g[RA][0] = sx(0x00286750);
                    c.g[A1][0] = 0u64;
                    call_ptr(c, 0x0014dd58, 0x00286750)?;
                    c.g[V0][0] = 0x530000;
                    c.g[A0][0] = 0x2;
                    c.g[V1][0] = sx((c.g[V0][0] as u32).wrapping_add(0x5bc8));
                    c.g[V0][0] = c.lb((c.g[V1][0] as u32).wrapping_add(0x49));
                    let t = c.g[V0][0] != c.g[A0][0];
                    c.g[A1][0] = c.lw((c.g[GP][0] as u32).wrapping_add(0x468));
                    if t {
                        pc = 0x00286784;
                        continue;
                    }
                    pc = 0x00286768;
                    continue;
                }
                0x00286768 => {
                    c.cycles += 7;
                    c.g[A0][0] = c.g[S4][0];
                    c.g[A2][0] = c.g[SP][0];
                    c.g[A3][0] = 0x2;
                    c.g[RA][0] = sx(0x0028677c);
                    c.g[T0][0] = 0x5;
                    call_ptr(c, 0x002a6d78, 0x0028677c)?;
                    let t = true;
                    c.g[A0][0] = c.g[S4][0];
                    if t {
                        pc = 0x0028679c;
                        continue;
                    }
                    pc = 0x00286784;
                    continue;
                }
                0x00286784 => {
                    c.cycles += 6;
                    c.g[A0][0] = c.g[S4][0];
                    c.g[A2][0] = c.g[SP][0];
                    c.g[A3][0] = 0x1;
                    c.g[RA][0] = sx(0x00286798);
                    c.g[T0][0] = 0x5;
                    call_ptr(c, 0x002a6d78, 0x00286798)?;
                    c.g[A0][0] = c.g[S4][0];
                    pc = 0x0028679c;
                    continue;
                }
                0x0028679c => {
                    c.cycles += 19;
                    c.g[RA][0] = sx(0x002867a4);
                    c.g[A1][0] = 0u64;
                    call_ptr(c, 0x0029f3f8, 0x002867a4)?;
                    c.g[V0][0] = 0x1;
                    c.g[A0][0] = c.g[S6][0];
                    c.sw((c.g[S4][0] as u32).wrapping_add(0x627c), c.g[V0][0]);
                    c.g[RA][0] = sx(0x002867b8);
                    c.g[A1][0] = 0x2;
                    call_ptr(c, 0x002a7890, 0x002867b8)?;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0xac0));
                    c.lq(17, (c.g[SP][0] as u32).wrapping_add(0xab0));
                    c.lq(18, (c.g[SP][0] as u32).wrapping_add(0xaa0));
                    c.lq(19, (c.g[SP][0] as u32).wrapping_add(0xa90));
                    c.lq(20, (c.g[SP][0] as u32).wrapping_add(0xa80));
                    c.lq(21, (c.g[SP][0] as u32).wrapping_add(0xa70));
                    c.lq(22, (c.g[SP][0] as u32).wrapping_add(0xa60));
                    c.lq(23, (c.g[SP][0] as u32).wrapping_add(0xa50));
                    c.lq(30, (c.g[SP][0] as u32).wrapping_add(0xa40));
                    c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0xa30));
                    let t = c.g[RA][0] as u32;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0xad0));
                    c.pc = t;
                    return Ok(());
                }
                _ => {
                    c.jump_out(pc, 0x002862a8, 0x002867e8);
                    return Ok(());
                }
            }
        }
    });
}

/// Native resume of `ssx_audio_system_load_world_audio` (converted from the `generated` body): any entry
/// other than 0x002862a8, after an unwound callee or event.
#[allow(
    unreachable_code,
    unused_assignments,
    unused_labels,
    unused_mut,
    unused_variables
)]
fn ssx_audio_system_load_world_audio_resume(c: &mut Cpu) {
    guest(c, |c| {
        let mut pc: u32 = c.pc;
        loop {
            match pc {
                0x002862a8 => {
                    c.cycles += 43;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0xad0));
                    c.g[V0][0] = 0x4a0000;
                    c.sq(16, (c.g[SP][0] as u32).wrapping_add(0xac0));
                    c.g[V1][0] = sx((c.g[V0][0] as u32).wrapping_add(0x35a0));
                    c.sq(20, (c.g[SP][0] as u32).wrapping_add(0xa80));
                    c.sq(22, (c.g[SP][0] as u32).wrapping_add(0xa60));
                    c.g[S4][0] = c.g[A0][0];
                    c.sq(17, (c.g[SP][0] as u32).wrapping_add(0xab0));
                    c.sq(18, (c.g[SP][0] as u32).wrapping_add(0xaa0));
                    c.sq(19, (c.g[SP][0] as u32).wrapping_add(0xa90));
                    c.sq(21, (c.g[SP][0] as u32).wrapping_add(0xa70));
                    c.sq(23, (c.g[SP][0] as u32).wrapping_add(0xa50));
                    c.sq(30, (c.g[SP][0] as u32).wrapping_add(0xa40));
                    c.sd((c.g[SP][0] as u32).wrapping_add(0xa30), c.g[RA][0]);
                    c.g[A1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x35a0));
                    c.g[A2][0] = c.lhu((c.g[V1][0] as u32).wrapping_add(0x4));
                    c.sw(c.g[SP][0] as u32, c.g[A1][0]);
                    c.sh((c.g[SP][0] as u32).wrapping_add(0x4), c.g[A2][0]);
                    c.g[RA][0] = sx(0x002862f8);
                    c.g[A1][0] = 0x1;
                    Callee {
                        addr: 0x00288d18,
                        f: ee::s07::SSXAudioSystem_SetupChannelGains,
                    }
                    .call(c, 0x002862f8)?;
                    c.g[V0][0] = c.lw((c.g[S4][0] as u32).wrapping_add(0x118));
                    c.g[A1][0] = 0u64;
                    c.g[A2][0] = 0u64;
                    c.g[RA][0] = sx(0x0028630c);
                    c.g[A0][0] = c.lw(c.g[V0][0] as u32);
                    Callee {
                        addr: 0x0028a1e8,
                        f: ee::s07::SndLoadQueue_AllocAsyncBuffer,
                    }
                    .call(c, 0x0028630c)?;
                    c.g[V0][0] = 0x4a0000;
                    c.g[S0][0] = sx((c.g[SP][0] as u32).wrapping_add(0xc0));
                    c.g[V1][0] = c.lbu((c.g[V0][0] as u32).wrapping_add(0x35a8));
                    c.g[A0][0] = c.g[S0][0];
                    c.sw((c.g[S4][0] as u32).wrapping_add(0x5878), 0u64);
                    c.g[A2][0] = 0x100;
                    c.sb((c.g[S4][0] as u32).wrapping_add(0x5838), c.g[V1][0]);
                    c.g[S6][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x00286334);
                    c.g[A1][0] = c.lw((c.g[GP][0] as u32).wrapping_add(0x464));
                    call_ptr(c, 0x002a77f8, 0x00286334)?;
                    c.g[V1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0xc4));
                    c.g[A1][0] = 0x4a0000;
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x3570));
                    c.g[A0][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x0028634c);
                    c.sw((c.g[SP][0] as u32).wrapping_add(0xc8), c.g[V1][0]);
                    call_ptr(c, 0x002a7bf8, 0x0028634c)?;
                    let t = c.g[V0][0] == 0u64;
                    c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0xc4));
                    if t {
                        pc = 0x002863a0;
                        continue;
                    }
                    pc = 0x00286354;
                    continue;
                }
                0x00286354 => {
                    c.cycles += 2;
                    let t = true;

                    if t {
                        pc = 0x00286390;
                        continue;
                    }
                    pc = 0x0028635c;
                    continue;
                }
                0x0028635c => {
                    c.cycles += 1;
                    pc = 0x00286360;
                    continue;
                }
                0x00286360 => {
                    c.cycles += 9;
                    c.g[RA][0] = sx(0x00286368);
                    c.g[A0][0] = c.g[S6][0];
                    call_ptr(c, 0x002a7da0, 0x00286368)?;
                    c.g[V1][0] = 0x480000;
                    c.g[A0][0] = c.g[V0][0];
                    c.g[S0][0] = sx((c.g[V1][0] as u32).wrapping_add(0x28c0));
                    c.g[RA][0] = sx(0x0028637c);
                    c.g[A1][0] = c.g[S0][0];
                    call_ptr(c, 0x0041aa88, 0x0028637c)?;
                    let t = c.g[V0][0] != 0u64;
                    c.g[A1][0] = c.g[S0][0];
                    if t {
                        pc = 0x00286390;
                        continue;
                    }
                    pc = 0x00286384;
                    continue;
                }
                0x00286384 => {
                    c.cycles += 3;
                    c.g[A0][0] = c.g[S6][0];
                    c.g[RA][0] = sx(0x00286390);
                    c.g[A2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x40));
                    call_ptr(c, 0x002a7ff8, 0x00286390)?;
                    pc = 0x00286390;
                    continue;
                }
                0x00286390 => {
                    c.cycles += 4;
                    c.g[RA][0] = sx(0x00286398);
                    c.g[A0][0] = c.g[S6][0];
                    call_ptr(c, 0x002a7f90, 0x00286398)?;
                    let t = c.g[V0][0] == 0u64;
                    c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0xc4));
                    if t {
                        if back_edge_unwinds(c, 0x00286360) {
                            return Ok(());
                        }
                        pc = 0x00286360;
                        continue;
                    }
                    pc = 0x002863a0;
                    continue;
                }
                0x002863a0 => {
                    c.cycles += 8;
                    c.g[V1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x8d0));
                    c.sw((c.g[SP][0] as u32).wrapping_add(0xa20), c.g[V1][0]);
                    c.g[S3][0] = sx((c.g[SP][0] as u32).wrapping_add(0x950));
                    c.g[S2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x9b0));
                    c.sw((c.g[SP][0] as u32).wrapping_add(0xc8), c.g[V0][0]);
                    c.g[FP][0] = 0x4a0000;
                    let t = true;
                    c.g[S7][0] = 0x4a0000;
                    if t {
                        pc = 0x002866ec;
                        continue;
                    }
                    pc = 0x002863c0;
                    continue;
                }
                0x002863c0 => {
                    c.cycles += 4;
                    c.g[RA][0] = sx(0x002863c8);
                    c.g[A1][0] = c.g[SP][0];
                    call_ptr(c, 0x004165a8, 0x002863c8)?;
                    let t = c.g[V0][0] != 0u64;
                    c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0xa20));
                    if t {
                        pc = 0x002866ec;
                        continue;
                    }
                    pc = 0x002863d0;
                    continue;
                }
                0x002863d0 => {
                    c.cycles += 7;
                    c.g[RA][0] = sx(0x002863d8);
                    c.g[A1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x40));
                    call_ptr(c, 0x004166f4, 0x002863d8)?;
                    c.g[A1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0xa20));
                    c.g[RA][0] = sx(0x002863e4);
                    c.g[A0][0] = sx((c.g[S4][0] as u32).wrapping_add(0x587c));
                    call_ptr(c, 0x004166f4, 0x002863e4)?;
                    let t = true;
                    c.g[S5][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0xa20));
                    if t {
                        pc = 0x002866dc;
                        continue;
                    }
                    pc = 0x002863ec;
                    continue;
                }
                0x002863ec => {
                    c.cycles += 1;
                    pc = 0x002863f0;
                    continue;
                }
                0x002863f0 => {
                    c.cycles += 15;
                    c.g[RA][0] = sx(0x002863f8);
                    c.g[A0][0] = c.g[S6][0];
                    call_ptr(c, 0x002a7da0, 0x002863f8)?;
                    c.g[S1][0] = c.g[V0][0];
                    c.g[A0][0] = c.g[S6][0];
                    c.g[V0][0] = 0x480000;
                    c.g[A2][0] = c.g[S5][0];
                    c.g[RA][0] = sx(0x00286410);
                    c.g[A1][0] = sx((c.g[V0][0] as u32).wrapping_add(0x28c0));
                    call_ptr(c, 0x002a7ff8, 0x00286410)?;
                    c.g[V1][0] = 0x4a0000;
                    c.g[A0][0] = c.g[S1][0];
                    c.g[S0][0] = sx((c.g[V1][0] as u32).wrapping_add(0x3580));
                    c.g[RA][0] = sx(0x00286424);
                    c.g[A1][0] = c.g[S0][0];
                    call_ptr(c, 0x0041aa88, 0x00286424)?;
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = 0x4a0000;
                    if t {
                        pc = 0x00286460;
                        continue;
                    }
                    pc = 0x0028642c;
                    continue;
                }
                0x0028642c => {
                    c.cycles += 13;
                    c.g[A1][0] = c.g[S0][0];
                    c.g[A0][0] = c.g[S6][0];
                    c.g[RA][0] = sx(0x0028643c);
                    c.g[A2][0] = c.g[S3][0];
                    call_ptr(c, 0x002a7ff8, 0x0028643c)?;
                    c.g[A0][0] = c.g[S2][0];
                    c.g[A1][0] = sx((c.g[FP][0] as u32).wrapping_add(0x3588));
                    c.g[A2][0] = sx((c.g[S7][0] as u32).wrapping_add(0x3590));
                    c.g[A3][0] = c.g[S5][0];
                    c.g[RA][0] = sx(0x00286454);
                    c.g[T0][0] = c.g[S3][0];
                    call_ptr(c, 0x00417828, 0x00286454)?;
                    c.g[V1][0] = c.lw((c.g[S4][0] as u32).wrapping_add(0x118));
                    let t = true;
                    c.g[A1][0] = 0u64;
                    if t {
                        pc = 0x00286670;
                        continue;
                    }
                    pc = 0x00286460;
                    continue;
                }
                0x00286460 => {
                    c.cycles += 6;
                    c.g[A0][0] = c.g[S1][0];
                    c.g[S0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x35b0));
                    c.g[RA][0] = sx(0x00286470);
                    c.g[A1][0] = c.g[S0][0];
                    call_ptr(c, 0x0041aa88, 0x00286470)?;
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = 0x480000;
                    if t {
                        pc = 0x002864ac;
                        continue;
                    }
                    pc = 0x00286478;
                    continue;
                }
                0x00286478 => {
                    c.cycles += 13;
                    c.g[A1][0] = c.g[S0][0];
                    c.g[A0][0] = c.g[S6][0];
                    c.g[RA][0] = sx(0x00286488);
                    c.g[A2][0] = c.g[S3][0];
                    call_ptr(c, 0x002a7ff8, 0x00286488)?;
                    c.g[A0][0] = c.g[S2][0];
                    c.g[A1][0] = sx((c.g[FP][0] as u32).wrapping_add(0x3588));
                    c.g[A2][0] = sx((c.g[S7][0] as u32).wrapping_add(0x3590));
                    c.g[A3][0] = c.g[S5][0];
                    c.g[RA][0] = sx(0x002864a0);
                    c.g[T0][0] = c.g[S3][0];
                    call_ptr(c, 0x00417828, 0x002864a0)?;
                    c.g[V1][0] = c.lw((c.g[S4][0] as u32).wrapping_add(0x118));
                    let t = true;
                    c.g[A1][0] = 0x1;
                    if t {
                        pc = 0x00286670;
                        continue;
                    }
                    pc = 0x002864ac;
                    continue;
                }
                0x002864ac => {
                    c.cycles += 6;
                    c.g[A0][0] = c.g[S1][0];
                    c.g[S0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x28d0));
                    c.g[RA][0] = sx(0x002864bc);
                    c.g[A1][0] = c.g[S0][0];
                    call_ptr(c, 0x0041aa88, 0x002864bc)?;
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = 0x4a0000;
                    if t {
                        pc = 0x002864f8;
                        continue;
                    }
                    pc = 0x002864c4;
                    continue;
                }
                0x002864c4 => {
                    c.cycles += 13;
                    c.g[A1][0] = c.g[S0][0];
                    c.g[A0][0] = c.g[S6][0];
                    c.g[RA][0] = sx(0x002864d4);
                    c.g[A2][0] = c.g[S3][0];
                    call_ptr(c, 0x002a7ff8, 0x002864d4)?;
                    c.g[A0][0] = c.g[S2][0];
                    c.g[A1][0] = sx((c.g[FP][0] as u32).wrapping_add(0x3588));
                    c.g[A2][0] = sx((c.g[S7][0] as u32).wrapping_add(0x3590));
                    c.g[A3][0] = c.g[S5][0];
                    c.g[RA][0] = sx(0x002864ec);
                    c.g[T0][0] = c.g[S3][0];
                    call_ptr(c, 0x00417828, 0x002864ec)?;
                    c.g[V1][0] = c.lw((c.g[S4][0] as u32).wrapping_add(0x118));
                    let t = true;
                    c.g[A1][0] = 0x10;
                    if t {
                        pc = 0x00286670;
                        continue;
                    }
                    pc = 0x002864f8;
                    continue;
                }
                0x002864f8 => {
                    c.cycles += 6;
                    c.g[A0][0] = c.g[S1][0];
                    c.g[S0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x35b8));
                    c.g[RA][0] = sx(0x00286508);
                    c.g[A1][0] = c.g[S0][0];
                    call_ptr(c, 0x0041aa88, 0x00286508)?;
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = 0x4a0000;
                    if t {
                        pc = 0x00286544;
                        continue;
                    }
                    pc = 0x00286510;
                    continue;
                }
                0x00286510 => {
                    c.cycles += 13;
                    c.g[A1][0] = c.g[S0][0];
                    c.g[A0][0] = c.g[S6][0];
                    c.g[RA][0] = sx(0x00286520);
                    c.g[A2][0] = c.g[S3][0];
                    call_ptr(c, 0x002a7ff8, 0x00286520)?;
                    c.g[A0][0] = c.g[S2][0];
                    c.g[A1][0] = sx((c.g[FP][0] as u32).wrapping_add(0x3588));
                    c.g[A2][0] = sx((c.g[S7][0] as u32).wrapping_add(0x3590));
                    c.g[A3][0] = c.g[S5][0];
                    c.g[RA][0] = sx(0x00286538);
                    c.g[T0][0] = c.g[S3][0];
                    call_ptr(c, 0x00417828, 0x00286538)?;
                    c.g[V1][0] = c.lw((c.g[S4][0] as u32).wrapping_add(0x118));
                    let t = true;
                    c.g[A1][0] = 0x5;
                    if t {
                        pc = 0x00286670;
                        continue;
                    }
                    pc = 0x00286544;
                    continue;
                }
                0x00286544 => {
                    c.cycles += 6;
                    c.g[A0][0] = c.g[S1][0];
                    c.g[S0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x35c0));
                    c.g[RA][0] = sx(0x00286554);
                    c.g[A1][0] = c.g[S0][0];
                    call_ptr(c, 0x0041aa88, 0x00286554)?;
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = 0x4a0000;
                    if t {
                        pc = 0x00286590;
                        continue;
                    }
                    pc = 0x0028655c;
                    continue;
                }
                0x0028655c => {
                    c.cycles += 13;
                    c.g[A1][0] = c.g[S0][0];
                    c.g[A0][0] = c.g[S6][0];
                    c.g[RA][0] = sx(0x0028656c);
                    c.g[A2][0] = c.g[S3][0];
                    call_ptr(c, 0x002a7ff8, 0x0028656c)?;
                    c.g[A0][0] = c.g[S2][0];
                    c.g[A1][0] = sx((c.g[FP][0] as u32).wrapping_add(0x3588));
                    c.g[A2][0] = sx((c.g[S7][0] as u32).wrapping_add(0x3590));
                    c.g[A3][0] = c.g[S5][0];
                    c.g[RA][0] = sx(0x00286584);
                    c.g[T0][0] = c.g[S3][0];
                    call_ptr(c, 0x00417828, 0x00286584)?;
                    c.g[V1][0] = c.lw((c.g[S4][0] as u32).wrapping_add(0x118));
                    let t = true;
                    c.g[A1][0] = 0x6;
                    if t {
                        pc = 0x00286670;
                        continue;
                    }
                    pc = 0x00286590;
                    continue;
                }
                0x00286590 => {
                    c.cycles += 6;
                    c.g[A0][0] = c.g[S1][0];
                    c.g[S0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x35c8));
                    c.g[RA][0] = sx(0x002865a0);
                    c.g[A1][0] = c.g[S0][0];
                    call_ptr(c, 0x0041aa88, 0x002865a0)?;
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = 0x480000;
                    if t {
                        pc = 0x002865dc;
                        continue;
                    }
                    pc = 0x002865a8;
                    continue;
                }
                0x002865a8 => {
                    c.cycles += 13;
                    c.g[A1][0] = c.g[S0][0];
                    c.g[A0][0] = c.g[S6][0];
                    c.g[RA][0] = sx(0x002865b8);
                    c.g[A2][0] = c.g[S3][0];
                    call_ptr(c, 0x002a7ff8, 0x002865b8)?;
                    c.g[A0][0] = c.g[S2][0];
                    c.g[A1][0] = sx((c.g[FP][0] as u32).wrapping_add(0x3588));
                    c.g[A2][0] = sx((c.g[S7][0] as u32).wrapping_add(0x3590));
                    c.g[A3][0] = c.g[S5][0];
                    c.g[RA][0] = sx(0x002865d0);
                    c.g[T0][0] = c.g[S3][0];
                    call_ptr(c, 0x00417828, 0x002865d0)?;
                    c.g[V1][0] = c.lw((c.g[S4][0] as u32).wrapping_add(0x118));
                    let t = true;
                    c.g[A1][0] = 0x7;
                    if t {
                        pc = 0x00286670;
                        continue;
                    }
                    pc = 0x002865dc;
                    continue;
                }
                0x002865dc => {
                    c.cycles += 6;
                    c.g[A0][0] = c.g[S1][0];
                    c.g[S0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x28e0));
                    c.g[RA][0] = sx(0x002865ec);
                    c.g[A1][0] = c.g[S0][0];
                    call_ptr(c, 0x0041aa88, 0x002865ec)?;
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = 0x480000;
                    if t {
                        pc = 0x00286628;
                        continue;
                    }
                    pc = 0x002865f4;
                    continue;
                }
                0x002865f4 => {
                    c.cycles += 13;
                    c.g[A1][0] = c.g[S0][0];
                    c.g[A0][0] = c.g[S6][0];
                    c.g[RA][0] = sx(0x00286604);
                    c.g[A2][0] = c.g[S3][0];
                    call_ptr(c, 0x002a7ff8, 0x00286604)?;
                    c.g[A0][0] = c.g[S2][0];
                    c.g[A1][0] = sx((c.g[FP][0] as u32).wrapping_add(0x3588));
                    c.g[A2][0] = sx((c.g[S7][0] as u32).wrapping_add(0x3590));
                    c.g[A3][0] = c.g[S5][0];
                    c.g[RA][0] = sx(0x0028661c);
                    c.g[T0][0] = c.g[S3][0];
                    call_ptr(c, 0x00417828, 0x0028661c)?;
                    c.g[V1][0] = c.lw((c.g[S4][0] as u32).wrapping_add(0x118));
                    let t = true;
                    c.g[A1][0] = 0x2;
                    if t {
                        pc = 0x00286670;
                        continue;
                    }
                    pc = 0x00286628;
                    continue;
                }
                0x00286628 => {
                    c.cycles += 6;
                    c.g[A0][0] = c.g[S1][0];
                    c.g[S0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x28f0));
                    c.g[RA][0] = sx(0x00286638);
                    c.g[A1][0] = c.g[S0][0];
                    call_ptr(c, 0x0041aa88, 0x00286638)?;
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = 0x4a0000;
                    if t {
                        pc = 0x00286688;
                        continue;
                    }
                    pc = 0x00286640;
                    continue;
                }
                0x00286640 => {
                    c.cycles += 12;
                    c.g[A1][0] = c.g[S0][0];
                    c.g[A0][0] = c.g[S6][0];
                    c.g[RA][0] = sx(0x00286650);
                    c.g[A2][0] = c.g[S3][0];
                    call_ptr(c, 0x002a7ff8, 0x00286650)?;
                    c.g[A0][0] = c.g[S2][0];
                    c.g[A1][0] = sx((c.g[FP][0] as u32).wrapping_add(0x3588));
                    c.g[A2][0] = sx((c.g[S7][0] as u32).wrapping_add(0x3590));
                    c.g[A3][0] = c.g[S5][0];
                    c.g[RA][0] = sx(0x00286668);
                    c.g[T0][0] = c.g[S3][0];
                    call_ptr(c, 0x00417828, 0x00286668)?;
                    c.g[V1][0] = c.lw((c.g[S4][0] as u32).wrapping_add(0x118));
                    c.g[A1][0] = 0x4;
                    pc = 0x00286670;
                    continue;
                }
                0x00286670 => {
                    c.cycles += 6;
                    c.g[A2][0] = c.g[S2][0];
                    c.g[A3][0] = 0u64;
                    c.g[RA][0] = sx(0x00286680);
                    c.g[A0][0] = c.lw(c.g[V1][0] as u32);
                    Callee {
                        addr: 0x0028bc58,
                        f: ee::s07::SndBankMan_LoadBank,
                    }
                    .call(c, 0x00286680)?;
                    let t = true;

                    if t {
                        pc = 0x002866dc;
                        continue;
                    }
                    pc = 0x00286688;
                    continue;
                }
                0x00286688 => {
                    c.cycles += 6;
                    c.g[A0][0] = c.g[S1][0];
                    c.g[S0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x35d0));
                    c.g[RA][0] = sx(0x00286698);
                    c.g[A1][0] = c.g[S0][0];
                    call_ptr(c, 0x0041aa88, 0x00286698)?;
                    let t = c.g[V0][0] != 0u64;
                    c.g[A1][0] = c.g[S0][0];
                    if t {
                        pc = 0x002866dc;
                        continue;
                    }
                    pc = 0x002866a0;
                    continue;
                }
                0x002866a0 => {
                    c.cycles += 15;
                    c.g[A0][0] = c.g[S6][0];
                    c.g[RA][0] = sx(0x002866ac);
                    c.g[A2][0] = c.g[S3][0];
                    call_ptr(c, 0x002a7ff8, 0x002866ac)?;
                    c.g[A0][0] = c.g[S2][0];
                    c.g[A1][0] = sx((c.g[FP][0] as u32).wrapping_add(0x3588));
                    c.g[A2][0] = sx((c.g[S7][0] as u32).wrapping_add(0x3590));
                    c.g[A3][0] = c.g[S5][0];
                    c.g[RA][0] = sx(0x002866c4);
                    c.g[T0][0] = c.g[S3][0];
                    call_ptr(c, 0x00417828, 0x002866c4)?;
                    c.g[V1][0] = c.lw((c.g[S4][0] as u32).wrapping_add(0x118));
                    c.g[A1][0] = 0xa;
                    c.g[A2][0] = c.g[S2][0];
                    c.g[A3][0] = 0u64;
                    c.g[RA][0] = sx(0x002866dc);
                    c.g[A0][0] = c.lw(c.g[V1][0] as u32);
                    Callee {
                        addr: 0x0028bc58,
                        f: ee::s07::SndBankMan_LoadBank,
                    }
                    .call(c, 0x002866dc)?;
                    pc = 0x002866dc;
                    continue;
                }
                0x002866dc => {
                    c.cycles += 4;
                    c.g[RA][0] = sx(0x002866e4);
                    c.g[A0][0] = c.g[S6][0];
                    call_ptr(c, 0x002a7f90, 0x002866e4)?;
                    let t = c.g[V0][0] == 0u64;

                    if t {
                        if back_edge_unwinds(c, 0x002863f0) {
                            return Ok(());
                        }
                        pc = 0x002863f0;
                        continue;
                    }
                    pc = 0x002866ec;
                    continue;
                }
                0x002866ec => {
                    c.cycles += 4;
                    c.g[RA][0] = sx(0x002866f4);
                    c.g[A0][0] = c.g[S6][0];
                    call_ptr(c, 0x002a7b08, 0x002866f4)?;
                    let t = c.g[V0][0] != 0u64;
                    c.g[A0][0] = c.g[V0][0];
                    if t {
                        if back_edge_unwinds(c, 0x002863c0) {
                            return Ok(());
                        }
                        pc = 0x002863c0;
                        continue;
                    }
                    pc = 0x002866fc;
                    continue;
                }
                0x002866fc => {
                    c.cycles += 27;
                    c.g[V0][0] = c.lw((c.g[S4][0] as u32).wrapping_add(0x118));
                    c.g[A2][0] = 0x10000;
                    c.g[A1][0] = 0x3;
                    c.g[A2][0] = c.g[A2][0] | 0x9000;
                    c.g[A0][0] = c.lw(c.g[V0][0] as u32);
                    c.g[A3][0] = 0u64;
                    c.g[RA][0] = sx(0x0028671c);
                    c.g[T0][0] = 0u64;
                    Callee {
                        addr: 0x0028bda8,
                        f: ee::s07::SndBankMan_SetBankMemory,
                    }
                    .call(c, 0x0028671c)?;
                    c.g[V0][0] = c.lw((c.g[S4][0] as u32).wrapping_add(0x118));
                    c.g[A2][0] = 0x60000;
                    c.g[A1][0] = 0xc;
                    c.g[A2][0] = c.g[A2][0] | 0xa400;
                    c.g[A0][0] = c.lw(c.g[V0][0] as u32);
                    c.g[A3][0] = 0u64;
                    c.g[RA][0] = sx(0x0028673c);
                    c.g[T0][0] = 0u64;
                    Callee {
                        addr: 0x0028bda8,
                        f: ee::s07::SndBankMan_SetBankMemory,
                    }
                    .call(c, 0x0028673c)?;
                    c.g[RA][0] = sx(0x00286744);
                    call_ptr(c, 0x0014dc80, 0x00286744)?;
                    c.g[A0][0] = c.g[V0][0];
                    c.g[RA][0] = sx(0x00286750);
                    c.g[A1][0] = 0u64;
                    call_ptr(c, 0x0014dd58, 0x00286750)?;
                    c.g[V0][0] = 0x530000;
                    c.g[A0][0] = 0x2;
                    c.g[V1][0] = sx((c.g[V0][0] as u32).wrapping_add(0x5bc8));
                    c.g[V0][0] = c.lb((c.g[V1][0] as u32).wrapping_add(0x49));
                    let t = c.g[V0][0] != c.g[A0][0];
                    c.g[A1][0] = c.lw((c.g[GP][0] as u32).wrapping_add(0x468));
                    if t {
                        pc = 0x00286784;
                        continue;
                    }
                    pc = 0x00286768;
                    continue;
                }
                0x00286768 => {
                    c.cycles += 7;
                    c.g[A0][0] = c.g[S4][0];
                    c.g[A2][0] = c.g[SP][0];
                    c.g[A3][0] = 0x2;
                    c.g[RA][0] = sx(0x0028677c);
                    c.g[T0][0] = 0x5;
                    call_ptr(c, 0x002a6d78, 0x0028677c)?;
                    let t = true;
                    c.g[A0][0] = c.g[S4][0];
                    if t {
                        pc = 0x0028679c;
                        continue;
                    }
                    pc = 0x00286784;
                    continue;
                }
                0x00286784 => {
                    c.cycles += 6;
                    c.g[A0][0] = c.g[S4][0];
                    c.g[A2][0] = c.g[SP][0];
                    c.g[A3][0] = 0x1;
                    c.g[RA][0] = sx(0x00286798);
                    c.g[T0][0] = 0x5;
                    call_ptr(c, 0x002a6d78, 0x00286798)?;
                    c.g[A0][0] = c.g[S4][0];
                    pc = 0x0028679c;
                    continue;
                }
                0x0028679c => {
                    c.cycles += 19;
                    c.g[RA][0] = sx(0x002867a4);
                    c.g[A1][0] = 0u64;
                    call_ptr(c, 0x0029f3f8, 0x002867a4)?;
                    c.g[V0][0] = 0x1;
                    c.g[A0][0] = c.g[S6][0];
                    c.sw((c.g[S4][0] as u32).wrapping_add(0x627c), c.g[V0][0]);
                    c.g[RA][0] = sx(0x002867b8);
                    c.g[A1][0] = 0x2;
                    call_ptr(c, 0x002a7890, 0x002867b8)?;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0xac0));
                    c.lq(17, (c.g[SP][0] as u32).wrapping_add(0xab0));
                    c.lq(18, (c.g[SP][0] as u32).wrapping_add(0xaa0));
                    c.lq(19, (c.g[SP][0] as u32).wrapping_add(0xa90));
                    c.lq(20, (c.g[SP][0] as u32).wrapping_add(0xa80));
                    c.lq(21, (c.g[SP][0] as u32).wrapping_add(0xa70));
                    c.lq(22, (c.g[SP][0] as u32).wrapping_add(0xa60));
                    c.lq(23, (c.g[SP][0] as u32).wrapping_add(0xa50));
                    c.lq(30, (c.g[SP][0] as u32).wrapping_add(0xa40));
                    c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0xa30));
                    let t = c.g[RA][0] as u32;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0xad0));
                    c.pc = t;
                    return Ok(());
                }
                _ => {
                    c.jump_out(pc, 0x002862a8, 0x002867e8);
                    return Ok(());
                }
            }
        }
    });
}

/// `SSXAudioSystem_LoadVolumeConfig(self)` (0x00287fc8): read the audio mix
/// config (an INI file of sections with MUSIC, DJ, PA, CHARACTER, BOARD,
/// COLLISION, AMBIENT, ARCADESFX, ARCADESPEECH levels and a TIME in ms) into
/// up to 25 mix records at `self + 0x64a0` (0x28 bytes each; `+0x6478` is the
/// record count). Every record starts at level 100, time 0.
///
/// The normal entry only, transcribed from the generated body; a resume
/// (`pc` inside the function) runs the generated body.
pub fn ssx_audio_system_load_volume_config(c: &mut Cpu) {
    if c.pc != 0x00287fc8 {
        return ssx_audio_system_load_volume_config_resume(c);
    }
    guest(c, |c| {
        let mut pc: u32 = 0x00287fc8;
        loop {
            match pc {
                0x00287fc8 => {
                    c.cycles += 38;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x8d0));
                    c.g[A1][0] = c.lw((c.g[GP][0] as u32).wrapping_add(0x470));
                    c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x8a0));
                    c.g[A2][0] = 0x100;
                    c.g[S2][0] = c.g[A0][0];
                    c.sq(20, (c.g[SP][0] as u32).wrapping_add(0x880));
                    c.g[V0][0] = sx((c.g[S2][0] as u32).wrapping_add(0x647c));
                    c.g[A0][0] = sx((c.g[S2][0] as u32).wrapping_add(0x6480));
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x814), c.g[V0][0]);
                    c.g[S4][0] = sx((c.g[S2][0] as u32).wrapping_add(0x64a0));
                    c.g[V0][0] = sx((c.g[S2][0] as u32).wrapping_add(0x6484));
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x818), c.g[A0][0]);
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x81c), c.g[V0][0]);
                    c.g[A0][0] = sx((c.g[S2][0] as u32).wrapping_add(0x6488));
                    c.g[V0][0] = sx((c.g[S2][0] as u32).wrapping_add(0x648c));
                    c.sq(21, (c.g[SP][0] as u32).wrapping_add(0x870));
                    c.sq(22, (c.g[SP][0] as u32).wrapping_add(0x860));
                    c.g[S5][0] = sx((c.g[S2][0] as u32).wrapping_add(0x649c));
                    c.sq(23, (c.g[SP][0] as u32).wrapping_add(0x850));
                    c.g[S6][0] = sx((c.g[S2][0] as u32).wrapping_add(0x6498));
                    c.sq(30, (c.g[SP][0] as u32).wrapping_add(0x840));
                    c.g[S7][0] = sx((c.g[S2][0] as u32).wrapping_add(0x6494));
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x820), c.g[A0][0]);
                    c.g[FP][0] = sx((c.g[S2][0] as u32).wrapping_add(0x6490));
                    c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x8c0));
                    c.g[A0][0] = c.g[SP][0];
                    c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x8b0));
                    c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x890));
                    c.sd((c.g[SP][0] as u32).wrapping_add(0x830), c.g[RA][0]);
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x824), c.g[V0][0]);
                    c.g[RA][0] = sx(0x00288048);
                    c.sw((c.g[S2][0] as u32).wrapping_add(0x6478), 0u64);
                    call_ptr(c, 0x002a77f8, 0x00288048)?;
                    c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x4));
                    c.g[A0][0] = 0x64;
                    c.g[V1][0] = c.g[S4][0];
                    c.g[A1][0] = 0x18;
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x8), c.g[V0][0]);
                    pc = 0x00288060;
                    continue;
                }
                0x00288060 => {
                    c.cycles += 13;
                    c.sw((c.g[V1][0] as u32).wrapping_sub(0x24), c.g[A0][0]);
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x1));
                    c.sw((c.g[V1][0] as u32).wrapping_sub(0x20), c.g[A0][0]);
                    c.sw((c.g[V1][0] as u32).wrapping_sub(0x1c), c.g[A0][0]);
                    c.sw((c.g[V1][0] as u32).wrapping_sub(0x18), c.g[A0][0]);
                    c.sw((c.g[V1][0] as u32).wrapping_sub(0x14), c.g[A0][0]);
                    c.sw((c.g[V1][0] as u32).wrapping_sub(0x10), c.g[A0][0]);
                    c.sw((c.g[V1][0] as u32).wrapping_sub(0xc), c.g[A0][0]);
                    c.sw((c.g[V1][0] as u32).wrapping_sub(0x8), c.g[A0][0]);
                    c.sw((c.g[V1][0] as u32).wrapping_sub(0x4), c.g[A0][0]);
                    c.sw(c.g[V1][0] as u32, 0u64);
                    let t = (c.g[A1][0] as i64) >= 0;
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x28));
                    if t {
                        if back_edge_unwinds(c, 0x00288060) {
                            return Ok(());
                        }
                        pc = 0x00288060;
                        continue;
                    }
                    pc = 0x00288094;
                    continue;
                }
                0x00288094 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[V0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x6478));
                    if t {
                        pc = 0x00288318;
                        continue;
                    }
                    pc = 0x0028809c;
                    continue;
                }
                0x0028809c => {
                    c.cycles += 1;
                    pc = 0x002880a0;
                    continue;
                }
                0x002880a0 => {
                    c.cycles += 10;
                    c.g[RA][0] = sx(0x002880a8);
                    c.g[A0][0] = c.g[SP][0];
                    call_ptr(c, 0x002a7da0, 0x002880a8)?;
                    c.g[S0][0] = c.g[V0][0];
                    c.g[V0][0] = 0x4a0000;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[S1][0] = sx((c.g[V0][0] as u32).wrapping_add(0x35d8));
                    c.g[RA][0] = sx(0x002880c0);
                    c.g[A1][0] = c.g[S1][0];
                    call_ptr(c, 0x0041aa88, 0x002880c0)?;
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = 0x4a0000;
                    if t {
                        pc = 0x002880e0;
                        continue;
                    }
                    pc = 0x002880c8;
                    continue;
                }
                0x002880c8 => {
                    c.cycles += 6;
                    c.g[A0][0] = c.g[SP][0];
                    c.g[A1][0] = c.g[S1][0];
                    c.g[RA][0] = sx(0x002880d8);
                    c.g[A2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x810));
                    call_ptr(c, 0x002a80d8, 0x002880d8)?;
                    let t = true;
                    c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x814));
                    if t {
                        pc = 0x0028819c;
                        continue;
                    }
                    pc = 0x002880e0;
                    continue;
                }
                0x002880e0 => {
                    c.cycles += 6;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[S1][0] = sx((c.g[V0][0] as u32).wrapping_add(0x35e0));
                    c.g[RA][0] = sx(0x002880f0);
                    c.g[A1][0] = c.g[S1][0];
                    call_ptr(c, 0x0041aa88, 0x002880f0)?;
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = 0x4a0000;
                    if t {
                        pc = 0x00288110;
                        continue;
                    }
                    pc = 0x002880f8;
                    continue;
                }
                0x002880f8 => {
                    c.cycles += 6;
                    c.g[A0][0] = c.g[SP][0];
                    c.g[A1][0] = c.g[S1][0];
                    c.g[RA][0] = sx(0x00288108);
                    c.g[A2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x810));
                    call_ptr(c, 0x002a80d8, 0x00288108)?;
                    let t = true;
                    c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x818));
                    if t {
                        pc = 0x0028819c;
                        continue;
                    }
                    pc = 0x00288110;
                    continue;
                }
                0x00288110 => {
                    c.cycles += 6;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[S1][0] = sx((c.g[V0][0] as u32).wrapping_add(0x35e8));
                    c.g[RA][0] = sx(0x00288120);
                    c.g[A1][0] = c.g[S1][0];
                    call_ptr(c, 0x0041aa88, 0x00288120)?;
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = 0x480000;
                    if t {
                        pc = 0x00288140;
                        continue;
                    }
                    pc = 0x00288128;
                    continue;
                }
                0x00288128 => {
                    c.cycles += 6;
                    c.g[A0][0] = c.g[SP][0];
                    c.g[A1][0] = c.g[S1][0];
                    c.g[RA][0] = sx(0x00288138);
                    c.g[A2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x810));
                    call_ptr(c, 0x002a80d8, 0x00288138)?;
                    let t = true;
                    c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x81c));
                    if t {
                        pc = 0x0028819c;
                        continue;
                    }
                    pc = 0x00288140;
                    continue;
                }
                0x00288140 => {
                    c.cycles += 6;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[S1][0] = sx((c.g[V0][0] as u32).wrapping_add(0x2930));
                    c.g[RA][0] = sx(0x00288150);
                    c.g[A1][0] = c.g[S1][0];
                    call_ptr(c, 0x0041aa88, 0x00288150)?;
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = 0x4a0000;
                    if t {
                        pc = 0x00288170;
                        continue;
                    }
                    pc = 0x00288158;
                    continue;
                }
                0x00288158 => {
                    c.cycles += 6;
                    c.g[A0][0] = c.g[SP][0];
                    c.g[A1][0] = c.g[S1][0];
                    c.g[RA][0] = sx(0x00288168);
                    c.g[A2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x810));
                    call_ptr(c, 0x002a80d8, 0x00288168)?;
                    let t = true;
                    c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x820));
                    if t {
                        pc = 0x0028819c;
                        continue;
                    }
                    pc = 0x00288170;
                    continue;
                }
                0x00288170 => {
                    c.cycles += 6;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[S1][0] = sx((c.g[V0][0] as u32).wrapping_add(0x35b0));
                    c.g[RA][0] = sx(0x00288180);
                    c.g[A1][0] = c.g[S1][0];
                    call_ptr(c, 0x0041aa88, 0x00288180)?;
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = 0x480000;
                    if t {
                        pc = 0x002881b4;
                        continue;
                    }
                    pc = 0x00288188;
                    continue;
                }
                0x00288188 => {
                    c.cycles += 5;
                    c.g[A0][0] = c.g[SP][0];
                    c.g[A1][0] = c.g[S1][0];
                    c.g[RA][0] = sx(0x00288198);
                    c.g[A2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x810));
                    call_ptr(c, 0x002a80d8, 0x00288198)?;
                    c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x824));
                    pc = 0x0028819c;
                    continue;
                }
                0x0028819c => {
                    c.cycles += 6;
                    c.g[V1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x6478));
                    c.lo[0] = c.g[A0][0];
                    c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x810));
                    c.madd(0, 3, 3, 19);
                    let t = true;
                    c.sw(c.g[V1][0] as u32, c.g[V0][0]);
                    if t {
                        pc = 0x002882f8;
                        continue;
                    }
                    pc = 0x002881b4;
                    continue;
                }
                0x002881b4 => {
                    c.cycles += 6;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[S1][0] = sx((c.g[V0][0] as u32).wrapping_add(0x2940));
                    c.g[RA][0] = sx(0x002881c4);
                    c.g[A1][0] = c.g[S1][0];
                    call_ptr(c, 0x0041aa88, 0x002881c4)?;
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = 0x4a0000;
                    if t {
                        pc = 0x002881f4;
                        continue;
                    }
                    pc = 0x002881cc;
                    continue;
                }
                0x002881cc => {
                    c.cycles += 10;
                    c.g[A0][0] = c.g[SP][0];
                    c.g[A1][0] = c.g[S1][0];
                    c.g[RA][0] = sx(0x002881dc);
                    c.g[A2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x810));
                    call_ptr(c, 0x002a80d8, 0x002881dc)?;
                    c.g[V1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x6478));
                    c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x810));
                    c.mult(0, 4, 3, 19);
                    c.g[V1][0] = sx((c.g[A0][0] as u32).wrapping_add(c.g[FP][0] as u32));
                    let t = true;
                    c.sw(c.g[V1][0] as u32, c.g[V0][0]);
                    if t {
                        pc = 0x002882f8;
                        continue;
                    }
                    pc = 0x002881f4;
                    continue;
                }
                0x002881f4 => {
                    c.cycles += 6;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[S1][0] = sx((c.g[V0][0] as u32).wrapping_add(0x35f0));
                    c.g[RA][0] = sx(0x00288204);
                    c.g[A1][0] = c.g[S1][0];
                    call_ptr(c, 0x0041aa88, 0x00288204)?;
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = 0x480000;
                    if t {
                        pc = 0x00288234;
                        continue;
                    }
                    pc = 0x0028820c;
                    continue;
                }
                0x0028820c => {
                    c.cycles += 10;
                    c.g[A0][0] = c.g[SP][0];
                    c.g[A1][0] = c.g[S1][0];
                    c.g[RA][0] = sx(0x0028821c);
                    c.g[A2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x810));
                    call_ptr(c, 0x002a80d8, 0x0028821c)?;
                    c.g[V1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x6478));
                    c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x810));
                    c.mult(0, 4, 3, 19);
                    c.g[V1][0] = sx((c.g[A0][0] as u32).wrapping_add(c.g[S7][0] as u32));
                    let t = true;
                    c.sw(c.g[V1][0] as u32, c.g[V0][0]);
                    if t {
                        pc = 0x002882f8;
                        continue;
                    }
                    pc = 0x00288234;
                    continue;
                }
                0x00288234 => {
                    c.cycles += 6;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[S1][0] = sx((c.g[V0][0] as u32).wrapping_add(0x2950));
                    c.g[RA][0] = sx(0x00288244);
                    c.g[A1][0] = c.g[S1][0];
                    call_ptr(c, 0x0041aa88, 0x00288244)?;
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = 0x480000;
                    if t {
                        pc = 0x00288274;
                        continue;
                    }
                    pc = 0x0028824c;
                    continue;
                }
                0x0028824c => {
                    c.cycles += 10;
                    c.g[A0][0] = c.g[SP][0];
                    c.g[A1][0] = c.g[S1][0];
                    c.g[RA][0] = sx(0x0028825c);
                    c.g[A2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x810));
                    call_ptr(c, 0x002a80d8, 0x0028825c)?;
                    c.g[V1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x6478));
                    c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x810));
                    c.mult(0, 4, 3, 19);
                    c.g[V1][0] = sx((c.g[A0][0] as u32).wrapping_add(c.g[S6][0] as u32));
                    let t = true;
                    c.sw(c.g[V1][0] as u32, c.g[V0][0]);
                    if t {
                        pc = 0x002882f8;
                        continue;
                    }
                    pc = 0x00288274;
                    continue;
                }
                0x00288274 => {
                    c.cycles += 6;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[S1][0] = sx((c.g[V0][0] as u32).wrapping_add(0x2960));
                    c.g[RA][0] = sx(0x00288284);
                    c.g[A1][0] = c.g[S1][0];
                    call_ptr(c, 0x0041aa88, 0x00288284)?;
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = 0x4a0000;
                    if t {
                        pc = 0x002882b4;
                        continue;
                    }
                    pc = 0x0028828c;
                    continue;
                }
                0x0028828c => {
                    c.cycles += 10;
                    c.g[A0][0] = c.g[SP][0];
                    c.g[A1][0] = c.g[S1][0];
                    c.g[RA][0] = sx(0x0028829c);
                    c.g[A2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x810));
                    call_ptr(c, 0x002a80d8, 0x0028829c)?;
                    c.g[V1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x6478));
                    c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x810));
                    c.mult(0, 4, 3, 19);
                    c.g[V1][0] = sx((c.g[A0][0] as u32).wrapping_add(c.g[S5][0] as u32));
                    let t = true;
                    c.sw(c.g[V1][0] as u32, c.g[V0][0]);
                    if t {
                        pc = 0x002882f8;
                        continue;
                    }
                    pc = 0x002882b4;
                    continue;
                }
                0x002882b4 => {
                    c.cycles += 6;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[S0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x35f8));
                    c.g[RA][0] = sx(0x002882c4);
                    c.g[A1][0] = c.g[S0][0];
                    call_ptr(c, 0x0041aa88, 0x002882c4)?;
                    let t = c.g[V0][0] != 0u64;
                    c.g[A1][0] = c.g[S0][0];
                    if t {
                        pc = 0x002882f8;
                        continue;
                    }
                    pc = 0x002882cc;
                    continue;
                }
                0x002882cc => {
                    c.cycles += 11;
                    c.g[A0][0] = c.g[SP][0];
                    c.g[RA][0] = sx(0x002882d8);
                    c.g[A2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x810));
                    call_ptr(c, 0x002a80d8, 0x002882d8)?;
                    c.g[V1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x6478));
                    c.lwc1(0, (c.g[SP][0] as u32).wrapping_add(0x810));
                    c.cvt_s_w(0, 0);
                    c.lwc1(1, (c.g[GP][0] as u32).wrapping_sub(0x461c));
                    c.mult(0, 2, 3, 19);
                    c.mul_s(0, 0, 1);
                    c.g[V1][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[S4][0] as u32));
                    c.swc1(0, c.g[V1][0] as u32);
                    pc = 0x002882f8;
                    continue;
                }
                0x002882f8 => {
                    c.cycles += 4;
                    c.g[RA][0] = sx(0x00288300);
                    c.g[A0][0] = c.g[SP][0];
                    call_ptr(c, 0x002a7f90, 0x00288300)?;
                    let t = c.g[V0][0] == 0u64;

                    if t {
                        if back_edge_unwinds(c, 0x002880a0) {
                            return Ok(());
                        }
                        pc = 0x002880a0;
                        continue;
                    }
                    pc = 0x00288308;
                    continue;
                }
                0x00288308 => {
                    c.cycles += 4;
                    c.g[V0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x6478));
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x1));
                    c.sw((c.g[S2][0] as u32).wrapping_add(0x6478), c.g[V0][0]);
                    c.g[V0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x6478));
                    pc = 0x00288318;
                    continue;
                }
                0x00288318 => {
                    c.cycles += 3;
                    c.g[V0][0] = ((c.g[V0][0] as i64) < 25i64) as u64;
                    let t = c.g[V0][0] == 0u64;
                    c.g[A0][0] = c.g[SP][0];
                    if t {
                        pc = 0x00288338;
                        continue;
                    }
                    pc = 0x00288324;
                    continue;
                }
                0x00288324 => {
                    c.cycles += 4;
                    c.g[RA][0] = sx(0x0028832c);
                    c.g[A0][0] = c.g[SP][0];
                    call_ptr(c, 0x002a7b08, 0x0028832c)?;
                    let t = c.g[V0][0] != 0u64;
                    c.g[S3][0] = 0x28;
                    if t {
                        if back_edge_unwinds(c, 0x002882f8) {
                            return Ok(());
                        }
                        pc = 0x002882f8;
                        continue;
                    }
                    pc = 0x00288334;
                    continue;
                }
                0x00288334 => {
                    c.cycles += 1;
                    c.g[A0][0] = c.g[SP][0];
                    pc = 0x00288338;
                    continue;
                }
                0x00288338 => {
                    c.cycles += 14;
                    c.g[RA][0] = sx(0x00288340);
                    c.g[A1][0] = 0x2;
                    call_ptr(c, 0x002a7890, 0x00288340)?;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x8c0));
                    c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x8b0));
                    c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x8a0));
                    c.lq(19, (c.g[SP][0] as u32).wrapping_add(0x890));
                    c.lq(20, (c.g[SP][0] as u32).wrapping_add(0x880));
                    c.lq(21, (c.g[SP][0] as u32).wrapping_add(0x870));
                    c.lq(22, (c.g[SP][0] as u32).wrapping_add(0x860));
                    c.lq(23, (c.g[SP][0] as u32).wrapping_add(0x850));
                    c.lq(30, (c.g[SP][0] as u32).wrapping_add(0x840));
                    c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x830));
                    let t = c.g[RA][0] as u32;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x8d0));
                    c.pc = t;
                    return Ok(());
                }
                _ => {
                    c.jump_out(pc, 0x00287fc8, 0x00288370);
                    return Ok(());
                }
            }
        }
    });
}

/// Native resume of `ssx_audio_system_load_volume_config` (converted from the `generated` body): any entry
/// other than 0x00287fc8, after an unwound callee or event.
#[allow(
    unreachable_code,
    unused_assignments,
    unused_labels,
    unused_mut,
    unused_variables
)]
fn ssx_audio_system_load_volume_config_resume(c: &mut Cpu) {
    guest(c, |c| {
        let mut pc: u32 = c.pc;
        loop {
            match pc {
                0x00287fc8 => {
                    c.cycles += 38;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x8d0));
                    c.g[A1][0] = c.lw((c.g[GP][0] as u32).wrapping_add(0x470));
                    c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x8a0));
                    c.g[A2][0] = 0x100;
                    c.g[S2][0] = c.g[A0][0];
                    c.sq(20, (c.g[SP][0] as u32).wrapping_add(0x880));
                    c.g[V0][0] = sx((c.g[S2][0] as u32).wrapping_add(0x647c));
                    c.g[A0][0] = sx((c.g[S2][0] as u32).wrapping_add(0x6480));
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x814), c.g[V0][0]);
                    c.g[S4][0] = sx((c.g[S2][0] as u32).wrapping_add(0x64a0));
                    c.g[V0][0] = sx((c.g[S2][0] as u32).wrapping_add(0x6484));
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x818), c.g[A0][0]);
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x81c), c.g[V0][0]);
                    c.g[A0][0] = sx((c.g[S2][0] as u32).wrapping_add(0x6488));
                    c.g[V0][0] = sx((c.g[S2][0] as u32).wrapping_add(0x648c));
                    c.sq(21, (c.g[SP][0] as u32).wrapping_add(0x870));
                    c.sq(22, (c.g[SP][0] as u32).wrapping_add(0x860));
                    c.g[S5][0] = sx((c.g[S2][0] as u32).wrapping_add(0x649c));
                    c.sq(23, (c.g[SP][0] as u32).wrapping_add(0x850));
                    c.g[S6][0] = sx((c.g[S2][0] as u32).wrapping_add(0x6498));
                    c.sq(30, (c.g[SP][0] as u32).wrapping_add(0x840));
                    c.g[S7][0] = sx((c.g[S2][0] as u32).wrapping_add(0x6494));
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x820), c.g[A0][0]);
                    c.g[FP][0] = sx((c.g[S2][0] as u32).wrapping_add(0x6490));
                    c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x8c0));
                    c.g[A0][0] = c.g[SP][0];
                    c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x8b0));
                    c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x890));
                    c.sd((c.g[SP][0] as u32).wrapping_add(0x830), c.g[RA][0]);
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x824), c.g[V0][0]);
                    c.g[RA][0] = sx(0x00288048);
                    c.sw((c.g[S2][0] as u32).wrapping_add(0x6478), 0u64);
                    call_ptr(c, 0x002a77f8, 0x00288048)?;
                    c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x4));
                    c.g[A0][0] = 0x64;
                    c.g[V1][0] = c.g[S4][0];
                    c.g[A1][0] = 0x18;
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x8), c.g[V0][0]);
                    pc = 0x00288060;
                    continue;
                }
                0x00288060 => {
                    c.cycles += 13;
                    c.sw((c.g[V1][0] as u32).wrapping_sub(0x24), c.g[A0][0]);
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_sub(0x1));
                    c.sw((c.g[V1][0] as u32).wrapping_sub(0x20), c.g[A0][0]);
                    c.sw((c.g[V1][0] as u32).wrapping_sub(0x1c), c.g[A0][0]);
                    c.sw((c.g[V1][0] as u32).wrapping_sub(0x18), c.g[A0][0]);
                    c.sw((c.g[V1][0] as u32).wrapping_sub(0x14), c.g[A0][0]);
                    c.sw((c.g[V1][0] as u32).wrapping_sub(0x10), c.g[A0][0]);
                    c.sw((c.g[V1][0] as u32).wrapping_sub(0xc), c.g[A0][0]);
                    c.sw((c.g[V1][0] as u32).wrapping_sub(0x8), c.g[A0][0]);
                    c.sw((c.g[V1][0] as u32).wrapping_sub(0x4), c.g[A0][0]);
                    c.sw(c.g[V1][0] as u32, 0u64);
                    let t = (c.g[A1][0] as i64) >= 0;
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x28));
                    if t {
                        if back_edge_unwinds(c, 0x00288060) {
                            return Ok(());
                        }
                        pc = 0x00288060;
                        continue;
                    }
                    pc = 0x00288094;
                    continue;
                }
                0x00288094 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[V0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x6478));
                    if t {
                        pc = 0x00288318;
                        continue;
                    }
                    pc = 0x0028809c;
                    continue;
                }
                0x0028809c => {
                    c.cycles += 1;
                    pc = 0x002880a0;
                    continue;
                }
                0x002880a0 => {
                    c.cycles += 10;
                    c.g[RA][0] = sx(0x002880a8);
                    c.g[A0][0] = c.g[SP][0];
                    call_ptr(c, 0x002a7da0, 0x002880a8)?;
                    c.g[S0][0] = c.g[V0][0];
                    c.g[V0][0] = 0x4a0000;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[S1][0] = sx((c.g[V0][0] as u32).wrapping_add(0x35d8));
                    c.g[RA][0] = sx(0x002880c0);
                    c.g[A1][0] = c.g[S1][0];
                    call_ptr(c, 0x0041aa88, 0x002880c0)?;
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = 0x4a0000;
                    if t {
                        pc = 0x002880e0;
                        continue;
                    }
                    pc = 0x002880c8;
                    continue;
                }
                0x002880c8 => {
                    c.cycles += 6;
                    c.g[A0][0] = c.g[SP][0];
                    c.g[A1][0] = c.g[S1][0];
                    c.g[RA][0] = sx(0x002880d8);
                    c.g[A2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x810));
                    call_ptr(c, 0x002a80d8, 0x002880d8)?;
                    let t = true;
                    c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x814));
                    if t {
                        pc = 0x0028819c;
                        continue;
                    }
                    pc = 0x002880e0;
                    continue;
                }
                0x002880e0 => {
                    c.cycles += 6;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[S1][0] = sx((c.g[V0][0] as u32).wrapping_add(0x35e0));
                    c.g[RA][0] = sx(0x002880f0);
                    c.g[A1][0] = c.g[S1][0];
                    call_ptr(c, 0x0041aa88, 0x002880f0)?;
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = 0x4a0000;
                    if t {
                        pc = 0x00288110;
                        continue;
                    }
                    pc = 0x002880f8;
                    continue;
                }
                0x002880f8 => {
                    c.cycles += 6;
                    c.g[A0][0] = c.g[SP][0];
                    c.g[A1][0] = c.g[S1][0];
                    c.g[RA][0] = sx(0x00288108);
                    c.g[A2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x810));
                    call_ptr(c, 0x002a80d8, 0x00288108)?;
                    let t = true;
                    c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x818));
                    if t {
                        pc = 0x0028819c;
                        continue;
                    }
                    pc = 0x00288110;
                    continue;
                }
                0x00288110 => {
                    c.cycles += 6;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[S1][0] = sx((c.g[V0][0] as u32).wrapping_add(0x35e8));
                    c.g[RA][0] = sx(0x00288120);
                    c.g[A1][0] = c.g[S1][0];
                    call_ptr(c, 0x0041aa88, 0x00288120)?;
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = 0x480000;
                    if t {
                        pc = 0x00288140;
                        continue;
                    }
                    pc = 0x00288128;
                    continue;
                }
                0x00288128 => {
                    c.cycles += 6;
                    c.g[A0][0] = c.g[SP][0];
                    c.g[A1][0] = c.g[S1][0];
                    c.g[RA][0] = sx(0x00288138);
                    c.g[A2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x810));
                    call_ptr(c, 0x002a80d8, 0x00288138)?;
                    let t = true;
                    c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x81c));
                    if t {
                        pc = 0x0028819c;
                        continue;
                    }
                    pc = 0x00288140;
                    continue;
                }
                0x00288140 => {
                    c.cycles += 6;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[S1][0] = sx((c.g[V0][0] as u32).wrapping_add(0x2930));
                    c.g[RA][0] = sx(0x00288150);
                    c.g[A1][0] = c.g[S1][0];
                    call_ptr(c, 0x0041aa88, 0x00288150)?;
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = 0x4a0000;
                    if t {
                        pc = 0x00288170;
                        continue;
                    }
                    pc = 0x00288158;
                    continue;
                }
                0x00288158 => {
                    c.cycles += 6;
                    c.g[A0][0] = c.g[SP][0];
                    c.g[A1][0] = c.g[S1][0];
                    c.g[RA][0] = sx(0x00288168);
                    c.g[A2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x810));
                    call_ptr(c, 0x002a80d8, 0x00288168)?;
                    let t = true;
                    c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x820));
                    if t {
                        pc = 0x0028819c;
                        continue;
                    }
                    pc = 0x00288170;
                    continue;
                }
                0x00288170 => {
                    c.cycles += 6;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[S1][0] = sx((c.g[V0][0] as u32).wrapping_add(0x35b0));
                    c.g[RA][0] = sx(0x00288180);
                    c.g[A1][0] = c.g[S1][0];
                    call_ptr(c, 0x0041aa88, 0x00288180)?;
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = 0x480000;
                    if t {
                        pc = 0x002881b4;
                        continue;
                    }
                    pc = 0x00288188;
                    continue;
                }
                0x00288188 => {
                    c.cycles += 5;
                    c.g[A0][0] = c.g[SP][0];
                    c.g[A1][0] = c.g[S1][0];
                    c.g[RA][0] = sx(0x00288198);
                    c.g[A2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x810));
                    call_ptr(c, 0x002a80d8, 0x00288198)?;
                    c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x824));
                    pc = 0x0028819c;
                    continue;
                }
                0x0028819c => {
                    c.cycles += 6;
                    c.g[V1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x6478));
                    c.lo[0] = c.g[A0][0];
                    c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x810));
                    c.madd(0, 3, 3, 19);
                    let t = true;
                    c.sw(c.g[V1][0] as u32, c.g[V0][0]);
                    if t {
                        pc = 0x002882f8;
                        continue;
                    }
                    pc = 0x002881b4;
                    continue;
                }
                0x002881b4 => {
                    c.cycles += 6;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[S1][0] = sx((c.g[V0][0] as u32).wrapping_add(0x2940));
                    c.g[RA][0] = sx(0x002881c4);
                    c.g[A1][0] = c.g[S1][0];
                    call_ptr(c, 0x0041aa88, 0x002881c4)?;
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = 0x4a0000;
                    if t {
                        pc = 0x002881f4;
                        continue;
                    }
                    pc = 0x002881cc;
                    continue;
                }
                0x002881cc => {
                    c.cycles += 10;
                    c.g[A0][0] = c.g[SP][0];
                    c.g[A1][0] = c.g[S1][0];
                    c.g[RA][0] = sx(0x002881dc);
                    c.g[A2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x810));
                    call_ptr(c, 0x002a80d8, 0x002881dc)?;
                    c.g[V1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x6478));
                    c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x810));
                    c.mult(0, 4, 3, 19);
                    c.g[V1][0] = sx((c.g[A0][0] as u32).wrapping_add(c.g[FP][0] as u32));
                    let t = true;
                    c.sw(c.g[V1][0] as u32, c.g[V0][0]);
                    if t {
                        pc = 0x002882f8;
                        continue;
                    }
                    pc = 0x002881f4;
                    continue;
                }
                0x002881f4 => {
                    c.cycles += 6;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[S1][0] = sx((c.g[V0][0] as u32).wrapping_add(0x35f0));
                    c.g[RA][0] = sx(0x00288204);
                    c.g[A1][0] = c.g[S1][0];
                    call_ptr(c, 0x0041aa88, 0x00288204)?;
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = 0x480000;
                    if t {
                        pc = 0x00288234;
                        continue;
                    }
                    pc = 0x0028820c;
                    continue;
                }
                0x0028820c => {
                    c.cycles += 10;
                    c.g[A0][0] = c.g[SP][0];
                    c.g[A1][0] = c.g[S1][0];
                    c.g[RA][0] = sx(0x0028821c);
                    c.g[A2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x810));
                    call_ptr(c, 0x002a80d8, 0x0028821c)?;
                    c.g[V1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x6478));
                    c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x810));
                    c.mult(0, 4, 3, 19);
                    c.g[V1][0] = sx((c.g[A0][0] as u32).wrapping_add(c.g[S7][0] as u32));
                    let t = true;
                    c.sw(c.g[V1][0] as u32, c.g[V0][0]);
                    if t {
                        pc = 0x002882f8;
                        continue;
                    }
                    pc = 0x00288234;
                    continue;
                }
                0x00288234 => {
                    c.cycles += 6;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[S1][0] = sx((c.g[V0][0] as u32).wrapping_add(0x2950));
                    c.g[RA][0] = sx(0x00288244);
                    c.g[A1][0] = c.g[S1][0];
                    call_ptr(c, 0x0041aa88, 0x00288244)?;
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = 0x480000;
                    if t {
                        pc = 0x00288274;
                        continue;
                    }
                    pc = 0x0028824c;
                    continue;
                }
                0x0028824c => {
                    c.cycles += 10;
                    c.g[A0][0] = c.g[SP][0];
                    c.g[A1][0] = c.g[S1][0];
                    c.g[RA][0] = sx(0x0028825c);
                    c.g[A2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x810));
                    call_ptr(c, 0x002a80d8, 0x0028825c)?;
                    c.g[V1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x6478));
                    c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x810));
                    c.mult(0, 4, 3, 19);
                    c.g[V1][0] = sx((c.g[A0][0] as u32).wrapping_add(c.g[S6][0] as u32));
                    let t = true;
                    c.sw(c.g[V1][0] as u32, c.g[V0][0]);
                    if t {
                        pc = 0x002882f8;
                        continue;
                    }
                    pc = 0x00288274;
                    continue;
                }
                0x00288274 => {
                    c.cycles += 6;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[S1][0] = sx((c.g[V0][0] as u32).wrapping_add(0x2960));
                    c.g[RA][0] = sx(0x00288284);
                    c.g[A1][0] = c.g[S1][0];
                    call_ptr(c, 0x0041aa88, 0x00288284)?;
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = 0x4a0000;
                    if t {
                        pc = 0x002882b4;
                        continue;
                    }
                    pc = 0x0028828c;
                    continue;
                }
                0x0028828c => {
                    c.cycles += 10;
                    c.g[A0][0] = c.g[SP][0];
                    c.g[A1][0] = c.g[S1][0];
                    c.g[RA][0] = sx(0x0028829c);
                    c.g[A2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x810));
                    call_ptr(c, 0x002a80d8, 0x0028829c)?;
                    c.g[V1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x6478));
                    c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x810));
                    c.mult(0, 4, 3, 19);
                    c.g[V1][0] = sx((c.g[A0][0] as u32).wrapping_add(c.g[S5][0] as u32));
                    let t = true;
                    c.sw(c.g[V1][0] as u32, c.g[V0][0]);
                    if t {
                        pc = 0x002882f8;
                        continue;
                    }
                    pc = 0x002882b4;
                    continue;
                }
                0x002882b4 => {
                    c.cycles += 6;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[S0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x35f8));
                    c.g[RA][0] = sx(0x002882c4);
                    c.g[A1][0] = c.g[S0][0];
                    call_ptr(c, 0x0041aa88, 0x002882c4)?;
                    let t = c.g[V0][0] != 0u64;
                    c.g[A1][0] = c.g[S0][0];
                    if t {
                        pc = 0x002882f8;
                        continue;
                    }
                    pc = 0x002882cc;
                    continue;
                }
                0x002882cc => {
                    c.cycles += 11;
                    c.g[A0][0] = c.g[SP][0];
                    c.g[RA][0] = sx(0x002882d8);
                    c.g[A2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x810));
                    call_ptr(c, 0x002a80d8, 0x002882d8)?;
                    c.g[V1][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x6478));
                    c.lwc1(0, (c.g[SP][0] as u32).wrapping_add(0x810));
                    c.cvt_s_w(0, 0);
                    c.lwc1(1, (c.g[GP][0] as u32).wrapping_sub(0x461c));
                    c.mult(0, 2, 3, 19);
                    c.mul_s(0, 0, 1);
                    c.g[V1][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[S4][0] as u32));
                    c.swc1(0, c.g[V1][0] as u32);
                    pc = 0x002882f8;
                    continue;
                }
                0x002882f8 => {
                    c.cycles += 4;
                    c.g[RA][0] = sx(0x00288300);
                    c.g[A0][0] = c.g[SP][0];
                    call_ptr(c, 0x002a7f90, 0x00288300)?;
                    let t = c.g[V0][0] == 0u64;

                    if t {
                        if back_edge_unwinds(c, 0x002880a0) {
                            return Ok(());
                        }
                        pc = 0x002880a0;
                        continue;
                    }
                    pc = 0x00288308;
                    continue;
                }
                0x00288308 => {
                    c.cycles += 4;
                    c.g[V0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x6478));
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x1));
                    c.sw((c.g[S2][0] as u32).wrapping_add(0x6478), c.g[V0][0]);
                    c.g[V0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x6478));
                    pc = 0x00288318;
                    continue;
                }
                0x00288318 => {
                    c.cycles += 3;
                    c.g[V0][0] = ((c.g[V0][0] as i64) < 25i64) as u64;
                    let t = c.g[V0][0] == 0u64;
                    c.g[A0][0] = c.g[SP][0];
                    if t {
                        pc = 0x00288338;
                        continue;
                    }
                    pc = 0x00288324;
                    continue;
                }
                0x00288324 => {
                    c.cycles += 4;
                    c.g[RA][0] = sx(0x0028832c);
                    c.g[A0][0] = c.g[SP][0];
                    call_ptr(c, 0x002a7b08, 0x0028832c)?;
                    let t = c.g[V0][0] != 0u64;
                    c.g[S3][0] = 0x28;
                    if t {
                        if back_edge_unwinds(c, 0x002882f8) {
                            return Ok(());
                        }
                        pc = 0x002882f8;
                        continue;
                    }
                    pc = 0x00288334;
                    continue;
                }
                0x00288334 => {
                    c.cycles += 1;
                    c.g[A0][0] = c.g[SP][0];
                    pc = 0x00288338;
                    continue;
                }
                0x00288338 => {
                    c.cycles += 14;
                    c.g[RA][0] = sx(0x00288340);
                    c.g[A1][0] = 0x2;
                    call_ptr(c, 0x002a7890, 0x00288340)?;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x8c0));
                    c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x8b0));
                    c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x8a0));
                    c.lq(19, (c.g[SP][0] as u32).wrapping_add(0x890));
                    c.lq(20, (c.g[SP][0] as u32).wrapping_add(0x880));
                    c.lq(21, (c.g[SP][0] as u32).wrapping_add(0x870));
                    c.lq(22, (c.g[SP][0] as u32).wrapping_add(0x860));
                    c.lq(23, (c.g[SP][0] as u32).wrapping_add(0x850));
                    c.lq(30, (c.g[SP][0] as u32).wrapping_add(0x840));
                    c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x830));
                    let t = c.g[RA][0] as u32;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x8d0));
                    c.pc = t;
                    return Ok(());
                }
                _ => {
                    c.jump_out(pc, 0x00287fc8, 0x00288370);
                    return Ok(());
                }
            }
        }
    });
}



/// `SSXAudioSystem_ReadPlaylistNames(self)` (0x00289470): when the playlist
/// file exists, read up to 20 section names into `self + 0x60a4` (0x14 bytes
/// each; `+0x6234` is the count, 0 when the file is missing).
///
/// The normal entry only, transcribed from the generated body.
pub fn ssx_audio_system_read_playlist_names(c: &mut Cpu) {
    if c.pc != 0x00289470 {
        return ssx_audio_system_read_playlist_names_resume(c);
    }
    guest(c, |c| {
        c.cycles += 10;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x840));
        c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x830));
        c.g[S0][0] = c.g[A0][0];
        c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x820));
        c.g[A0][0] = c.lw((c.g[GP][0] as u32).wrapping_add(0x46c));
        c.sd((c.g[SP][0] as u32).wrapping_add(0x810), c.g[RA][0]);
        c.g[RA][0] = sx(0x00289490);
        call_ptr(c, 0x00317f38, 0x00289490)?;
        let missing = c.g[V0][0] == 0u64;
        c.g[A1][0] = c.lw((c.g[GP][0] as u32).wrapping_add(0x46c));
        if missing {
            // no playlist file (0x00289504): count 0
            c.cycles += 2;
            c.sw((c.g[S0][0] as u32).wrapping_add(0x6234), 0u64);
            c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x830));
        } else {
            // open the file and read the section names (0x00289498)
            c.cycles += 6;
            c.g[A0][0] = c.g[SP][0];
            c.g[A2][0] = 0x100;
            c.g[RA][0] = sx(0x002894a8);
            c.g[S1][0] = 0x14;
            call_ptr(c, 0x002a77f8, 0x002894a8)?;
            c.sw((c.g[S0][0] as u32).wrapping_add(0x6234), 0u64);
            loop {
                // room left? (0x002894d0)
                c.cycles += 4;
                c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x6234));
                c.g[V0][0] = ((c.g[V0][0] as i64) < 20i64) as u64;
                let full = c.g[V0][0] == 0u64;
                c.g[A0][0] = c.g[SP][0];
                if full {
                    break;
                }
                // next section (0x002894e0)
                c.cycles += 4;
                c.g[RA][0] = sx(0x002894e8);
                c.g[A0][0] = c.g[SP][0];
                call_ptr(c, 0x002a7b08, 0x002894e8)?;
                if c.g[V0][0] == 0u64 {
                    // no more sections (0x002894f0)
                    c.cycles += 1;
                    c.g[A0][0] = c.g[SP][0];
                    break;
                }
                c.g[A0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x6234));
                if back_edge_unwinds(c, 0x002894b0) {
                    return Ok(());
                }
                // store the name at +0x60a4 + count * 0x14 (0x002894b0)
                c.cycles += 8;
                c.g[A1][0] = c.g[V0][0];
                c.mult(0, 4, 4, 17);
                c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x60a4));
                c.g[RA][0] = sx(0x002894c4);
                c.g[A0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                call_ptr(c, 0x004166f4, 0x002894c4)?;
                c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x6234));
                c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x1));
                c.sw((c.g[S0][0] as u32).wrapping_add(0x6234), c.g[V1][0]);
            }
            // close the file (0x002894f4)
            c.cycles += 4;
            c.g[RA][0] = sx(0x002894fc);
            c.g[A1][0] = 0x2;
            call_ptr(c, 0x002a7890, 0x002894fc)?;
            c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x830));
        }
        // epilogue (0x0028950c)
        c.cycles += 4;
        c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x820));
        c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x810));
        let t = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x840));
        c.pc = t;
        Ok(())
    });
}

/// Native resume of `ssx_audio_system_read_playlist_names` (converted from the `generated` body): any entry
/// other than 0x00289470, after an unwound callee or event.
#[allow(
    unreachable_code,
    unused_assignments,
    unused_labels,
    unused_mut,
    unused_variables
)]
fn ssx_audio_system_read_playlist_names_resume(c: &mut Cpu) {
    guest(c, |c| {
        let mut pc: u32 = c.pc;
        loop {
            match pc {
                0x00289470 => {
                    c.cycles += 10;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x840));
                    c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x830));
                    c.g[S0][0] = c.g[A0][0];
                    c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x820));
                    c.g[A0][0] = c.lw((c.g[GP][0] as u32).wrapping_add(0x46c));
                    c.sd((c.g[SP][0] as u32).wrapping_add(0x810), c.g[RA][0]);
                    c.g[RA][0] = sx(0x00289490);
                    call_ptr(c, 0x00317f38, 0x00289490)?;
                    let t = c.g[V0][0] == 0u64;
                    c.g[A1][0] = c.lw((c.g[GP][0] as u32).wrapping_add(0x46c));
                    if t {
                        pc = 0x00289504;
                        continue;
                    }
                    pc = 0x00289498;
                    continue;
                }
                0x00289498 => {
                    c.cycles += 6;
                    c.g[A0][0] = c.g[SP][0];
                    c.g[A2][0] = 0x100;
                    c.g[RA][0] = sx(0x002894a8);
                    c.g[S1][0] = 0x14;
                    call_ptr(c, 0x002a77f8, 0x002894a8)?;
                    let t = true;
                    c.sw((c.g[S0][0] as u32).wrapping_add(0x6234), 0u64);
                    if t {
                        pc = 0x002894d0;
                        continue;
                    }
                    pc = 0x002894b0;
                    continue;
                }
                0x002894b0 => {
                    c.cycles += 8;
                    c.g[A1][0] = c.g[V0][0];
                    c.mult(0, 4, 4, 17);
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x60a4));
                    c.g[RA][0] = sx(0x002894c4);
                    c.g[A0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    call_ptr(c, 0x004166f4, 0x002894c4)?;
                    c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x6234));
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x1));
                    c.sw((c.g[S0][0] as u32).wrapping_add(0x6234), c.g[V1][0]);
                    pc = 0x002894d0;
                    continue;
                }
                0x002894d0 => {
                    c.cycles += 4;
                    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x6234));
                    c.g[V0][0] = ((c.g[V0][0] as i64) < 20i64) as u64;
                    let t = c.g[V0][0] == 0u64;
                    c.g[A0][0] = c.g[SP][0];
                    if t {
                        pc = 0x002894f4;
                        continue;
                    }
                    pc = 0x002894e0;
                    continue;
                }
                0x002894e0 => {
                    c.cycles += 4;
                    c.g[RA][0] = sx(0x002894e8);
                    c.g[A0][0] = c.g[SP][0];
                    call_ptr(c, 0x002a7b08, 0x002894e8)?;

                    if c.g[V0][0] != 0u64 {
                        c.g[A0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x6234));
                        if back_edge_unwinds(c, 0x002894b0) {
                            return Ok(());
                        }
                        pc = 0x002894b0;
                        continue;
                    }
                    pc = 0x002894f0;
                    continue;
                }
                0x002894f0 => {
                    c.cycles += 1;
                    c.g[A0][0] = c.g[SP][0];
                    pc = 0x002894f4;
                    continue;
                }
                0x002894f4 => {
                    c.cycles += 4;
                    c.g[RA][0] = sx(0x002894fc);
                    c.g[A1][0] = 0x2;
                    call_ptr(c, 0x002a7890, 0x002894fc)?;
                    let t = true;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x830));
                    if t {
                        pc = 0x0028950c;
                        continue;
                    }
                    pc = 0x00289504;
                    continue;
                }
                0x00289504 => {
                    c.cycles += 2;
                    c.sw((c.g[S0][0] as u32).wrapping_add(0x6234), 0u64);
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x830));
                    pc = 0x0028950c;
                    continue;
                }
                0x0028950c => {
                    c.cycles += 4;
                    c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x820));
                    c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x810));
                    let t = c.g[RA][0] as u32;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x840));
                    c.pc = t;
                    return Ok(());
                }
                _ => {
                    c.jump_out(pc, 0x00289470, 0x0028951c);
                    return Ok(());
                }
            }
        }
    });
}

// ---------------------------------------------------------------------------
// SSXAudioSystem_dtor (0x285210)
// ---------------------------------------------------------------------------








#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::difftest::check;


    pub(crate) use crate::game::fe::uitemplatemap::tests::oc777_install_fakes;

    pub(crate) use crate::game::sound::icepick::worldtriggermanager::tests::oc784_install_fakes;

    use crate::difftest::fakes;

    use crate::difftest::fakes::machine;





    use crate::difftest::Rng;
    use crate::difftest::DATA;
    use crate::difftest::GAME_GP;




































    use ssx3_ee as ee;







    // ---------------------------------------------------------------- audio






    // ------------------------------------------------------------------
    // Audio.


    // --------------------------------------------------------------- sound


    // ------------------------------------------------------------------
    // Audio.



    // ------------------------------------------------------------------
    // Audio.













    // ------------------------------------------------------------------ audio


    // ---------------------------------------------------------------- scripts



    // ---------------------------------------------------------------- audio




    use ssx3_ee_rt::Cpu;


    // ---------------------------------------- SSXAudioSystem_UpdateSpeechDucking


    // ------------------------------------------- SSXAudioSystem_UpdateMixRamp


    // `SSXAudioSystem_IsAnyViewInRange`: 0..3 views, near or far, in
    // front or behind, no game module (one view); then events off,
    // delivered, or unwinding at the loop's back edge and re-entering at
    // the head.
    crate::difftest::events::driven!(oc305_gen_view_in_range, ee::s07::f_00288c08__generated);





    use std::ptr::addr_of_mut;
    use std::sync::atomic::AtomicUsize;

    pub(crate) use crate::game::fe::feridermanager::tests::oc777_pat;









    pub(crate) use crate::game::fe::festatetrophyroom::tests::oc784_arm;

    pub(crate) use crate::game::fe::festatetrophyroom::tests::OC784_OBJ;
    pub(crate) use crate::game::fe::ovtemplatedialog::tests::oc784_force;
    pub(crate) use crate::game::fe::ovtemplatedialog::tests::oc784_force_zero;

    pub(crate) use crate::game::fe::ovtemplatedialog::tests::OC784_FILE;
    pub(crate) use crate::game::fe::uitemplatemap::tests::oc777_gate;

    pub(crate) use crate::game::fe::uitemplatemap::tests::OC777_OBJ;


    pub(crate) use crate::game::sound::icepick::worldtriggermanager::tests::oc784_count;
    pub(crate) use crate::game::sound::soundsys::tests::oc777_tables;

    // -- SSXAudioSystem_SetupChannelGains --------------------------------



    /// Shared fixture of the front-end audio load: the audio system object
    /// (`this`), its music system pointer (+0x118) and stream-system chain,
    /// the object at +0x5558 whose vtable entry 2 is a fake, and the game
    /// tables the channel-gain setup dispatches on.
    pub(crate) fn oc777_audio_fixture(c: &mut Cpu, r: &mut Rng) {
        oc777_tables(c);
        let this = OC777_OBJ;
        let music = OC777_OBJ + 0x1000;
        let bank_man = OC777_OBJ + 0x1100;
        let gain_obj = OC777_OBJ + 0x1200;
        c.bus.write32(this + 0x118, music);
        c.bus.write32(music, bank_man);
        c.bus.write32(bank_man + 0xacc, r.next_u32());
        c.bus.write32(this + 0x5558, gain_obj);
        c.bus.write16(gain_obj + 0x10, (r.next_u32() & 0x7c) as u16);
        c.bus.write32(gain_obj + 0x14, fakes::FAKE + 0x20);
        c.bus.write32(this + 0x608c, r.next_u32());
        c.bus.write32(GAME_GP + 0x464, r.next_u32());
        c.g[A0][0] = sx(this);
    }

    /// `SSXAudioSystem_LoadFrontEndAudio`: the ini parser calls are gated
    /// fakes with scripted results (section found or not, end-of-file after
    /// 0..4 keys, `strcasecmp` equal for some keys); the channel-gain setup,
    /// `SetChannelVolume`, `GetName` and `SndBankMan_LoadBank` run for real
    /// (the parser object is zeroed stack, so `GetName` ends at once).
    #[test]
    fn ssx_audio_system_load_front_end_audio_matches() {
        oc777_install_fakes();
        check(
            ee::s07::f_00285fb0__generated,
            ssx_audio_system_load_front_end_audio,
            72,
            &|c, seed| {
                let mut r = machine(c, seed, 0x777d, 60);
                c.pc = 0x0028_5fb0;
                oc777_gate(c);
                oc777_audio_fixture(c, &mut r);
                oc777_pat(c, 0x002a_7bf8, r.next_u32() & 3, 0);
                oc777_pat(c, 0x002a_7f90, r.next_u32() & 0xf, 0);
                oc777_pat(c, 0x0041_aa88, r.next_u32() & 0xff, 0);
                oc777_pat(c, 0x0028_b830, r.next_u32() & 3, 0);
            },
        );
    }

    /// The first `n` calls of the fake for `addr` return 1.
    pub(crate) fn oc784_first_ones(c: &mut Cpu, addr: u32, n: u32) {
        c.bus.write32(oc784_count(addr), n);
    }

    /// `SSXAudioSystem_LoadPlaylist`: section found or not, how many names
    /// mismatch before the match (or none matches), and the unwinds. The song
    /// scan loop (`IsEOF` false) needs the real `IniParser_ReadToken`
    /// (0x2a7da0, no override slot), so `IsEOF` always reports end of file.
    #[test]
    fn ssx_audio_system_load_playlist_matches() {
        oc784_install_fakes();
        fakes::covered(
            ee::s07::f_00289520__generated,
            ssx_audio_system_load_playlist,
            250,
            &|c, seed| {
                let mut r = machine(c, seed, 0x784d, 10);
                oc784_arm(c);
                c.pc = 0x0028_9520;
                c.g[A0][0] = sx(OC784_OBJ);
                c.g[A1][0] = sx(OC784_FILE);
                c.bus.write32(GAME_GP + 0x46c, r.next_u32());
                c.bus.write32(OC784_OBJ + 0x510, r.next_u32());
                c.bus.write32(OC784_OBJ + 0x514, r.next_u32());
                if seed % 3 == 0 {
                    oc784_force_zero(c, 0x002a_7c68);
                } else {
                    oc784_force(c, 0x002a_7c68, 5);
                }
                oc784_force(c, 0x002a_7f90, 5);
                oc784_first_ones(c, 0x0041_65a8, (seed / 3) % 22);
                if (seed / 66) % 2 == 0 {
                    oc784_force_zero(c, 0x0041_65a8);
                }
            },
        );
    }




    use crate::difftest::fresh;

    use crate::difftest::run_generated;
    use std::collections::BTreeSet;

    /// Gate word of the oc805 fakes: they act only on machines that hold the magic here.
    pub(crate) const OC805_CTRL: u32 = DATA + 0x20_0000;

    pub(crate) const OC805_MAGIC: u32 = 0x0c80_5a5a;

    /// Result queues of the fakes: one 0x80-byte record per callee at `OC805_Q + 0x80 * index`
    /// (word 0: calls made, word 1: code after the queue ran out, words 2..: queued codes).
    pub(crate) const OC805_Q: u32 = DATA + 0x20_1000;

    pub(crate) const OC805_QLEN: u32 = 24;

    /// Every callee of the four functions (their override slots are faked).
    pub(crate) const OC805_CALLEES: &[u32] = &[
        0x0026ada8, 0x0026b310, 0x0026b410, 0x0026ba68, 0x00317e98, 0x003e22f0, 0x00287700,
        0x00287968, 0x00287fc8, 0x00288f60, 0x00289470, 0x00289520, 0x0028b9b8, 0x0028f700,
        0x002948a0, 0x00297f70, 0x0029ed90, 0x002a4590, 0x002aa490, 0x002ab200, 0x002ade88,
        0x002b0ce0, 0x002b0e60, 0x00317e30, 0x003b5a28, 0x0014dc80, 0x0014dd58, 0x00288d18,
        0x0028a1e8, 0x0028bc58, 0x0028bda8, 0x0029f3f8, 0x002a6d78, 0x002a77f8, 0x002a7890,
        0x002a7b08, 0x002a7bf8, 0x002a7da0, 0x002a7f90, 0x002a7ff8, 0x004165a8, 0x004166f4,
        0x00417828, 0x0041aa88, 0x002b4388, 0x003b8160,
    ];

    /// A queue code: 0 = the fake's default pointer, else the forced `v0` plus one.
    pub(crate) fn oc805_code(v: u32) -> u32 {
        v.wrapping_add(1)
    }

    /// Queue the results of the fake for `addr`; `after` is used once the queue ran out.
    pub(crate) fn oc805_queue(c: &mut Cpu, addr: u32, codes: &[u32], after: u32) {
        let i = OC805_CALLEES.iter().position(|&a| a == addr).unwrap() as u32;
        let q = OC805_Q + 0x80 * i;
        c.bus.write32(q, 0);
        c.bus.write32(q + 4, after);
        for (n, &code) in codes.iter().enumerate() {
            c.bus.write32(q + 8 + 4 * n as u32, code);
        }
    }

    /// Random queue: each entry is the forced value `zero` or the default pointer.
    pub(crate) fn oc805_random_queue(
        c: &mut Cpu,
        r: &mut Rng,
        addr: u32,
        len: u32,
        zero_in: u32,
        after: u32,
    ) {
        let codes: Vec<u32> = (0..len)
            .map(|_| {
                if r.next_u32() % zero_in == 0 {
                    oc805_code(0)
                } else {
                    0
                }
            })
            .collect();
        oc805_queue(c, addr, &codes, after);
    }

    pub(crate) fn oc805_unhooked(_c: &mut Cpu) {
        unreachable!("oc805 fake called before it was hooked");
    }

    /// The fake callee for `A`: logs the call like `fakes::fake_call` and returns the queued
    /// result (or the default pointer); machines without the gate word run the old body.
    pub(crate) fn oc805_fake<const A: u32>(c: &mut Cpu) {
        if c.bus.read32(OC805_CTRL) != OC805_MAGIC {
            return fakes::fall_back(c, fakes::prev_cell(oc805_fake::<A>), oc805_unhooked);
        }
        let i = OC805_CALLEES.iter().position(|&a| a == A).unwrap() as u32;
        let q = OC805_Q + 0x80 * i;
        let n = c.bus.read32(q);
        c.bus.write32(q, n + 1);
        let code = if n < OC805_QLEN {
            c.bus.read32(q + 8 + 4 * n)
        } else {
            c.bus.read32(q + 4)
        };
        let ra = c.g[RA][0] as u32;
        fakes::fake_call(c, A);
        if c.pc == ra && code != 0 {
            c.g[V0][0] = code.wrapping_sub(1) as u64;
        }
    }

    macro_rules! oc805_hooks {
        ($($slot:path => $addr:literal),* $(,)?) => {
            pub(crate) fn oc805_install_fakes() {
                $( fakes::hook(addr_of_mut!($slot), oc805_fake::<$addr>, fakes::prev_cell(oc805_fake::<$addr>)); )*
            }
        };
    }

    oc805_hooks! {
        ee::s07::OVERRIDE_0026ADA8 => 0x0026ada8,
        ee::s07::OVERRIDE_0026B310 => 0x0026b310,
        ee::s07::OVERRIDE_0026B410 => 0x0026b410,
        ee::s07::OVERRIDE_0026BA68 => 0x0026ba68,
        ee::s10::OVERRIDE_00317E98 => 0x00317e98,
        ee::s14::OVERRIDE_003E22F0 => 0x003e22f0,
        ee::s07::OVERRIDE_00287700 => 0x00287700,
        ee::s07::OVERRIDE_00287968 => 0x00287968,
        ee::s07::OVERRIDE_00287FC8 => 0x00287fc8,
        ee::s07::OVERRIDE_00288F60 => 0x00288f60,
        ee::s07::OVERRIDE_00289470 => 0x00289470,
        ee::s07::OVERRIDE_00289520 => 0x00289520,
        ee::s07::OVERRIDE_0028B9B8 => 0x0028b9b8,
        ee::s07::OVERRIDE_0028F700 => 0x0028f700,
        ee::s07::OVERRIDE_002948A0 => 0x002948a0,
        ee::s08::OVERRIDE_00297F70 => 0x00297f70,
        ee::s08::OVERRIDE_0029ED90 => 0x0029ed90,
        ee::s08::OVERRIDE_002A4590 => 0x002a4590,
        ee::s08::OVERRIDE_002AA490 => 0x002aa490,
        ee::s08::OVERRIDE_002AB200 => 0x002ab200,
        ee::s08::OVERRIDE_002ADE88 => 0x002ade88,
        ee::s08::OVERRIDE_002B0CE0 => 0x002b0ce0,
        ee::s08::OVERRIDE_002B0E60 => 0x002b0e60,
        ee::s10::OVERRIDE_00317E30 => 0x00317e30,
        ee::s13::OVERRIDE_003B5A28 => 0x003b5a28,
        ee::s01::OVERRIDE_0014DC80 => 0x0014dc80,
        ee::s01::OVERRIDE_0014DD58 => 0x0014dd58,
        ee::s07::OVERRIDE_00288D18 => 0x00288d18,
        ee::s07::OVERRIDE_0028A1E8 => 0x0028a1e8,
        ee::s07::OVERRIDE_0028BC58 => 0x0028bc58,
        ee::s07::OVERRIDE_0028BDA8 => 0x0028bda8,
        ee::s08::OVERRIDE_0029F3F8 => 0x0029f3f8,
        ee::s08::OVERRIDE_002A6D78 => 0x002a6d78,
        ee::s08::OVERRIDE_002A77F8 => 0x002a77f8,
        ee::s08::OVERRIDE_002A7890 => 0x002a7890,
        ee::s08::OVERRIDE_002A7B08 => 0x002a7b08,
        ee::s08::OVERRIDE_002A7BF8 => 0x002a7bf8,
        ee::s08::OVERRIDE_002A7DA0 => 0x002a7da0,
        ee::s08::OVERRIDE_002A7F90 => 0x002a7f90,
        ee::s08::OVERRIDE_002A7FF8 => 0x002a7ff8,
        ee::s15::OVERRIDE_004165A8 => 0x004165a8,
        ee::s15::OVERRIDE_004166F4 => 0x004166f4,
        ee::s15::OVERRIDE_00417828 => 0x00417828,
        ee::s15::OVERRIDE_0041AA88 => 0x0041aa88,
        ee::s08::OVERRIDE_002B4388 => 0x002b4388,
        ee::s13::OVERRIDE_003B8160 => 0x003b8160,
    }

    /// Scrambled machine with the fake hooks, the gate word set and `pc` at the entry.
    pub(crate) fn oc805_machine(c: &mut Cpu, seed: u32, salt: u64, calls: u32, entry: u32) -> Rng {
        oc805_install_fakes();
        let r = machine(c, seed, salt, calls);
        c.bus.write32(OC805_CTRL, OC805_MAGIC);
        c.pc = entry;
        r
    }

    /// Distinct total cycle counts of the generated body over the seeds (one per path taken).
    pub(crate) fn oc805_paths(
        generated: fn(&mut Cpu),
        seeds: u32,
        setup: &dyn Fn(&mut Cpu, u32),
    ) -> usize {
        let mut seen = BTreeSet::new();
        for seed in 0..seeds {
            let mut c = fresh();
            setup(&mut c, seed);
            let before = c.cycles;
            run_generated(&mut c, generated);
            seen.insert(c.cycles - before);
        }
        seen.len()
    }



    pub(crate) fn load_world_audio_setup(c: &mut Cpu, seed: u32) {
        let mut r = oc805_machine(c, seed, 0x62a8, 70, 0x0028_62a8);
        let this = DATA + 0x100;
        c.g[A0][0] = this as u64;
        c.bus.write32(this + 0x118, DATA + 0x2_0000);
        // cBENewRaceInterface.cGamePath == 2 or not.
        c.bus
            .write8(0x0053_5bc8 + 0x49, if seed % 3 == 0 { 2 } else { 1 });
        // The ini parser: FindSection, sections (strcmp 0 = the world section), keys
        // (strcasecmp 0 = this key), section ends. Past their queues the section scan stops
        // and the key loops end.
        oc805_random_queue(c, &mut r, 0x002a_7bf8, 2, 3, 0);
        oc805_random_queue(c, &mut r, 0x002a_7b08, 4, 3, oc805_code(0));
        oc805_random_queue(c, &mut r, 0x0041_65a8, 4, 2, 0);
        oc805_random_queue(c, &mut r, 0x0041_aa88, 24, 3, 0);
        // AtSectionEnd: a forced 0 keeps scanning keys, the default pointer (nonzero) ends
        // the section; past the queue it always ends.
        let ends: Vec<u32> = (0..24)
            .map(|_| {
                if r.next_u32() % 4 == 0 {
                    0
                } else {
                    oc805_code(0)
                }
            })
            .collect();
        oc805_queue(c, 0x002a_7f90, &ends, 0);
    }

    /// `SSXAudioSystem_LoadWorldAudio`: the ini scan with random section and key matches.
    #[test]
    fn ssx_audio_system_load_world_audio_matches() {
        check(
            ee::s07::f_002862a8__generated,
            ssx_audio_system_load_world_audio,
            300,
            &load_world_audio_setup,
        );
        assert!(oc805_paths(ee::s07::f_002862a8__generated, 300, &load_world_audio_setup) >= 6);
    }


    /// Gate word of this module's callee fakes (in the test machine's RAM).
    pub(crate) const OC806_CTRL: u32 = DATA + 0x20_0000;

    pub(crate) const OC806_MAGIC: u32 = 0x4f43_3830;

    /// Per-fake result policy words: `OC806_CTRL + 0x10 + 4 * index`.
    pub(crate) const OC806_POLICY: u32 = OC806_CTRL + 0x10;

    /// The shared salt of the policy hash.
    pub(crate) const OC806_SALT: u32 = OC806_CTRL + 4;

    // Fake indexes (policy slots).
    pub(crate) const FX_NEXT_SECTION: u32 = 2;

    pub(crate) const FX_AT_SECTION_END: u32 = 4;

    pub(crate) const FX_STRCASECMP: u32 = 6;

    pub(crate) const FX_PATH_EXISTS: u32 = 9;

    /// The fake callee: logs the call like `fakes::fake_call` (arguments,
    /// registers, cycles), then, when the machine's policy word for this fake
    /// is `p` in 1..=9, returns 1 with probability `(p - 1) / 8` and 0
    /// otherwise (a pointer-like value when the policy is 0).
    pub(crate) fn oc806_fake_call(c: &mut Cpu, addr: u32, index: u32) {
        let n = c.bus.read32(fakes::LOG_COUNT);
        let ra = c.g[RA][0] as u32;
        let policy = c.bus.read32(OC806_POLICY + 4 * index);
        let salt = c.bus.read32(OC806_SALT);
        fakes::fake_call(c, addr);
        if c.pc == ra && policy != 0 {
            let h = fakes::mix(u64::from(salt) ^ u64::from(n) << 20 ^ u64::from(addr));
            c.g[V0][0] = ((h & 7) < u64::from(policy - 1)) as u64;
        }
    }

    macro_rules! oc806_fakes {
        ($(($fake:ident, $prev:ident, $slot:expr, $gen:expr, $addr:expr, $index:expr)),* $(,)?) => {
            $(
                static $prev: AtomicUsize = AtomicUsize::new(0);
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(OC806_CTRL) != OC806_MAGIC {
                        return fakes::fall_back(c, &$prev, $gen);
                    }
                    oc806_fake_call(c, $addr, $index);
                }
            )*
            fn oc806_install_fakes() {
                use std::ptr::addr_of_mut;
                $( fakes::hook(addr_of_mut!($slot), $fake, &$prev); )*
            }
        };
    }

    oc806_fakes!(
        (
            oc806_fake_2a77f8,
            OC806_PREV_2A77F8,
            ee::s08::OVERRIDE_002A77F8,
            ee::s08::f_002a77f8__generated,
            0x002a_77f8,
            0
        ),
        (
            oc806_fake_2a7890,
            OC806_PREV_2A7890,
            ee::s08::OVERRIDE_002A7890,
            ee::s08::f_002a7890__generated,
            0x002a_7890,
            1
        ),
        (
            oc806_fake_2a7b08,
            OC806_PREV_2A7B08,
            ee::s08::OVERRIDE_002A7B08,
            ee::s08::f_002a7b08__generated,
            0x002a_7b08,
            2
        ),
        (
            oc806_fake_2a7da0,
            OC806_PREV_2A7DA0,
            ee::s08::OVERRIDE_002A7DA0,
            ee::s08::f_002a7da0__generated,
            0x002a_7da0,
            3
        ),
        (
            oc806_fake_2a7f90,
            OC806_PREV_2A7F90,
            ee::s08::OVERRIDE_002A7F90,
            ee::s08::f_002a7f90__generated,
            0x002a_7f90,
            4
        ),
        (
            oc806_fake_2a80d8,
            OC806_PREV_2A80D8,
            ee::s08::OVERRIDE_002A80D8,
            ee::s08::f_002a80d8__generated,
            0x002a_80d8,
            5
        ),
        (
            oc806_fake_41aa88,
            OC806_PREV_41AA88,
            ee::s15::OVERRIDE_0041AA88,
            ee::s15::f_0041aa88__generated,
            0x0041_aa88,
            6
        ),
        (
            oc806_fake_2875d0,
            OC806_PREV_2875D0,
            ee::s07::OVERRIDE_002875D0,
            ee::s07::f_002875d0__generated,
            0x0028_75d0,
            7
        ),
        (
            oc806_fake_287700,
            OC806_PREV_287700,
            ee::s07::OVERRIDE_00287700,
            ee::s07::f_00287700__generated,
            0x0028_7700,
            8
        ),
        (
            oc806_fake_317f38,
            OC806_PREV_317F38,
            ee::s10::OVERRIDE_00317F38,
            ee::s10::f_00317f38__generated,
            0x0031_7f38,
            9
        ),
        (
            oc806_fake_4166f4,
            OC806_PREV_4166F4,
            ee::s15::OVERRIDE_004166F4,
            ee::s15::f_004166f4__generated,
            0x0041_66f4,
            10
        ),
        (
            oc806_fake_2adf60,
            OC806_PREV_2ADF60,
            ee::s08::OVERRIDE_002ADF60,
            ee::s08::f_002adf60__generated,
            0x002a_df60,
            11
        ),
        (
            oc806_fake_28d8a0,
            OC806_PREV_28D8A0,
            ee::s07::OVERRIDE_0028D8A0,
            ee::s07::f_0028d8a0__generated,
            0x0028_d8a0,
            12
        ),
        (
            oc806_fake_2b42b8,
            OC806_PREV_2B42B8,
            ee::s08::OVERRIDE_002B42B8,
            ee::s08::f_002b42b8__generated,
            0x002b_42b8,
            13
        ),
    );

    /// A scrambled machine with the fakes armed: the object at `DATA + 0x1000`
    /// in `a0`, the fake policies and `pc` at the function's entry.
    pub(crate) fn oc806_machine(
        c: &mut Cpu,
        seed: u32,
        salt: u64,
        calls: u32,
        entry: u32,
        policies: &[(u32, u32)],
    ) {
        oc806_install_fakes();
        fakes::machine(c, seed, salt, calls);
        c.bus.write32(OC806_CTRL, OC806_MAGIC);
        c.bus.write32(OC806_SALT, seed);
        for &(index, policy) in policies {
            c.bus.write32(OC806_POLICY + 4 * index, policy);
        }
        c.g[A0][0] = u64::from(DATA + 0x1000);
        c.pc = entry;
    }

    /// Mix-file parse: keys that match or not (policy of the `strcasecmp`
    /// fake), sections ending early or late, up to 25 mixes, unwinds.
    #[test]
    fn ssx_audio_system_load_volume_config_matches() {
        fakes::covered(
            ee::s07::f_00287fc8__generated,
            ssx_audio_system_load_volume_config,
            300,
            &|c, seed| {
                oc806_machine(
                    c,
                    seed,
                    0x806_0001,
                    150,
                    0x0028_7fc8,
                    &[
                        (FX_STRCASECMP, 1 + (seed / 3) % 9),
                        (FX_AT_SECTION_END, 4 + seed % 6),
                        (FX_NEXT_SECTION, 2 + (seed / 7) % 8),
                    ],
                );
            },
        );
    }


    /// Playlist file missing or present, 0..=20 sections.
    #[test]
    fn ssx_audio_system_read_playlist_names_matches() {
        fakes::covered(
            ee::s07::f_00289470__generated,
            ssx_audio_system_read_playlist_names,
            240,
            &|c, seed| {
                oc806_machine(
                    c,
                    seed,
                    0x806_0003,
                    10,
                    0x0028_9470,
                    &[
                        (FX_PATH_EXISTS, if seed % 4 == 0 { 1 } else { 9 }),
                        (FX_NEXT_SECTION, 2 + (seed / 4) % 8),
                    ],
                );
            },
        );
    }








    // Fixture objects live in DATA+0x200000 and up: clear of the fake log
    // (DATA+0x100000) and of the pointers the fakes return (DATA..DATA+0x40000).









}
