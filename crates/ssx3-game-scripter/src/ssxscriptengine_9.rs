//! `src/scripter/ssxscriptengine.cpp`, native (`docs/plans/single-loop.md`, cluster n6, list
//! `list-n6-scripter-ssxscriptengine-9`): the script lists' skip, the rider pose of the script
//! engine, the key-block and track-block getters of the camera/view/rider script objects, the
//! script audio object's key event (`ScriptAudioObj_Apply`, `cScriptObjEvent::OnInSeqKeyEvent`)
//! and the two sound-bank getters.
//!
//! The script audio object (`this`, `cScriptObjEvent`) is typed
//! (`ssx3_game_base::script_engine::ScriptObjEvent`): its abort pair list (20 pairs of `{ hash,
//! section }` and their count), its four sound triggers (the handle, negative when free, the end
//! flag and the sound it plays), the speech flags and the sound bank entry pointer. A pair count
//! or a trigger slot outside its array (the game never makes one) keeps the old body's address
//! arithmetic on the object's guest bytes, lent for it. The script entity the key event and the
//! camera header getters get (`cScriptPlayerEntity`) and the script camera
//! (`cScriptObjCamera`, the weight setter) are typed too, and so are the InSeq records the event
//! frame points at: the world/music/speech event pairs (`EventEntry`) and the sound list's
//! records (`ObjectEntry`), each read once per use. The event frame itself (a lent buffer the
//! register-level `ScriptAudio_ReadFields` fills) and the custom tag bytes the records point at
//! (loaded script data) stay guest. The audio system (`snd`) is a guest object with two "push
//! systems" (`+0x0`, `+0x118` via a pointer) whose arrays the key event writes entry by entry;
//! their layout is named below. The words that lead to them are `cSSXAudio`'s virtual-base
//! pointers (`ssx3_game_base::vbase`), read through `vbase`.
//!
//! Calls into code that is still register-level are `gcall`s by address, so the call logs match
//! the old bodies'. The key-block and track-block wrappers and the skip hand on the registers the
//! old bodies left set (`a1`..`a3` pass through to the callee, as the compiled calls leave them).
//! `ScriptAudioObj_Apply` passes each callee the arguments it takes (the C++ signatures); the
//! stale values the old body left in the other argument registers are not reproduced (the
//! boundary oracle compares up to the last argument the typed side passes, and the orchestrator's
//! argument audit lists them).
//!
//! The game-event frame `ScriptAudio_ReadFields` fills (`tSSXFrameGameEvent`) is the first `0x28`
//! bytes of a `0x50` byte lent guest buffer (`scratch::lend`, the size of the old frame's room
//! below its first register save), with the two words the sound-bank getter fills at `+0x30` and
//! `+0x34`.
//!
//! Floats: `ScriptEngine_GetRiderPose` and the "start frame before `when`" test go through the
//! PS2 float helpers (`FpuF32`: flushed denormals, saturation, `c.lt.s` order), as the old
//! bodies' FPU code did; the `atan` is the game's own `Math_Atan` (`0x31c228`), called with `f12`.
//!
//! Not reproduced on purpose: cycle charges, event delivery inside the loops, stack frames and
//! saved registers, FPU condition bits and the scratch values the old bodies left in registers
//! (and `v0` of the void functions).

/// `InSeq_FindChannelData(self, entity)`.
#[cfg(test)]
const FIND_CHANNEL_DATA: u32 = 0x0027_4d90;
/// `InSeq_GetBlockPayload(channel, variation)`.
#[cfg(test)]
const GET_BLOCK_PAYLOAD: u32 = 0x0027_4318;
/// `InSeq_ChannelGetBlockPayload(self)`.
#[cfg(test)]
const CHANNEL_GET_BLOCK_PAYLOAD: u32 = 0x0027_42e0;
/// `ScriptEngine_ListGetEntryType(list, 1, 0)`.
#[cfg(test)]
const LIST_GET_ENTRY_TYPE: u32 = 0x0027_9148;
/// `ScriptEngine_ListSkip(list, 1, kind, 1)`.
#[cfg(test)]
const LIST_SKIP: u32 = 0x0027_9070;
use crate::abi::{ret, set_ret};
use crate::call::{Unwound, gcall, gvcall};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::audio::{BANK_MANAGER, SsxAudio, read_audio, read_audio_base, with_audio_base};
use ssx3_game_base::icall::{Args, Done, Out, adapt};
use ssx3_game_base::inseq_state::{read_event_entry, read_object_entry, read_script_player_entity};
use ssx3_game_base::race::GameModule;
use ssx3_game_base::scratch::lend;
use ssx3_game_base::script_engine::{
    ScriptObjEvent, read_obj_event, script_engine, with_obj_event, with_script_obj_camera,
};
use ssx3_game_base::vbase::vbase;
use ssx3_game_base::wscript_state::the_wscript_man;

type R<T> = Result<T, Unwound>;

const NO_ARGS: [u32; 0] = [];

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

