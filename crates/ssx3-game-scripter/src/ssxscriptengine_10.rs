//! `src/scripter/ssxscriptengine.cpp` and `all_in_one_scripter.cpp`, native
//! (`docs/plans/single-loop.md`, cluster n6, list `list-n6-scripter-ssxscriptengine-10`): the
//! script view object (`cScriptObjCameraManager`: removing a camera, the per-frame beat and
//! transition update), the scripter's static constructors, the destructors of the
//! `ScriptObj`-derived objects, the character bit roles of the script subjects, the finish-line
//! NIS list, and the trivial listener and database slots.
//!
//! The view is a typed `ScriptObjCamMgr` (`ssx3_game_base::script_engine`, issue #407: the camera
//! slots, the transition object, the attached-camera indices, the transition and beat state); its
//! cScriptObject header (`+0x4` id, `+0x8` in-use count, the vtables) stays guest. A camera's
//! entity is `ScriptObjCamera::camera_entity`; its object id is in the guest header. The
//! destructors of the view and of a camera write their typed object back and drop it. Other state
//! stays in guest RAM, through named offsets: the active camera node the view's frame lists
//! (`+0x4` track, `+0x8` script start frame, `+0x10` overlap in frames, `+0x14` the custom data
//! whose first byte is the transition kind), and the rider set (`+0x28` players,
//! `+0x40`/`+0x48`/`+0x5c` the groups, counts at `+0x78`..`+0x84`).
//!
//! Calls into code that is still register-level are `gcall`s by address, so the call logs match
//! the old bodies' (the arguments the old bodies hand on untouched are passed on: the base
//! destructor gets `flags`). Floats go through [`FpuF32`] in the old operation order (the frame
//! counters convert as unsigned words, the script start frame as a signed one, the weight is a
//! division); the float arguments of a callee travel in `f12` as the old bodies left them.
//!
//! The view's frame record (what `ScriptView_ReadFields` fills: the count of active cameras and
//! the first camera node) is lent guest memory of the old frame's size (`scratch::lend`), read
//! once after the last call that gets its address.
//!
//! Not reproduced on purpose: cycle charges, event delivery inside the loops, stack frames and
//! saved registers (including `f20`..`f22`), the scratch values the old bodies left in registers
//! (and `v0` of the void functions), the FCC bit the compares left latched.

/// `ScriptViewObj_CutToShot(view, frame, currFrame in f12)`.
#[cfg(test)]
const CUT_TO_SHOT: u32 = 0x0028_1c68;
/// `ScriptView_ReadFields(obj, frame)` / `ScriptView_GetParams(obj)`.
#[cfg(test)]
const VIEW_READ_FIELDS: u32 = 0x0027_c8e0;
#[cfg(test)]
const VIEW_GET_PARAMS: u32 = 0x0027_c888;
/// `SSXAudioSystem_GetInstance()`, `SSXAudioSystem_HandleMusicEvent(audio, event, 1)`.
#[cfg(test)]
const AUDIO_GET_INSTANCE: u32 = 0x0028_b180;
#[cfg(test)]
const AUDIO_HANDLE_MUSIC_EVENT: u32 = 0x0028_e8c0;
/// `cMusicSys_GetTimeToNextBeat(timer)` (the float answer is in `f0`).
#[cfg(test)]
const TIME_TO_NEXT_BEAT: u32 = 0x002b_4920;
use crate::abi::{arg, farg, ret, set_ret};
use crate::call::{Unwound, gcall};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::audio::read_audio;
use ssx3_game_base::icall::{Args, Done, Out, adapt};
use ssx3_game_base::race::{Ai, GameModule};
use ssx3_game_base::scratch::lend;
use ssx3_game_base::script_engine::{read_cam_mgr, read_script_obj_camera, with_cam_mgr};
use ssx3_game_base::vbase::vbase;