fn rdf(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(rd32(c, a))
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

// --- Guest functions still called by address. ------------------------------------------------

/// `Math_Atan(x)` (`f12` in, `f0` out).
const MATH_ATAN: u32 = 0x0031_c228;
/// `ScriptAudio_ReadFields(self, out)`.
#[cfg(test)]
const READ_FIELDS: u32 = 0x0027_cc28;
/// `cBE_getBE()`, `cBE_getInterface(be, 0)`.
const GET_BE: u32 = 0x0014_dc80;
#[cfg(test)]
const GET_INTERFACE: u32 = 0x0014_dd58;
/// `GetSSXScriptHeader(owner)` (a pointer to the header; its first byte is the transport flag).
#[cfg(test)]
const SCRIPT_DATA_INFO: u32 = 0x0027_c070;
/// `cSSXScriptEngine::GetTransportWorldSectionID(engine)`.
#[cfg(test)]
const ENGINE_WORLD_SECTION: u32 = 0x0027_a688;
/// `cBENewRaceInterface::getLocation(iface)`: a pointer whose first word is the location id.
#[cfg(test)]
const BE_TRACK_INFO: u32 = 0x0014_4bc0;
/// `cSectionMan::getWorldSectionIDFromBELocationID(manager, location)`.
#[cfg(test)]
const SECTION_OWNER: u32 = 0x0022_e098;
/// `cWScriptMan::runFunc(man, owner, event)`.
#[cfg(test)]
const WSCRIPT_CALL: u32 = 0x0030_9e50;
/// `cAudioInterface::bxAudio()`.
const AUDIO_INSTANCE: u32 = 0x0028_b180;
/// `cSSXAudio::HandleMusicEvent(snd, id, 0)`.
#[cfg(test)]
const MUSIC_EVENT: u32 = 0x0028_e8c0;
/// `cSSXAudio::PlayScriptSpeechEvent(snd, id)`.
#[cfg(test)]
const SPEECH_EVENT: u32 = 0x002a_19d8;
/// `BANKMONITOR_StopHandle(monitor, handle, 1, f12 = 0.0)`.
#[cfg(test)]
const BANK_MONITOR_STOP: u32 = 0x002a_d5f0;
/// `memset(dst, 0, 8)`.
#[cfg(test)]
const MEMSET: u32 = 0x0041_6210;
/// `ScriptAudioObj_GetSoundBankEntry(self, id, &index, &bank)`.
#[cfg(test)]
const SOUND_BANK_ENTRY: u32 = 0x0028_1000;
/// `cSSXAudio::GetCurrAppliedVolumePtr(snd, 4, 0)`.
#[cfg(test)]
const CHANNEL_GAIN: u32 = 0x0028_7968;
/// `cBankSys::SFX_End(snd)`: pushes the described sound, its handle.
#[cfg(test)]
const PLAY_PUSHED_SOUND: u32 = 0x0029_06b8;

// --- Guest data. -------------------------------------------------------------------------------

/// The value of `gp` the game runs with.
const GP_BASE: u32 = 0x004a_30f0;
/// `gp + 0x216c`: the hash of "NoScript".
const GP_NO_SCRIPT: u32 = 0x216c;
/// `gp - 0x848`: the world (`+0x84` the section manager, whose `+0x78` is the logical section).
const GP_WORLD: u32 = 0x848;
/// `gp + 0xa70`: the render state's indoor flag.
const GP_INDOOR: u32 = 0xa70;
const WORLD_SECTION_MAN: u32 = 0x84;
/// `gp - 0x47cc` and on: the `pi/2` style constants of the rider pose.
const GP_POSE_YAW_NEG: u32 = 0x47cc;
const GP_POSE_YAW_POS: u32 = 0x47c8;
const GP_POSE_YAW_ADD: u32 = 0x47c4;
const GP_POSE_YAW_SUB: u32 = 0x47c0;
const GP_POSE_PITCH_NEG: u32 = 0x47bc;
const GP_POSE_PITCH_POS: u32 = 0x47b8;
const GP_POSE_PITCH_ADD: u32 = 0x47b4;
const GP_POSE_PITCH_SUB: u32 = 0x47b0;

/// The skip kinds of the entry types 12..20 (the old body's jump table at `0x481e20`: 3, 2, 1,
/// 0, 0, 0, 3, 2, 1); any other type gives 0.
const SKIP_KIND: [u32; 9] = [3, 2, 1, 0, 0, 0, 3, 2, 1];

/// The rider pose: the rider sub-object (`+0x6c0`, vtable slot 5 gives the position), the
/// heading row (`+0x1b0`, 16 bytes: x, y, z).
const POSE_SUB: u32 = 0x6c0;
const POSE_ROW: u32 = 0x1b0;
const POSE_SLOT_POSITION: u32 = 5;

/// The script audio object's (`cScriptObjEvent`) arrays, for an index past them (raw): the
/// abort pairs (`{ hash, section }`), the count, and the sound triggers (`{ handle, end flag,
/// sound }`).
const A_PAIRS_A: u32 = 0x1c;
const A_PAIRS_B: u32 = 0x20;
const A_PAIR_COUNT: u32 = 0xec;
const A_TRIGGERS: u32 = 0xbc;
const A_TRIGGER_COUNT: u32 = 4;
const A_TRIGGER_SIZE: u32 = 0xc;
const T_HANDLE: u32 = 0x0;
const T_END_FLAG: u32 = 0x4;
const T_TARGET: u32 = 0x8;
/// The rider script object's (`cScriptObjRider`, not typed) sound-bank entry pointer.
const RIDER_BANK_ENTRY: u32 = 0x20;

/// The game-event frame (`tSSXFrameGameEvent`): count and array pairs of the world-script, music
/// and speech events, and the sound list head.
const INFO_WORLD_COUNT: u32 = 0x0;
const INFO_WORLD_EVENTS: u32 = 0x4;
const INFO_MUSIC_COUNT: u32 = 0x8;
const INFO_MUSIC_EVENTS: u32 = 0xc;
const INFO_SPEECH_COUNT: u32 = 0x10;
const INFO_SPEECH_EVENTS: u32 = 0x14;
const INFO_SOUND_LIST: u32 = 0x1c;
/// The two words the sound-bank getter fills (the game sound index, the bank).
const INFO_SOUND_INDEX: u32 = 0x30;
const INFO_SOUND_BANK: u32 = 0x34;
/// The room the old frame gave the event frame and the two words.
const INFO_SIZE: u32 = 0x50;
/// A sound list entry (`tObjectEntry`), where the fixtures write it: the sound, the start frame
/// (an int), the trigger slot, the volume pointer and the next entry.
#[cfg(test)]
const SE_ID: u32 = 0x0;
#[cfg(test)]
const SE_WHEN: u32 = 0x4;
#[cfg(test)]
const SE_SLOT: u32 = 0xc;
#[cfg(test)]
const SE_VOLUME: u32 = 0x1c;
#[cfg(test)]
const SE_NEXT: u32 = 0x20;
/// The audio system: the push systems (`+0x0` and, through a pointer, `+0x118`: virtual-base
/// words), the bank and patch arrays.
const SND_PUSH: u32 = 0x0;
#[cfg(test)]
const SND_BANK: u32 = 0x4;
#[cfg(test)]
const SND_PATCH: u32 = 0x8;
const SND_VOLUME_PUSH: u32 = 0x118;
/// A push system: the sub-record at `+0x1d8` (`sWtSub`), whose `+0x1c` is the current index (so
/// at `+0x1f4`) and `+0x4` the 24-byte default entry (`+0x1dc`).
const PS_SUB: u32 = 0x1d8;
#[cfg(test)]
const PS_CUR: u32 = 0x1f4;
const PS_DEFAULT: u32 = 0x1dc;
const PS_DEFAULT_SIZE: u32 = 0x18;
/// The sub-record's fields: the entry array (`+0x20`), the per-index pointer arrays and the
/// 8-byte inline records (`+0x40`); the inline word array is at `+0x24` (`0x1fc` in the system).
#[cfg(test)]
const SUB_ENTRIES: u32 = 0x20;
const SUB_INLINE_WORDS: u32 = 0x1fc;
#[cfg(test)]
const SUB_P34: u32 = 0x34;
#[cfg(test)]
const SUB_P38: u32 = 0x38;
#[cfg(test)]
const SUB_P3C: u32 = 0x3c;
const SUB_INLINE_RECORDS: u32 = 0x40;
#[cfg(test)]
const SUB_P60: u32 = 0x60;
#[cfg(test)]
const SUB_P64: u32 = 0x64;
#[cfg(test)]
const SUB_P68: u32 = 0x68;
#[cfg(test)]
const SUB_P6C: u32 = 0x6c;
#[cfg(test)]
const SUB_P70: u32 = 0x70;
#[cfg(test)]
const SUB_P74: u32 = 0x74;
#[cfg(test)]
const SUB_P78: u32 = 0x78;
#[cfg(test)]
const SUB_P7C: u32 = 0x7c;
#[cfg(test)]
const SUB_P80: u32 = 0x80;
#[cfg(test)]
const SUB_P84: u32 = 0x84;
/// An entry (`0x18` bytes): its first byte is the volume.
const ENTRY_SIZE: u32 = 0x18;
/// The volume push system's arrays seen from the system: the third array pointer (`+0x214`) and
/// the sixth (`+0x23c`).
#[cfg(test)]
const PS_P3C: u32 = 0x214;
#[cfg(test)]
const PS_P64: u32 = 0x23c;
/// The `{ f0, f4, f8, fC }` records of the `+0x70` array are 16 bytes each.
const REC_SIZE_SHIFT: u32 = 4;

// --- ScriptEngine_SkipFinishScript. ----------------------------------------------------------

/// `bool ScriptEngine_SkipFinishScript(list)` (0x27a9f0): the type of the current entry
/// (`ScriptEngine_ListGetEntryType(list, 1, 0)`) gives the skip kind (12..20: 3, 2, 1, 0, 0, 0, 3,
/// 2, 1; any other type 0), `ScriptEngine_ListSkip(list, 1, kind, 1)`, and the result is whether
/// the kind is above zero. `a3` goes on to the first call untouched, as the old body left it.
pub fn script_engine_skip_finish_script(c: &mut Cpu, list: u32, a3: u32) -> R<u32> {
    let entry_type = crate::ssxscriptengine::call_list_get_entry_type(c, list, 1, 0, a3)?;
    let index = entry_type.wrapping_sub(0xc);
    let kind = SKIP_KIND.get(index as usize).copied().unwrap_or(0);
    crate::ssxscriptengine::call_list_skip(c, list, 1, kind, 1)?;
    Ok((kind as i32 > 0) as u32)
}

// --- ScriptEngine_GetRiderPose. --------------------------------------------------------------

/// A `Math_Atan` call.
fn atan(c: &mut Cpu, x: FpuF32) -> R<FpuF32> {
    c.f[12] = x.0;
    gcall(c, MATH_ATAN, NO_ARGS)?;
    Ok(FpuF32(c.f[0]))
}

/// The word of the game's constant pool `gp - off`, as a float.
fn gp_const(c: &mut Cpu, off: u32) -> FpuF32 {
    rdf(c, GP_BASE.wrapping_sub(off))
}

/// The angle `atan(num / den)` placed in its quadrant: with `den` below zero the constant at
/// `gp - add_off` is added when `num` is above zero, else the one at `gp - sub_off` subtracted.
fn quadrant_atan(c: &mut Cpu, num: FpuF32, den: FpuF32, add_off: u32, sub_off: u32) -> R<FpuF32> {
    let zero = FpuF32::ZERO;
    let r = atan(c, num.div(den))?;
    Ok(if den.lt(zero) {
        if zero.lt(num) {
            let k = gp_const(c, add_off);
            r + k
        } else {
            let k = gp_const(c, sub_off);
            r - k
        }
    } else {
        r
    })
}

/// `void ScriptEngine_GetRiderPose(self, obj, pos, roll, pitch, yaw)` (0x27b948,
/// `FillOrientationFromRiderOrientationInfo`). The rider sub-object (`obj + 0x6c0`) gives the
/// position through its vtable slot 5 (a 16-byte vector, copied to `pos`). The heading is row 1
/// of the orientation (`obj + 0x1b0`: x, y, z): `*yaw = atan2(y, x)` and `*pitch = atan2(z,
/// length(x, y))`, each with the quadrant corrections (the zero cases give 0 or the constants of
/// the pool), `*roll = 0`. The stores go in the old order (the position, yaw, pitch, roll).
pub fn script_engine_get_rider_pose(
    c: &mut Cpu,
    _this: u32,
    obj: u32,
    pos: u32,
    roll: u32,
    pitch: u32,
    yaw: u32,
) -> R<()> {
    let sub = obj.wrapping_add(POSE_SUB);
    // The method sees its argument registers as the compiled call leaves them.
    c.g[T0][0] = sx(pitch);
    c.g[T1][0] = sx(yaw);
    let got = gvcall(c, sub, 0, POSE_SLOT_POSITION, &[sub, pos, roll])?;
    // `lq`/`sq` ignore the low four address bits.
    let from = got & !0xf;
    let to = pos & !0xf;
    // The position may sit in a typed rider part: read it through a window.
    let quad: [u32; 4] = c.peek_at(&[from], |c| {
        std::array::from_fn(|i| rd32(c, from.wrapping_add(4 * i as u32)))
    });
    for (i, w) in quad.iter().enumerate() {
        wr32(c, to.wrapping_add(4 * i as u32), *w);
    }
    let row = obj.wrapping_add(POSE_ROW) & !0xf;
    let (dx, dy, dz) = c.peek_at(&[row], |c| {
        (
            rdf(c, row),
            rdf(c, row.wrapping_add(4)),
            rdf(c, row.wrapping_add(8)),
        )
    });
    let zero = FpuF32::ZERO;

    // Yaw.
    let yaw_value = if dx.eq_s(zero) {
        if dy.eq_s(zero) {
            dy
        } else if zero.le(dy) {
            gp_const(c, GP_POSE_YAW_POS)
        } else {
            gp_const(c, GP_POSE_YAW_NEG)
        }
    } else {
        quadrant_atan(c, dy, dx, GP_POSE_YAW_ADD, GP_POSE_YAW_SUB)?
    };
    wr32(c, yaw, yaw_value.0);

    // Pitch: the horizontal length of the heading is the denominator.
    let horizontal = (dx * dx + dy * dy).sqrt();
    let pitch_value = if horizontal.eq_s(zero) {
        if dz.eq_s(zero) {
            dz
        } else if zero.le(dz) {
            gp_const(c, GP_POSE_PITCH_POS)
        } else {
            gp_const(c, GP_POSE_PITCH_NEG)
        }
    } else {
        quadrant_atan(c, dz, horizontal, GP_POSE_PITCH_ADD, GP_POSE_PITCH_SUB)?
    };
    wr32(c, pitch, pitch_value.0);
    wr32(c, roll, 0);
    Ok(())
}

// --- The key-block and track-block getters. --------------------------------------------------

/// `void* Script*_GetKeyBlock(self)` (0x27c0a0, 0x27c2b0, 0x27c4c0, 0x27c6a8, 0x27c890,
/// 0x27c960): `InSeq_ChannelGetBlockPayload(self)`. `a1`..`a3` go on as the entry left them.
pub fn script_get_key_block(c: &mut Cpu, this: u32, a1: u32, _a2: u32, _a3: u32) -> R<u32> {
    crate::ssxscriptengine::call_inseq_channel_get_block_payload(c, this, a1)
}

/// `void* Script*_GetTrackBlock(self, entity, variation)` (0x27c0c0, 0x27c2d0, 0x27c4e0,
/// 0x27c6c8, 0x27c8b0, 0x27c980): `InSeq_FindChannelData(self, entity)` gives the channel, then
/// `InSeq_GetBlockPayload(channel, variation)`. The registers the old body left set go on: `a2`
/// (the variation) and `a3` of the entry.
pub fn script_get_track_block(
    c: &mut Cpu,
    this: u32,
    entity: u32,
    variation: u32,
    _a3: u32,
) -> R<u32> {
    let channel = ssx3_game_replay::replaycache_8::call_find_channel_data(c, this, entity)?;
    ssx3_game_replay::replaycache_7::call_get_block_payload(c, channel, variation)
}

/// `void* ScriptCam_GetSubjectParams(self)` / `ScriptCam_GetAlgorithmicParams(self)` (0x27c4b8,
/// 0x27c6a0, `GetSSXCamera{Subject,Algorithmic}Header`): the script entity's `mpHeader`.
pub fn script_cam_get_params(c: &mut Cpu, this: u32) -> u32 {
    read_script_player_entity(c, this, |e| e.header)
}

/// `void ScriptObjCam_SetWeight(self, weight)` (0x27d788): the float argument goes to the
/// camera's `mWeight` as it is.
pub fn script_obj_cam_set_weight(c: &mut Cpu, this: u32, weight: FpuF32) {
    with_script_obj_camera(c, this, |o| o.weight = f32::from_bits(weight.0));
}

/// The body of `RiderScriptObj_GetSoundBankEntry(self, id, out_index, out_bank)` (0x280548) and
/// `ScriptAudioObj_GetSoundBankEntry` (0x281000), given the object's sound-bank entry pointer
/// `entry` (a `tScriptSoundBankInfo` record): `*out_bank` gets the entry's second word,
/// `*out_index` gets `id`, in that order.
pub fn script_get_sound_bank_entry(
    c: &mut Cpu,
    entry: u32,
    id: u32,
    out_index: u32,
    out_bank: u32,
) {
    let bank = rd32(c, entry.wrapping_add(4));
    wr32(c, out_bank, bank);
    wr32(c, out_index, id);
}

// --- ScriptAudioObj_Apply. -------------------------------------------------------------------

/// Run raw code over the event object's guest bytes (lent): an index outside its arrays keeps the
/// old body's address arithmetic.
fn raw_event<T>(c: &mut Cpu, this: u32, f: impl FnOnce(&mut Cpu) -> T) -> T {
    c.lend_span(this, ScriptObjEvent::SIZE, f)
}

/// Add the abort pair `(hash, owner)` to the list unless it is there. A count outside 0..20
/// (never in the game) runs the old body's word arithmetic on the guest bytes.
fn record_abort_pair(c: &mut Cpu, this: u32, hash: u32, owner: u32) {
    let done = with_obj_event(c, this, |e| {
        let n = e.num_abort_world_scripts;
        let count = usize::try_from(n)
            .ok()
            .filter(|&k| k < e.abort_world_scripts.len())?;
        let listed = e.abort_world_scripts[..count]
            .iter()
            .any(|p| p.hash_id == hash && p.world_section_id as u32 == owner);
        if !listed {
            let pair = &mut e.abort_world_scripts[count];
            pair.hash_id = hash;
            pair.world_section_id = owner as i32;
            e.num_abort_world_scripts = n + 1;
        }
        Some(())
    });
    if done.is_none() {
        raw_event(c, this, |c| record_abort_pair_raw(c, this, hash, owner));
    }
}

/// [`record_abort_pair`] for a count outside the array: the old body's words (the 32-bit shifts
/// and the repeated reads of the count, so a list that overlaps what it stores behaves the same).
fn record_abort_pair_raw(c: &mut Cpu, this: u32, hash: u32, owner: u32) {
    let count = rd32(c, this.wrapping_add(A_PAIR_COUNT)) as i32;
    let mut j = 0i32;
    while j < count {
        let at = (j as u32) << 3;
        let a = rd32(c, this.wrapping_add(A_PAIRS_A).wrapping_add(at));
        if a == hash {
            let b = rd32(c, this.wrapping_add(A_PAIRS_B).wrapping_add(at));
            if b == owner {
                return;
            }
        }
        j += 1;
    }
    let at = this
        .wrapping_add(A_PAIRS_A)
        .wrapping_add((count as u32) << 3);
    wr32(c, at, hash);
    let n = rd32(c, this.wrapping_add(A_PAIR_COUNT));
    wr32(c, this.wrapping_add(A_PAIRS_B).wrapping_add(n << 3), owner);
    let n = rd32(c, this.wrapping_add(A_PAIR_COUNT));
    wr32(c, this.wrapping_add(A_PAIR_COUNT), n.wrapping_add(1));
}

/// The address of trigger `slot`'s word `field` (raw, for a slot outside the array).
fn trigger_at(this: u32, slot: u32, field: u32) -> u32 {
    this.wrapping_add(A_TRIGGERS)
        .wrapping_add(slot.wrapping_mul(A_TRIGGER_SIZE))
        .wrapping_add(field)
}

/// Trigger `slot`'s word `field` (`T_HANDLE`, `T_END_FLAG` or `T_TARGET`).
fn trigger_word(c: &mut Cpu, this: u32, slot: u32, field: u32) -> u32 {
    if slot < A_TRIGGER_COUNT {
        read_obj_event(c, this, |e| {
            let s = &e.sounds[slot as usize];
            (match field {
                T_HANDLE => s.sound_handle,
                T_END_FLAG => s.end_sound,
                _ => s.sound_id,
            }) as u32
        })
    } else {
        let at = trigger_at(this, slot, field);
        c.peek_span(this, ScriptObjEvent::SIZE, |c| rd32(c, at))
    }
}

/// Set trigger `slot`'s end flag.
fn set_trigger_end(c: &mut Cpu, this: u32, slot: u32, flag: u32) {
    if slot < A_TRIGGER_COUNT {
        with_obj_event(c, this, |e| e.sounds[slot as usize].end_sound = flag as i32);
    } else {
        let at = trigger_at(this, slot, T_END_FLAG);
        raw_event(c, this, |c| wr32(c, at, flag));
    }
}

/// Give trigger `slot` a started sound: its handle, the sound and a clear end flag.
fn start_trigger(c: &mut Cpu, this: u32, slot: u32, handle: u32, sound: u32) {
    if slot < A_TRIGGER_COUNT {
        with_obj_event(c, this, |e| {
            let s = &mut e.sounds[slot as usize];
            s.sound_handle = handle as i32;
            s.sound_id = sound as i32;
            s.end_sound = 0;
        });
    } else {
        raw_event(c, this, |c| {
            wr32(c, trigger_at(this, slot, T_HANDLE), handle);
            wr32(c, trigger_at(this, slot, T_TARGET), sound);
            wr32(c, trigger_at(this, slot, T_END_FLAG), 0);
        });
    }
}

/// The audio system around the bank manager at `man` (the push system's base).
fn bm<T>(c: &mut Cpu, man: u32, f: impl FnOnce(&SsxAudio) -> T) -> T {
    read_audio_base(c, man, BANK_MANAGER, f)
}

/// Change the audio system around the bank manager at `man`.
fn bm_mut<T>(c: &mut Cpu, man: u32, f: impl FnOnce(&mut SsxAudio) -> T) -> T {
    with_audio_base(c, man, BANK_MANAGER, f)
}

/// The push system's current index (`opts_inst`).
fn push_cursor(c: &mut Cpu, system: u32) -> u32 {
    bm(c, system, |a| a.opts_inst as u32)
}

/// A word of a push system's per-index array: `*(table + (cur << shift) + add) = value`, with the
/// table pointer `field` reads and the current index read from the system as the old body re-read
/// them for each store.
fn store_indexed(
    c: &mut Cpu,
    system: u32,
    field: fn(&SsxAudio) -> u32,
    shift: u32,
    add: u32,
    value: u32,
) {
    let cur = push_cursor(c, system);
    let base = bm(c, system, field);
    wr32(c, base.wrapping_add(cur << shift).wrapping_add(add), value);
}

/// A sound list entry (`tSound`, an `ObjectEntry` of the InSeq heap): the script sound id
/// (`objectID`), the frame it starts at, the trigger slot (`trackIndex`), the custom tag (loaded
/// data, its first byte is the volume) and the next entry.
#[derive(Clone, Copy)]
struct SoundEntry {
    id: u32,
    when: i32,
    slot: u32,
    volume: u32,
    next: u32,
}

/// One read of the sound list entry at `at`.
fn sound_entry(c: &mut Cpu, at: u32) -> SoundEntry {
    read_object_entry(c, at, |e| SoundEntry {
        id: e.object_id as u32,
        when: e.script_start_frame,
        slot: e.track_index as u32,
        volume: e.custom,
        next: e.next,
    })
}

/// Whether a sound list entry's start frame lies before `when` (`(float)entry.when < when`).
fn starts_before(frame: i32, when: FpuF32) -> bool {
    FpuF32::from_i32(frame).lt(when)
}

/// The volume push system: `cMusicSys::_vb$10cStreamSys` (`snd + 0x118`), then that stream
/// system's `_vb$12cBankManager`.
fn volume_push(c: &mut Cpu, snd: u32) -> u32 {
    let sys = vbase(c, snd.wrapping_add(SND_VOLUME_PUSH));
    vbase(c, sys)
}

/// Push the sound of the list entry `s` (its game sound index `index` and bank `bank` came from
/// the sound-bank getter) as a new entry of the audio system's push system and give the trigger
/// `s.slot` its handle: the default entry copied to the next index, the per-index arrays reset,
/// the bank and patch recorded, the volume (clamped to 0..127) and the volume setting of the
/// volume push system, then `cBankSys::SFX_End`.
fn push_sound(c: &mut Cpu, this: u32, snd: u32, s: SoundEntry, bank: u32, index: u32) -> R<()> {
    let p0 = vbase(c, snd.wrapping_add(SND_PUSH));
    let sub = p0.wrapping_add(PS_SUB);
    let next = push_cursor(c, p0).wrapping_add(1);
    bm_mut(c, p0, |a| a.opts_inst = next as i32);

    // The default entry (24 bytes, unaligned doublewords: all read, then all written) to
    // `entries[cur]`.
    let cur = push_cursor(c, p0);
    let entries = bm(c, p0, |a| a.opts_current);
    let dst = entries.wrapping_add(cur.wrapping_mul(ENTRY_SIZE));
    let mut default = [0u8; PS_DEFAULT_SIZE as usize];
    for (i, b) in default.iter_mut().enumerate() {
        *b = c.lbu(p0.wrapping_add(PS_DEFAULT).wrapping_add(i as u32)) as u8;
    }
    for (i, b) in default.iter().enumerate() {
        c.sb(dst.wrapping_add(i as u32), *b as u64);
    }

    // The per-index arrays.
    let cur = push_cursor(c, p0);
    if (cur as usize) < 4 {
        bm_mut(c, p0, |a| a.opts_position[cur as usize] = 0);
    } else {
        wr32(
            c,
            p0.wrapping_add(cur << 2).wrapping_add(SUB_INLINE_WORDS),
            0,
        );
    }
    store_indexed(c, p0, |a| a.opts_pos_static, 2, 0, 0);
    // `base_vol[cur]` takes the first (signed) byte of `entries[cur]`.
    let cur = push_cursor(c, p0);
    let entries = bm(c, p0, |a| a.opts_current);
    let b0 = c.lb(entries.wrapping_add(cur.wrapping_mul(ENTRY_SIZE))) as u32;
    let base_vol = bm(c, p0, |a| a.opts_base_vol);
    wr32(c, base_vol.wrapping_add(cur << 2), b0);
    store_indexed(c, p0, |a| a.opts_vol_control, 2, 0, 0);
    // The 8-byte callback slot at `sub + cur * 8 + 0x40` is cleared by `memset` (a guest
    // routine: the slot is lent).
    let cur = push_cursor(c, p0);
    let record = sub.wrapping_add(cur << 3).wrapping_add(SUB_INLINE_RECORDS);
    c.lend_at(&[record], |c| {
        ssx3_game_libc::mem::call_memset(c, record, 0, 8)
    })?;
    store_indexed(c, p0, |a| a.opts_ptr, 2, 0, 0);
    store_indexed(c, p0, |a| a.opts_viewport, 2, 0, 0);
    store_indexed(c, p0, |a| a.opts_vanish, 2, 0, 0);
    store_indexed(c, p0, |a| a.opts_radius, 2, 0, 0);
    store_indexed(c, p0, |a| a.opts_delay, REC_SIZE_SHIFT, 4, 0);
    store_indexed(c, p0, |a| a.opts_delay, REC_SIZE_SHIFT, 0, 100);
    store_indexed(c, p0, |a| a.opts_delay, REC_SIZE_SHIFT, 8, 90);
    store_indexed(c, p0, |a| a.opts_delay, REC_SIZE_SHIFT, 0xc, 50);
    store_indexed(c, p0, |a| a.opts_external_vol, 2, 0, 0);
    store_indexed(c, p0, |a| a.opts_two_player_pan, 2, 0, 0);
    store_indexed(c, p0, |a| a.opts_two_player_side, 2, 0, 0);
    store_indexed(c, p0, |a| a.opts_map_to_max_vol, 2, 0, 0x7f);
    store_indexed(c, p0, |a| a.opts_close_on_end, 2, 0, 1);

    // The bank and the patch of the current index.
    let p0_now = vbase(c, snd.wrapping_add(SND_PUSH));
    let banks = read_audio(c, snd, |a| a.bank_sys_bank);
    let cur = push_cursor(c, p0_now);
    wr32(c, banks.wrapping_add(cur << 2), bank);
    let p0_now = vbase(c, snd.wrapping_add(SND_PUSH));
    let patches = read_audio(c, snd, |a| a.bank_sys_patch);
    let cur = push_cursor(c, p0_now);
    wr32(c, patches.wrapping_add(cur << 2), index);

    // The volume push system: the sound's volume (a signed byte) and its clamp into the entry.
    let p1 = volume_push(c, snd);
    let volume = c.lb(s.volume) as u32;
    let cur1 = push_cursor(c, p1);
    let base_vol = bm(c, p1, |a| a.opts_base_vol);
    wr32(c, base_vol.wrapping_add(cur1 << 2), volume);
    let cur1 = push_cursor(c, p1);
    let cur_s = push_cursor(c, p1);
    let base_vol = bm(c, p1, |a| a.opts_base_vol);
    let entries1 = bm(c, p1, |a| a.opts_current);
    let stored = rd32(c, base_vol.wrapping_add(cur_s << 2)) as i32;
    let clamped = if stored >= 127 {
        0x7f
    } else if stored < 0 {
        0
    } else {
        stored as u8
    };
    c.sb(
        cur1.wrapping_mul(ENTRY_SIZE).wrapping_add(entries1),
        clamped as u64,
    );

    // The volume setting.
    let setting = ssx3_game_sound::audio_update::call_get_channel_gain_ptr(c, snd, 4, 0)?;
    let p1 = volume_push(c, snd);
    let cur = push_cursor(c, p1);
    let arr = bm(c, p1, |a| a.opts_vol_control);
    wr32(c, arr.wrapping_add(cur << 2), setting);
    let p1 = volume_push(c, snd);
    let cur = push_cursor(c, p1);
    let arr = bm(c, p1, |a| a.opts_viewport);
    wr32(c, arr.wrapping_add(cur << 2), 0);

    // Start it: the handle, the sound and the end flag into the trigger.
    let handle = ssx3_game_sound::soundsys_15::call_audio_play_pushed_sound(c, snd)?;
    start_trigger(c, this, s.slot, handle, s.id);
    Ok(())
}

/// `void ScriptAudioObj_Apply(self, obj, entity_type, when, flags)` (0x2808e8,
/// `cScriptObjEvent::OnInSeqKeyEvent`): one in-sequence key event of the script audio object.
/// `ScriptAudio_ReadFields(obj)` gives the game-event frame:
///
/// - the owner is the transport section when the script header's first byte is set, else the
///   section of the new race's location;
/// - each world script event runs `cWScriptMan::runFunc(owner, id)`; its abort hash (unless
///   "NoScript") is added once per (hash, owner) to the pair list;
/// - flag 8 clears and flag 4 sets the render state's indoor flag;
/// - each music event (id 0xff skipped) goes to the audio system; each speech event goes to the
///   speech system and sets `+0xf0`, except id 17 (skipped) and id 16, which sets `+0xf4`;
/// - flag 2: every trigger holding a sound gets its end flag set to 1, then the triggers of the
///   frame's sounds clear it;
/// - flag 1: walks the sound list until a sound starting before `when`; a trigger that is free,
///   or holds another sound (stopped first), starts the sound.
///
/// `entity_type` is not used. `when` is the `f12` argument.
pub fn script_audio_obj_apply(
    c: &mut Cpu,
    this: u32,
    obj: u32,
    _entity_type: u32,
    when: FpuF32,
    flags: u32,
) -> R<()> {
    lend(c, INFO_SIZE, |c, info| -> R<()> {
        crate::ssxscriptengine_4::call_audio_read_fields(c, obj, info)?;
        let _be = gcall(c, GET_BE, NO_ARGS)?;
        let _iface = ssx3_game_be::library::call_be_library_get_interface(c, 0)?;
        let source = read_script_player_entity(c, obj, |e| e.owner);
        let header = crate::ssxscriptengine_7::call_data_get_info(c, source)?;
        let transport = c.lb(header) != 0;
        let world = rd32(c, GP_BASE.wrapping_sub(GP_WORLD));
        let owner = if transport {
            let _engine = script_engine(c);
            crate::ssxscriptengine::call_get_world_section2b(c, 0, 0)?
        } else {
            let manager = rd32(c, world.wrapping_add(WORLD_SECTION_MAN));
            let _name = c.read_object::<GameModule, _>(manager, |g| g.section_man);
            let location = ssx3_game_fe::profile_support::call_get_track_info_adapter(c)?;
            let location_id = rd32(c, location);
            ssx3_game_main::game::call_section_man_get_event_world_section(c, location_id)?
        };

        // The world script events and their abort pairs.
        let world_events = rd32(c, info.wrapping_add(INFO_WORLD_COUNT)) as i32;
        if world_events > 0 {
            let no_script = rd32(c, GP_BASE.wrapping_add(GP_NO_SCRIPT));
            let mut i = 0i32;
            loop {
                let events = rd32(c, info.wrapping_add(INFO_WORLD_EVENTS));
                let event = events.wrapping_add((i as u32) << 3);
                let man = the_wscript_man(c);
                let event_id = read_event_entry(c, event, |e| e.event_id as u32);
                ssx3_game_wscript::wscriptman::call_wscript_man_call_table_function(
                    c, man, owner, event_id,
                )?;
                // The script call may change the frame's records: read the tag after it.
                let custom = read_event_entry(c, event, |e| e.custom);
                let hash = rd32(c, custom);
                if hash != no_script {
                    record_abort_pair(c, this, hash, owner);
                }
                i += 1;
                if i >= rd32(c, info.wrapping_add(INFO_WORLD_COUNT)) as i32 {
                    break;
                }
            }
        }

        // The indoor flag.
        if flags & 8 != 0 {
            wr32(c, GP_BASE.wrapping_add(GP_INDOOR), 0);
        }
        if flags & 4 != 0 {
            wr32(c, GP_BASE.wrapping_add(GP_INDOOR), 1);
        }

        // Music events.
        let snd = gcall(c, AUDIO_INSTANCE, NO_ARGS)?;
        if rd32(c, info.wrapping_add(INFO_MUSIC_COUNT)) as i32 > 0 {
            let mut i = 0i32;
            loop {
                let events = rd32(c, info.wrapping_add(INFO_MUSIC_EVENTS));
                let id = read_event_entry(c, events.wrapping_add((i as u32) << 3), |e| {
                    e.event_id as u32
                });
                if id != 0xff {
                    ssx3_game_sound::bankmanager_6::call_ssx_audio_system_handle_music_event(
                        c, snd, id, 0,
                    )?;
                }
                i += 1;
                if i >= rd32(c, info.wrapping_add(INFO_MUSIC_COUNT)) as i32 {
                    break;
                }
            }
        }

        // Speech events.
        if rd32(c, info.wrapping_add(INFO_SPEECH_COUNT)) as i32 > 0 {
            let mut i = 0i32;
            loop {
                let events = rd32(c, info.wrapping_add(INFO_SPEECH_EVENTS));
                let id = read_event_entry(c, events.wrapping_add((i as u32) << 3), |e| {
                    e.event_id as u32
                });
                if id != 17 {
                    if id == 16 {
                        with_obj_event(c, this, |e| e.check_for_stop_on_speech_end = 1);
                    } else {
                        ssx3_game_sound::soundsys_33::call_ssx_audio_system_trigger_speech_event(
                            c, snd, id,
                        )?;
                        with_obj_event(c, this, |e| e.has_triggered_speech_events = 1);
                    }
                }
                i += 1;
                if i >= rd32(c, info.wrapping_add(INFO_SPEECH_COUNT)) as i32 {
                    break;
                }
            }
        }

        // Flag 2: end flags.
        if flags & 2 != 0 {
            with_obj_event(c, this, |e| {
                for s in e.sounds.iter_mut().filter(|s| s.sound_handle >= 0) {
                    s.end_sound = 1;
                }
            });
            let mut entry = rd32(c, info.wrapping_add(INFO_SOUND_LIST));
            while entry != 0 {
                let s = sound_entry(c, entry);
                set_trigger_end(c, this, s.slot, 0);
                entry = s.next;
            }
        }

        // Flag 1: start the sounds, until the end of the list or one starting before `when`.
        if flags & 1 != 0 {
            let mut entry = rd32(c, info.wrapping_add(INFO_SOUND_LIST));
            while entry != 0 {
                let s = sound_entry(c, entry);
                if starts_before(s.when, when) {
                    break;
                }
                let handle = trigger_word(c, this, s.slot, T_HANDLE);
                let play = if (handle as i32) < 0 {
                    true
                } else if trigger_word(c, this, s.slot, T_TARGET) == s.id {
                    false
                } else {
                    // Another sound holds the trigger: stop it first.
                    let monitor = volume_push(c, snd).wrapping_add(PS_SUB);
                    ssx3_game_sound::bank_lookup::call_bank_monitor_stop_handle(
                        c, monitor, handle, 1, 0,
                    )?;
                    true
                };
                if play {
                    call_audio_sound_bank_entry(
                        c,
                        this,
                        s.id,
                        info.wrapping_add(INFO_SOUND_INDEX),
                        info.wrapping_add(INFO_SOUND_BANK),
                    )?;
                    let bank = rd32(c, info.wrapping_add(INFO_SOUND_BANK));
                    let index = rd32(c, info.wrapping_add(INFO_SOUND_INDEX));
                    push_sound(c, this, snd, s, bank, index)?;
                }
                entry = s.next;
            }
        }
        Ok(())
    })
}

// --- Adapters. ---------------------------------------------------------------------------------

fn a_skip_finish_script(c: &mut Cpu) {
    adapt(c, e_skip_finish_script)
}

fn e_skip_finish_script(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(script_engine_skip_finish_script(
        c,
        a.w(0),
        a.w(3),
    )?))
}