type R<T> = Result<T, Unwound>;

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// Finish a function that made calls: its result and the caller's return address back (nothing
/// if a callee unwound).
fn done(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// As [`done`], for a function with no result (`v0` is not touched).
fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// A call with the registers `t0..t3` (the fifth to eighth argument) set too.
fn gcall_t(c: &mut Cpu, f: u32, a: [u32; 4], t: [u32; 4]) -> R<u32> {
    for (i, v) in t.iter().enumerate() {
        c.g[T0 + i][0] = sx(*v);
    }
    gcall(c, f, a)
}

// --- Guest functions still called by address. ------------------------------------------------

/// `ScriptViewObj_GetSlotCam(view, track)`.
#[cfg(test)]
const GET_SLOT_CAM: u32 = 0x0028_1c40;
/// `ScriptObjCam_SetWeight(cam, weight in f12)`.
#[cfg(test)]
const CAM_SET_WEIGHT: u32 = 0x0027_d788;
/// `ScriptObjCam_SetCameraEntity(cam, 0)` / `ScriptObjCam_SetCameraManager(cam, 0)`.
#[cfg(test)]
const CAM_SET_ENTITY: u32 = 0x0027_d688;
#[cfg(test)]
const CAM_SET_MANAGER: u32 = 0x0027_d680;
/// `cTransitionMan_ScriptAdvanceTimer(transition, dt in f12)`.
#[cfg(test)]
const TRANSITION_ADVANCE_TIMER: u32 = 0x0028_2d30;
/// `ScriptObj_dtor(obj, flags)`.
#[cfg(test)]
const SCRIPT_OBJ_DTOR: u32 = 0x0028_3228;
/// `__builtin_delete(ptr)`.
#[cfg(test)]
const BUILTIN_DELETE: u32 = 0x0031_7e50;
/// `ScriptEngine_StaticInitDestroy(init, priority)`.
#[cfg(test)]
const STATIC_INIT: u32 = 0x0028_3e60;
/// `GetHashValue32(str)`.
#[cfg(test)]
const STR_HASH: u32 = 0x0031_7670;
/// `cRider_getIdentity(rider)`.
#[cfg(test)]
const RIDER_IDENTITY: u32 = 0x0012_3128;
/// `ScriptEngine_ListAddChoice(engine, list, a, b, c, d, e, f)`, `ListPrepare(engine, list)`,
/// `ListStart(engine, list, 0, 1)`.
const LIST_ADD_CHOICE: u32 = 0x0027_8e50;
#[cfg(test)]
const LIST_PREPARE: u32 = 0x0027_8f38;
#[cfg(test)]
const LIST_START: u32 = 0x0027_8f68;

// --- Guest data. -------------------------------------------------------------------------------

/// The world (`gp - 0x848`) and the finish-line flags owner (`gp - 0x854`).
const GP_WORLD: u32 = 0x848;
const GP_FLAGS_OWNER: u32 = 0x854;
/// The world's manager (`+0x84`), its rider set (`+0xc`) and the world mode (`+0x7c` of the set).
const W_MANAGER: u32 = 0x84;
#[cfg(test)]
const M_SET: u32 = 0xc;
#[cfg(test)]
const SET_WORLD_MODE: u32 = 0x7c;
/// The flags owner's skip-page-flip flag.
const OWNER_SKIP_FLIP: u32 = 0xf44;

/// The rider set: the player list (`+0x28`, six), the groups of player objects (`+0x40` two,
/// `+0x48` five, `+0x5c` five; the rider of an object is at `+0x18`) and the counts.
const SET_PLAYERS: u32 = 0x28;
const SET_GROUP_A: u32 = 0x40;
const SET_GROUP_B: u32 = 0x48;
const SET_GROUP_C: u32 = 0x5c;
#[cfg(test)]
const SET_NUM_PLAYERS: u32 = 0x78;
#[cfg(test)]
const SET_NUM_A: u32 = 0x7c;
#[cfg(test)]
const SET_NUM_B: u32 = 0x80;
#[cfg(test)]
const SET_NUM_C: u32 = 0x84;
/// A player object's rider: its ground motion's `_vb$6cRider` word (a typed `VbPtr`).
const OBJ_RIDER: u32 = 0x18;
/// `kCharacterMappingTable` (`.rodata`): the character bit of an identity.
const CHARACTER_TABLE: u32 = 0x0048_1bb0;
/// The script subjects (`keSSXSubject_*`): the slots of the role array.
const SUBJECTS: u32 = 21;
const SUBJECT_MAIN: u32 = 0;
const SUBJECT_SUPPORT0: u32 = 1;
const SUBJECT_SUPPORT1: u32 = 2;
const SUBJECT_PLAYER0: u32 = 3;
const SUBJECT_COMPUTER0: u32 = 5;
const SUBJECT_ACTOR0: u32 = 10;
const SUBJECT_RIDER0: u32 = 15;

/// The view's guest header (`cScriptObject`): the in-use count.
const V_IN_USE: u32 = 0x8;
/// A camera object's guest header: the object id.
const CAM_OBJ_ID: u32 = 0x4;
/// The transition object's in-use count.
const TR_IN_USE: u32 = 0x8;
/// The audio system: the song-playing word and the music timer (the beat clock).
#[cfg(test)]
const AUDIO_SONG_PLAYING: u32 = 0x530;
const AUDIO_TIMER: u32 = 0x118;
/// The frame the view lists: the count of active cameras and the first camera node.
const FRAME_COUNT: u32 = 0x0;
const FRAME_NODE: u32 = 0x4;
/// The frame record's scratch buffer (the old frame kept `ra` at `+0x10`).
const FRAME_SIZE: u32 = 0x20;
/// An active camera node: the track, the script start frame, the overlap in frames, the custom
/// data (the first byte is the transition kind).
const N_TRACK: u32 = 0x4;
const N_START_FRAME: u32 = 0x8;
const N_OVERLAP: u32 = 0x10;
const N_CUSTOM: u32 = 0x14;
/// The transition kinds (`eScriptTransition`).
const T_CAMERA_BLEND: u8 = 0;
const T_CROSS_FADE: u8 = 7;
const T_CUT: u8 = 8;

/// `__sti__all_in_one_scripter_cpp`'s destinations: the gp-relative slots (`gp + 0x20f0`: the
/// invalid animation id, `+0x20f8`/`+0x20fc` two words, `+0x2100` the 14 numbered slots of 8
/// bytes, `+0x216c` the hash of "NoScript") and the string the hash is taken of.
const GP_ANIM_ID_INVALID: u32 = 0x20f0;
const GP_ZERO_A: u32 = 0x20f8;
const GP_ZERO_B: u32 = 0x20fc;
const GP_SLOTS: u32 = 0x2100;
const SLOT_COUNT: u32 = 14;
const SLOT_SIZE: u32 = 8;
const GP_NO_SCRIPT_HASH: u32 = 0x216c;
const STR_NO_SCRIPT: u32 = 0x0048_25f8;
/// The priority (`DEFAULT_INIT_PRIORITY`) at which the constructors run.
const INIT_PRIORITY: u32 = 0xffff;

// --- The view. ---------------------------------------------------------------------------------

/// `bool ScriptViewObj_RemoveCam(view, key)` (0x2811e8, the C++
/// `cScriptObjCameraManager::RemoveCameraObject`): the camera in one of the view's two slots
/// whose object id is `key`'s. A found camera that has an entity while the view is in use loses
/// the entity (and the attached-camera index that named its slot is cleared), its manager is
/// reset and the slot emptied. Gives 1 when a camera was removed, else 0.
pub fn script_view_obj_remove_cam(c: &mut Cpu, this: u32, key: u32) -> R<u32> {
    let id = rd32(c, key.wrapping_add(CAM_OBJ_ID));
    // Nothing before the removal writes the view: one read of the slots.
    let cameras = read_cam_mgr(c, this, |m| m.camera_objects);
    for (i, cam) in (0u32..).zip(cameras) {
        if cam == 0 || rd32(c, cam.wrapping_add(CAM_OBJ_ID)) != id {
            continue;
        }
        let in_use = rd32(c, this.wrapping_add(V_IN_USE)) as i32;
        if in_use > 0 && read_script_obj_camera(c, cam, |m| m.camera_entity) != 0 {
            crate::ssxscriptengine_4::call_cam_set_binding(c, cam, 0)?;
            with_cam_mgr(c, this, |m| {
                if let Some(a) = m
                    .attached_camera_object
                    .iter_mut()
                    .find(|a| **a as u32 == i)
                {
                    *a = -1;
                }
            });
        }
        // The slot is read again, as the old body did.
        let cam = read_cam_mgr(c, this, |m| m.camera_objects[i as usize]);
        crate::ssxscriptengine_8::call_cam_set_owner(c, cam, 0)?;
        with_cam_mgr(c, this, |m| m.camera_objects[i as usize] = 0);
        return Ok(1);
    }
    Ok(0)
}

/// A word as the float the old body made of it with `mtc1`/`cvt.s.w` for an unsigned count: a
/// word with the top bit set is halved (keeping the low bit), converted and doubled.
fn unsigned_to_float(x: u32) -> FpuF32 {
    if (x as i32) < 0 {
        let half = FpuF32::from_i32(((x & 1) | (x >> 1)) as i32);
        half + half
    } else {
        FpuF32::from_i32(x as i32)
    }
}

/// The frame at which the camera node's transition ends: start frame plus overlap, as an unsigned
/// word converted to a float.
fn transition_end(c: &mut Cpu, node: u32) -> FpuF32 {
    let overlap = rd32(c, node.wrapping_add(N_OVERLAP));
    let start = rd32(c, node.wrapping_add(N_START_FRAME));
    unsigned_to_float(overlap.wrapping_add(start))
}

/// `ScriptObjCam_SetWeight(cam, weight)` (the weight travels in `f12`).
fn set_weight(c: &mut Cpu, cam: u32, weight: FpuF32) -> R<()> {
    crate::ssxscriptengine_9::call_obj_cam_set_weight(c, cam, weight.0)?;
    Ok(())
}

/// The cameras of the node's track and of the other track.
fn node_cameras(c: &mut Cpu, this: u32, node: u32) -> R<(u32, u32)> {
    let track = rd32(c, node.wrapping_add(N_TRACK));
    let cam = crate::ssxscriptengine_5::call_view_get_slot_cam(c, this, track)?;
    let track = rd32(c, node.wrapping_add(N_TRACK));
    let other =
        crate::ssxscriptengine_5::call_view_get_slot_cam(c, this, 1u32.wrapping_sub(track))?;
    Ok((cam, other))
}

/// Advance the view's transition object by `dt` (`dt` travels in `f12`); the object's in-use
/// count (its guest header).
fn advance_transition(c: &mut Cpu, this: u32, dt: FpuF32) -> R<u32> {
    let transition = read_cam_mgr(c, this, |m| m.transition_object);
    crate::bxscriptengine::call_transition_advance_timer(c, transition, dt.0)?;
    let transition = read_cam_mgr(c, this, |m| m.transition_object);
    Ok(rd32(c, transition.wrapping_add(TR_IN_USE)))
}

/// The view's transition is over.
fn end_transition(c: &mut Cpu, this: u32) {
    with_cam_mgr(c, this, |m| m.in_transition = 0);
}

/// `void ScriptViewObj_Tick(view, obj, type, currFrame, dt)` (0x2816a0, the C++
/// `cScriptObjCameraManager::OnInSeqUpdate`): follows the music beat (with the audio's song
/// playing, the time left to the next beat rising above the last one is a beat, which runs a
/// pending cut; without a song every frame is a beat), then with active cameras and a running
/// transition steps it by the first camera's transition kind: a camera blend weighs the two
/// cameras by the position in the overlap, the fades step the transition object and weigh the
/// cameras 1/0 until the overlap is over, the cross fade only steps the object, a cut does
/// nothing.
///
/// PS2 float rules (`FpuF32`, the old body's operation order): the weights reach the cameras.
pub fn script_view_obj_tick(c: &mut Cpu, this: u32, obj: u32, cur: FpuF32, dt: FpuF32) -> R<()> {
    // The frame record `ScriptView_ReadFields` fills and the cut reads: guest memory.
    let (count, node) = lend(c, FRAME_SIZE, |c, frame| -> R<(u32, u32)> {
        crate::ssxscriptengine_3::call_view_read_fields(c, obj, frame)?;
        let params = crate::ssxscriptengine_7::call_view_get_params(c, obj)?;
        if c.lb(params) != 0 {
            with_cam_mgr(c, this, |m| m.beat_occurred = 0);
            let audio = ssx3_game_sound::asyncsys::call_ssx_audio_system_get_instance(c)?;
            if read_audio(c, audio, |a| a.music_song_playing) != 0 {
                ssx3_game_sound::bankmonitor_3::call_music_player_get_ms_to_next_beat(
                    c,
                    audio.wrapping_add(AUDIO_TIMER),
                )?;
                let now = FpuF32(c.f[0]);
                let (last, cut) = read_cam_mgr(c, this, |m| {
                    (FpuF32(m.last_beat_time_left.to_bits()), m.cut_on_beat)
                });
                let beat = last.lt(now);
                if beat && cut != 0 {
                    // The cut sees the beat; the cut flag and the clock are written after it.
                    with_cam_mgr(c, this, |m| m.beat_occurred = 1);
                    crate::ssxscriptengine_7::call_cut_to_shot(c, this, frame, cur.0)?;
                    with_cam_mgr(c, this, |m| {
                        m.cut_on_beat = 0;
                        m.last_beat_time_left = f32::from_bits(now.0);
                    });
                } else {
                    with_cam_mgr(c, this, |m| {
                        if beat {
                            m.beat_occurred = 1;
                        }
                        m.last_beat_time_left = f32::from_bits(now.0);
                    });
                }
            } else {
                with_cam_mgr(c, this, |m| m.beat_occurred = 1);
            }
        }
        Ok((
            rd32(c, frame.wrapping_add(FRAME_COUNT)),
            rd32(c, frame.wrapping_add(FRAME_NODE)),
        ))
    })?;
    if count == 0 {
        return Ok(());
    }
    if read_cam_mgr(c, this, |m| m.in_transition) == 0 {
        return Ok(());
    }
    let custom = rd32(c, node.wrapping_add(N_CUSTOM));
    let kind = c.lb(custom) as u8;
    if kind > T_CUT {
        return Ok(());
    }
    match kind {
        T_CAMERA_BLEND => tick_camera_blend(c, this, node, cur),
        T_CROSS_FADE => {
            let in_use = advance_transition(c, this, dt)? as i32;
            if in_use <= 0 {
                end_transition(c, this);
            }
            Ok(())
        }
        T_CUT => Ok(()),
        _ => tick_fade(c, this, node, cur, dt),
    }
}

/// The camera blend: the transition ends once the overlap is over (or at once when the other
/// track has no camera); the camera of the track weighs the position in the overlap, the other
/// one the rest.
fn tick_camera_blend(c: &mut Cpu, this: u32, node: u32, cur: FpuF32) -> R<()> {
    let end = transition_end(c, node);
    if end.lt(cur) {
        end_transition(c, this);
    }
    let (cam, other) = node_cameras(c, this, node)?;
    if other == 0 {
        end_transition(c, this);
        return Ok(());
    }
    let end = transition_end(c, node);
    let weight = if end.lt(cur) {
        end_transition(c, this);
        FpuF32::ONE
    } else {
        let start = rd32(c, node.wrapping_add(N_START_FRAME));
        let overlap = rd32(c, node.wrapping_add(N_OVERLAP));
        let passed = cur - FpuF32::from_i32(start as i32);
        passed.div(unsigned_to_float(overlap))
    };
    set_weight(c, cam, weight)?;
    set_weight(c, other, FpuF32::ONE - weight)
}

/// The fades and wipes: the transition object steps by `dt` and ends when it is no longer in use;
/// while it runs and the overlap is not over the other camera weighs 1 and this one 0, else the
/// other one (if any) 0 and this one 1.
fn tick_fade(c: &mut Cpu, this: u32, node: u32, cur: FpuF32, dt: FpuF32) -> R<()> {
    let (cam, other) = node_cameras(c, this, node)?;
    let in_use = advance_transition(c, this, dt)? as i32;
    if in_use <= 0 {
        end_transition(c, this);
    }
    if read_cam_mgr(c, this, |m| m.in_transition) != 0 && other != 0 {
        let end = transition_end(c, node);
        if cur.lt(end) {
            set_weight(c, other, FpuF32::ONE)?;
            return set_weight(c, cam, FpuF32::ZERO);
        }
    }
    if other != 0 {
        set_weight(c, other, FpuF32::ZERO)?;
    }
    set_weight(c, cam, FpuF32::ONE)
}

// --- Static constructors. ----------------------------------------------------------------------

// --- The colours of the static constructors. ---------------------------------------------------

/// The vec4 constants (address, the four float bit patterns), from the C++ constructors.
const COLOURS: [(u32, [u32; 4]); 56] = [
    (0x004d3798, [0x3f800000, 0x3f800000, 0x3f800000, 0x3f000000]),
    (0x004d37a8, [0x3effeeb3, 0x3f800000, 0x3f800000, 0x00000000]),
    (0x004d37b8, [0x3e04a01b, 0x3f800000, 0x3f800000, 0x00000000]),
    (0x004d37c8, [0x3e65a6c6, 0x3f70b2fb, 0x3f0ae1ac, 0x39d349bf]),
    (0x004d37d8, [0x3eee2fbe, 0x3ea4b685, 0x3f7e8d54, 0x00000000]),
    (0x004d37e8, [0x3e36323c, 0x3f800000, 0x3f800000, 0x00000000]),
    (0x004d37f8, [0x3ee1e18f, 0x3ed3e8de, 0x3ea46aa1, 0x3ee1309c]),
    (0x004d3808, [0x3f004157, 0x3e7e75bc, 0x3f800000, 0x3f800000]),
    (0x004d3818, [0x3e8dc24c, 0x3f23ba56, 0x3e0975f3, 0x00000000]),
    (0x004d3828, [0x3f64c5da, 0x3f06bead, 0x3f01512f, 0x3f5e6517]),
    (0x004d3838, [0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000]),
    (0x004d3848, [0x3f800000, 0x00000000, 0x00000000, 0x00000000]),
    (0x004d3858, [0x3f800000, 0x3f0ccccd, 0x3f08f5c3, 0x3f0ccccd]),
    (0x004d3868, [0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000]),
    (0x004d3878, [0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000]),
    (0x004d3888, [0x3f800000, 0x00000000, 0x00000000, 0x00000000]),
    (0x004d3898, [0x3f800000, 0x00000000, 0x00000000, 0x00000000]),
    (0x004d38a8, [0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000]),
    (0x004d38b8, [0x3f800000, 0x3f000000, 0x3f800000, 0x3f000000]),
    (0x004d38c8, [0x3f800000, 0x3f000000, 0x3f800000, 0x3f000000]),
    (0x004d38d8, [0x3f800000, 0x3f000000, 0x3f800000, 0x3f000000]),
    (0x004d38e8, [0x3f800000, 0x3f48665e, 0x3d7ccd10, 0x3d233376]),
    (0x004d38f8, [0x3f800000, 0x3f800000, 0x3f4c7fdc, 0x00000000]),
    (0x004d3908, [0x3f7d198b, 0x3f6c4d01, 0x3eafad08, 0x00000000]),
    (0x004d3918, [0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000]),
    (0x004d3928, [0x3f800000, 0x3f800000, 0x3f4c3255, 0x00000000]),
    (0x004d3938, [0x3f800000, 0x3f6c19b1, 0x3eaf0004, 0x00000000]),
    (0x004d3948, [0x3f800000, 0x3f48e64b, 0x3d780022, 0x3d266666]),
    (0x004d3958, [0x3f800000, 0x3f4ccccd, 0x3ee66666, 0x3f800000]),
    (0x004d3968, [0x3f800000, 0x3ea80022, 0x3f800000, 0x3eb5332b]),
    (0x004d3978, [0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000]),
    (0x004d3988, [0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000]),
    (0x004d3998, [0x3f800000, 0x3f5c800f, 0x3ec332f0, 0x00000000]),
    (0x004d39a8, [0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000]),
    (0x004d39b8, [0x3f800000, 0x3ea61cbd, 0x3f800000, 0x00000000]),
    (0x004d39c8, [0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000]),
    (0x004d39d8, [0x3f800000, 0x3f800000, 0x00000000, 0x00000000]),
    (0x004d39e8, [0x3f336178, 0x00000000, 0x00000000, 0x00000000]),
    (0x004d39f8, [0x3f800000, 0x3f48690e, 0x3d7b84dc, 0x3d29d51b]),
    (0x004d3a08, [0x3f800000, 0x3ea65626, 0x3f800000, 0x3eb4a255]),
    (0x004d3a18, [0x3f800000, 0x3f800000, 0x3f4c386d, 0x00000000]),
    (0x004d3a28, [0x3f800000, 0x3efcccab, 0x3f800000, 0x3efbccd1]),
    (0x004d3a38, [0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000]),
    (0x004d3a48, [0x3f800000, 0x3f4ccccd, 0x3f800000, 0x3f4ccccd]),
    (0x004d3a58, [0x3f800000, 0x3f800000, 0x00000000, 0x00000000]),
    (0x004d3a68, [0x3f800000, 0x3f800000, 0x00000000, 0x00000000]),
    (0x004d3a78, [0x3f800000, 0x3f800000, 0x00000000, 0x00000000]),
    (0x004d3a88, [0x3f800000, 0x3ea7995f, 0x3f800000, 0x3eb53309]),
    (0x004d3a98, [0x3f800000, 0x3f800000, 0x3d79db23, 0x3d1fbe77]),
    (0x004d3aa8, [0x3f800000, 0x3f800000, 0x3f4cccab, 0x00000000]),
    (0x004d3ab8, [0x3f800000, 0x3f757ffa, 0x3f1d47f1, 0x00000000]),
    (0x004d3ac8, [0x3f800000, 0x3f6db329, 0x3eae1262, 0x00000000]),
    (0x004d3ad8, [0x3f800000, 0x3f5fb2ff, 0x3e7f4cf5, 0x3c8fffbd]),
    (0x004d3ae8, [0x3f800000, 0x3f48ccbc, 0x3d7b3312, 0x3d219978]),
    (0x004d3af8, [0x3f800000, 0x00000000, 0x3f800000, 0x00000000]),
    (0x004d3b08, [0x3f800000, 0x3f800000, 0x00000000, 0x00000000]),
];

/// `void ScriptEngine_StaticInitDestroy(int init, int priority)` (0x283e60, the C++
/// `__sti__all_in_one_scripter_cpp`): at the default priority and with `init` set, builds the
/// scripter's static tables: the invalid animation id (-1), the colour vec4s, the two zero words,
/// the 14 numbered slots (the number in the low byte and the next 24 bits) and the hash of
/// "NoScript". Anything else does nothing.
pub fn script_engine_static_init_destroy(c: &mut Cpu, init: u32, priority: u32) -> R<()> {
    if priority != INIT_PRIORITY || init == 0 {
        return Ok(());
    }
    let gp = c.g[GP][0] as u32;
    wr32(c, gp.wrapping_add(GP_ANIM_ID_INVALID), u32::MAX);
    for (at, v) in COLOURS {
        for (k, word) in v.into_iter().enumerate() {
            wr32(c, at + 4 * k as u32, word);
        }
    }
    wr32(c, gp.wrapping_add(GP_ZERO_B), 0);
    wr32(c, gp.wrapping_add(GP_ZERO_A), 0);
    for n in 0..SLOT_COUNT {
        wr32(c, gp.wrapping_add(GP_SLOTS + SLOT_SIZE * n), n | (n << 8));
    }
    let hash = ssx3_game_fe::ui_boundaries::call_str_hash_a(c, STR_NO_SCRIPT)?;
    wr32(c, gp.wrapping_add(GP_NO_SCRIPT_HASH), hash);
    Ok(())
}

/// `void ScriptEngine_GlobalCtors(void)` (0x284b80): the static initialisation of the scripter's
/// globals (construction pass, default priority).
pub fn script_engine_global_ctors(c: &mut Cpu) -> R<()> {
    call_static_init_destroy(c, 1, INIT_PRIORITY)?;
    Ok(())
}

// --- Destructors. ------------------------------------------------------------------------------

/// `ScriptViewObj_dtor(this, flags)` (0x2848a0): the view's two vtables (guest), the typed view
/// written back and dropped, then the base `ScriptObj` destructor (which gets `flags` as it
/// stands and deletes the object).
pub fn script_view_obj_dtor(c: &mut Cpu, this: u32, flags: u32) -> R<()> {
    wr32(c, this.wrapping_add(0x10), 0x0048_2360);
    wr32(c, this.wrapping_add(0xc), 0x0048_2398);
    c.release_object(this);
    crate::bxscriptengine::call_script_obj_dtor(c, this, flags)?;
    Ok(())
}

/// The destructors of the `ScriptObj`-derived objects: the object's two vtables (`+0x18` the
/// script's, `+0x0` the class's), the base `ScriptObj` destructor on `obj + 0xc` (no flags) and
/// the object freed when bit 0 of `flags` is set.
fn script_obj_derived_dtor(
    c: &mut Cpu,
    this: u32,
    flags: u32,
    script_vtbl: u32,
    vtbl: u32,
) -> R<()> {
    wr32(c, this.wrapping_add(0x18), script_vtbl);
    wr32(c, this, vtbl);
    crate::bxscriptengine::call_script_obj_dtor(c, this.wrapping_add(0xc), 0)?;
    if flags & 1 != 0 {
        ssx3_game_mem::delete::call_builtin_delete_a(c, this)?;
    }
    Ok(())
}

/// `ScriptDummyObj_dtor(this, flags)` (0x2848d8).
pub fn script_dummy_obj_dtor(c: &mut Cpu, this: u32, flags: u32) -> R<()> {
    script_obj_derived_dtor(c, this, flags, 0x0048_2318, 0x0048_22e0)
}

/// `ScriptAudioObj_dtor(this, flags)` (0x284950).
pub fn script_audio_obj_dtor(c: &mut Cpu, this: u32, flags: u32) -> R<()> {
    script_obj_derived_dtor(c, this, flags, 0x0048_2298, 0x0048_2260)
}

/// `RiderScriptObj_dtor(this, flags)` (0x284ae8).
pub fn rider_script_obj_dtor(c: &mut Cpu, this: u32, flags: u32) -> R<()> {
    script_obj_derived_dtor(c, this, flags, 0x0048_2018, 0x0048_1fd8)
}

/// `ScriptObjCam_dtor(this, flags)` (0x284a28): the typed camera written back and dropped (the
/// base destructor may free its block), then the base `ScriptObj` destructor with the registers
/// as they came.
pub fn script_obj_cam_dtor(c: &mut Cpu, this: u32, flags: u32) -> R<()> {
    c.release_object(this);
    crate::bxscriptengine::call_script_obj_dtor(c, this, flags)?;
    Ok(())
}

// --- The script subjects. ----------------------------------------------------------------------

/// The rider set of the world (`world + 0x84 -> +0xc`).
fn rider_set(c: &mut Cpu) -> u32 {
    let gp = c.g[GP][0] as u32;
    let world = rd32(c, gp.wrapping_sub(GP_WORLD));
    let manager = rd32(c, world.wrapping_add(W_MANAGER));
    c.read_object::<GameModule, _>(manager, |g| g.ai)
}

/// Word `index` of the run the old bodies indexed from `Ai+0x28`: the riders, the players, the
/// computers, then the actors (`+0x28..+0x70`, 18 words). An index past it is a state the game
/// never reaches and halts.
fn ai_run_word(c: &mut Cpu, ai: u32, index: u32) -> R<u32> {
    let word = c.read_object::<Ai, _>(ai, |a| {
        let i = index as usize;
        if i < 6 {
            Some(a.riders[i])
        } else if i < 8 {
            Some(a.players[i - 6])
        } else if i < 13 {
            Some(a.computers[i - 8])
        } else if i < 18 {
            Some(a.actors[i - 13])
        } else {
            None
        }
    });
    match word {
        Some(w) => Ok(w),
        None => {
            let pc = c.pc;
            (c.hooks.fatal)(
                c,
                pc,
                "ScriptEngine_EvalChoiceParams: index past the AI tables",
            );
            Err(Unwound)
        }
    }
}

/// The character bit of the rider `rider` (`kCharacterMappingTable[cRider_getIdentity(rider)]`).
fn character_bit(c: &mut Cpu, rider: u32) -> R<u32> {
    let identity = ssx3_game_ai::rider_16::call_rider_get_character(c, rider)?;
    Ok(rd32(c, (identity << 2).wrapping_add(CHARACTER_TABLE)))
}

/// `void ScriptEngine_EvalChoiceParams(self, int* flags, int main, int support0, int support1)`
/// (0x27bdb8, the C++ `cSSXScriptEngine::BuildCharacterBitRoleArray`): the character bit of the
/// rider in each of the 21 script subject slots, 0 for an empty slot. The main character and the
/// two supporting ones are the players at the given AI indices (none when negative); the next
/// slots take the two player objects, five computer objects, five actor objects of the rider set
/// (as many as its counts say), then the players in order. The counts of the first two groups are
/// read once, the others when their slots come.
pub fn script_engine_eval_choice_params(
    c: &mut Cpu,
    flags: u32,
    main: u32,
    support0: u32,
    support1: u32,
) -> R<()> {
    let set = rider_set(c);
    let (num_a, num_b) =
        c.read_object::<Ai, _>(set, |a| (a.players_allocated, a.computers_allocated));
    for i in 0..SUBJECTS {
        wr32(c, flags.wrapping_add(i << 2), 0);
        // The rider's object (or the player) of the slot, none when the slot stays empty.
        let rider = match i {
            SUBJECT_MAIN | SUBJECT_SUPPORT0 | SUBJECT_SUPPORT1 => {
                let index = match i {
                    SUBJECT_MAIN => main,
                    SUBJECT_SUPPORT0 => support0,
                    _ => support1,
                };
                if (index as i32) < 0 {
                    continue;
                }
                ai_run_word(c, set, index)?
            }
            SUBJECT_PLAYER0..=4 | SUBJECT_COMPUTER0..=9 | SUBJECT_ACTOR0..=14 => {
                let (first, group, count) = if i < SUBJECT_COMPUTER0 {
                    (SUBJECT_PLAYER0, SET_GROUP_A, num_a)
                } else if i < SUBJECT_ACTOR0 {
                    (SUBJECT_COMPUTER0, SET_GROUP_B, num_b)
                } else {
                    let num_c = c.read_object::<Ai, _>(set, |a| a.actors_allocated);
                    (SUBJECT_ACTOR0, SET_GROUP_C, num_c)
                };
                let k = i - first;
                if (k as i32) >= count {
                    continue;
                }
                let object = ai_run_word(c, set, (group - SET_PLAYERS) / 4 + k)?;
                vbase(c, object.wrapping_add(OBJ_RIDER))
            }
            _ => {
                let num_players = c.read_object::<Ai, _>(set, |a| a.riders_allocated);
                let k = i - SUBJECT_RIDER0;
                if (k as i32) >= num_players {
                    continue;
                }
                ai_run_word(c, set, k)?
            }
        };
        let bit = character_bit(c, rider)?;
        wr32(c, flags.wrapping_add(i << 2), bit);
    }
    Ok(())
}

// --- The finish-line NIS list. -----------------------------------------------------------------

/// `ScriptEngine_ListAddChoice(self, 1, a2, a3, t0, -1, -1, -1)`.
fn add_choice(c: &mut Cpu, this: u32, a2: u32, a3: u32, t0: u32) -> R<()> {
    gcall_t(
        c,
        LIST_ADD_CHOICE,
        [this, 1, a2, a3],
        [t0, u32::MAX, u32::MAX, u32::MAX],
    )?;
    Ok(())
}

/// Whether the world's mode (`world -> +0x84 -> +0xc -> +0x7c`) is 1.
fn world_mode_is_one(c: &mut Cpu) -> bool {
    let set = rider_set(c);
    c.read_object::<Ai, _>(set, |a| a.players_allocated) == 1
}

/// `void ScriptEngine_QueueFinishScripts(self, int online, int intro)` (0x27a860, the C++
/// `cSSXScriptEngine_PlayTransportSequence`): queues the finish-line NIS scripts as a list (an
/// optional intro, the finish script, and the world-mode dependent final script; offline also
/// sets the finish-line owner's skip-page-flip flag), prepares and starts the list, and sends
/// the music event 20.
pub fn script_engine_queue_finish_scripts_4(
    c: &mut Cpu,
    this: u32,
    online: u32,
    intro: u32,
) -> R<()> {
    if online != 0 {
        if intro != 0 {
            add_choice(c, this, 0x12, 1, 1)?;
        }
        add_choice(c, this, 0x13, 0, 0)?;
        let one = world_mode_is_one(c);
        add_choice(c, this, if one { 0x14 } else { 0x15 }, 8, 0)?;
    } else {
        if intro != 0 {
            add_choice(c, this, 0xc, 1, 1)?;
        }
        add_choice(c, this, 0xd, 0, 1)?;
        let gp = c.g[GP][0] as u32;
        let owner = rd32(c, gp.wrapping_sub(GP_FLAGS_OWNER));
        wr32(c, owner.wrapping_add(OWNER_SKIP_FLIP), 1);
        if world_mode_is_one(c) {
            add_choice(c, this, 0xe, 8, 1)?;
        } else {
            add_choice(c, this, 0xf, 8, 0)?;
        }
    }
    ssx3_game_main::gamestate_2::call_script_engine_list_prepare(c, this, 1)?;
    crate::ssxscriptengine::call_list_start(c, this, 1, 0, 1)?;
    let audio = ssx3_game_sound::asyncsys::call_ssx_audio_system_get_instance(c)?;
    ssx3_game_sound::bankmanager_6::call_ssx_audio_system_handle_music_event(c, audio, 0x14, 1)?;
    Ok(())
}

// --- Trivial slots. ----------------------------------------------------------------------------

/// `ScriptViewObj_GetBindingCount` (0x281168): ten bindings.
pub fn script_view_obj_get_binding_count() -> u32 {
    10
}

/// The listener's slots that do nothing (`SeqListenerOnAdvance`, `OnEnd`, `v07`, `v08`) and those
/// that answer 1 (`v05`, `v11`), and the script database's slots that do nothing or answer 0
/// (`LoadBank`).
pub fn seq_listener_nothing() {}
pub fn seq_listener_yes() -> u32 {
    1
}
pub fn script_db_load_bank() -> u32 {
    0
}

// --- Adapters. ---------------------------------------------------------------------------------

fn a_remove_cam(c: &mut Cpu) {
    adapt(c, e_remove_cam)
}

fn e_remove_cam(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(script_view_obj_remove_cam(c, a.w(0), a.w(1))?))
}