fn a_get_rider_pose(c: &mut Cpu) {
    adapt(c, e_get_rider_pose)
}

fn e_get_rider_pose(c: &mut Cpu, a: &Args) -> Done {
    script_engine_get_rider_pose(c, a.w(0), a.w(1), a.w(2), a.w(3), a.w(4), a.w(5))?;
    Ok(Out::VOID)
}

fn a_get_key_block(c: &mut Cpu) {
    adapt(c, e_get_key_block)
}

fn e_get_key_block(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(script_get_key_block(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
        a.w(3),
    )?))
}

fn a_get_track_block(c: &mut Cpu) {
    adapt(c, e_get_track_block)
}

fn e_get_track_block(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(script_get_track_block(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
        a.w(3),
    )?))
}

fn a_cam_get_params(c: &mut Cpu) {
    adapt(c, e_cam_get_params)
}

fn e_cam_get_params(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(script_cam_get_params(c, a.w(0))))
}

fn a_obj_cam_set_weight(c: &mut Cpu) {
    adapt(c, e_obj_cam_set_weight)
}

fn e_obj_cam_set_weight(c: &mut Cpu, a: &Args) -> Done {
    let weight = a.f(0);
    script_obj_cam_set_weight(c, a.w(0), weight);
    Ok(Out::VOID)
}