fn a_static_init_destroy(c: &mut Cpu) {
    adapt(c, e_static_init_destroy)
}

fn e_static_init_destroy(c: &mut Cpu, a: &Args) -> Done {
    script_engine_static_init_destroy(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_view_dtor(c: &mut Cpu) {
    adapt(c, e_view_dtor)
}

fn e_view_dtor(c: &mut Cpu, a: &Args) -> Done {
    script_view_obj_dtor(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_dummy_dtor(c: &mut Cpu) {
    adapt(c, e_dummy_dtor)
}

fn e_dummy_dtor(c: &mut Cpu, a: &Args) -> Done {
    script_dummy_obj_dtor(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_audio_dtor(c: &mut Cpu) {
    adapt(c, e_audio_dtor)
}

fn e_audio_dtor(c: &mut Cpu, a: &Args) -> Done {
    script_audio_obj_dtor(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_cam_dtor(c: &mut Cpu) {
    adapt(c, e_cam_dtor)
}

fn e_cam_dtor(c: &mut Cpu, a: &Args) -> Done {
    script_obj_cam_dtor(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_rider_dtor(c: &mut Cpu) {
    adapt(c, e_rider_dtor)
}

fn e_rider_dtor(c: &mut Cpu, a: &Args) -> Done {
    rider_script_obj_dtor(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_global_ctors(c: &mut Cpu) {
    adapt(c, e_global_ctors)
}

fn e_global_ctors(c: &mut Cpu, _: &Args) -> Done {
    script_engine_global_ctors(c)?;
    Ok(Out::VOID)
}

fn a_eval_choice_params(c: &mut Cpu) {
    adapt(c, e_eval_choice_params)
}

fn e_eval_choice_params(c: &mut Cpu, a: &Args) -> Done {
    script_engine_eval_choice_params(c, a.w(1), a.w(2), a.w(3), a.w(4))?;
    Ok(Out::VOID)
}

fn a_view_tick(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (cur, dt) = (farg(c, 0), farg(c, 1));
    let r = script_view_obj_tick(c, arg(c, 0), arg(c, 1), cur, dt);
    done_void(c, ra, r);
}

fn a_queue_finish_scripts(c: &mut Cpu) {
    adapt(c, e_queue_finish_scripts)
}

fn e_queue_finish_scripts(c: &mut Cpu, a: &Args) -> Done {
    script_engine_queue_finish_scripts_4(c, a.w(0), a.w(1), a.w(2))?;
    Ok(Out::VOID)
}

fn a_binding_count(c: &mut Cpu) {
    adapt(c, e_binding_count)
}

fn e_binding_count(c: &mut Cpu, _: &Args) -> Done {
    set_ret(c, script_view_obj_get_binding_count());
    Ok(Out::VOID)
}

fn a_nothing(c: &mut Cpu) {
    seq_listener_nothing();
    ret(c);
}

fn a_yes(c: &mut Cpu) {
    adapt(c, e_yes)
}

fn e_yes(c: &mut Cpu, _: &Args) -> Done {
    set_ret(c, seq_listener_yes());
    Ok(Out::VOID)
}

fn a_load_bank(c: &mut Cpu) {
    adapt(c, e_load_bank)
}

fn e_load_bank(c: &mut Cpu, _: &Args) -> Done {
    set_ret(c, script_db_load_bank());
    Ok(Out::VOID)
}

/// The replacements of this unit: (address, adapter, name).
/// ScriptEngine_StaticInitDestroy called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_static_init_destroy(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00283e60;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_static_init_destroy)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = script_engine_static_init_destroy(c, x0, x1);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptEngine_EvalChoiceParams called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_eval_choice_params(
    c: &mut Cpu,
    x1: u32,
    x2: u32,
    x3: u32,
    x4: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0027bdb8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_eval_choice_params)
    {
        return ssx3_game_base::call::gcall(c, AT, [0, x1, x2, x3, x4]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [0, x1 as u64, x2 as u64, x3 as u64, x4 as u64, 0, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.g[ssx3_ee_rt::cpu::reg::T0][0] = ssx3_ee_rt::cpu::sx(x4);
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = script_engine_eval_choice_params(c, x1, x2, x3, x4);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptViewObj_RemoveCam called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_remove_cam(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002811e8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_remove_cam)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = script_view_obj_remove_cam(c, x0, x1);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0028_11e8, a_remove_cam, "ScriptViewObj_RemoveCam"),
    (
        0x0028_3e60,
        a_static_init_destroy,
        "ScriptEngine_StaticInitDestroy",
    ),
    (0x0028_48a0, a_view_dtor, "ScriptViewObj_dtor"),
    (0x0028_48d8, a_dummy_dtor, "ScriptDummyObj_dtor"),
    (0x0028_4950, a_audio_dtor, "ScriptAudioObj_dtor"),
    (0x0028_4a28, a_cam_dtor, "ScriptObjCam_dtor"),
    (0x0028_4ae8, a_rider_dtor, "RiderScriptObj_dtor"),
    (0x0028_4b80, a_global_ctors, "ScriptEngine_GlobalCtors"),
    (
        0x0027_bdb8,
        a_eval_choice_params,
        "ScriptEngine_EvalChoiceParams",
    ),
    (0x0028_16a0, a_view_tick, "ScriptViewObj_Tick"),
    (
        0x0027_a860,
        a_queue_finish_scripts,
        "ScriptEngine_QueueFinishScripts",
    ),
    (
        0x0028_1168,
        a_binding_count,
        "ScriptViewObj_GetBindingCount",
    ),
    (0x0028_47e8, a_nothing, "ScriptEngine_SeqListenerOnAdvance"),
    (0x0028_47f0, a_nothing, "ScriptEngine_SeqListenerOnEnd"),
    (0x0028_47f8, a_yes, "ScriptEngine_SeqListener_v05"),
    (0x0028_4800, a_nothing, "ScriptEngine_SeqListener_v07"),
    (0x0028_4808, a_nothing, "ScriptEngine_SeqListener_v08"),
    (0x0028_4810, a_yes, "ScriptEngine_SeqListener_v11"),
    (0x0028_4820, a_load_bank, "ScriptEngine_ScriptDbLoadBank"),
    (0x0028_4828, a_nothing, "ScriptEngine_ScriptDbCancelBank"),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, Map, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng, SP as TEST_SP, elf_image, maybe_stale};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_game_base::script_engine::{ScriptObjCamMgr, ScriptObjCamera};

    const SEEDS: u32 = 300;
    /// This file's gate word and magic (the real bodies run when it is off), where the wrappers
    /// store `v0`, the trace of the fifth to eighth argument of the list calls, and the answers
    /// the fixtures script (the cameras of track 0 and 1, the beat clock).
    const GATE: u32 = DATA + 0x5a00;
    const MAGIC: u32 = 0x5e0a_000a;
    const RES: u32 = DATA + 0x5a08;
    const TRACE_N: u32 = DATA + 0x5a0c;
    const ANS_CAM0: u32 = DATA + 0x5a10;
    const ANS_CAM1: u32 = DATA + 0x5a14;
    const ANS_BEAT: u32 = DATA + 0x5a18;
    const TRACE: u32 = DATA + 0x5a40;

    /// The view's fields the fixtures write raw (`ScriptObjCamMgr`: the camera slots, the
    /// transition object, the attached indices, in transition, cut on beat, the last beat time
    /// left) and a camera's entity (`ScriptObjCamera::camera_entity`).
    const V_CAMERAS: u32 = 0xd0;
    const V_TRANSITION: u32 = 0xd8;
    const V_ATTACHED: u32 = 0xdc;
    const V_IN_TRANSITION: u32 = 0xe8;
    const V_CUT_ON_BEAT: u32 = 0xec;
    const V_LAST_BEAT: u32 = 0xf4;
    const CAM_ENTITY: u32 = 0x14;

    /// The view (0x120 bytes), the key camera object, two camera objects (0x80 bytes each, clear
    /// of each other: they may be live), the active camera node, its custom data, the transition
    /// object, the view parameters, the source of the frame the field reader fills, the player
    /// object, the audio system (its song word at `+0x530`).
    const VIEW: u32 = DATA + 0xf000;
    const KEY: u32 = DATA + 0xe000;
    const CAM_A: u32 = DATA + 0xe080;
    const CAM_B: u32 = DATA + 0xe100;
    const NODE: u32 = DATA + 0xf200;
    const CUSTOM: u32 = DATA + 0xf240;
    const TRANS: u32 = DATA + 0xf260;
    const PARAMS: u32 = DATA + 0xf2a0;
    const FRAME_SRC: u32 = DATA + 0xf2c0;
    const OBJ: u32 = DATA + 0xf2e0;
    const AUDIO: u32 = DATA + 0xf3d0;
    /// The world, its manager, the rider set (0x90 bytes), twelve player objects, the role
    /// array, and the finish-line flags owner.
    const WORLD: u32 = DATA + 0xf600;
    const MANAGER: u32 = DATA + 0xf640;
    const SET: u32 = DATA + 0xf680;
    const GROUPS: u32 = DATA + 0xf720;
    const FLAGS: u32 = DATA + 0xf9a0;
    const OWNER: u32 = DATA + 0xe400;
    /// The destinations of the static constructors: the colours and the gp-relative slots.
    const COLOUR_AREA: u32 = 0x004d_3798;

    macro_rules! store_v0 {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                ($f)(c);
                let v = c.g[V0][0] as u32;
                c.bus.write32(RES, v);
            }
        };
    }

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    /// Argument registers as the compiled caller leaves 32-bit values (sign-extended); the
    /// others are zero.
    fn args(c: &mut Cpu, a: &[u32]) {
        for (i, reg) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().enumerate() {
            c.g[reg][0] = sx(a.get(i).copied().unwrap_or(0));
        }
    }

    fn pick(r: &mut Rng, of: &[u32]) -> u32 {
        of[r.next_u32() as usize % of.len()]
    }

    /// `words` random words from `at`.
    fn noise(c: &mut Cpu, r: &mut Rng, at: u32, words: u32) {
        for w in 0..words {
            let v = r.next_u32();
            put32(c, at + 4 * w, v);
        }
    }

    /// Zero the stack window, so both sides read the same stale words.
    fn clear_stack(c: &mut Cpu) {
        for a in ((TEST_SP - 0x2000)..TEST_SP).step_by(4) {
            put32(c, a, 0);
        }
    }

    /// The callees' float arguments only count where the callee takes one: `f13` never, `f12`
    /// for the weight, the cut and the timer step.
    fn map(_c: &mut Cpu, r: &[u64; 7]) -> Map {
        let mut r = *r;
        r[6] = 0;
        if !matches!(
            r[0] as u32,
            CAM_SET_WEIGHT | CUT_TO_SHOT | TRANSITION_ADVANCE_TIMER
        ) {
            r[5] = 0;
        }
        Map::As(r)
    }

    /// Boundary run: a scrambled machine at `entry` (the generated twins need `pc`), then `fix`.
    fn run(typed: fn(&mut Cpu), entry: u32, fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        fakes::boundary_mapped(
            typed,
            SEEDS,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x5e0a_0a00 ^ entry as u64, 0);
                c.pc = entry;
                fix(c, &mut r, seed);
            },
            map,
            &[],
        );
    }

    // --- Fake callees (gated by `GATE`). --------------------------------------------------------

    /// A fake callee: the logged call (target, `a0`..`a3`, `f12`, `f13`) of the fake machinery,
    /// with the answers the fixtures script: the field reader fills the frame buffer from
    /// `FRAME_SRC`, the list call traces its fifth to eighth argument, the parameter, audio and
    /// camera lookups answer fixture objects, the beat clock its scripted time, the rider
    /// identity a character index from the rider.
    fn fake_for(c: &mut Cpu, addr: u32) {
        let ra = c.g[RA][0] as u32;
        let a0 = c.g[A0][0] as u32;
        let a1 = c.g[A1][0] as u32;
        match addr {
            VIEW_READ_FIELDS => {
                for k in 0..4 {
                    let w = c.bus.read32(FRAME_SRC + 4 * k);
                    c.bus.write32(a1.wrapping_add(4 * k), w);
                }
            }
            LIST_ADD_CHOICE => {
                let n = c.bus.read32(TRACE_N);
                for (k, reg) in [T0, T1, T2, T3].into_iter().enumerate() {
                    let v = c.g[reg][0] as u32;
                    c.bus.write32(TRACE + 16 * n + 4 * k as u32, v);
                }
                c.bus.write32(TRACE_N, n + 1);
            }
            _ => {}
        }
        fakes::fake(c, addr, ra);
        match addr {
            VIEW_GET_PARAMS => c.g[V0][0] = sx(PARAMS),
            AUDIO_GET_INSTANCE => c.g[V0][0] = sx(AUDIO),
            TIME_TO_NEXT_BEAT => c.f[0] = c.bus.read32(ANS_BEAT),
            GET_SLOT_CAM => {
                let cam = match a1 {
                    0 => c.bus.read32(ANS_CAM0),
                    1 => c.bus.read32(ANS_CAM1),
                    _ => 0,
                };
                c.g[V0][0] = sx(cam);
            }
            RIDER_IDENTITY => c.g[V0][0] = fakes::mix(a0 as u64) % 10,
            _ => {}
        }
    }

    macro_rules! gate_fakes {
        ($(($fake:ident, $prev:ident, $addr:expr, $slot:path, $generated:path)),* $(,)?) => {
            $(
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fall_back(c);
                    }
                    fake_for(c, $addr);
                }
            )*
            /// Hook the fakes into the override slots (once per process) and gate them on for
            /// this machine.
            fn arm(c: &mut Cpu) {
                $( hook(ssx3_game_base::ports::named(stringify!($slot)), $fake); )*
                c.bus.write32(GATE, MAGIC);
                c.bus.write32(TRACE_N, 0);
                c.bus.write32(ANS_CAM0, 0);
                c.bus.write32(ANS_CAM1, 0);
                c.bus.write32(ANS_BEAT, 0);
            }
        };
    }

    gate_fakes! {
        (fk_read_fields, PV_READ_FIELDS, VIEW_READ_FIELDS, ssx3_ee::s07::OVERRIDE_0027C8E0, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_get_params, PV_GET_PARAMS, VIEW_GET_PARAMS, ssx3_ee::s07::OVERRIDE_0027C888, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_audio_instance, PV_AUDIO_INSTANCE, AUDIO_GET_INSTANCE, ssx3_ee::s07::OVERRIDE_0028B180, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_music_event, PV_MUSIC_EVENT, AUDIO_HANDLE_MUSIC_EVENT, ssx3_ee::s07::OVERRIDE_0028E8C0, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_next_beat, PV_NEXT_BEAT, TIME_TO_NEXT_BEAT, ssx3_ee::s08::OVERRIDE_002B4920, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_cut_to_shot, PV_CUT_TO_SHOT, CUT_TO_SHOT, ssx3_ee::s07::OVERRIDE_00281C68, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_get_slot_cam, PV_GET_SLOT_CAM, GET_SLOT_CAM, ssx3_ee::s07::OVERRIDE_00281C40, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_set_weight, PV_SET_WEIGHT, CAM_SET_WEIGHT, ssx3_ee::s07::OVERRIDE_0027D788, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_set_entity, PV_SET_ENTITY, CAM_SET_ENTITY, ssx3_ee::s07::OVERRIDE_0027D688, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_set_manager, PV_SET_MANAGER, CAM_SET_MANAGER, ssx3_ee::s07::OVERRIDE_0027D680, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_advance_timer, PV_ADVANCE_TIMER, TRANSITION_ADVANCE_TIMER, ssx3_ee::s07::OVERRIDE_00282D30, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_obj_dtor, PV_OBJ_DTOR, SCRIPT_OBJ_DTOR, ssx3_ee::s07::OVERRIDE_00283228, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_delete, PV_DELETE, BUILTIN_DELETE, ssx3_ee::s10::OVERRIDE_00317E50, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_static_init, PV_STATIC_INIT, STATIC_INIT, ssx3_ee::s07::OVERRIDE_00283E60, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_str_hash, PV_STR_HASH, STR_HASH, ssx3_ee::s10::OVERRIDE_00317670, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_rider_identity, PV_RIDER_IDENTITY, RIDER_IDENTITY, ssx3_ee::s00::OVERRIDE_00123128, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_list_add_choice, PV_LIST_ADD_CHOICE, LIST_ADD_CHOICE, ssx3_ee::s07::OVERRIDE_00278E50, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_list_prepare, PV_LIST_PREPARE, LIST_PREPARE, ssx3_ee::s07::OVERRIDE_00278F38, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_list_start, PV_LIST_START, LIST_START, ssx3_ee::s07::OVERRIDE_00278F68, ssx3_game_base::difftest::fakes::deleted_body),
    }

    // --- Fixtures. -------------------------------------------------------------------------------

    /// Frame counts and floats the tick fixtures draw from (words past the sign bit, the
    /// unsigned conversion's edge, small frames; floats around them).
    const FRAMES: [u32; 8] = [
        0,
        1,
        5,
        10,
        0x7fff_ffff,
        0x8000_0000,
        0xffff_fff0,
        0xffff_ffff,
    ];
    const FLOATS: [u32; 10] = [
        0x0000_0000, // 0.0
        0x3f80_0000, // 1.0
        0x4040_0000, // 3.0
        0x40f0_0000, // 7.5
        0x4140_0000, // 12.0
        0x42c8_0000, // 100.0
        0x4f80_0000, // 4294967296.0
        0xbf80_0000, // -1.0
        0x3f00_0000, // 0.5
        0x4f00_0000, // 2147483648.0
    ];

    /// The camera objects, random words but the object id (`+0x4`) and the entity (`+0x14`).
    fn cameras(c: &mut Cpu, r: &mut Rng, id: u32) {
        for cam in [CAM_A, CAM_B] {
            noise(c, r, cam, 8);
            let own = pick(r, &[id, id, id.wrapping_add(1)]);
            put32(c, cam + CAM_OBJ_ID, own);
            let entity = pick(r, &[0, 0x1234]);
            put32(c, cam + CAM_ENTITY, entity);
        }
    }

    /// The world chain to the rider set `SET`.
    fn world(c: &mut Cpu) {
        put32(c, GAME_GP - GP_WORLD, WORLD);
        put32(c, WORLD + W_MANAGER, MANAGER);
        put32(c, MANAGER + M_SET, SET);
    }

    // --- Tests. ---------------------------------------------------------------------------------

    /// A key with the id of the camera in slot 0, 1 or none; cameras with and without an entity;
    /// the view in use (count 0, 1, 5, negative); the attached indices naming slot 0, 1 or
    /// neither, in either position.
    #[test]
    fn remove_cam_boundary() {
        store_v0!(t, a_remove_cam);
        run(t, 0x0028_11e8, &|c, r, _| {
            clear_stack(c);
            arm(c);
            let id = pick(r, &[1, 2, 3]);
            noise(c, r, VIEW, 0x40);
            noise(c, r, KEY, 8);
            put32(c, KEY + CAM_OBJ_ID, id);
            cameras(c, r, id);
            for i in 0..2 {
                let cam = pick(r, &[0, CAM_A, CAM_B]);
                put32(c, VIEW + V_CAMERAS + 4 * i, cam);
                let attached = pick(r, &[0, 1, 2, u32::MAX]);
                put32(c, VIEW + V_ATTACHED + 4 * i, attached);
            }
            let in_use = pick(r, &[0, 1, 5, 0xffff_ffff, 0x8000_0000]);
            put32(c, VIEW + V_IN_USE, in_use);
            args(c, &[VIEW, KEY]);
            // Half the seeds each: the view and the cameras are live typed objects.
            maybe_stale::<ScriptObjCamMgr>(c, r, VIEW);
            maybe_stale::<ScriptObjCamera>(c, r, CAM_A);
            maybe_stale::<ScriptObjCamera>(c, r, CAM_B);
        });
    }

    /// The four (init, priority) pairs (only (1, 0xffff) builds the tables), with the pool of
    /// float constants loaded from the image and the destinations random: every word the old
    /// body leaves alone stays, every word it sets is the typed one.
    #[test]
    fn static_init_destroy_boundary() {
        run(a_static_init_destroy, 0x0028_3e60, &|c, r, _| {
            elf_image(c);
            crate::difftest::colour_pool(c, 0x0049_e97c, |k| COLOURS[k / 4].1[k % 4]);
            clear_stack(c);
            arm(c);
            noise(c, r, COLOUR_AREA, 56 * 4);
            noise(c, r, GAME_GP + 0x20e0, 0x30);
            let (init, prio) = pick2(r);
            args(c, &[init, prio]);
        });
    }

    fn pick2(r: &mut Rng) -> (u32, u32) {
        let pairs = [
            (1, 0xffff),
            (1, 0xffff),
            (0, 0xffff),
            (1, 0),
            (1, 1),
            (7, 0xffff),
        ];
        pairs[r.next_u32() as usize % pairs.len()]
    }

    /// The object random; flags 0, 1, 2, 3 and all ones (the view's destructor hands `flags` on;
    /// the derived ones delete on bit 0).
    fn dtor_fixture(c: &mut Cpu, r: &mut Rng) {
        clear_stack(c);
        arm(c);
        noise(c, r, OBJ, 12);
        let flags = pick(r, &[0, 1, 2, 3, 0xffff_ffff]);
        args(c, &[OBJ, flags]);
    }

    #[test]
    fn view_obj_dtor_boundary() {
        run(a_view_dtor, 0x0028_48a0, &|c, r, _| {
            dtor_fixture(c, r);
            maybe_stale::<ScriptObjCamMgr>(c, r, OBJ);
        });
    }

    #[test]
    fn dummy_obj_dtor_boundary() {
        run(a_dummy_dtor, 0x0028_48d8, &|c, r, _| dtor_fixture(c, r));
    }

    #[test]
    fn audio_obj_dtor_boundary() {
        run(a_audio_dtor, 0x0028_4950, &|c, r, _| dtor_fixture(c, r));
    }

    #[test]
    fn obj_cam_dtor_boundary() {
        run(a_cam_dtor, 0x0028_4a28, &|c, r, _| {
            dtor_fixture(c, r);
            maybe_stale::<ScriptObjCamera>(c, r, OBJ);
        });
    }

    #[test]
    fn rider_obj_dtor_boundary() {
        run(a_rider_dtor, 0x0028_4ae8, &|c, r, _| dtor_fixture(c, r));
    }

    /// One call, `StaticInitDestroy(1, 0xffff)`.
    #[test]
    fn global_ctors_boundary() {
        run(a_global_ctors, 0x0028_4b80, &|c, _, _| {
            clear_stack(c);
            arm(c);
        });
    }

    /// The rider set with random counts (negative, zero, up to the group sizes), the groups of
    /// player objects and random players; the three AI indices none (negative), in range or
    /// one past the six players. The jump table and the character table come from the image.
    #[test]
    fn eval_choice_params_boundary() {
        run(a_eval_choice_params, 0x0027_bdb8, &|c, r, seed| {
            elf_image(c);
            clear_stack(c);
            arm(c);
            world(c);
            noise(c, r, SET, 0x24);
            for k in 0..12 {
                noise(c, r, GROUPS + 0x20 * k, 8);
            }
            for k in 0..2 {
                put32(c, SET + SET_GROUP_A + 4 * k, GROUPS + 0x20 * k);
            }
            for k in 0..5 {
                put32(c, SET + SET_GROUP_B + 4 * k, GROUPS + 0x20 * (2 + k));
                put32(c, SET + SET_GROUP_C + 4 * k, GROUPS + 0x20 * (7 + k));
            }
            let n = pick(r, &[u32::MAX, 0, 1, 2]);
            put32(c, SET + SET_NUM_A, n);
            let n = pick(r, &[u32::MAX, 0, 2, 5]);
            put32(c, SET + SET_NUM_B, n);
            let n = pick(r, &[u32::MAX, 0, 3, 5]);
            put32(c, SET + SET_NUM_C, n);
            let n = pick(r, &[u32::MAX, 0, 3, 6]);
            put32(c, SET + SET_NUM_PLAYERS, n);
            noise(c, r, FLAGS, SUBJECTS);
            let ai = [u32::MAX, 0, 1, 5, 6, 3];
            let main = pick(r, &ai);
            let support0 = pick(r, &ai);
            let support1 = pick(r, &ai);
            args(c, &[0x1234, FLAGS, main, support0, support1]);
            // Odd seeds: the player objects' `_vb$6cRider` words typed, their blocks wrong.
            if seed % 2 == 1 {
                for k in 0..12 {
                    crate::difftest::adopt_stale::<ssx3_game_base::vbase::VbPtr>(
                        c,
                        GROUPS + 0x20 * k + OBJ_RIDER,
                    );
                }
            }
        });
    }

    /// Online and offline, with and without the intro, the world mode 1 or not; the music
    /// timer and the list calls logged, the fifth to eighth arguments of the choices traced.
    #[test]
    fn queue_finish_scripts_boundary() {
        run(a_queue_finish_scripts, 0x0027_a860, &|c, r, _| {
            clear_stack(c);
            arm(c);
            world(c);
            noise(c, r, SET, 0x24);
            let mode = pick(r, &[0, 1, 2]);
            put32(c, SET + SET_WORLD_MODE, mode);
            put32(c, GAME_GP - GP_FLAGS_OWNER, OWNER);
            noise(c, r, OWNER + OWNER_SKIP_FLIP, 1);
            let online = pick(r, &[0, 1, 0xffff_ffff]);
            let intro = pick(r, &[0, 1, 3]);
            args(c, &[VIEW, online, intro]);
        });
    }

    /// The view tick: the parameters with the music sync on or off (a nonzero upper byte only),
    /// a song playing or not and the beat clock above, equal to or below the last one; a pending
    /// cut; no active cameras; no transition running; every transition kind (0..8, and the
    /// out-of-range 9, 0x80 and 0xff); frames at the unsigned conversion's edge, tracks 0, 1 and
    /// out of range; cameras present or missing per track; the transition object in use or not.
    #[test]
    fn view_obj_tick_boundary() {
        run(a_view_tick, 0x0028_16a0, &|c, r, _| {
            elf_image(c);
            clear_stack(c);
            arm(c);
            noise(c, r, VIEW, 0x40);
            put32(c, VIEW + V_TRANSITION, TRANS);
            noise(c, r, TRANS, 8);
            let in_use = pick(r, &[0, 1, 3, 0xffff_ffff]);
            put32(c, TRANS + TR_IN_USE, in_use);
            let running = pick(r, &[0, 1, 1, 1]);
            put32(c, VIEW + V_IN_TRANSITION, running);
            let cut = pick(r, &[0, 1]);
            put32(c, VIEW + V_CUT_ON_BEAT, cut);
            let last = pick(r, &FLOATS);
            put32(c, VIEW + V_LAST_BEAT, last);
            let now = pick(r, &FLOATS);
            put32(c, ANS_BEAT, now);
            noise(c, r, AUDIO + AUDIO_SONG_PLAYING, 1);
            let song = pick(r, &[0, 1]);
            put32(c, AUDIO + AUDIO_SONG_PLAYING, song);
            let sync = pick(r, &[0, 1, 0x0100, 0xffff_ff00]);
            put32(c, PARAMS, sync);
            let count = pick(r, &[0, 1, 2, 1]);
            put32(c, FRAME_SRC, count);
            put32(c, FRAME_SRC + 4, NODE);
            noise(c, r, FRAME_SRC + 8, 2);
            noise(c, r, NODE, 8);
            let track = pick(r, &[0, 1, 2, 0xffff_ffff]);
            put32(c, NODE + N_TRACK, track);
            let start = pick(r, &FRAMES);
            put32(c, NODE + N_START_FRAME, start);
            let overlap = pick(r, &FRAMES);
            put32(c, NODE + N_OVERLAP, overlap);
            put32(c, NODE + N_CUSTOM, CUSTOM);
            let kind = pick(r, &[0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 0x80, 0xff, 0, 1, 7, 6]);
            let junk = r.next_u32() & !0xff;
            put32(c, CUSTOM, junk | kind);
            let cam = pick(r, &[0, CAM_A]);
            put32(c, ANS_CAM0, cam);
            let cam = pick(r, &[0, CAM_B]);
            put32(c, ANS_CAM1, cam);
            args(c, &[VIEW, OBJ]);
            c.f[12] = pick(r, &FLOATS);
            c.f[13] = pick(r, &FLOATS);
            maybe_stale::<ScriptObjCamMgr>(c, r, VIEW);
        });
    }

    /// The leaf slots: no calls, the answers 10, 1, 1 and 0 and the void ones.
    fn leaf_run(typed: fn(&mut Cpu), entry: u32) {
        run(typed, entry, &|c, r, _| {
            clear_stack(c);
            arm(c);
            let a = r.next_u32();
            args(c, &[a]);
        });
    }

    #[test]
    fn view_obj_get_binding_count_boundary() {
        store_v0!(t, a_binding_count);
        leaf_run(t, 0x0028_1168);
    }

    #[test]
    fn seq_listener_on_advance_boundary() {
        leaf_run(a_nothing, 0x0028_47e8);
    }

    #[test]
    fn seq_listener_on_end_boundary() {
        leaf_run(a_nothing, 0x0028_47f0);
    }

    #[test]
    fn seq_listener_v05_boundary() {
        store_v0!(t, a_yes);
        leaf_run(t, 0x0028_47f8);
    }

    #[test]
    fn seq_listener_v07_boundary() {
        leaf_run(a_nothing, 0x0028_4800);
    }

    #[test]
    fn seq_listener_v08_boundary() {
        leaf_run(a_nothing, 0x0028_4808);
    }

    #[test]
    fn seq_listener_v11_boundary() {
        store_v0!(t, a_yes);
        leaf_run(t, 0x0028_4810);
    }

    #[test]
    fn script_db_load_bank_boundary() {
        store_v0!(t, a_load_bank);
        leaf_run(t, 0x0028_4820);
    }

    #[test]
    fn script_db_cancel_bank_boundary() {
        leaf_run(a_nothing, 0x0028_4828);
    }
}