fn a_rider_sound_bank_entry(c: &mut Cpu) {
    adapt(c, e_rider_sound_bank_entry)
}

fn e_rider_sound_bank_entry(c: &mut Cpu, a: &Args) -> Done {
    let entry = rd32(c, a.w(0).wrapping_add(RIDER_BANK_ENTRY));
    script_get_sound_bank_entry(c, entry, a.w(1), a.w(2), a.w(3));
    Ok(Out::VOID)
}

fn a_audio_sound_bank_entry(c: &mut Cpu) {
    adapt(c, e_audio_sound_bank_entry)
}

fn e_audio_sound_bank_entry(c: &mut Cpu, a: &Args) -> Done {
    let entry = read_obj_event(c, a.w(0), |e| e.sound_bank_info);
    script_get_sound_bank_entry(c, entry, a.w(1), a.w(2), a.w(3));
    Ok(Out::VOID)
}

fn a_audio_apply(c: &mut Cpu) {
    adapt(c, e_audio_apply)
}

fn e_audio_apply(c: &mut Cpu, a: &Args) -> Done {
    let when = a.f(0);
    script_audio_obj_apply(c, a.w(0), a.w(1), a.w(2), when, a.w(3))?;
    Ok(Out::VOID)
}

/// The replacements of this unit: (address, adapter, name).
/// ScriptCam_GetAlgorithmicParams called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_cam_get_params_27c6a0(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0027c6a0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_cam_get_params)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let v = script_cam_get_params(c, x0);
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptRider_GetKeyBlock called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_get_key_block_27c960(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0027c960;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_get_key_block)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [x0 as u64, x1 as u64, x2 as u64, x3 as u64, 0, 0, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = script_get_key_block(c, x0, x1, x2, x3);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptObjCam_SetWeight called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_obj_cam_set_weight(
    c: &mut Cpu,
    x0: u32,
    f0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0027d788;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_obj_cam_set_weight)
    {
        c.f[12] = f0;
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter_f(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0], [f0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.f[12] = f0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let weight = ssx3_game_base::ps2f::FpuF32(f0);
        script_obj_cam_set_weight(c, x0, weight);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptAudioObj_GetSoundBankEntry called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_audio_sound_bank_entry(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00281000;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_audio_sound_bank_entry)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [x0 as u64, x1 as u64, x2 as u64, x3 as u64, 0, 0, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let entry = read_obj_event(c, x0, |e| e.sound_bank_info);
        script_get_sound_bank_entry(c, entry, x1, x2, x3);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0027_a9f0,
        a_skip_finish_script,
        "ScriptEngine_SkipFinishScript",
    ),
    (0x0027_b948, a_get_rider_pose, "ScriptEngine_GetRiderPose"),
    (0x0027_c0a0, a_get_key_block, "ScriptCam_ManualGetKeyBlock"),
    (
        0x0027_c0c0,
        a_get_track_block,
        "ScriptCam_ManualGetTrackBlock",
    ),
    (0x0027_c2b0, a_get_key_block, "ScriptCam_TargetGetKeyBlock"),
    (
        0x0027_c2d0,
        a_get_track_block,
        "ScriptCam_TargetGetTrackBlock",
    ),
    (0x0027_c4b8, a_cam_get_params, "ScriptCam_GetSubjectParams"),
    (0x0027_c4c0, a_get_key_block, "ScriptCam_SubjectGetKeyBlock"),
    (
        0x0027_c4e0,
        a_get_track_block,
        "ScriptCam_SubjectGetTrackBlock",
    ),
    (
        0x0027_c6a0,
        a_cam_get_params,
        "ScriptCam_GetAlgorithmicParams",
    ),
    (
        0x0027_c6a8,
        a_get_key_block,
        "ScriptCam_AlgorithmicGetKeyBlock",
    ),
    (
        0x0027_c6c8,
        a_get_track_block,
        "ScriptCam_AlgorithmicGetTrackBlock",
    ),
    (0x0027_c890, a_get_key_block, "ScriptView_GetKeyBlock"),
    (0x0027_c8b0, a_get_track_block, "ScriptView_GetTrackBlock"),
    (0x0027_c960, a_get_key_block, "ScriptRider_GetKeyBlock"),
    (0x0027_c980, a_get_track_block, "ScriptRider_GetTrackBlock"),
    (0x0027_d788, a_obj_cam_set_weight, "ScriptObjCam_SetWeight"),
    (
        0x0028_0548,
        a_rider_sound_bank_entry,
        "RiderScriptObj_GetSoundBankEntry",
    ),
    (0x0028_08e8, a_audio_apply, "ScriptAudioObj_Apply"),
    (
        0x0028_1000,
        a_audio_sound_bank_entry,
        "ScriptAudioObj_GetSoundBankEntry",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, Map, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng, adopt_stale};
    use ssx3_game_base::inseq_state::{EventEntry, ObjectEntry, ScriptPlayerEntity};
    use ssx3_game_base::script_engine::{GP_SCRIPT_ENGINE as GP_ENGINE, ScriptObjCamera};
    use ssx3_game_base::vbase::VbPtr;
    use ssx3_game_base::wscript_state::GP_WSCRIPT_MAN;

    const SECTION_MAN_NAME: u32 = 0x78;
    /// `cScriptObjEvent::mpSoundBankInfo`.
    const AUDIO_BANK_ENTRY: u32 = 0xf8;
    /// `cScriptPlayerEntity::mpOwner`.
    const OBJ_OWNER: u32 = 0x8;

    const SEEDS: u32 = 300;
    /// Where the wrappers store `v0`.
    const RES: u32 = DATA + 0xdf00;
    /// This file's gate word of the fake callees (the real bodies run when it is off), their
    /// call counter and the scripted answers.
    const GATE: u32 = DATA + 0x5900;
    const COUNTER: u32 = GATE + 4;
    const ANS_VCALL: u32 = GATE + 8;
    const ANS_TYPE: u32 = GATE + 0xc;
    const ANS_HDR: u32 = GATE + 0x10;
    const ANS_OWNER: u32 = GATE + 0x14;
    const ANS_SND: u32 = GATE + 0x18;
    const MAGIC: u32 = 0x5e09_0009;

    /// The fixture area: `DATA + 0xe000 .. 0xee00`.
    const B: u32 = DATA + 0xe000;
    // The rider pose: the rider object (its sub-object at `+0x6c0`), the sub-object's vtable, the
    // vector its method answers, the position and the three angle outputs.
    const POSE_OBJ: u32 = B;
    const POSE_VT: u32 = B + 0x700;
    const POSE_VEC: u32 = B + 0x780;
    const POSE_POS: u32 = B + 0x7a0;
    const POSE_ROLL: u32 = B + 0x7c0;
    const POSE_PITCH: u32 = B + 0x7d0;
    const POSE_YAW: u32 = B + 0x7e0;
    // The script audio object and its world.
    const SELF: u32 = B;
    const INFO_SRC: u32 = B + 0x100;
    const WARR: u32 = B + 0x140;
    const CUST: u32 = B + 0x160;
    const MARR: u32 = B + 0x180;
    const SARR: u32 = B + 0x1a0;
    const ENT: u32 = B + 0x1c0;
    const VOLB: u32 = B + 0x260;
    const SND: u32 = B + 0x280;
    const P0: u32 = B + 0x3a0;
    const P1: u32 = B + 0x620;
    const P1PTR: u32 = B + 0x8a0;
    const ARR0: u32 = B + 0x8c0;
    const P70: u32 = B + 0x980;
    const ENTS0: u32 = B + 0x9c0;
    const P38B1: u32 = B + 0xa40;
    const ENTS1: u32 = B + 0xa50;
    const P3CB1: u32 = B + 0xad0;
    const P64B1: u32 = B + 0xae0;
    const MBANK: u32 = B + 0xaf0;
    const MPATCH: u32 = B + 0xb00;
    const WORLD: u32 = B + 0xb10;
    const MGR: u32 = B + 0xba0;
    const HDRB: u32 = B + 0xc20;
    const AOBJ: u32 = B + 0xc40;
    // Small objects of the other tests.
    const WRAP_OBJ: u32 = B + 0xc60;
    const ENTRY: u32 = B + 0xd60;
    const OUT_A: u32 = B + 0xd80;
    const OUT_B: u32 = B + 0xd90;
    const NO_SCRIPT: u32 = 0x1234_abcd;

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

    fn noise(c: &mut Cpu, r: &mut Rng, at: u32, words: u32) {
        for w in 0..words {
            let v = r.next_u32();
            put32(c, at + 4 * w, v);
        }
    }

    /// The virtual call answers from `ANS_VCALL` (the miss hook cannot answer zero).
    fn map(c: &mut Cpu, r: &[u64; 7]) -> Map {
        if r[0] as u32 == fakes::FAKE {
            Map::AsWith(*r, c.bus.read32(ANS_VCALL) as u64)
        } else {
            Map::Keep
        }
    }

    /// Boundary run: a scrambled machine at `entry` (the generated twins need `pc`), then `fix`.
    fn run(typed: fn(&mut Cpu), entry: u32, seeds: u32, fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        fakes::boundary_mapped(
            typed,
            seeds,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x5e09_0000 ^ entry as u64, 0);
                c.pc = entry;
                fix(c, &mut r, seed);
            },
            map,
            &[],
        );
    }

    // --- Fake callees (gated by `GATE`). --------------------------------------------------------

    fn fake_answer(c: &mut Cpu, addr: u32) {
        let n = c.bus.read32(COUNTER);
        c.bus.write32(COUNTER, n + 1);
        let h = fakes::mix(((n as u64) << 32) ^ addr as u64);
        let v0 = match addr {
            READ_FIELDS => {
                let out = c.g[A1][0] as u32;
                for k in 0..10 {
                    let w = c.bus.read32(INFO_SRC + 4 * k);
                    c.bus.write32(out + 4 * k, w);
                }
                0
            }
            SCRIPT_DATA_INFO => c.bus.read32(ANS_HDR),
            ENGINE_WORLD_SECTION | SECTION_OWNER => c.bus.read32(ANS_OWNER),
            AUDIO_INSTANCE => c.bus.read32(ANS_SND),
            LIST_GET_ENTRY_TYPE => c.bus.read32(ANS_TYPE),
            SOUND_BANK_ENTRY => {
                // As the real getter: the bank word and the id, through the pointers.
                let id = c.g[A1][0] as u32;
                let index = c.g[A2][0] as u32;
                let bank = c.g[A3][0] as u32;
                c.bus.write32(bank, 0x20 + (h as u32 & 7));
                c.bus.write32(index, id);
                0
            }
            MATH_ATAN => {
                let x = FpuF32(c.f[12]);
                c.f[0] = (x * FpuF32::from_f32(0.75) + FpuF32::from_f32(0.125)).0;
                0
            }
            _ => 0x0080_0000 + (h as u32 & 0x3fff0),
        };
        c.g[V0][0] = sx(v0);
        c.pc = c.g[RA][0] as u32;
    }

    macro_rules! gate_fakes {
        ($(($fake:ident, $prev:ident, $addr:expr, $slot:path, $generated:path)),* $(,)?) => {
            $(
                fn $fake(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fall_back(c);
                    }
                    fake_answer(c, $addr);
                }
            )*
            /// Hook the fakes into the override slots (once per process) and gate them on for
            /// this machine.
            fn arm(c: &mut Cpu) {
                $( hook(ssx3_game_base::ports::named(stringify!($slot)), $fake); )*
                c.bus.write32(GATE, MAGIC);
                c.bus.write32(COUNTER, 0);
                c.bus.write32(ANS_VCALL, 0);
                c.bus.write32(ANS_TYPE, 0);
                c.bus.write32(ANS_HDR, HDRB);
                c.bus.write32(ANS_OWNER, 7);
                c.bus.write32(ANS_SND, SND);
            }
        };
    }

    gate_fakes! {
        (fk_list_type, PV_LIST_TYPE, LIST_GET_ENTRY_TYPE, ssx3_ee::s07::OVERRIDE_00279148, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_list_skip, PV_LIST_SKIP, LIST_SKIP, ssx3_ee::s07::OVERRIDE_00279070, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_find_channel, PV_FIND_CHANNEL, FIND_CHANNEL_DATA, ssx3_ee::s07::OVERRIDE_00274D90, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_block_payload, PV_BLOCK_PAYLOAD, GET_BLOCK_PAYLOAD, ssx3_ee::s07::OVERRIDE_00274318, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_channel_payload, PV_CHANNEL_PAYLOAD, CHANNEL_GET_BLOCK_PAYLOAD, ssx3_ee::s07::OVERRIDE_002742E0, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_atan, PV_ATAN, MATH_ATAN, ssx3_ee::s10::OVERRIDE_0031C228, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_read_fields, PV_READ_FIELDS, READ_FIELDS, ssx3_ee::s07::OVERRIDE_0027CC28, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_get_be, PV_GET_BE, GET_BE, ssx3_ee::s01::OVERRIDE_0014DC80, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_get_interface, PV_GET_INTERFACE, GET_INTERFACE, ssx3_ee::s01::OVERRIDE_0014DD58, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_data_info, PV_DATA_INFO, SCRIPT_DATA_INFO, ssx3_ee::s07::OVERRIDE_0027C070, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_world_section, PV_WORLD_SECTION, ENGINE_WORLD_SECTION, ssx3_ee::s07::OVERRIDE_0027A688, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_track_info, PV_TRACK_INFO, BE_TRACK_INFO, ssx3_ee::s01::OVERRIDE_00144BC0, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_section_owner, PV_SECTION_OWNER, SECTION_OWNER, ssx3_ee::s05::OVERRIDE_0022E098, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_wscript, PV_WSCRIPT, WSCRIPT_CALL, ssx3_ee::s10::OVERRIDE_00309E50, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_audio_instance, PV_AUDIO_INSTANCE, AUDIO_INSTANCE, ssx3_ee::s07::OVERRIDE_0028B180, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_music, PV_MUSIC, MUSIC_EVENT, ssx3_ee::s07::OVERRIDE_0028E8C0, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_speech, PV_SPEECH, SPEECH_EVENT, ssx3_ee::s08::OVERRIDE_002A19D8, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_bank_stop, PV_BANK_STOP, BANK_MONITOR_STOP, ssx3_ee::s08::OVERRIDE_002AD5F0, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_memset, PV_MEMSET, MEMSET, ssx3_ee::s15::OVERRIDE_00416210, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_bank_entry, PV_BANK_ENTRY, SOUND_BANK_ENTRY, ssx3_ee::s07::OVERRIDE_00281000, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_gain, PV_GAIN, CHANNEL_GAIN, ssx3_ee::s07::OVERRIDE_00287968, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_push, PV_PUSH, PLAY_PUSHED_SOUND, ssx3_ee::s07::OVERRIDE_002906B8, ssx3_game_base::difftest::fakes::deleted_body),
    }

    // --- Skip. ----------------------------------------------------------------------------------

    /// The entry type answers 12..20 (all nine skip kinds, kind 0 three times) and outside the
    /// table (below 12, above 20, huge): the list skip made with the kind and the result true
    /// for kinds above zero.
    #[test]
    fn skip_finish_script_boundary() {
        store_v0!(t, a_skip_finish_script);
        run(t, 0x0027_a9f0, SEEDS, &|c, r, _| {
            arm(c);
            // The old body's jump table (types 12..=20; `.rodata` is zero in the test machine).
            for (i, w) in [
                0x0027aa3c, 0x0027aa44, 0x0027aa4c, 0x0027aa50, 0x0027aa50, 0x0027aa50, 0x0027aa3c,
                0x0027aa44, 0x0027aa4c,
            ]
            .iter()
            .enumerate()
            {
                put32(c, 0x0048_1e20 + 4 * i as u32, *w);
            }
            let ty = pick(
                r,
                &[
                    12,
                    13,
                    14,
                    15,
                    16,
                    17,
                    18,
                    19,
                    20,
                    11,
                    21,
                    0,
                    0xffff_ffff,
                    0x8000_0000,
                ],
            );
            put32(c, ANS_TYPE, ty);
            let list = r.next_u32() & !3;
            let a3 = r.next_u32();
            args(c, &[list, 5, 6, a3]);
        });
    }

    // --- Rider pose. ----------------------------------------------------------------------------

    /// The rider object with a random heading row from zeros (both signs), denormal and
    /// saturated values and ordinary floats, so every branch of the yaw (x zero: y zero, positive
    /// or negative; x positive; x negative with y positive or not) and the pitch (length zero:
    /// z zero, positive or negative; length positive; the length-negative corrections cannot be
    /// reached: the root is never below zero) runs. The method of the sub-object answers a
    /// random vector; the pool constants at `gp - 0x47cc..` are distinct floats.
    #[test]
    fn get_rider_pose_boundary() {
        run(a_get_rider_pose, 0x0027_b948, SEEDS, &|c, r, _| {
            arm(c);
            let sub = POSE_OBJ + POSE_SUB;
            put32(c, sub, POSE_VT);
            let delta = pick(r, &[0, 8, 0x10, 0xfff8, 0xffe0, 0x7ffc]);
            c.bus.write16(POSE_VT + 0x28, delta as u16);
            put32(c, POSE_VT + 0x2c, fakes::FAKE);
            put32(c, ANS_VCALL, POSE_VEC);
            noise(c, r, POSE_VEC, 4);
            noise(c, r, POSE_POS, 4);
            let values = [
                0u32,
                0x8000_0000,
                0x3f80_0000,
                0xbf80_0000,
                0x4020_0000,
                0xc040_0000,
                0x0000_0001,
                0x7f7f_ffff,
                0xff7f_ffff,
            ];
            for k in 0..4 {
                let v = if k < 3 {
                    pick(r, &values)
                } else {
                    r.next_u32()
                };
                put32(c, POSE_OBJ + POSE_ROW + 4 * k, v);
            }
            for (k, off) in [
                GP_POSE_YAW_NEG,
                GP_POSE_YAW_POS,
                GP_POSE_YAW_ADD,
                GP_POSE_YAW_SUB,
                GP_POSE_PITCH_NEG,
                GP_POSE_PITCH_POS,
                GP_POSE_PITCH_ADD,
                GP_POSE_PITCH_SUB,
            ]
            .into_iter()
            .enumerate()
            {
                put32(c, GAME_GP - off, FpuF32::from_f32(0.5 + 0.25 * k as f32).0);
            }
            for a in [POSE_ROLL, POSE_PITCH, POSE_YAW] {
                put32(c, a, 0xdead_beef);
            }
            let this = r.next_u32() & !3;
            args(
                c,
                &[this, POSE_OBJ, POSE_POS, POSE_ROLL, POSE_PITCH, POSE_YAW],
            );
        });
    }

    // --- Getters. -------------------------------------------------------------------------------

    /// Run a getter pair with `fix`, storing `v0`.
    fn getter(
        entry: u32,
        old: fn(&mut Cpu),
        typed: fn(&mut Cpu),
        fix: &dyn Fn(&mut Cpu, &mut Rng, u32),
    ) {
        use std::cell::Cell;
        fn nop(_: &mut Cpu) {}
        thread_local! {
            static PAIR: Cell<(fn(&mut Cpu), fn(&mut Cpu))> = Cell::new((nop, nop));
        }
        fn typedv(c: &mut Cpu) {
            let f = PAIR.with(|p| p.get()).1;
            f(c);
            let v = c.g[V0][0] as u32;
            c.bus.write32(RES, v);
        }
        PAIR.with(|p| p.set((old, typed)));
        run(typedv, entry, 60, fix);
    }

    /// The six key-block getters: one call with the entry's four argument registers (random).
    #[test]
    fn get_key_block_boundary() {
        let all: [(u32, fn(&mut Cpu)); 6] = [
            (0x0027_c0a0, ssx3_game_base::difftest::fakes::deleted_body),
            (0x0027_c2b0, ssx3_game_base::difftest::fakes::deleted_body),
            (0x0027_c4c0, ssx3_game_base::difftest::fakes::deleted_body),
            (0x0027_c6a8, ssx3_game_base::difftest::fakes::deleted_body),
            (0x0027_c890, ssx3_game_base::difftest::fakes::deleted_body),
            (0x0027_c960, ssx3_game_base::difftest::fakes::deleted_body),
        ];
        for (entry, old) in all {
            getter(entry, old, a_get_key_block, &|c, r, _| {
                arm(c);
                let a = [r.next_u32(), r.next_u32(), r.next_u32(), r.next_u32()];
                args(c, &a);
            });
        }
    }

    /// The six track-block getters: the channel lookup and the payload call, with the variation
    /// in `a2` (random) passed on.
    #[test]
    fn get_track_block_boundary() {
        let all: [(u32, fn(&mut Cpu)); 6] = [
            (0x0027_c0c0, ssx3_game_base::difftest::fakes::deleted_body),
            (0x0027_c2d0, ssx3_game_base::difftest::fakes::deleted_body),
            (0x0027_c4e0, ssx3_game_base::difftest::fakes::deleted_body),
            (0x0027_c6c8, ssx3_game_base::difftest::fakes::deleted_body),
            (0x0027_c8b0, ssx3_game_base::difftest::fakes::deleted_body),
            (0x0027_c980, ssx3_game_base::difftest::fakes::deleted_body),
        ];
        for (entry, old) in all {
            getter(entry, old, a_get_track_block, &|c, r, _| {
                arm(c);
                let a = [r.next_u32(), r.next_u32(), r.next_u32(), r.next_u32()];
                args(c, &a);
            });
        }
    }

    /// The two parameter getters: the entity's header word at `+0x20` (random); the entity
    /// typed (stale block) on odd seeds.
    #[test]
    fn cam_get_params_boundary() {
        let all: [(u32, fn(&mut Cpu)); 2] = [
            (0x0027_c4b8, ssx3_game_base::difftest::fakes::deleted_body),
            (0x0027_c6a0, ssx3_game_base::difftest::fakes::deleted_body),
        ];
        for (entry, old) in all {
            getter(entry, old, a_cam_get_params, &|c, r, seed| {
                arm(c);
                noise(c, r, WRAP_OBJ, 16);
                args(c, &[WRAP_OBJ]);
                if seed % 2 == 1 {
                    adopt_stale::<ScriptPlayerEntity>(c, WRAP_OBJ);
                }
            });
        }
    }

    /// The weight (random float bits, edge values among them) stored at `+0x18`; the camera
    /// typed (stale block) on odd seeds.
    #[test]
    fn obj_cam_set_weight_boundary() {
        run(a_obj_cam_set_weight, 0x0027_d788, SEEDS, &|c, r, seed| {
            arm(c);
            noise(c, r, WRAP_OBJ, 16);
            c.f[12] = r.edge_f32();
            args(c, &[WRAP_OBJ]);
            if seed % 2 == 1 {
                adopt_stale::<ScriptObjCamera>(c, WRAP_OBJ);
            }
        });
    }

    /// Both sound-bank getters: the entry pointer at `+0x20` / `+0xf8`, its second word to
    /// `*a3`, `a1` to `*a2`; the event object typed (stale block) on odd seeds.
    #[test]
    fn sound_bank_entry_boundary() {
        run(a_rider_sound_bank_entry, 0x0028_0548, SEEDS, &|c, r, _| {
            arm(c);
            noise(c, r, WRAP_OBJ, 64);
            put32(c, WRAP_OBJ + RIDER_BANK_ENTRY, ENTRY);
            noise(c, r, ENTRY, 4);
            let id = r.next_u32();
            args(c, &[WRAP_OBJ, id, OUT_A, OUT_B]);
        });
        run(
            a_audio_sound_bank_entry,
            0x0028_1000,
            SEEDS,
            &|c, r, seed| {
                arm(c);
                noise(c, r, WRAP_OBJ, 64);
                put32(c, WRAP_OBJ + AUDIO_BANK_ENTRY, ENTRY);
                noise(c, r, ENTRY, 4);
                let id = r.next_u32();
                args(c, &[WRAP_OBJ, id, OUT_A, OUT_B]);
                if seed % 2 == 1 {
                    adopt_stale::<ScriptObjEvent>(c, WRAP_OBJ);
                }
            },
        );
    }

    // --- Apply. ---------------------------------------------------------------------------------

    /// The script audio object, its audio system and the event frame, from the seed.
    fn apply_fixture(c: &mut Cpu, r: &mut Rng) {
        arm(c);
        // gp words.
        put32(c, GAME_GP + GP_NO_SCRIPT, NO_SCRIPT);
        put32(c, GAME_GP + GP_WSCRIPT_MAN, 0x7000);
        put32(c, GAME_GP - GP_WORLD, WORLD);
        put32(c, GAME_GP - GP_ENGINE, 0x7100);
        put32(c, GAME_GP + GP_INDOOR, 0x55);
        put32(c, WORLD + WORLD_SECTION_MAN, MGR);
        put32(c, MGR + SECTION_MAN_NAME, 0x7200);
        let owner = pick(r, &[7, 8]);
        put32(c, ANS_OWNER, owner);
        let header = pick(r, &[0, 0, 1, 0x80]);
        c.bus.write8(HDRB, header as u8);
        put32(c, AOBJ + OBJ_OWNER, 0x7300);

        // The script audio object: random words, then the pair list and the triggers.
        noise(c, r, SELF, 0x40);
        let count = pick(r, &[0, 1, 2, 5, 19, 0xffff_ffff]);
        put32(c, SELF + A_PAIR_COUNT, count);
        let n = if (count as i32) < 0 { 0 } else { count };
        for j in 0..n.min(20) {
            let a = pick(r, &[1, 2, 3, 4]);
            let b = pick(r, &[7, 8, 9]);
            put32(c, SELF + A_PAIRS_A + 8 * j, a);
            put32(c, SELF + A_PAIRS_B + 8 * j, b);
        }
        for k in 0..A_TRIGGER_COUNT {
            let t = SELF + A_TRIGGERS + k * A_TRIGGER_SIZE;
            let handle = pick(r, &[0xffff_ffff, 0x8000_0000, 0, 5, 0x7f]);
            let flag = r.next_u32();
            let target = pick(r, &[0, 1, 2, 3, 4, 5]);
            put32(c, t + T_HANDLE, handle);
            put32(c, t + T_END_FLAG, flag);
            put32(c, t + T_TARGET, target);
        }

        // The event frame: world script events, music, speech, the sound list.
        let nw = pick(r, &[0, 1, 3]);
        let nm = pick(r, &[0, 1, 3]);
        let ns = pick(r, &[0, 1, 4]);
        let x6 = r.next_u32();
        let head = if r.next_u32() % 5 == 0 { 0 } else { ENT };
        let x8 = r.next_u32();
        let x9 = r.next_u32();
        let words = [nw, WARR, nm, MARR, ns, SARR, x6, head, x8, x9];
        for (k, w) in words.iter().enumerate() {
            put32(c, INFO_SRC + 4 * k as u32, *w);
        }
        for i in 0..3 {
            let ev = r.next_u32();
            let hash = pick(r, &[NO_SCRIPT, 1, 2, 3, 4, 5]);
            let music = pick(r, &[0xff, 1, 2]);
            put32(c, WARR + 8 * i, ev);
            put32(c, WARR + 8 * i + 4, CUST + 4 * i);
            put32(c, CUST + 4 * i, hash);
            put32(c, MARR + 8 * i, music);
        }
        for i in 0..4 {
            let speech = pick(r, &[0x10, 0x11, 5, 6]);
            put32(c, SARR + 8 * i, speech);
        }
        let vols = [0x80u8, 0xff, 0, 5, 100, 126, 127, 0x7f];
        for (k, v) in vols.iter().enumerate() {
            c.bus.write8(VOLB + k as u32, *v);
        }
        let entries = pick(r, &[1, 2, 3]);
        for i in 0..3u32 {
            let e = ENT + 0x30 * i;
            let id = pick(r, &[0, 1, 2, 3, 4, 5]);
            let when = pick(r, &[0, 1, 5, 9, 10, 0xffff_fffd, 100]);
            let slot = pick(r, &[0, 1, 2, 3]);
            let vol = pick(r, &[0, 1, 2, 3, 4, 5, 6, 7]);
            put32(c, e + SE_ID, id);
            put32(c, e + SE_WHEN, when);
            put32(c, e + SE_SLOT, slot);
            put32(c, e + SE_VOLUME, VOLB + vol);
            put32(c, e + SE_NEXT, if i + 1 < entries { e + 0x30 } else { 0 });
        }

        // The audio system and its two push systems.
        noise(c, r, SND, 0x48);
        put32(c, SND + SND_PUSH, P0);
        put32(c, SND + SND_BANK, MBANK);
        put32(c, SND + SND_PATCH, MPATCH);
        put32(c, SND + SND_VOLUME_PUSH, P1PTR);
        put32(c, P1PTR, P1);
        noise(c, r, P0, 0xa0);
        noise(c, r, P1, 0xa0);
        let cur0 = pick(r, &[0, 1, 2]);
        let cur1 = pick(r, &[0, 1, 2, 3]);
        put32(c, P0 + PS_CUR, cur0);
        put32(c, P1 + PS_CUR, cur1);
        noise(c, r, ENTS0, 0x20);
        noise(c, r, ENTS1, 0x20);
        noise(c, r, ARR0, 0x40);
        put32(c, P0 + PS_SUB + SUB_ENTRIES, ENTS0);
        let arrays = [
            (SUB_P34, 0x00),
            (SUB_P38, 0x10),
            (SUB_P3C, 0x20),
            (SUB_P60, 0x30),
            (SUB_P64, 0x40),
            (SUB_P68, 0x50),
            (SUB_P6C, 0x60),
            (SUB_P74, 0x70),
            (SUB_P78, 0x80),
            (SUB_P7C, 0x90),
            (SUB_P80, 0xa0),
            (SUB_P84, 0xb0),
        ];
        for (off, at) in arrays {
            put32(c, P0 + PS_SUB + off, ARR0 + at);
        }
        put32(c, P0 + PS_SUB + SUB_P70, P70);
        put32(c, P1 + PS_SUB + SUB_ENTRIES, ENTS1);
        put32(c, P1 + PS_SUB + SUB_P38, P38B1);
        put32(c, P1 + PS_P3C, P3CB1);
        put32(c, P1 + PS_P64, P64B1);
    }

    /// Both owners (transport and location); one to three world events with the abort hash
    /// "NoScript", a pair already listed, a pair with the other owner and a new one (and 20
    /// pairs, none, and a negative count); the indoor flag cleared, set and both; one to three
    /// music events (0xff skipped), speech events 0x10, 0x11 and others; flag 2 (triggers with
    /// and without a handle, the sound list slots) and flag 1 (the sound list empty, the first
    /// entry starting before `when`, free triggers, the same sound on the trigger and another
    /// sound that is stopped first; the volume clamped from -128 to 127; both push systems'
    /// indices). Not reached: a pair list of 21 or more entries and an index past the arrays.
    /// The event object and the script entity are typed (stale blocks) on odd seeds; the
    /// negative count then runs the raw path over the lent object. The frame's records and the
    /// audio system's virtual-base words are typed on every other pair of seeds.
    #[test]
    fn audio_obj_apply_boundary() {
        run(a_audio_apply, 0x0028_08e8, SEEDS, &|c, r, seed| {
            apply_fixture(c, r);
            let flags = r.next_u32() & 0xf;
            c.f[12] = pick(
                r,
                &[
                    FpuF32::from_f32(0.0).0,
                    FpuF32::from_f32(4.0).0,
                    FpuF32::from_f32(9.5).0,
                    FpuF32::from_f32(-3.0).0,
                    FpuF32::from_f32(200.0).0,
                ],
            );
            let ety = r.next_u32();
            args(c, &[SELF, AOBJ, ety, flags]);
            if seed % 2 == 1 {
                adopt_stale::<ScriptObjEvent>(c, SELF);
                adopt_stale::<ScriptPlayerEntity>(c, AOBJ);
            }
            if (seed / 2) % 2 == 1 {
                apply_records_stale(c);
            }
        });
    }

    /// The InSeq records of the event frame (the event pairs and the sound list entries) and the
    /// audio system's three virtual-base words as typed objects (stale blocks).
    fn apply_records_stale(c: &mut Cpu) {
        for i in 0..3 {
            adopt_stale::<EventEntry>(c, WARR + 8 * i);
            adopt_stale::<EventEntry>(c, MARR + 8 * i);
            adopt_stale::<ObjectEntry>(c, ENT + 0x30 * i);
        }
        for i in 0..4 {
            adopt_stale::<EventEntry>(c, SARR + 8 * i);
        }
        adopt_stale::<VbPtr>(c, SND + SND_PUSH);
        adopt_stale::<VbPtr>(c, SND + SND_VOLUME_PUSH);
        adopt_stale::<VbPtr>(c, P1PTR);
    }
}
