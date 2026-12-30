//! `src/scripter/ssxscriptengine.cpp`, native (`docs/plans/single-loop.md`, cluster n6, list
//! `list-n6-scripter-ssxscriptengine-6`): the script engine's destructor, its audio object's sound
//! upkeep, the async load poll, the movie pause, the NIS HUD rule, the target lookups
//! (`GetTargetObject`, `GetTargetPose`, `GetRiderPathPose`, `GetLocatorPose`), the camera and rider
//! script objects' base transforms (`BuildMatrixFromScript`, `RiderScriptObj_Activate`), the data
//! and script start hooks (`OnDataAdded`, `v10`, `v02`, `v04`) and the binding helpers.
//!
//! Typed state (issue #407, `ssx3_game_base::script_engine`, `inseq_state`): the engine's own
//! fields, its bank slots, its event object (`ScriptAudioObj_*`), its camera managers
//! (`ScriptViewObj_*`), the script cameras and the InSeq script players and entities are read and
//! changed through their views. What stays guest: the cScriptObject headers (type, in-use, vptr),
//! the cScriptEntity parts and entity cameras, the rider's `cScriptObjRider` base, the channels'
//! vptrs, the script data. A value pointer a channel hands out is read through a window. Calls
//! into the functions of this file and the rest of the engine are `gcall`s by address, so the call
//! logs match the old bodies'. Every argument register the old body hands on is passed on where
//! the callee may read it; floats a callee takes in `f12` are set before the call.
//!
//! Buffers handed to callees as out parameters are lent guest memory (`scratch::lend`): the pose
//! lookups' vector and three angle words, the `Math_SinCos` pair, the ground probe's two vectors,
//! the choice flags (21 words) `EvalChoiceParams` fills for `v10`. Everything else is Rust.
//!
//! Floats go through the PS2 helpers: the rotations' scalar maths is `FpuF32` in the order of the
//! compiled code, the matrix and vector products are `VuF32` (`MULA`, two `MADDA`, `MADD`) as the
//! VU0 macro instructions are. `f12` of a call is set where the callee takes a float; the `f13`
//! and the VU0 registers the old bodies left behind are scratch and not reproduced.
//!
//! Algorithmic cameras: `BuildMatrixFromScript` ends with the X rotation (`0x27f8b0..0x27f930`),
//! which an older generated body and the old port missed (the boundary export took only the first
//! 2000 instructions of a function).
//!
//! Not reproduced on purpose: cycle charges, event delivery at the loop back edges, stack frames
//! and saved registers, resume entries of the dispatcher-shaped old bodies, the scratch values
//! the old bodies left in registers (and `v0` of the void functions).

/// `ScriptEngine_DestroyScriptDatabase(engine, flags)` / `ScriptEngine_ObjTableDtor(engine, flags)`.
#[cfg(test)]
const DESTROY_SCRIPT_DATABASE: u32 = 0x0028_2020;
use crate::abi::{ret, set_ret};
use crate::call::{Unwound, gcall, gvcall};
use crate::ps2f::{FpuF32, VuF32};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt};
use ssx3_game_base::inseq_state::{read_script_player, read_script_player_entity};
use ssx3_game_base::race::{Ai, GameModule};
use ssx3_game_base::scratch::lend;
use ssx3_game_base::script_engine::{
    BANK_SLOT_COUNT, ScriptEngine, bank_slot_at, read_bank_slot, read_cam_mgr, read_obj_event,
    read_script_engine, read_script_obj_camera, script_engine, with_cam_mgr, with_obj_event,
    with_script_engine, with_script_obj_camera,
};
use ssx3_game_base::vbase::vbase;
use ssx3_game_base::world::find_instance;

type R<T> = Result<T, Unwound>;

/// No argument registers (`gcall` clears them all).
const NO_ARGS: [u32; 0] = [];

// --- Guest functions still called by address. ------------------------------------------------

#[cfg(test)]
const OBJ_TABLE_DTOR: u32 = 0x0027_ce58;
/// `SSXAudioSystem_GetInstance()`.
const AUDIO_GET_INSTANCE: u32 = 0x0028_b180;
/// `BankMonitor_StopHandle(bm, id, kind, fade /* f12 */)` / `BankMonitor_FindInstance(bm, id, kind)`.
#[cfg(test)]
const BANK_MONITOR_STOP_HANDLE: u32 = 0x002a_d5f0;
#[cfg(test)]
const BANK_MONITOR_FIND_INSTANCE: u32 = 0x002a_d550;
/// `SpeechSystem_IsInstanceReady(speech, index)`.
#[cfg(test)]
const SPEECH_IS_INSTANCE_READY: u32 = 0x002b_0e28;
/// `ScriptEngine_ListSkip(engine, list, a2, a3)`.
#[cfg(test)]
const LIST_SKIP: u32 = 0x0027_9070;
/// `AsyncFile_IsDone(handle)` (through the function table).
#[cfg(test)]
const ASYNC_FILE_IS_DONE: u32 = 0x003d_f980;
/// `ScriptEngine_OnFilterLoaded(engine, handle)` / `ScriptEngine_OnBankLoaded(engine, handle)`.
#[cfg(test)]
const ON_FILTER_LOADED: u32 = 0x0027_b6b0;
#[cfg(test)]
const ON_BANK_LOADED: u32 = 0x0027_b5d8;
/// `ScriptMovie_TogglePause(movie)`.
#[cfg(test)]
const MOVIE_TOGGLE_PAUSE: u32 = 0x0028_3af8;
/// `ScriptList_CanSkip(list)` / `ScriptList_GetPlayStatus(list)`.
#[cfg(test)]
const LIST_CAN_SKIP: u32 = 0x0027_7060;
#[cfg(test)]
const LIST_GET_PLAY_STATUS: u32 = 0x0027_6bd8;
/// The target lookups of this file, called by address from each other.
#[cfg(test)]
const GET_TARGET_OBJECT: u32 = 0x0027_9f18;
const GET_RIDER_POSE: u32 = 0x0027_b948;
const GET_RIDER_PATH_POSE: u32 = 0x0027_b750;
const GET_LOCATOR_POSE: u32 = 0x0027_bb08;
const GET_TARGET_POSE: u32 = 0x0027_a0d8;
/// `ScriptData_GetInfo(obj)`: the script header (its first byte picks the locator category).
#[cfg(test)]
const SCRIPT_DATA_GET_INFO: u32 = 0x0027_c070;
/// `BXNash_GetGroundHeight(nash, pos, &hit, &normal)`.
const GROUND_HEIGHT: u32 = 0x0033_69d8;
/// `InSeq_ChannelGetTrack(channel, index)` / `InSeq_ChannelGetId(channel)`.
#[cfg(test)]
const CHANNEL_GET_TRACK: u32 = 0x0027_42c8;
#[cfg(test)]
const CHANNEL_GET_ID: u32 = 0x0027_43c8;
/// `ScriptCam_Get{Manual,Target,Subject,Algorithmic}Params(owner)`.
const GET_MANUAL_PARAMS: u32 = 0x0027_c098;
const GET_TARGET_PARAMS: u32 = 0x0027_c2a8;
const GET_SUBJECT_PARAMS: u32 = 0x0027_c4b8;
#[cfg(test)]
const GET_ALGORITHMIC_PARAMS: u32 = 0x0027_c6a0;
/// `Math_SinCos(&sin, &cos, angle /* f12 */)`, `Math_Atan(x /* f12 */)` and the pitch function
/// (`f12` in, `f0` out).
const MATH_SIN_COS: u32 = 0x0031_be50;
const MATH_ATAN: u32 = 0x0031_c228;
const MATH_PITCH: u32 = 0x0031_c128;
/// `ScriptObj_Activate(obj)` and `ScriptRider_GetParams(obj)`.
#[cfg(test)]
const SCRIPT_OBJ_ACTIVATE: u32 = 0x0028_3430;
#[cfg(test)]
const SCRIPT_RIDER_GET_PARAMS: u32 = 0x0027_c958;
/// `ScriptEngine_FindAnimBank(engine, bank)` / `ScriptEngine_FindSoundBank(engine, bank)`.
#[cfg(test)]
const FIND_ANIM_BANK: u32 = 0x0027_9ed8;
#[cfg(test)]
const FIND_SOUND_BANK: u32 = 0x0027_9ef8;
/// `strncmp(a, b, n)`.
#[cfg(test)]
const STRNCMP: u32 = 0x0041_6b18;
/// `ScriptData_GetBankList(data)`, `ScriptEngine_RegisterScript(engine, data, list)`,
/// `ScriptAnimBankMan_AddBank(manager, bank, data)`, `ScriptSoundBankMan_AddBank(manager, bank,
/// data, size)`.
#[cfg(test)]
const GET_BANK_LIST: u32 = 0x0027_c078;
#[cfg(test)]
const REGISTER_SCRIPT: u32 = 0x0028_2150;
#[cfg(test)]
const ANIM_BANK_ADD: u32 = 0x0027_5500;
#[cfg(test)]
const SOUND_BANK_ADD: u32 = 0x0028_3580;
/// `ScriptEngine_EvalChoiceParams(engine, flags, p0, p1, p2)`, `InSeq_InstanceGetChannel(script,
/// i)`, `InSeq_ChannelGetHeaderField4(channel)`, `ScriptRider_GetKeyBlock(channel, k)`,
/// `BXrand()`, `InSeq_ChannelSelectBlock(channel, k)`.
const EVAL_CHOICE_PARAMS: u32 = 0x0027_bdb8;
#[cfg(test)]
const INSEQ_INSTANCE_GET_CHANNEL: u32 = 0x0027_4c20;
#[cfg(test)]
const INSEQ_CHANNEL_HEADER_FIELD4: u32 = 0x0027_4388;
#[cfg(test)]
const SCRIPT_RIDER_GET_KEY_BLOCK: u32 = 0x0027_c960;
const BXRAND: u32 = 0x0031_77f0;
#[cfg(test)]
const INSEQ_CHANNEL_SELECT_BLOCK: u32 = 0x0027_3a60;
/// `ScriptEngine_AddScriptObj(engine, obj)`, `ScriptViewObj_AddCam(view, obj)`,
/// `ScriptViewObj_SetTransition(view, obj)`.
#[cfg(test)]
const ADD_SCRIPT_OBJ: u32 = 0x0027_cea8;
#[cfg(test)]
const VIEW_ADD_CAM: u32 = 0x0028_1190;
#[cfg(test)]
const VIEW_SET_TRANSITION: u32 = 0x0028_12e0;
/// `ScriptEngine_GetScriptObj(engine, index)`, `ScriptObjCam_IsBoundToProcess(obj, process)`,
/// `ScriptObjCam_HasBinding(obj, process)`, `ScriptEngine_IsObjBoundToProcess(engine, index,
/// process)`.
#[cfg(test)]
const GET_SCRIPT_OBJ: u32 = 0x0027_d320;
#[cfg(test)]
const CAM_IS_BOUND_TO_PROCESS: u32 = 0x0027_d790;
#[cfg(test)]
const CAM_HAS_BINDING: u32 = 0x0028_2ef0;
#[cfg(test)]
const IS_OBJ_BOUND_TO_PROCESS: u32 = 0x0027_d210;
/// `ScriptEngine_GetInstanceScript(engine, player)`.
#[cfg(test)]
const GET_INSTANCE_SCRIPT: u32 = 0x0027_a668;
/// `PathData_FindMarker(paths, id, path)`.
#[cfg(test)]
const PATH_DATA_FIND_MARKER: u32 = 0x0026_b5e0;
/// `cBE_getBE()`, `cBE_getInterface(be, 0)`, `cBENewRaceInterface_getLocation(interface)`.
const BE_GET_BE: u32 = 0x0014_dc80;
#[cfg(test)]
const BE_GET_INTERFACE: u32 = 0x0014_dd58;
#[cfg(test)]
const BE_GET_LOCATION: u32 = 0x0014_4bc0;
/// `ScriptEngine_BindingHasProcess(engine, index, process)`.
#[cfg(test)]
const BINDING_HAS_PROCESS: u32 = 0x0027_d2c8;
/// `ScriptObjCam_SetBinding(rig, anim)` / `ScriptBinding_IsBound(entry)`.
#[cfg(test)]
const CAM_SET_BINDING: u32 = 0x0027_d688;
#[cfg(test)]
const BINDING_IS_BOUND: u32 = 0x0028_2f80;

// --- Guest data. -------------------------------------------------------------------------------

/// `gp`-relative words: the application (`gp - 0x848`, whose `+0x84` is the game and the game's
/// `+0x20` the BXNash), the world pointer (`gp + 0x16c8`) and the script database (`gp + 0x3f8`).
/// The script engine (`gp - 0x84c`) is [`script_engine`].
const GP_APP: u32 = 0x848;
const GP_DATABASE_LIVE: u32 = 0x3f8;
/// The script engine's pieces used here by address: the vtables the database destructor installs
/// (raw), a NIS list's size, the movie, the anchor tables (`mpAnchorTableDB`) and the camera
/// managers. Its fields are read through [`ScriptEngine`].
const E_VTABLE_A: u32 = 0x2a8;
const E_VTABLE_B: u32 = 0x2ac;
const DB_VTABLE_A: u32 = 0x0048_24b8;
const DB_VTABLE_B: u32 = 0x0048_2450;
const LIST_SIZE: u32 = 0xcc;
const E_MOVIE: u32 = 0x500;
const E_ANCHOR_TABLES: u32 = 0x558;
const E_VIEWS: u32 = 0x6d0;
const VIEW_SIZE: u32 = 0x120;
/// `SSXAudioSystem`: the root (`+0x118`, a pointer to the sound system whose `+0x1d8` is the bank
/// monitor) and the speech system (`+0x5560`).
const AUDIO_ROOT: u32 = 0x118;
const SND_BANK_MONITOR: u32 = 0x1d8;
const AUDIO_SPEECH: u32 = 0x5560;
/// The bank monitor instance kind of an SND handle.
const KIND_SND: u32 = 1;
/// The game's data: the identity matrix, the three axis vectors and the literals.
const IDENTITY: u32 = 0x004f_f1a0;
const AXIS_X: u32 = 0x004f_f140;
const AXIS_Y: u32 = 0x004f_f150;
const AXIS_Z: u32 = 0x004f_f160;
const SIGN: u32 = 0x8000_0000;
const ONE: u32 = 0x3f80_0000;
/// The 20..22 anchor offsets table (12 bytes per id, indexed by the raw id) and its init flag
/// (`gp + 0x20e8`).
const POSE_OFFSETS: u32 = 0x004d_3680;
const GP_POSE_INIT: u32 = 0x20e8;
/// The anchor offset literals (`gp - 0x47f4`, `gp - 0x47f0`: -275 and 275).
const GP_LIT_NEG_275: u32 = 0x47f4;
const GP_LIT_POS_275: u32 = 0x47f0;
/// The path set the rider's start marker is searched in.
const PATHS: u32 = 0x004d_33a0;
/// The location table: the section of each race location (`0x482660`).
const LOCATION_SECTIONS: u32 = 0x0048_2660;
/// The choice slot map (`0x482608`): the player flag slot of a script slot, -1 for none.
const SLOT_MAP: u32 = 0x0048_2608;
/// The extension literals `OnDataAdded` compares against.
const EXT_SCRIPT: u32 = 0x004a_34c8;
const EXT_ANIM: u32 = 0x004a_34d0;
const EXT_SOUND: u32 = 0x004a_34d8;
/// Rider script object (`cScriptObjRider`): the base object (`+0xc`), the script entity (`+0x8`),
/// the anim and sound bank infos (`+0x1c`, `+0x20`), the base transform (`+0x30`) and the base
/// rotations (`+0x70`..`+0x78`); the camera script object shares the transform and rotations.
const O_ENTITY: u32 = 0x8;
const O_BASE: u32 = 0xc;
const O_ANIM_BANK: u32 = 0x1c;
const O_SOUND_BANK: u32 = 0x20;
const O_MATRIX: u32 = 0x30;
const O_ROT_X: u32 = 0x70;
const O_ROT_Y: u32 = 0x74;
const O_ROT_Z: u32 = 0x78;
/// The rider's actor header fields: the anchor type byte, the offset (`+0x8`..), the angles in
/// degrees (`+0x14` z, `+0x18` y, `+0x1c` x). The camera headers have the anchor type at `+0x20`.
const H_RIDER_ANCHOR: u32 = 0x1;
const H_OFFSET: u32 = 0x8;
const H_ANGLE_Z: u32 = 0x14;
const H_ANGLE_Y: u32 = 0x18;
const H_ANGLE_X: u32 = 0x1c;
const H_CAM_ANCHOR: u32 = 0x20;
/// The degrees to radians literals (`gp - k`).
const GP_RIDER_DEG2RAD: u32 = 0x478c;
const GP_MANUAL_DEG2RAD: u32 = 0x479c;
const GP_TARGET_DEG2RAD: u32 = 0x4798;
const GP_SUBJECT_DEG2RAD: u32 = 0x4794;
const GP_ALGORITHMIC_DEG2RAD: u32 = 0x4790;

// --- Helpers. ----------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

fn gp(c: &Cpu) -> u32 {
    c.g[GP][0] as u32
}

/// The word at `gp - off`.
fn rd_gp_minus(c: &mut Cpu, off: u32) -> u32 {
    let a = gp(c).wrapping_sub(off);
    rd32(c, a)
}

/// Call a guest function with up to eight register arguments (`a0`..`a3`, `t0`..`t3`).
fn call(c: &mut Cpu, f: u32, a: &[u32]) -> R<u32> {
    for (i, v) in a.iter().enumerate().skip(4).take(4) {
        c.g[T0 + i - 4][0] = sx(*v);
    }
    gcall(c, f, a)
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

/// A 4x4 matrix as 16 float words (row-major, rows of four lanes).
type Mat = [u32; 16];

fn rd_mat(c: &mut Cpu, a: u32) -> Mat {
    let mut m = [0u32; 16];
    for (i, w) in m.iter_mut().enumerate() {
        *w = rd32(c, a.wrapping_add(4 * i as u32));
    }
    m
}

fn wr_mat(c: &mut Cpu, a: u32, m: &Mat) {
    for (i, w) in m.iter().enumerate() {
        wr32(c, a.wrapping_add(4 * i as u32), *w);
    }
}

fn rd_vec(c: &mut Cpu, a: u32) -> [u32; 4] {
    [
        rd32(c, a),
        rd32(c, a.wrapping_add(4)),
        rd32(c, a.wrapping_add(8)),
        rd32(c, a.wrapping_add(12)),
    ]
}

fn wr_vec(c: &mut Cpu, a: u32, v: [u32; 4]) {
    for (i, w) in v.iter().enumerate() {
        wr32(c, a.wrapping_add(4 * i as u32), *w);
    }
}

/// `v * m` through VU0: `MULA` by `v.x` of row 0, `MADDA` by `y` and `z` of rows 1 and 2, `MADD`
/// by `w` of row 3, all four lanes.
fn vu_row(m: &Mat, v: [u32; 4]) -> [u32; 4] {
    let mut out = [0u32; 4];
    for (i, lane) in out.iter_mut().enumerate() {
        let mut acc = VuF32(m[i]) * VuF32(v[0]);
        acc = VuF32::madd(acc, VuF32(m[4 + i]), VuF32(v[1]));
        acc = VuF32::madd(acc, VuF32(m[8 + i]), VuF32(v[2]));
        *lane = VuF32::madd(acc, VuF32(m[12 + i]), VuF32(v[3])).0;
    }
    out
}

/// `a * b` for two 4x4 matrices (each row of `b` is a combination of the rows of `a`).
fn mat_mul(a: &Mat, b: &Mat) -> Mat {
    let mut out = [0u32; 16];
    for k in 0..4 {
        let row = vu_row(a, [b[4 * k], b[4 * k + 1], b[4 * k + 2], b[4 * k + 3]]);
        out[4 * k..4 * k + 4].copy_from_slice(&row);
    }
    out
}

/// The axis-angle rotation matrix of the compiled code (FPU maths in its order): `s` and `co` are
/// the sine and cosine, `axis` the unit axis.
fn rot_matrix(s: u32, co: u32, axis: [u32; 3]) -> Mat {
    let (s, co) = (FpuF32(s), FpuF32(co));
    let (x, y, z) = (FpuF32(axis[0]), FpuF32(axis[1]), FpuF32(axis[2]));
    let t = FpuF32::ONE - co;
    let tz = t * z;
    let tx = t * x;
    let ty = t * y;
    let sz = s * z;
    let sx_ = s * x;
    let tz_z = tz * z;
    let tx_z = tx * z;
    let tz_x = tz * x;
    let tx_x = tx * x;
    let ty_z = ty * z;
    let ty_x = ty * x;
    let sy = s * y;
    let tz_y = tz * y;
    let tx_y = tx * y;
    let ty_y = ty * y;
    let mut m = [0u32; 16];
    m[0] = (tx_x + co).0;
    m[1] = (ty_x - sz).0;
    m[2] = (tz_x + sy).0;
    m[4] = (tx_y + sz).0;
    m[5] = (ty_y + co).0;
    m[6] = (tz_y - sx_).0;
    m[8] = (tx_z - sy).0;
    m[9] = (ty_z + sx_).0;
    m[10] = (tz_z + co).0;
    m[15] = ONE;
    m
}

/// The rotation matrix about the axis vector at `axis` by `angle` (the bits `f12` holds):
/// `Math_SinCos` writes the sine and cosine at `sc` and `sc + 4`.
fn rotation(c: &mut Cpu, angle: u32, axis: u32, sc: u32) -> R<Mat> {
    c.f[12] = angle;
    gcall(c, MATH_SIN_COS, [sc, sc.wrapping_add(4)])?;
    let s = rd32(c, sc);
    let co = rd32(c, sc.wrapping_add(4));
    let a = [
        rd32(c, axis),
        rd32(c, axis.wrapping_add(4)),
        rd32(c, axis.wrapping_add(8)),
    ];
    Ok(rot_matrix(s, co, a))
}

/// `atan2(y, x)` as the compiled code inlines it: `x == 0` gives `y` itself when that is zero, else
/// the literal `gp - k[0]` (`k[1]` for `y >= 0`); otherwise `Math_Atan(y / x)`, moved by the literal
/// `gp - k[2]` (added for `y > 0`) or `gp - k[3]` (subtracted) when `x < 0`. The bits.
fn atan2(c: &mut Cpu, y: FpuF32, x: FpuF32, k: [u32; 4]) -> R<u32> {
    let zero = FpuF32::ZERO;
    if !x.eq_s(zero) {
        c.f[12] = y.div(x).0;
        gcall(c, MATH_ATAN, NO_ARGS)?;
        let mut r = FpuF32(c.f[0]);
        if x.lt(zero) {
            if zero.lt(y) {
                r = r + FpuF32(rd_gp_minus(c, k[2]));
            } else {
                r = r - FpuF32(rd_gp_minus(c, k[3]));
            }
        }
        Ok(r.0)
    } else if y.eq_s(zero) {
        Ok(y.0)
    } else if zero.le(y) {
        Ok(rd_gp_minus(c, k[1]))
    } else {
        Ok(rd_gp_minus(c, k[0]))
    }
}

fn fl(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(rd32(c, a))
}

/// The word at `at` through a window on whatever typed object holds it: an index past one of the
/// typed arrays (a state the game never reaches) reads the word it lands on.
fn peek32(c: &mut Cpu, at: u32) -> u32 {
    c.peek_span(at, 4, |c| rd32(c, at))
}

/// [`peek32`] for a write.
fn lend32(c: &mut Cpu, at: u32, v: u32) {
    c.lend_span(at, 4, |c| wr32(c, at, v));
}

// --- Destructor, sounds, loads, movie, HUD. ----------------------------------------------------

/// `void ScriptEngine_ScriptDbDtor(ScriptEngine* e, int flags)` (0x281ed8): the engine's
/// vtables back to the database classes, the database destroyed, the live pointer cleared and the
/// object table destroyed (with the same flags).
pub fn script_engine_script_db_dtor(c: &mut Cpu, this: u32, flags: u32) -> R<()> {
    wr32(c, this.wrapping_add(E_VTABLE_B), DB_VTABLE_B);
    wr32(c, this.wrapping_add(E_VTABLE_A), DB_VTABLE_A);
    crate::bxscriptengine::call_destroy_script_database(c, this)?;
    let at = gp(c).wrapping_add(GP_DATABASE_LIVE);
    wr32(c, at, 0);
    crate::ssxscriptengine_4::call_obj_table_dtor(c, this, flags)?;
    Ok(())
}

/// The bank monitor of the audio system: `**(audio + 0x118) + 0x1d8`, through two of its
/// virtual-base words (`cMusicSys::_vb$10cStreamSys`, then `cStreamSys::_vb$12cBankManager`).
fn bank_monitor(c: &mut Cpu, audio: u32) -> u32 {
    let root = vbase(c, audio.wrapping_add(AUDIO_ROOT));
    let snd = vbase(c, root);
    snd.wrapping_add(SND_BANK_MONITOR)
}

/// `void ScriptAudioObj_UpdateSounds(ScriptAudioObj* self)` (0x280640, `cScriptObjEvent`): for
/// each of the four sounds (`mSounds`) one with a handle (`>= 0`) either stops it now (`endSound`
/// set: the fade is 0.0) or is cleared once the bank monitor no longer has an instance playing it;
/// a cleared sound gets handle and id -1 and no end request. Then, when a stop on the speech's end
/// is pending (`mCheckForStopOnSpeechEnd`), clear it and, if speech instance 0 is ready, skip one
/// entry of the script engine's playing NIS list.
///
/// The four sounds and the flag are read once; the clears go back in one write before the speech
/// calls (the bank monitor calls between them do not touch the event object).
pub fn script_audio_obj_update_sounds(c: &mut Cpu, this: u32) -> R<()> {
    let audio = gcall(c, AUDIO_GET_INSTANCE, NO_ARGS)?;
    let (sounds, pending) = read_obj_event(c, this, |e| (e.sounds, e.check_for_stop_on_speech_end));
    let mut cleared = [false; 4];
    for (k, s) in sounds.iter().enumerate() {
        if s.sound_handle < 0 {
            continue;
        }
        let handle = s.sound_handle as u32;
        let bm = bank_monitor(c, audio);
        if s.end_sound != 0 {
            ssx3_game_sound::bank_lookup::call_bank_monitor_stop_handle(
                c, bm, handle, KIND_SND, 0,
            )?;
            cleared[k] = true;
        } else if ssx3_game_sound::bank_lookup::call_bank_monitor_find_instance(
            c, bm, handle, KIND_SND,
        )? == 0
        {
            cleared[k] = true;
        }
    }
    if cleared.contains(&true) || pending != 0 {
        with_obj_event(c, this, |e| {
            for (s, _) in e.sounds.iter_mut().zip(cleared).filter(|&(_, k)| k) {
                s.sound_id = -1;
                s.sound_handle = -1;
                s.end_sound = 0;
            }
            if pending != 0 {
                e.check_for_stop_on_speech_end = 0;
            }
        });
    }
    if pending != 0 {
        let ready = ssx3_game_sound::bankmonitor_5::call_speech_system_is_instance_ready(
            c,
            audio.wrapping_add(AUDIO_SPEECH),
            0,
        )?;
        if ready != 0 {
            let engine = script_engine(c);
            let list = read_script_engine(c, engine, |e| e.playing_nis_list as u32);
            crate::ssxscriptengine::call_list_skip(c, engine, list, 1, 1)?;
        }
    }
    Ok(())
}

/// `void ScriptEngine_PollAsyncLoads(ScriptEngine* self)` (0x278918): while loads are pending
/// (`mNumAsyncs`), hand every finished async load to its handler: the filter file
/// (`mFilterTableAsyncHandle`, `OnFilterLoaded`), then each of the ten bank slots' async files
/// (`OnBankLoaded`).
pub fn script_engine_poll_async_loads(c: &mut Cpu, this: u32) -> R<()> {
    let (pending, filter) =
        read_script_engine(c, this, |e| (e.num_asyncs, e.filter_table_async_handle));
    if pending == 0 {
        return Ok(());
    }
    if filter != 0 {
        let done = ssx3_game_sys::ea_stream_file::call_is_done(c, filter)?;
        if done != 0 {
            let handle = read_script_engine(c, this, |e| e.filter_table_async_handle);
            crate::ssxscriptengine_3::call_on_filter_loaded(c, this, handle)?;
        }
    }
    for i in 0..BANK_SLOT_COUNT {
        let handle = read_bank_slot(c, bank_slot_at(this, i), |b| b.async_handle);
        if handle != 0 {
            let done = ssx3_game_sys::ea_stream_file::call_is_done(c, handle)?;
            if done != 0 {
                crate::ssxscriptengine_3::call_on_bank_loaded(c, this, handle)?;
            }
        }
    }
    Ok(())
}

/// `void ScriptEngine_ToggleMoviePause(ScriptEngine* self)` (0x2789c0): pause or resume the
/// engine's movie (`ScriptMovie_TogglePause` on the movie embedded at `+0x500`).
pub fn script_engine_toggle_movie_pause(c: &mut Cpu, this: u32) -> R<()> {
    crate::videngine::call_toggle_pause(c, this.wrapping_add(E_MOVIE))?;
    Ok(())
}

/// The NIS list `index` of the engine's lists at `lists` (`mpNISLists`, `0xcc` bytes each; the
/// 32-bit product wraps).
fn nis_list(lists: u32, index: u32) -> u32 {
    index.wrapping_mul(LIST_SIZE).wrapping_add(lists)
}

/// `bool ScriptEngine_IsHUDAllowed(ScriptEngine* self)` (0x2792e0): true while no NIS list is
/// playing (`mPlayingNISList` 2); else false while the no-skip frames run (`mNumFramesNoSkip`),
/// otherwise whether the playing list can be skipped and is not in play state 3.
pub fn script_engine_is_hud_allowed(c: &mut Cpu, this: u32) -> R<u32> {
    let (index, no_skip, lists) = read_script_engine(c, this, |e| {
        (e.playing_nis_list as u32, e.num_frames_no_skip, e.nis_lists)
    });
    if index == 2 {
        return Ok(1);
    }
    if no_skip != 0 {
        return Ok(0);
    }
    if crate::datamanager::call_script_list_can_skip(c, nis_list(lists, index))? == 0 {
        return Ok(0);
    }
    let (index, lists) = read_script_engine(c, this, |e| (e.playing_nis_list as u32, e.nis_lists));
    let status =
        crate::datamanager::call_script_list_get_play_status(c, nis_list(lists, index), 0, 0)?;
    Ok((status != 3) as u32)
}

// --- Target lookups. ---------------------------------------------------------------------------

/// The AI of the application's game: `*(*(*(gp - 0x848) + 0x84) + 0xc)`.
fn game_ai(c: &mut Cpu) -> u32 {
    let app = rd_gp_minus(c, GP_APP);
    let game = rd32(c, app.wrapping_add(0x84));
    c.read_object::<GameModule, _>(game, |g| g.ai)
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
                "ScriptEngine_GetTargetObject: index past the AI tables",
            );
            Err(Unwound)
        }
    }
}

/// The word `j` of the AI table that starts at byte `off` (`+0x28` riders, `+0x40` players,
/// `+0x48` computers, `+0x5c` actors).
fn ai_table_word(c: &mut Cpu, ai: u32, off: u32, j: u32) -> R<u32> {
    ai_run_word(c, ai, (off - 0x28) / 4 + j)
}

/// The rider `index` (a word index) of the AI's rider list (`+0x28`).
fn ai_rider(c: &mut Cpu, index: u32) -> R<u32> {
    let ai = game_ai(c);
    ai_run_word(c, ai, index)
}

/// The object entry `entry` (or null) as `GetTargetObject` answers it: the word at `+0x18` (a
/// rider handler's first `_vb$6cRider`, its rider).
fn entry_object(c: &mut Cpu, entry: u32) -> u32 {
    if entry != 0 {
        vbase(c, entry.wrapping_add(0x18))
    } else {
        0
    }
}

/// `Object* ScriptEngine_GetTargetObject(ScriptEngine* self, int slot, int player)` (0x279f18): the
/// object the script's target `slot` (0..20) names: slots 0-2 are the player's rider indices from
/// the instance script (words 0..2 of `GetInstanceScript`), 3-4 and 5-14 index the AI's object
/// tables (`+0x40`; `+0x48` and `+0x5c`, split at the counts at `+0x80`/`+0x84`) and 15-20 its rider
/// list (`+0x28`). The result is the object's word at `+0x18` (or the rider pointer), 0 when out of
/// range.
pub fn script_engine_get_target_object(c: &mut Cpu, this: u32, slot: u32, player: u32) -> R<u32> {
    if slot >= 0x15 {
        return Ok(0);
    }
    match slot {
        0..=2 => {
            let script = crate::ssxscriptengine_7::call_get_instance_script(c, this, player)?;
            let index = rd32(c, script.wrapping_add(4 * slot));
            if (index as i32) < 0 {
                return Ok(0);
            }
            ai_rider(c, index)
        }
        3 | 4 => {
            let j = slot - 3;
            let ai = game_ai(c);
            let n = c.read_object::<Ai, _>(ai, |a| a.players_allocated);
            if (j as i32) >= n {
                return Ok(0);
            }
            let entry = ai_table_word(c, ai, 0x40, j)?;
            Ok(entry_object(c, entry))
        }
        5..=14 => {
            let first_group_b = slot < 10;
            let j = if first_group_b { slot - 5 } else { slot - 10 };
            let ai = game_ai(c);
            let (n80, n84) = c.read_object::<Ai, _>(ai, |a| {
                (a.computers_allocated as u32, a.actors_allocated as u32)
            });
            if (j as i32) >= (n80.wrapping_add(n84) as i32) {
                return Ok(0);
            }
            // Slots 5..9: the +0x48 table first (n80 entries), then the +0x5c one; slots 10..14
            // the other way round.
            let (first_n, first_off, second_off) = if first_group_b {
                (n80, 0x48, 0x5c)
            } else {
                (n84, 0x5c, 0x48)
            };
            let entry = if (j as i32) < (first_n as i32) {
                ai_table_word(c, ai, first_off, j)?
            } else {
                let k = j.wrapping_sub(first_n);
                ai_table_word(c, ai, second_off, k)?
            };
            Ok(entry_object(c, entry))
        }
        _ => {
            let j = slot - 15;
            let ai = game_ai(c);
            let n = c.read_object::<Ai, _>(ai, |a| a.riders_allocated);
            if (j as i32) >= n {
                return Ok(0);
            }
            ai_table_word(c, ai, 0x28, j)
        }
    }
}

/// The ground drop of a pose: the BXNash probe from `pos` (the hit's z replaces `pos.z` when it
/// hits). The probe's hit and normal vectors are scratch.
fn drop_to_ground(c: &mut Cpu, pos: u32) -> R<()> {
    let app = rd_gp_minus(c, GP_APP);
    let game = rd32(c, app.wrapping_add(0x84));
    let nash = c.read_object::<GameModule, _>(game, |g| g.nash);
    lend(c, 0x20, |c, base| -> R<()> {
        let hit = base.wrapping_add(0x10);
        let hit_at = gcall(c, GROUND_HEIGHT, [nash, pos, hit, base])?;
        if hit_at != 0 {
            let z = rd32(c, hit.wrapping_add(8));
            wr32(c, pos.wrapping_add(8), z);
        }
        Ok(())
    })
}

/// `void ScriptEngine_GetTargetPose(self, int id, obj, float* pos, int* flag, float* pitch, float*
/// yaw)` (0x27a0d8): the position and orientation a script camera/object aims at, by target id.
/// Clears `flag`, `pitch`, `yaw` and sets `pos = (0, 0, 0, 1)`, then:
/// - 40-60: the rider `id - 40` (`GetTargetObject`, `GetRiderPose`);
/// - 1-18: the start point of rider `id + 2` (`GetTargetObject`, `GetRiderPathPose`);
/// - 19-39: a locator by kind (`GetLocatorPose`, kind 7, 0-11, 1..4, 9.., category 50, or 43 for
///   the kinds 5 and 6 when the script header's first byte is set), most of them dropped onto the
///   ground (`pos.z` from the BXNash probe); 25 first lowers `pos.z` by 1000; 20-22 use the offsets
///   of the table at `0x4d3680` (built on first use); other ids leave the cleared values.
#[allow(clippy::too_many_arguments)]
pub fn script_engine_get_target_pose(
    c: &mut Cpu,
    this: u32,
    id: u32,
    obj: u32,
    pos: u32,
    flag: u32,
    pitch: u32,
    yaw: u32,
) -> R<()> {
    wr32(c, flag, 0);
    wr32(c, pitch, 0);
    wr32(c, yaw, 0);
    wr_vec(c, pos, [0, 0, 0, ONE]);
    if id.wrapping_sub(1) >= 0x3c {
        return Ok(());
    }
    // `GetLocatorPose(this, slot, pos, flag, pitch, yaw, cat, off)`.
    let locator = |c: &mut Cpu, slot: u32, cat: u32, off: u32| -> R<()> {
        call(
            c,
            GET_LOCATOR_POSE,
            &[this, slot, pos, flag, pitch, yaw, cat, off],
        )?;
        Ok(())
    };
    match id {
        40..=60 => {
            let rider = call_get_target_object(c, this, id - 40, obj)?;
            if rider != 0 {
                call(c, GET_RIDER_POSE, &[this, rider, pos, flag, pitch, yaw])?;
            }
        }
        1..=18 => {
            let rider = call_get_target_object(c, this, id + 2, obj)?;
            if rider != 0 {
                call(
                    c,
                    GET_RIDER_PATH_POSE,
                    &[this, rider, pos, flag, pitch, yaw],
                )?;
            }
        }
        19 => {
            locator(c, 7, 0x32, 0)?;
            drop_to_ground(c, pos)?;
        }
        20..=22 => {
            let at = gp(c).wrapping_add(GP_POSE_INIT);
            if rd32(c, at) == 0 {
                let neg_275 = rd_gp_minus(c, GP_LIT_NEG_275);
                let pos_275 = rd_gp_minus(c, GP_LIT_POS_275);
                let t = POSE_OFFSETS + 0xf0;
                let words = [
                    (0x00, 0xc1a0_0000),
                    (0x04, 0),
                    (0x08, 0x43aa_0000),
                    (0x0c, 0xc1a0_0000),
                    (0x10, neg_275),
                    (0x14, 0x438c_0000),
                    (0x18, 0xc1a0_0000),
                    (0x1c, pos_275),
                    (0x20, 0x438c_0000),
                ];
                for (off, w) in words {
                    wr32(c, t + off, w);
                }
                wr32(c, at, 1);
            }
            let entry = POSE_OFFSETS.wrapping_add(id.wrapping_mul(12));
            let off = [
                rd32(c, entry),
                rd32(c, entry.wrapping_add(4)),
                rd32(c, entry.wrapping_add(8)),
                0,
            ];
            lend(c, 0x10, |c, base| {
                wr_vec(c, base, off);
                locator(c, 0, 0x32, base)
            })?;
        }
        23 => {
            locator(c, 0, 0x32, 0)?;
            drop_to_ground(c, pos)?;
        }
        24 => locator(c, 8, 0x32, 0)?,
        25 => {
            locator(c, 1, 0x32, 0)?;
            let z = fl(c, pos.wrapping_add(8)) - FpuF32(0x447a_0000);
            wr32(c, pos.wrapping_add(8), z.0);
            drop_to_ground(c, pos)?;
        }
        26..=28 => {
            locator(c, id - 24, 0x32, 0)?;
            drop_to_ground(c, pos)?;
        }
        29 | 30 => {
            let header = crate::ssxscriptengine_7::call_data_get_info(c, obj)?;
            let cat = if (c.lb(header) as i8) == 0 {
                0x32
            } else {
                0x2b
            };
            locator(c, id - 24, cat, 0)?;
        }
        31 => {
            locator(c, 9, 0x32, 0)?;
            drop_to_ground(c, pos)?;
        }
        32 | 33 => locator(c, id - 22, 0x32, 0)?,
        34..=36 => {
            locator(c, id - 22, 0x32, 0)?;
            drop_to_ground(c, pos)?;
        }
        _ => locator(c, id - 22, 0x32, 0)?,
    }
    Ok(())
}

// --- Rider and path poses. ---------------------------------------------------------------------

/// `void ScriptEngine_GetRiderPathPose(ScriptEngine*, Rider* rider, Vec4* pos, float* roll, float*
/// pitch, float* yaw)` (0x27b750): the start point of the rider's path (marker 1 of the path set at
/// `0x4d33a0`, for the path id the rider's sub-object at `+0x6c0` answers in vtable slot 7): `*pos`
/// = its position (w = 1.0), `*yaw = atan2(dy, dx)`, `*pitch = atan2(dz, sqrt(dx*dx + dy*dy))`,
/// `*roll = 0`. The engine argument is not read.
pub fn script_engine_get_rider_path_pose(
    c: &mut Cpu,
    _engine: u32,
    rider: u32,
    pos: u32,
    roll: u32,
    pitch: u32,
    yaw: u32,
) -> R<()> {
    let path = gvcall(c, rider.wrapping_add(0x6c0), 0, 7, &[])?;
    let marker = ssx3_game_path::pathsys::call_find_marker(c, PATHS, 1, path)?;
    let at = |k: u32| marker.wrapping_add(k);
    let v = [rd32(c, at(0x8)), rd32(c, at(0xc)), rd32(c, at(0x10)), ONE];
    wr_vec(c, pos, v);
    let dx = fl(c, at(0x14));
    let dy = fl(c, at(0x18));
    let heading = atan2(c, dy, dx, [0x47ec, 0x47e8, 0x47e4, 0x47e0])?;
    wr32(c, yaw, heading);
    let dz = fl(c, at(0x1c));
    let dx = fl(c, at(0x14));
    let dy = fl(c, at(0x18));
    let hyp = (dx * dx + dy * dy).sqrt();
    let elevation = atan2(c, dz, hyp, [0x47dc, 0x47d8, 0x47d4, 0x47d0])?;
    wr32(c, pitch, elevation);
    wr32(c, roll, 0);
    Ok(())
}

/// `void ScriptEngine::GetLocatorPose(this, slot, Vec4* pos, int* flag, float* pitch, float* yaw,
/// int cat, Vec4* off)` (0x27bb08): the bone a script locator names. The anchor table of category
/// `cat` is `mpAnchorTableDB[cat]` (category 50 maps through the race location,
/// `0x482660[location]`; a category past the 50 tables, which the game never has, reads the engine
/// word it lands on); a missing table or an empty (-1) code leaves the outputs alone.
/// Otherwise the bone of the world model `code & 0xff` gives the position (w = 1), the yaw
/// (`atan2` of its first row) and the pitch (`f(row0.z)`); `*flag` is cleared and, with an offset,
/// the offset rotated by the bone's matrix is added to the position.
#[allow(clippy::too_many_arguments)]
pub fn script_engine_get_locator_pose(
    c: &mut Cpu,
    this: u32,
    slot: u32,
    pos: u32,
    flag: u32,
    pitch: u32,
    yaw: u32,
    cat: u32,
    off: u32,
) -> R<()> {
    let mut cat = cat;
    if cat == 0x32 {
        let _be = gcall(c, BE_GET_BE, NO_ARGS)?;
        let _interface = ssx3_game_be::library::call_be_library_get_interface(c, 0)?;
        let location = ssx3_game_fe::profile_support::call_get_track_info_adapter(c)?;
        let id = rd32(c, location);
        cat = rd32(c, LOCATION_SECTIONS.wrapping_add(id << 2));
    }
    let typed = read_script_engine(c, this, |e| e.anchor_table_db.get(cat as usize).copied());
    let table = match typed {
        Some(table) => table,
        None => peek32(c, this.wrapping_add(cat << 2).wrapping_add(E_ANCHOR_TABLES)),
    };
    if table == 0 {
        return Ok(());
    }
    let code = rd32(c, table.wrapping_add(slot << 2));
    if code == u32::MAX {
        return Ok(());
    }
    // The anchor: the instance `code` names.
    let anchor = find_instance(c, code);
    let at = |k: u32| anchor.wrapping_add(k);
    let p = [rd32(c, at(0x40)), rd32(c, at(0x44)), rd32(c, at(0x48)), ONE];
    wr_vec(c, pos, p);
    let x = fl(c, at(0x10));
    let y = fl(c, at(0x14));
    let heading = atan2(c, y, x, [0x47ac, 0x47a8, 0x47a4, 0x47a0])?;
    wr32(c, yaw, heading);
    c.f[12] = rd32(c, at(0x18));
    gcall(c, MATH_PITCH, NO_ARGS)?;
    let elevation = c.f[0];
    wr32(c, pitch, elevation);
    wr32(c, flag, 0);
    if off != 0 {
        let rot = rd_mat(c, at(0x10));
        let mut v = rd_vec(c, off);
        v[3] = 0;
        let r = vu_row(&rot, v);
        let p = rd_vec(c, pos);
        let mut sum = [0u32; 4];
        for i in 0..4 {
            sum[i] = (VuF32(p[i]) + VuF32(r[i])).0;
        }
        wr_vec(c, pos, sum);
    }
    Ok(())
}

/// `ScriptCam_GetTargetParams` (0x27c2a8, `GetSSXCameraTargetHeader(void*)`): the custom header
/// (`mpHeader`) of the script entity `this` (a `cScriptPlayerEntity`).
pub fn script_cam_get_target_params(c: &mut Cpu, this: u32) -> u32 {
    read_script_player_entity(c, this, |e| e.header)
}

// --- The channel field reader of the rider. ----------------------------------------------------

/// A track object (`*(obj + 4)` is its vtable) and the vtable slots read here (`{ i16 delta; i16;
/// u32 fn }` at `vtable + 0x20` / `+ 0x28`): the value pointer and the end word.
const T_VTABLE: u32 = 0x4;
const T_SLOT_VALUE: u32 = 0x20;
const T_SLOT_END: u32 = 0x28;

/// A call of the track's method at `vtable + slot`: `this = track + delta`, `a1` holds the method's
/// address (the compiled call issues it from that register).
fn track_call(c: &mut Cpu, track: u32, slot: u32) -> R<u32> {
    let vt = rd32(c, track.wrapping_add(T_VTABLE));
    let at = vt.wrapping_add(slot);
    let delta = c.lh(at) as u32;
    let f = rd32(c, at.wrapping_add(4));
    gcall(c, f, [track.wrapping_add(delta), f])
}

/// How `ScriptRider_ReadFields` stores one track value.
#[derive(Clone, Copy)]
enum Store {
    /// `out[n] = *value` (a word through the returned pointer; a float is copied as its bits).
    Deref,
    /// `out[n] = value` (the call returns the word itself).
    Direct,
}

/// `void ScriptRider_ReadFields(ScriptEntity* self, ScriptRiderFields* out)` (0x27c9b0,
/// `GetSSXActorFrame`): the twelve values of the rider's script channels into `out`: tracks 0..2
/// give two words each (the value pointer's word, the end word), tracks 3..8 one value each (a
/// float's bits). Each is one `InSeq_ChannelGetTrack(self, track)` and one virtual read call on the
/// track. A value pointer may point into the typed channel (its current key value): its word is
/// read through a window.
pub fn script_rider_read_fields(c: &mut Cpu, this: u32, out: u32) -> R<()> {
    // (track, vtable slot, store, out offset)
    const STEPS: [(u32, u32, Store, u32); 12] = [
        (0, T_SLOT_VALUE, Store::Deref, 0x0),
        (0, T_SLOT_END, Store::Direct, 0x4),
        (1, T_SLOT_VALUE, Store::Deref, 0x8),
        (1, T_SLOT_END, Store::Direct, 0xc),
        (2, T_SLOT_VALUE, Store::Deref, 0x10),
        (2, T_SLOT_END, Store::Direct, 0x14),
        (3, T_SLOT_VALUE, Store::Deref, 0x18),
        (4, T_SLOT_VALUE, Store::Deref, 0x1c),
        (5, T_SLOT_VALUE, Store::Deref, 0x20),
        (6, T_SLOT_VALUE, Store::Deref, 0x24),
        (7, T_SLOT_VALUE, Store::Deref, 0x28),
        (8, T_SLOT_VALUE, Store::Deref, 0x2c),
    ];
    for (track_index, slot, store, dst) in STEPS {
        let track =
            ssx3_game_replay::replaycache::call_in_seq_channel_get_track(c, this, track_index)?;
        let v = track_call(c, track, slot)?;
        let w = match store {
            Store::Deref => c.peek_at(&[v], |c| rd32(c, v)),
            Store::Direct => v,
        };
        wr32(c, out.wrapping_add(dst), w);
    }
    Ok(())
}

// --- The script objects' base transforms. ------------------------------------------------------

/// A script object's base transform (`+0x30`, by rows) and base rotations (`+0x70..+0x78`: x, y,
/// z), as the float bits the old bodies stored. Built in Rust and stored once: the camera's into
/// its typed [`ScriptObjCamera`](ssx3_game_base::script_engine::ScriptObjCamera), the rider's into
/// its `cScriptObjRider` base (guest RAM).
#[derive(Clone, Copy)]
struct BaseTransform {
    matrix: Mat,
    rot: [u32; 3],
}

impl BaseTransform {
    /// The identity matrix of the game and zero rotations.
    fn reset(c: &mut Cpu) -> Self {
        BaseTransform {
            matrix: rd_mat(c, IDENTITY),
            rot: [0; 3],
        }
    }

    /// Store into the typed script camera at `cam`.
    fn store_camera(&self, c: &mut Cpu, cam: u32) {
        let f = |w: u32| FpuF32(w).to_f32();
        with_script_obj_camera(c, cam, |o| {
            for (row, src) in o.base_transform.iter_mut().zip(self.matrix.chunks_exact(4)) {
                for (d, &w) in row.iter_mut().zip(src) {
                    *d = f(w);
                }
            }
            o.base_rot_x = f(self.rot[0]);
            o.base_rot_y = f(self.rot[1]);
            o.base_rot_z = f(self.rot[2]);
        });
    }

    /// Store into the raw script object at `this` (the rider's `cScriptObjRider` base).
    fn store_raw(&self, c: &mut Cpu, this: u32) {
        wr_mat(c, this.wrapping_add(O_MATRIX), &self.matrix);
        for (k, w) in [O_ROT_X, O_ROT_Y, O_ROT_Z].into_iter().zip(self.rot) {
            wr32(c, this.wrapping_add(k), w);
        }
    }
}

/// The rotations from a header's angles (degrees, times the radians literal `gp - k`): x from
/// `+0x1c`, y from `+0x18`, z from `+0x14`.
fn set_rotations(c: &mut Cpu, base: &mut BaseTransform, header: u32, deg2rad_off: u32) {
    let d2r = FpuF32(rd_gp_minus(c, deg2rad_off));
    for (field, dst) in [H_ANGLE_X, H_ANGLE_Y, H_ANGLE_Z]
        .into_iter()
        .zip(base.rot.iter_mut())
    {
        *dst = (fl(c, header.wrapping_add(field)) * d2r).0;
    }
}

/// `m = m * R(Z, -rz) * R(Y, ry) * R(X, rx)` for the angle bits `[rx, ry, rz]` (`rz` is negated);
/// `sc` is the scratch of `Math_SinCos`' pair.
fn rotate_zyx(c: &mut Cpu, m: &mut Mat, rot: [u32; 3], sc: u32) -> R<()> {
    for (angle, axis) in [(rot[2] ^ SIGN, AXIS_Z), (rot[1], AXIS_Y), (rot[0], AXIS_X)] {
        let r = rotation(c, angle, axis, sc)?;
        *m = mat_mul(m, &r);
    }
    Ok(())
}

/// The base transform of a script object from a header: the local matrix (the header's offset and
/// the rotations), the anchor pose `GetTargetPose(engine, anchor, owner object, ...)` and
/// `matrix = (translate(pos), rotations of the pose) * local`; the pose's angles are added to the
/// rotations. `header_obj` is the owner's object word the pose lookup takes. The caller has set the
/// rotations from the header (`set_rotations`). The pose comes back through lent guest memory (the
/// callee's out parameters).
fn base_transform(
    c: &mut Cpu,
    base: &mut BaseTransform,
    header: u32,
    anchor: u32,
    header_obj: u32,
) -> R<()> {
    let offset = [
        rd32(c, header.wrapping_add(H_OFFSET)),
        rd32(c, header.wrapping_add(H_OFFSET + 4)),
        rd32(c, header.wrapping_add(H_OFFSET + 8)),
        ONE,
    ];
    let mut local = rd_mat(c, IDENTITY);
    let row = vu_row(&local, offset);
    local[12..16].copy_from_slice(&row);
    lend(c, 0x40, |c, sb| -> R<()> {
        // The pair for `Math_SinCos`, the pose's position and its three angle words.
        let sc = sb;
        let pos = sb.wrapping_add(0x10);
        let (px, py, pz) = (
            sb.wrapping_add(0x20),
            sb.wrapping_add(0x24),
            sb.wrapping_add(0x28),
        );
        rotate_zyx(c, &mut local, base.rot, sc)?;
        let engine = script_engine(c);
        call(
            c,
            GET_TARGET_POSE,
            &[engine, anchor, header_obj, pos, px, py, pz],
        )?;
        let pv = rd_vec(c, pos);
        let pose = [rd32(c, px), rd32(c, py), rd32(c, pz)];
        let mut mat = base.matrix;
        let row = vu_row(&mat, pv);
        mat[12..16].copy_from_slice(&row);
        rotate_zyx(c, &mut mat, pose, sc)?;
        base.matrix = mat_mul(&mat, &local);
        for (r, d) in base.rot.iter_mut().zip(pose) {
            *r = (FpuF32(*r) + FpuF32(d)).0;
        }
        Ok(())
    })
}

/// `void RiderScriptObj_Activate(RiderScriptObj* self)` (0x27f9f8, `cScriptObjRider::
/// OnStartObjectUse`): activate the base script object (`self + 0xc`), then build the object's base
/// transform at `self + 0x30` from the rider's actor header (offset and angles in degrees,
/// converted to radians into `self + 0x70..0x78`) and the anchor pose of the header's anchor type,
/// and look up the animation and sound banks of the object's script header. The script entity
/// (`self + 0x8`, `cScriptEntity::mpEntity`) is a typed `cScriptPlayerEntity`; the object itself
/// (the rider's `cScriptObjRider` base) stays in guest RAM.
pub fn rider_script_obj_activate(c: &mut Cpu, this: u32) -> R<()> {
    crate::bxscriptengine::call_script_obj_activate(c, this.wrapping_add(O_BASE))?;
    let obj = rd32(c, this.wrapping_add(O_ENTITY));
    let mut base = BaseTransform::reset(c);
    let info = crate::ssxscriptengine_7::call_rider_get_params(c, obj)?;
    set_rotations(c, &mut base, info, GP_RIDER_DEG2RAD);
    let anchor = c.lb(info.wrapping_add(H_RIDER_ANCHOR)) as u32;
    let owner = read_script_player_entity(c, obj, |e| e.owner);
    base_transform(c, &mut base, info, anchor, owner)?;
    base.store_raw(c, this);
    let script = crate::ssxscriptengine_7::call_data_get_info(c, owner)?;
    let engine = script_engine(c);
    let bank = rd32(c, script.wrapping_add(0x1c));
    let anim = crate::ssxscriptengine_7::call_find_anim_bank(c, engine, bank)?;
    wr32(c, this.wrapping_add(O_ANIM_BANK), anim);
    let engine = script_engine(c);
    let bank = rd32(c, script.wrapping_add(0x1c));
    let sound = crate::ssxscriptengine_7::call_find_sound_bank(c, engine, bank)?;
    wr32(c, this.wrapping_add(O_SOUND_BANK), sound);
    Ok(())
}

/// One camera mode of the base transform (manual, target, subject): the header the params getter
/// gives, then the base transform of the header with its anchor type at `+0x20`; the entity's
/// player (`mpOwner`) is the pose lookup's object.
fn camera_mode(
    c: &mut Cpu,
    base: &mut BaseTransform,
    entity: u32,
    getter: u32,
    deg2rad_off: u32,
) -> R<()> {
    let header = gcall(c, getter, [entity])?;
    set_rotations(c, base, header, deg2rad_off);
    let anchor = c.lb(header.wrapping_add(H_CAM_ANCHOR)) as u32;
    let object = read_script_player_entity(c, entity, |e| e.owner);
    base_transform(c, base, header, anchor, object)
}

/// The algorithmic camera mode: the header's angles (`+0x10` x, `+0xc` y, `+0x8` z, degrees) as
/// the transform's rotations about Z (negated), Y and X.
fn camera_algorithmic(c: &mut Cpu, base: &mut BaseTransform, entity: u32) -> R<()> {
    let header = crate::ssxscriptengine_9::call_cam_get_params_27c6a0(c, entity)?;
    let d2r = FpuF32(rd_gp_minus(c, GP_ALGORITHMIC_DEG2RAD));
    for (field, dst) in [0x10, 0xc, 0x8].into_iter().zip(base.rot.iter_mut()) {
        *dst = (fl(c, header.wrapping_add(field)) * d2r).0;
    }
    lend(c, 0x10, |c, sc| {
        rotate_zyx(c, &mut base.matrix, base.rot, sc)
    })
}

/// `void ScriptObjCam_BuildMatrixFromScript(ScriptObjCam* cam, ScriptArg* arg)` (0x27d970,
/// `cScriptObjCamera_CalculateBaseTransform`): the typed script camera's base transform
/// (`mBaseTransform`) and rotations (`mBaseRotX/Y/Z`) from the params of the script entity
/// `arg + 8` (`cScriptEntity::mpEntity`, a `cScriptPlayerEntity`). The channel id selects the mode:
/// 0 manual, 1 target, 2 subject, 3 algorithmic (anything else leaves the identity and zero
/// rotations). The camera is written once, at the end.
pub fn script_obj_cam_build_matrix_from_script(c: &mut Cpu, this: u32, arg: u32) -> R<()> {
    let entity = rd32(c, arg.wrapping_add(8));
    let mut base = BaseTransform::reset(c);
    match ssx3_game_replay::replaycache::call_in_seq_channel_get_id(c, entity)? as i32 {
        0 => camera_mode(c, &mut base, entity, GET_MANUAL_PARAMS, GP_MANUAL_DEG2RAD)?,
        1 => camera_mode(c, &mut base, entity, GET_TARGET_PARAMS, GP_TARGET_DEG2RAD)?,
        2 => camera_mode(c, &mut base, entity, GET_SUBJECT_PARAMS, GP_SUBJECT_DEG2RAD)?,
        3 => camera_algorithmic(c, &mut base, entity)?,
        _ => {}
    }
    base.store_camera(c, this);
    Ok(())
}

// --- Script data and script start hooks. -------------------------------------------------------

/// `void ScriptEngine_OnDataAdded(ScriptEngine* engine, const char* ext, void* data, uint size,
/// int* kind, int* bank)` (0x2798c0): a data file was loaded; by its extension (three characters
/// compared with the literals "scr", "anm", "snd"):
/// - script: the bank list's `+0x1c` gets the engine's current attaching bank
///   (`mCurrAttachingBankNum`), `*kind = 0`, and the script is registered
///   (`RegisterScript(engine, data, list->+0x18)`);
/// - animation bank: `*kind = 1`, `*bank` the current bank, linked into the anim bank manager
///   (`engine + 0xa28`);
/// - sound bank: `*kind = 2`, `*bank` the current bank, linked into the sound bank manager
///   (`engine + 0xa38`, with `size`).
pub fn script_engine_on_data_added(
    c: &mut Cpu,
    this: u32,
    ext: u32,
    data: u32,
    size: u32,
    kind: u32,
    bank: u32,
) -> R<()> {
    if ssx3_game_seg::seg_316fb8::call_strncmp(c, EXT_SCRIPT, ext, 3)? == 0 {
        let list = crate::ssxscriptengine_7::call_data_get_bank_list(c, data)?;
        let current = attaching_bank(c, this);
        wr32(c, list.wrapping_add(0x1c), current);
        wr32(c, kind, 0);
        let registered = rd32(c, list.wrapping_add(0x18));
        crate::bxscriptengine::call_register_script(c, this, data, registered)?;
        return Ok(());
    }
    if ssx3_game_seg::seg_316fb8::call_strncmp(c, EXT_ANIM, ext, 3)? == 0 {
        let current = attaching_bank(c, this);
        wr32(c, kind, 1);
        wr32(c, bank, current);
        let banks = this.wrapping_add(ScriptEngine::ANIM_BANKS);
        crate::scanimmgr::call_add_bank(c, banks, current, data)?;
        return Ok(());
    }
    if ssx3_game_seg::seg_316fb8::call_strncmp(c, EXT_SOUND, ext, 3)? == 0 {
        let current = attaching_bank(c, this);
        wr32(c, kind, 2);
        wr32(c, bank, current);
        let banks = this.wrapping_add(ScriptEngine::SOUND_BANKS);
        crate::scsndmgr::call_add_bank(c, banks, current, data, size)?;
    }
    Ok(())
}

/// The engine's `mCurrAttachingBankNum`.
fn attaching_bank(c: &mut Cpu, engine: u32) -> u32 {
    read_script_engine(c, engine, |e| e.curr_attaching_bank_num as u32)
}

/// The choice slot of a script slot (`0x482608[slot]`, the byte sign-extended): -1 for none.
fn choice_slot(c: &mut Cpu, slot_byte: u32) -> u32 {
    rd32(c, SLOT_MAP.wrapping_add(slot_byte << 2))
}

/// `void ScriptEngine_v10(this, Script* script, int idx, int* players)` (0x279a70,
/// `cSSXScriptEngine::OnStartScript(cScriptPlayerMain*, int, void*)`): choose the variation of
/// every choice event of a script before it starts. Builds the 21 player flag words
/// (`EvalChoiceParams` into lent memory, then kept in Rust), then for each entity of the script
/// (the count in byte 1 of its system header, `mpSystemHeader`): type-5 entities pick randomly
/// among the options whose slot mask matches the flags (a used slot's flags are consumed), other
/// entities with at least two variations pick one at random (`BXrand`). Finally counts the script
/// in the master table (`mpMasterTable`, 12 bytes per script, the count at `+0`).
pub fn script_engine_v10(c: &mut Cpu, this: u32, script: u32, idx: u32, players: u32) -> R<()> {
    let mut flags = [0u32; 21];
    let p0 = rd32(c, players);
    let p1 = rd32(c, players.wrapping_add(4));
    let p2 = rd32(c, players.wrapping_add(8));
    lend(c, 0x60, |c, at| -> R<()> {
        call(c, EVAL_CHOICE_PARAMS, &[this, at, p0, p1, p2])?;
        for (k, f) in flags.iter_mut().enumerate() {
            *f = rd32(c, at.wrapping_add(4 * k as u32));
        }
        Ok(())
    })?;
    let mut all = flags.iter().fold(0, |a, f| a | f);
    let mut cands = [0u32; 32];
    let mut event = 0u32;
    loop {
        let header = read_script_player(c, script, |p| p.system_header);
        let events = c.lbu(header.wrapping_add(1)) as u32;
        if (event as i32) >= (events as i32) {
            break;
        }
        let ev = ssx3_game_replay::replaycache::call_a5_instance_get_channel(c, script, event)?;
        let id = ssx3_game_replay::replaycache::call_in_seq_channel_get_id(c, ev)?;
        let count = ssx3_game_replay::replaycache_6::call_channel_get_header_field4(c, ev)? as i32;
        if id == 5 {
            if count >= 2 {
                let mut m = 0usize;
                for k in 0..count as u32 {
                    let block =
                        crate::ssxscriptengine_9::call_get_key_block_27c960(c, ev, k, 0, 0)?;
                    let slot = c.lb(block) as u32;
                    let mask = c.lh(block.wrapping_add(2)) as u32;
                    let mapped = choice_slot(c, slot);
                    let have = match flag_index(mapped) {
                        None => all,
                        Some(i) => flag_word(&flags, i),
                    };
                    if mask == 0 || (mask & have) != 0 {
                        // More than 32 options overrun the old frame: a state the game never
                        // reaches (a choice track has a handful), kept to the 32 slots.
                        if let Some(w) = cands.get_mut(m) {
                            *w = k;
                        }
                        m += 1;
                    }
                }
                if m > 0 {
                    let r = gcall(c, BXRAND, NO_ARGS)?;
                    let cand = cands[(r % m as u32) as usize % cands.len()];
                    ssx3_game_replay::replaycache::call_channel_select_block(c, ev, cand)?;
                    let params = crate::ssxscriptengine_7::call_rider_get_params(c, ev)?;
                    let slot = c.lb(params) as u32;
                    if let Some(i) = flag_index(choice_slot(c, slot)) {
                        let used = flag_word(&flags, i);
                        if let Some(f) = flags.get_mut(i) {
                            *f = 0;
                        }
                        all &= !used;
                    }
                }
            }
        } else if count >= 2 {
            let r = gcall(c, BXRAND, NO_ARGS)?;
            ssx3_game_replay::replaycache::call_channel_select_block(c, ev, r % count as u32)?;
        }
        event += 1;
    }
    let table = read_script_engine(c, this, |e| e.master_table);
    let entry = idx.wrapping_mul(12).wrapping_add(table);
    let n = rd32(c, entry).wrapping_add(1);
    wr32(c, entry, n);
    Ok(())
}

/// The flag word a mapped choice slot names (none for a negative slot).
fn flag_index(mapped: u32) -> Option<usize> {
    ((mapped as i32) >= 0).then_some(mapped as usize)
}

/// Flag word `i`; a slot past the 21 words has no flags (the game's map holds -1..14).
fn flag_word(flags: &[u32; 21], i: usize) -> u32 {
    flags.get(i).copied().unwrap_or(0)
}

/// `int ScriptEngine_v02(ScriptEngine* engine, ScriptObj* obj)` (0x279d00): add a script object to
/// the engine (`AddScriptObj`) and hook it up by its type word (`+0`, the raw cScriptObject
/// header): a type-1 object (a typed script camera) is added to its view's camera manager
/// (`engine + 0x6d0 + mViewIndex * 0x120`, `ScriptViewObj_AddCam`), a type-2 object asks its owner
/// (vtable slot 9) for a view and has its transition set
/// (`ScriptViewObj_SetTransition(engine + 0x6d0 + view * 0x120, obj)`). Gives the new object's index.
pub fn script_engine_v02(c: &mut Cpu, this: u32, obj: u32) -> R<u32> {
    let index = crate::ssxscriptengine_4::call_add_script_obj(c, this, obj)?;
    let kind = rd32(c, obj);
    if kind == 1 {
        let view = read_script_obj_camera(c, obj, |o| o.view_index as u32);
        let at = view
            .wrapping_mul(VIEW_SIZE)
            .wrapping_add(E_VIEWS)
            .wrapping_add(this);
        crate::ssxscriptengine_5::call_view_add_cam(c, at, obj)?;
    } else if kind == 2 {
        let view = gvcall(c, obj, 0xc, 9, &[])?;
        let at = view
            .wrapping_mul(VIEW_SIZE)
            .wrapping_add(E_VIEWS)
            .wrapping_add(this);
        crate::ssxscriptengine_5::call_view_set_transition(c, at, obj)?;
    }
    Ok(index)
}

/// `bool ScriptEngine_v04(ScriptEngine* engine, int index, int process)` (0x279e50, `IsObjInUseBy
/// Player`): the script object at `index` forwarded by its type word: type 1 (a camera object) to
/// `ScriptObjCam_IsBoundToProcess(obj, process)`, type 2 to `ScriptObjCam_HasBinding(obj,
/// process)`, anything else to `ScriptEngine_IsObjBoundToProcess(engine, index, process)`.
pub fn script_engine_v04(c: &mut Cpu, this: u32, index: u32, process: u32) -> R<u32> {
    let obj = crate::ssxscriptengine_4::call_get_script_obj(c, this, index)?;
    let kind = rd32(c, obj);
    if kind == 1 {
        crate::ssxscriptengine_5::call_cam_is_bound(c, obj, process)
    } else if kind == 2 {
        crate::bxscriptengine::call_cam_has_binding(c, obj, process)
    } else {
        call_is_obj_bound_to_process(c, this, index, process)
    }
}

// --- Bindings. ---------------------------------------------------------------------------------

/// `bool ScriptEngine_IsObjBoundToProcess(ScriptEngine* self, int idx, int process)` (0x27d210,
/// `cScriptDatabaseObject::IsObjInUseByPlayer`): asks the object `mpObjectDatabase[idx]` (vtable
/// slot 6: how many bindings it has) and checks each binding (slot 7, `binding[1]`) with
/// `ScriptEngine_BindingHasProcess`; true when one is bound to `process`. An index past the 20
/// objects (never passed) reads the engine word it lands on.
pub fn script_engine_is_obj_bound_to_process(
    c: &mut Cpu,
    this: u32,
    idx: u32,
    process: u32,
) -> R<u32> {
    let typed = read_script_engine(c, this, |e| e.object_database.get(idx as usize).copied());
    let obj = match typed {
        Some(obj) => obj,
        None => peek32(c, this.wrapping_add(idx << 2)),
    };
    let count = gvcall(c, obj, 0xc, 6, &[])? as i32;
    if count > 0 {
        for i in 0..count as u32 {
            let binding = gvcall(c, obj, 0xc, 7, &[i])?;
            let key = rd32(c, binding.wrapping_add(4));
            if crate::ssxscriptengine_4::call_binding_has_process(c, this, key, process)? != 0 {
                return Ok(1);
            }
        }
    }
    Ok(0)
}

/// `int ScriptEngine_AddBinding(ScriptEngine* engine, int key, Binding* binding)` (0x27d330,
/// `cScriptDatabaseObject::AddEntity(int objID, cScriptEntity*)`): put the entity into the first
/// free of the 30 records (`mEntityDatabase`: `pEntity`, `objID`), write the record index into the
/// entity's `mDBID` (`binding + 4`, raw) and give it (30 when full).
pub fn script_engine_add_binding(c: &mut Cpu, this: u32, key: u32, binding: u32) -> u32 {
    let (slot, count) = with_script_engine(c, this, |e| {
        let count = e.entity_database.len() as u32;
        let free = e.entity_database.iter().position(|r| r.entity == 0);
        if let Some(i) = free {
            let r = &mut e.entity_database[i];
            r.obj_id = key as i32;
            r.entity = binding;
        }
        (free.map(|i| i as u32), count)
    });
    match slot {
        Some(i) => {
            wr32(c, binding.wrapping_add(4), i);
            i
        }
        None => count,
    }
}

/// The camera manager (`cScriptObjCameraManager`): the nine entity cameras (`mEntityCameras` at
/// `+0x1c`, `0x14` bytes each, the subtype at `+0xc`: raw, generic entity code), the two camera
/// objects (`mpCameraObjects` at `+0xd0`) and the camera of each track (`mAttachedCameraObject` at
/// `+0xdc`, negative for none). A camera object is in use while its raw `mInUse` (`+8`) is
/// positive.
const V_ENTRIES: u32 = 0x1c;
const V_ENTRY_COUNT: u32 = 9;
const V_ENTRY_SIZE: u32 = 0x14;
const V_ENTRY_ID: u32 = 0xc;
const V_RIGS: u32 = 0xd0;
const V_CHANNELS: u32 = 0xdc;
const RIG_BUSY: u32 = 0x8;
/// The animation id that unbinds the channel.
const ANIM_UNBIND: u32 = 9;

/// `mAttachedCameraObject[ch]` of the camera manager `mgr`; a track past the two (never passed)
/// reads the manager's word it lands on.
fn attached_camera(c: &mut Cpu, mgr: u32, ch: u32) -> u32 {
    let typed = read_cam_mgr(c, mgr, |m| {
        m.attached_camera_object.get(ch as usize).copied()
    });
    match typed {
        Some(v) => v as u32,
        None => peek32(c, mgr.wrapping_add(ch << 2).wrapping_add(V_CHANNELS)),
    }
}

/// Set `mAttachedCameraObject[ch]` (a track past the two writes the word it lands on).
fn set_attached_camera(c: &mut Cpu, mgr: u32, ch: u32, v: u32) {
    let set = with_cam_mgr(c, mgr, |m| {
        match m.attached_camera_object.get_mut(ch as usize) {
            Some(w) => {
                *w = v as i32;
                true
            }
            None => false,
        }
    });
    if !set {
        lend32(c, mgr.wrapping_add(ch << 2).wrapping_add(V_CHANNELS), v);
    }
}

/// `mpCameraObjects[slot]` (a slot past the two reads the word it lands on).
fn camera_object(c: &mut Cpu, mgr: u32, slot: u32) -> u32 {
    match read_cam_mgr(c, mgr, |m| m.camera_objects.get(slot as usize).copied()) {
        Some(v) => v,
        None => peek32(
            c,
            mgr.wrapping_add(V_RIGS).wrapping_add(slot.wrapping_shl(2)),
        ),
    }
}

/// `void ScriptViewObj_BindCamSlot(ScriptViewObj* self, int ch, int anim)` (0x281ac8,
/// `cScriptObjCameraManager::SetupCameraObject`): bind the script camera animation `anim` to a
/// camera object for track `ch`. The track's camera is `mAttachedCameraObject[ch]`; when unset
/// (negative) the first of the two camera objects that exists and is not in use (`mInUse <= 0`) is
/// taken, unless `anim == 9` (unbind) or none is free. With `anim == 9` the camera is unbound
/// (`SetBinding(camera, 0)`) and the track set back to -1. A camera whose entity
/// (`mpCameraEntity`) does not already play `anim` gets the first of the nine entity cameras that
/// is playing (`ScriptBinding_IsBound`) and has that subtype (`ScriptObjCam_SetBinding(camera,
/// entry)`); the track then names the camera.
pub fn script_view_obj_bind_cam_slot(c: &mut Cpu, this: u32, ch: u32, anim: u32) -> R<()> {
    let mut slot = attached_camera(c, this, ch);
    if (slot as i32) < 0 {
        if anim == ANIM_UNBIND {
            return Ok(());
        }
        let cameras = read_cam_mgr(c, this, |m| m.camera_objects);
        for (i, camera) in (0u32..).zip(cameras) {
            if camera != 0 && (rd32(c, camera.wrapping_add(RIG_BUSY)) as i32) <= 0 {
                slot = i;
                break;
            }
        }
        if (slot as i32) < 0 {
            return Ok(());
        }
    }
    if anim == ANIM_UNBIND {
        let camera = camera_object(c, this, slot);
        crate::ssxscriptengine_4::call_cam_set_binding(c, camera, 0)?;
        set_attached_camera(c, this, ch, u32::MAX);
        return Ok(());
    }
    let camera = camera_object(c, this, slot);
    let bound = read_script_obj_camera(c, camera, |o| o.camera_entity);
    if bound != 0 && rd32(c, bound.wrapping_add(V_ENTRY_ID)) == anim {
        set_attached_camera(c, this, ch, slot);
        return Ok(());
    }
    for i in 0..V_ENTRY_COUNT {
        let entry = this.wrapping_add(V_ENTRIES + V_ENTRY_SIZE * i);
        if crate::bxscriptengine::call_binding_is_bound(c, entry)? == 0 {
            continue;
        }
        if rd32(c, entry.wrapping_add(V_ENTRY_ID)) != anim {
            continue;
        }
        let camera = camera_object(c, this, slot);
        crate::ssxscriptengine_4::call_cam_set_binding(c, camera, entry)?;
        set_attached_camera(c, this, ch, slot);
        return Ok(());
    }
    Ok(())
}

// --- Adapters. ---------------------------------------------------------------------------------

fn a_script_db_dtor(c: &mut Cpu) {
    adapt(c, e_script_db_dtor)
}

fn e_script_db_dtor(c: &mut Cpu, a: &Args) -> Done {
    script_engine_script_db_dtor(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_update_sounds(c: &mut Cpu) {
    adapt(c, e_update_sounds)
}

fn e_update_sounds(c: &mut Cpu, a: &Args) -> Done {
    script_audio_obj_update_sounds(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_poll_async_loads(c: &mut Cpu) {
    adapt(c, e_poll_async_loads)
}

fn e_poll_async_loads(c: &mut Cpu, a: &Args) -> Done {
    script_engine_poll_async_loads(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_toggle_movie_pause(c: &mut Cpu) {
    adapt(c, e_toggle_movie_pause)
}

fn e_toggle_movie_pause(c: &mut Cpu, a: &Args) -> Done {
    script_engine_toggle_movie_pause(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_is_hud_allowed(c: &mut Cpu) {
    adapt(c, e_is_hud_allowed)
}

fn e_is_hud_allowed(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(script_engine_is_hud_allowed(c, a.w(0))?))
}

fn a_get_target_pose(c: &mut Cpu) {
    adapt(c, e_get_target_pose)
}

fn e_get_target_pose(c: &mut Cpu, a: &Args) -> Done {
    script_engine_get_target_pose(c, a.w(0), a.w(1), a.w(2), a.w(3), a.w(4), a.w(5), a.w(6))?;
    Ok(Out::VOID)
}

fn a_rider_read_fields(c: &mut Cpu) {
    adapt(c, e_rider_read_fields)
}

fn e_rider_read_fields(c: &mut Cpu, a: &Args) -> Done {
    script_rider_read_fields(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_build_matrix(c: &mut Cpu) {
    adapt(c, e_build_matrix)
}

fn e_build_matrix(c: &mut Cpu, a: &Args) -> Done {
    script_obj_cam_build_matrix_from_script(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_rider_activate(c: &mut Cpu) {
    adapt(c, e_rider_activate)
}

fn e_rider_activate(c: &mut Cpu, a: &Args) -> Done {
    rider_script_obj_activate(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_on_data_added(c: &mut Cpu) {
    adapt(c, e_on_data_added)
}

fn e_on_data_added(c: &mut Cpu, a: &Args) -> Done {
    script_engine_on_data_added(c, a.w(0), a.w(1), a.w(2), a.w(3), a.w(4), a.w(5))?;
    Ok(Out::VOID)
}

fn a_v10(c: &mut Cpu) {
    adapt(c, e_v10)
}

fn e_v10(c: &mut Cpu, a: &Args) -> Done {
    script_engine_v10(c, a.w(0), a.w(1), a.w(2), a.w(3))?;
    Ok(Out::VOID)
}

fn a_v02(c: &mut Cpu) {
    adapt(c, e_v02)
}

fn e_v02(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(script_engine_v02(c, a.w(0), a.w(1))?))
}

fn a_v04(c: &mut Cpu) {
    adapt(c, e_v04)
}

fn e_v04(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(script_engine_v04(c, a.w(0), a.w(1), a.w(2))?))
}

fn a_get_target_object(c: &mut Cpu) {
    adapt(c, e_get_target_object)
}

fn e_get_target_object(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(script_engine_get_target_object(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
    )?))
}

fn a_get_rider_path_pose(c: &mut Cpu) {
    adapt(c, e_get_rider_path_pose)
}

fn e_get_rider_path_pose(c: &mut Cpu, a: &Args) -> Done {
    script_engine_get_rider_path_pose(c, a.w(0), a.w(1), a.w(2), a.w(3), a.w(4), a.w(5))?;
    Ok(Out::VOID)
}

fn a_get_locator_pose(c: &mut Cpu) {
    adapt(c, e_get_locator_pose)
}

fn e_get_locator_pose(c: &mut Cpu, a: &Args) -> Done {
    script_engine_get_locator_pose(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
        a.w(3),
        a.w(4),
        a.w(5),
        a.w(6),
        a.w(7),
    )?;
    Ok(Out::VOID)
}

fn a_cam_get_target_params(c: &mut Cpu) {
    adapt(c, e_cam_get_target_params)
}

fn e_cam_get_target_params(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(script_cam_get_target_params(c, a.w(0))))
}

fn a_is_obj_bound_to_process(c: &mut Cpu) {
    adapt(c, e_is_obj_bound_to_process)
}

fn e_is_obj_bound_to_process(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(script_engine_is_obj_bound_to_process(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
    )?))
}

fn a_add_binding(c: &mut Cpu) {
    adapt(c, e_add_binding)
}

fn e_add_binding(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(script_engine_add_binding(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
    )))
}

fn a_bind_cam_slot(c: &mut Cpu) {
    adapt(c, e_bind_cam_slot)
}

fn e_bind_cam_slot(c: &mut Cpu, a: &Args) -> Done {
    script_view_obj_bind_cam_slot(c, a.w(0), a.w(1), a.w(2))?;
    Ok(Out::VOID)
}

/// The replacements of this unit: (address, adapter, name).
/// ScriptEngine_PollAsyncLoads called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_poll_async_loads(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00278918;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_poll_async_loads)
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
        let ra = c.g[RA][0];
        let r = script_engine_poll_async_loads(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptEngine_GetTargetObject called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_get_target_object(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00279f18;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_get_target_object)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, x2 as u64, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = script_engine_get_target_object(c, x0, x1, x2);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptEngine_IsObjBoundToProcess called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_is_obj_bound_to_process(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0027d210;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_is_obj_bound_to_process)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, x2 as u64, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = script_engine_is_obj_bound_to_process(c, x0, x1, x2);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptEngine_AddBinding called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_add_binding(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0027d330;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_add_binding)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, x2 as u64, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let v = script_engine_add_binding(c, x0, x1, x2);
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptObjCam_BuildMatrixFromScript called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_build_matrix(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0027d970;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_build_matrix)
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
        let r = script_obj_cam_build_matrix_from_script(c, x0, x1);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptViewObj_BindCamSlot called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_bind_cam_slot(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00281ac8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_bind_cam_slot)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, x2 as u64, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = script_view_obj_bind_cam_slot(c, x0, x1, x2);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptAudioObj_UpdateSounds called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_update_sounds(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00280640;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_update_sounds)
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
        let ra = c.g[RA][0];
        let r = script_audio_obj_update_sounds(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptEngine_ScriptDbDtor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_script_db_dtor(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00281ed8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_script_db_dtor)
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
        let r = script_engine_script_db_dtor(c, x0, x1);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0028_1ed8, a_script_db_dtor, "ScriptEngine_ScriptDbDtor"),
    (0x0028_0640, a_update_sounds, "ScriptAudioObj_UpdateSounds"),
    (
        0x0027_8918,
        a_poll_async_loads,
        "ScriptEngine_PollAsyncLoads",
    ),
    (
        0x0027_89c0,
        a_toggle_movie_pause,
        "ScriptEngine_ToggleMoviePause",
    ),
    (0x0027_92e0, a_is_hud_allowed, "ScriptEngine_IsHUDAllowed"),
    (0x0027_a0d8, a_get_target_pose, "ScriptEngine_GetTargetPose"),
    (0x0027_c9b0, a_rider_read_fields, "ScriptRider_ReadFields"),
    (
        0x0027_d970,
        a_build_matrix,
        "ScriptObjCam_BuildMatrixFromScript",
    ),
    (0x0027_f9f8, a_rider_activate, "RiderScriptObj_Activate"),
    (0x0027_98c0, a_on_data_added, "ScriptEngine_OnDataAdded"),
    (0x0027_9a70, a_v10, "ScriptEngine_v10"),
    (0x0027_9d00, a_v02, "ScriptEngine_v02"),
    (0x0027_9e50, a_v04, "ScriptEngine_v04"),
    (
        0x0027_9f18,
        a_get_target_object,
        "ScriptEngine_GetTargetObject",
    ),
    (
        0x0027_b750,
        a_get_rider_path_pose,
        "ScriptEngine_GetRiderPathPose",
    ),
    (
        0x0027_bb08,
        a_get_locator_pose,
        "ScriptEngine_GetLocatorPose",
    ),
    (
        0x0027_c2a8,
        a_cam_get_target_params,
        "ScriptCam_GetTargetParams",
    ),
    (
        0x0027_d210,
        a_is_obj_bound_to_process,
        "ScriptEngine_IsObjBoundToProcess",
    ),
    (0x0027_d330, a_add_binding, "ScriptEngine_AddBinding"),
    (0x0028_1ac8, a_bind_cam_slot, "ScriptViewObj_BindCamSlot"),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, Map, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng, SP, adopt_stale, hold_live, put_words};
    use ssx3_game_base::inseq_state::{
        NODE_PLAYER, ScriptChannelSpline, ScriptMainNode, ScriptPlayerEntity,
    };
    use ssx3_game_base::script_engine::{
        GP_SCRIPT_ENGINE, ScriptBankInfo, ScriptObjCamMgr, ScriptObjCamera, ScriptObjEvent,
    };
    use ssx3_game_base::vbase::VbPtr;
    use ssx3_game_base::world::World;

    const GP_WORLD: u32 = 0x16c8;
    const GP_ENGINE: u32 = GP_SCRIPT_ENGINE;
    /// The offsets the fixtures write raw (the typed side reads them through the views): the
    /// engine's playing NIS list, no-skip frames, NIS lists, filter handle, async count, bank slot
    /// 0's async handle (the slots 0x10 apart), master table and entity records (`pEntity` first);
    /// the event object's sounds (handle, end request) and speech-end flag; a script camera's
    /// entity.
    const E_LIST: u32 = 0x550;
    const E_SKIP_DELAY: u32 = 0x554;
    const E_LISTS: u32 = 0x54c;
    const E_FILTER: u32 = 0x538;
    const E_PENDING: u32 = 0x620;
    const E_BANKS: u32 = 0x630;
    const BANK_SLOT_SIZE: u32 = 0x10;
    const BANK_SLOTS: u32 = 10;
    const E_COUNTS: u32 = 0x530;
    const E_BINDINGS: u32 = 0x50;
    const BINDING_SIZE: u32 = 0x14;
    const BINDING_COUNT: u32 = 30;
    const A_TRIGGERS: u32 = 0xbc;
    const TRIGGER_SIZE: u32 = 0xc;
    const TRIGGER_ID: u32 = 0x0;
    const TRIGGER_STOP: u32 = 0x4;
    const A_SPEECH_PENDING: u32 = 0xf4;
    const RIG_ENTRY: u32 = 0x14;

    /// Half the seeds adopt the typed objects (after the fixture's last raw write).
    fn half(r: &mut Rng) -> bool {
        r.next_u32() % 2 == 0
    }

    const SEEDS: u32 = 300;
    /// Where the wrappers store `v0`.
    const RES: u32 = DATA + 0x5640;
    /// This file's gate word of the fake callees (the real bodies run when it is off) and the words
    /// that steer them: the call counter, the seed, the answers of the two virtual call targets,
    /// the track and object answers and the six ids `InSeq_ChannelGetId` answers from.
    const GATE: u32 = DATA + 0x5600;
    const COUNTER: u32 = GATE + 4;
    const SALT: u32 = GATE + 8;
    const ANS_VCALL: u32 = GATE + 0xc;
    const ANS_VCALL2: u32 = GATE + 0x10;
    const ANS_TRACK: u32 = GATE + 0x14;
    const ANS_OBJ: u32 = GATE + 0x18;
    const ID_TABLE: u32 = GATE + 0x20;
    const MAGIC: u32 = 0x5e06_0006;

    /// The fixtures live in `DATA + 0xb000 ..`: each test lays its own structures out from `F`; the
    /// answers of the fakes sit above them: the instance script, the audio system, the path marker,
    /// the location and a pool of eight random cells (the header and parameter blocks the fakes give
    /// out).
    const F: u32 = DATA + 0xb000;
    const LOCATION: u32 = DATA + 0xba70;
    const MARKER: u32 = DATA + 0xba80;
    const INSTANCE: u32 = DATA + 0xbac0;
    const AUDIO: u32 = DATA + 0xbae0;
    const POOL: u32 = DATA + 0xbc00;
    const POOL_CELLS: u32 = 8;
    /// The vtable method target of the second virtual call.
    const FAKE2: u32 = fakes::FAKE + 4;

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

    /// Argument registers as the compiled caller leaves 32-bit values (sign-extended); the others
    /// are zero.
    fn args(c: &mut Cpu, a: &[u32]) {
        for (i, reg) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().enumerate() {
            c.g[reg][0] = sx(a.get(i).copied().unwrap_or(0));
        }
    }

    fn pick(r: &mut Rng, of: &[u32]) -> u32 {
        of[r.next_u32() as usize % of.len()]
    }

    /// `words` edge-case floats from `at`.
    fn edges(c: &mut Cpu, r: &mut Rng, at: u32, words: u32) {
        for w in 0..words {
            let v = r.edge_f32();
            put32(c, at + 4 * w, v);
        }
    }

    /// `words` random words from `at`.
    fn noise(c: &mut Cpu, r: &mut Rng, at: u32, words: u32) {
        for w in 0..words {
            let v = r.next_u32();
            put32(c, at + 4 * w, v);
        }
    }

    /// A finite normal float from random bits (what a fake float answer is made of).
    fn nf(x: u64) -> u32 {
        0x3f00_0000 | (x as u32 & 0x007f_ffff) | (((x >> 40) as u32 & 1) << 31)
    }

    /// The pool of cells the fakes hand out as headers and parameter blocks: floats everywhere,
    /// byte 0 a small slot (0..7), byte 1 an anchor type, the halfword at `+2` a mask.
    fn pool(c: &mut Cpu, r: &mut Rng) {
        for cell in 0..POOL_CELLS {
            let at = POOL + 0x40 * cell;
            edges(c, r, at, 16);
            c.bus.write8(at, (r.next_u32() % 8) as u8);
            c.bus.write8(at + 1, (r.next_u32() % 64) as u8);
            let rnd = r.next_u32() & 0xffff;
            let mask = pick(r, &[0, 1, 2, 4, 0xff, 0x8001, rnd]);
            c.bus.write16(at + 2, mask as u16);
        }
    }

    /// The game's constants the transforms read: the identity matrix and the axes (random floats,
    /// so the products are not trivial), the radian literals and the atan and pitch literals.
    fn constants(c: &mut Cpu, r: &mut Rng) {
        edges(c, r, IDENTITY, 16);
        edges(c, r, AXIS_X, 12);
        let gp = GAME_GP;
        for k in [
            GP_RIDER_DEG2RAD,
            GP_MANUAL_DEG2RAD,
            GP_TARGET_DEG2RAD,
            GP_SUBJECT_DEG2RAD,
            GP_ALGORITHMIC_DEG2RAD,
        ] {
            let v = nf(r.next_u32() as u64);
            put32(c, gp - k, v);
        }
        for k in 0..20u32 {
            let v = nf(r.next_u32() as u64);
            put32(c, gp - 0x47ec + 4 * k, v);
        }
    }

    /// What a fake callee answers: from a hash of the call index, the seed and the target (both
    /// sides make the same calls in the same order), shaped for what the caller does with it
    /// (pointers into the fixtures, small counts, bits), and the words it writes through its
    /// pointer arguments.
    fn fake_answer(c: &mut Cpu, addr: u32) {
        let n = c.bus.read32(COUNTER);
        c.bus.write32(COUNTER, n + 1);
        let salt = c.bus.read32(SALT);
        let h = fakes::mix(((n as u64) << 32) ^ addr as u64 ^ ((salt as u64) << 40) ^ salt as u64);
        let bit = |k: u32| ((h >> k) & 1) as u32;
        let cell = POOL + 0x40 * ((h >> 16) as u32 % POOL_CELLS);
        let a0 = c.g[A0][0] as u32;
        let a1 = c.g[A1][0] as u32;
        let a2 = c.g[A2][0] as u32;
        let a3 = c.g[A3][0] as u32;
        let t0 = c.g[T0][0] as u32;
        let t1 = c.g[T1][0] as u32;
        let t2 = c.g[T2][0] as u32;
        let mut v0 = cell;
        match addr {
            AUDIO_GET_INSTANCE => v0 = AUDIO,
            BANK_MONITOR_FIND_INSTANCE
            | ASYNC_FILE_IS_DONE
            | SPEECH_IS_INSTANCE_READY
            | LIST_CAN_SKIP
            | BINDING_HAS_PROCESS
            | BINDING_IS_BOUND => v0 = bit(41),
            GROUND_HEIGHT => {
                v0 = bit(41);
                for k in 0..4u64 {
                    c.bus.write32(a2 + 4 * k as u32, nf(fakes::mix(h + k)));
                }
            }
            LIST_GET_PLAY_STATUS => v0 = [3, 0, 1, 2][(h >> 20) as usize & 3],
            GET_TARGET_OBJECT => v0 = if bit(24) == 1 { cell } else { 0 },
            GET_INSTANCE_SCRIPT => v0 = INSTANCE,
            SCRIPT_DATA_GET_INFO => v0 = POOL,
            GET_LOCATOR_POSE => {
                for k in 0..4u64 {
                    c.bus.write32(a2 + 4 * k as u32, nf(fakes::mix(h + k)));
                }
            }
            GET_TARGET_POSE => {
                for k in 0..4u64 {
                    c.bus.write32(a3 + 4 * k as u32, nf(fakes::mix(h + k)));
                }
                for (k, p) in [t0, t1, t2].into_iter().enumerate() {
                    c.bus.write32(p, nf(fakes::mix(h + 8 + k as u64)));
                }
            }
            CHANNEL_GET_TRACK => v0 = c.bus.read32(ANS_TRACK),
            CHANNEL_GET_ID => v0 = c.bus.read32(ID_TABLE + 4 * ((h >> 8) as u32 % 6)),
            INSEQ_CHANNEL_HEADER_FIELD4 => v0 = (h >> 12) as u32 % 5,
            EVAL_CHOICE_PARAMS => {
                for k in 0..21u64 {
                    let w = if bit(50 + (k as u32 % 8)) == 1 {
                        fakes::mix(h + 100 + k) as u32
                    } else {
                        0
                    };
                    c.bus.write32(a1 + 4 * k as u32, w);
                }
            }
            BXRAND => v0 = (h >> 8) as u32,
            MATH_SIN_COS => {
                let x = fakes::mix(h ^ c.f[12] as u64);
                c.bus.write32(a0, nf(x));
                c.bus.write32(a1, nf(x >> 20));
            }
            MATH_ATAN | MATH_PITCH => {
                c.f[0] = nf(fakes::mix(h ^ c.f[12] as u64));
            }
            GET_SCRIPT_OBJ => v0 = c.bus.read32(ANS_OBJ),
            PATH_DATA_FIND_MARKER => v0 = MARKER,
            BE_GET_LOCATION => v0 = LOCATION,
            STRNCMP => v0 = bit(33),
            _ => {}
        }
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
                c.bus.write32(ANS_VCALL2, 0);
                c.bus.write32(ANS_TRACK, 0);
                c.bus.write32(ANS_OBJ, 0);
                for (k, id) in [5u32, 5, 5, 0, 1, 2].into_iter().enumerate() {
                    c.bus.write32(ID_TABLE + 4 * k as u32, id);
                }
            }
        };
    }

    gate_fakes! {
        (fk_destroy_script_database, PV_DESTROY_SCRIPT_DATABASE, DESTROY_SCRIPT_DATABASE, ssx3_ee::s07::OVERRIDE_00282020, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_obj_table_dtor, PV_OBJ_TABLE_DTOR, OBJ_TABLE_DTOR, ssx3_ee::s07::OVERRIDE_0027CE58, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_audio_get_instance, PV_AUDIO_GET_INSTANCE, AUDIO_GET_INSTANCE, ssx3_ee::s07::OVERRIDE_0028B180, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_bank_monitor_stop_handle, PV_BANK_MONITOR_STOP_HANDLE, BANK_MONITOR_STOP_HANDLE, ssx3_ee::s08::OVERRIDE_002AD5F0, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_bank_monitor_find_instance, PV_BANK_MONITOR_FIND_INSTANCE, BANK_MONITOR_FIND_INSTANCE, ssx3_ee::s08::OVERRIDE_002AD550, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_speech_is_instance_ready, PV_SPEECH_IS_INSTANCE_READY, SPEECH_IS_INSTANCE_READY, ssx3_ee::s08::OVERRIDE_002B0E28, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_list_skip, PV_LIST_SKIP, LIST_SKIP, ssx3_ee::s07::OVERRIDE_00279070, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_async_file_is_done, PV_ASYNC_FILE_IS_DONE, ASYNC_FILE_IS_DONE, ssx3_ee::s14::OVERRIDE_003DF980, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_on_filter_loaded, PV_ON_FILTER_LOADED, ON_FILTER_LOADED, ssx3_ee::s07::OVERRIDE_0027B6B0, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_on_bank_loaded, PV_ON_BANK_LOADED, ON_BANK_LOADED, ssx3_ee::s07::OVERRIDE_0027B5D8, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_movie_toggle_pause, PV_MOVIE_TOGGLE_PAUSE, MOVIE_TOGGLE_PAUSE, ssx3_ee::s07::OVERRIDE_00283AF8, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_list_can_skip, PV_LIST_CAN_SKIP, LIST_CAN_SKIP, ssx3_ee::s07::OVERRIDE_00277060, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_list_get_play_status, PV_LIST_GET_PLAY_STATUS, LIST_GET_PLAY_STATUS, ssx3_ee::s07::OVERRIDE_00276BD8, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_get_target_object, PV_GET_TARGET_OBJECT, GET_TARGET_OBJECT, ssx3_ee::s07::OVERRIDE_00279F18, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_get_rider_pose, PV_GET_RIDER_POSE, GET_RIDER_POSE, ssx3_ee::s07::OVERRIDE_0027B948, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_get_rider_path_pose, PV_GET_RIDER_PATH_POSE, GET_RIDER_PATH_POSE, ssx3_ee::s07::OVERRIDE_0027B750, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_get_locator_pose, PV_GET_LOCATOR_POSE, GET_LOCATOR_POSE, ssx3_ee::s07::OVERRIDE_0027BB08, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_get_target_pose, PV_GET_TARGET_POSE, GET_TARGET_POSE, ssx3_ee::s07::OVERRIDE_0027A0D8, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_script_data_get_info, PV_SCRIPT_DATA_GET_INFO, SCRIPT_DATA_GET_INFO, ssx3_ee::s07::OVERRIDE_0027C070, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_ground_height, PV_GROUND_HEIGHT, GROUND_HEIGHT, ssx3_ee::s11::OVERRIDE_003369D8, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_channel_get_track, PV_CHANNEL_GET_TRACK, CHANNEL_GET_TRACK, ssx3_ee::s07::OVERRIDE_002742C8, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_channel_get_id, PV_CHANNEL_GET_ID, CHANNEL_GET_ID, ssx3_ee::s07::OVERRIDE_002743C8, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_get_manual_params, PV_GET_MANUAL_PARAMS, GET_MANUAL_PARAMS, ssx3_ee::s07::OVERRIDE_0027C098, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_get_target_params, PV_GET_TARGET_PARAMS, GET_TARGET_PARAMS, ssx3_ee::s07::OVERRIDE_0027C2A8, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_get_subject_params, PV_GET_SUBJECT_PARAMS, GET_SUBJECT_PARAMS, ssx3_ee::s07::OVERRIDE_0027C4B8, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_get_algorithmic_params, PV_GET_ALGORITHMIC_PARAMS, GET_ALGORITHMIC_PARAMS, ssx3_ee::s07::OVERRIDE_0027C6A0, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_math_sin_cos, PV_MATH_SIN_COS, MATH_SIN_COS, ssx3_ee::s10::OVERRIDE_0031BE50, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_math_atan, PV_MATH_ATAN, MATH_ATAN, ssx3_ee::s10::OVERRIDE_0031C228, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_math_pitch, PV_MATH_PITCH, MATH_PITCH, ssx3_ee::s10::OVERRIDE_0031C128, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_script_obj_activate, PV_SCRIPT_OBJ_ACTIVATE, SCRIPT_OBJ_ACTIVATE, ssx3_ee::s07::OVERRIDE_00283430, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_script_rider_get_params, PV_SCRIPT_RIDER_GET_PARAMS, SCRIPT_RIDER_GET_PARAMS, ssx3_ee::s07::OVERRIDE_0027C958, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_find_anim_bank, PV_FIND_ANIM_BANK, FIND_ANIM_BANK, ssx3_ee::s07::OVERRIDE_00279ED8, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_find_sound_bank, PV_FIND_SOUND_BANK, FIND_SOUND_BANK, ssx3_ee::s07::OVERRIDE_00279EF8, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_strncmp, PV_STRNCMP, STRNCMP, ssx3_ee::s15::OVERRIDE_00416B18, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_get_bank_list, PV_GET_BANK_LIST, GET_BANK_LIST, ssx3_ee::s07::OVERRIDE_0027C078, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_register_script, PV_REGISTER_SCRIPT, REGISTER_SCRIPT, ssx3_ee::s07::OVERRIDE_00282150, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_anim_bank_add, PV_ANIM_BANK_ADD, ANIM_BANK_ADD, ssx3_ee::s07::OVERRIDE_00275500, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_sound_bank_add, PV_SOUND_BANK_ADD, SOUND_BANK_ADD, ssx3_ee::s07::OVERRIDE_00283580, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_eval_choice_params, PV_EVAL_CHOICE_PARAMS, EVAL_CHOICE_PARAMS, ssx3_ee::s07::OVERRIDE_0027BDB8, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_inseq_instance_get_channel, PV_INSEQ_INSTANCE_GET_CHANNEL, INSEQ_INSTANCE_GET_CHANNEL, ssx3_ee::s07::OVERRIDE_00274C20, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_inseq_channel_header_field4, PV_INSEQ_CHANNEL_HEADER_FIELD4, INSEQ_CHANNEL_HEADER_FIELD4, ssx3_ee::s07::OVERRIDE_00274388, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_script_rider_get_key_block, PV_SCRIPT_RIDER_GET_KEY_BLOCK, SCRIPT_RIDER_GET_KEY_BLOCK, ssx3_ee::s07::OVERRIDE_0027C960, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_bxrand, PV_BXRAND, BXRAND, ssx3_ee::s10::OVERRIDE_003177F0, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_inseq_channel_select_block, PV_INSEQ_CHANNEL_SELECT_BLOCK, INSEQ_CHANNEL_SELECT_BLOCK, ssx3_ee::s07::OVERRIDE_00273A60, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_add_script_obj, PV_ADD_SCRIPT_OBJ, ADD_SCRIPT_OBJ, ssx3_ee::s07::OVERRIDE_0027CEA8, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_view_add_cam, PV_VIEW_ADD_CAM, VIEW_ADD_CAM, ssx3_ee::s07::OVERRIDE_00281190, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_view_set_transition, PV_VIEW_SET_TRANSITION, VIEW_SET_TRANSITION, ssx3_ee::s07::OVERRIDE_002812E0, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_get_script_obj, PV_GET_SCRIPT_OBJ, GET_SCRIPT_OBJ, ssx3_ee::s07::OVERRIDE_0027D320, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_cam_is_bound_to_process, PV_CAM_IS_BOUND_TO_PROCESS, CAM_IS_BOUND_TO_PROCESS, ssx3_ee::s07::OVERRIDE_0027D790, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_cam_has_binding, PV_CAM_HAS_BINDING, CAM_HAS_BINDING, ssx3_ee::s07::OVERRIDE_00282EF0, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_is_obj_bound_to_process, PV_IS_OBJ_BOUND_TO_PROCESS, IS_OBJ_BOUND_TO_PROCESS, ssx3_ee::s07::OVERRIDE_0027D210, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_get_instance_script, PV_GET_INSTANCE_SCRIPT, GET_INSTANCE_SCRIPT, ssx3_ee::s07::OVERRIDE_0027A668, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_path_data_find_marker, PV_PATH_DATA_FIND_MARKER, PATH_DATA_FIND_MARKER, ssx3_ee::s07::OVERRIDE_0026B5E0, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_be_get_be, PV_BE_GET_BE, BE_GET_BE, ssx3_ee::s01::OVERRIDE_0014DC80, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_be_get_interface, PV_BE_GET_INTERFACE, BE_GET_INTERFACE, ssx3_ee::s01::OVERRIDE_0014DD58, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_be_get_location, PV_BE_GET_LOCATION, BE_GET_LOCATION, ssx3_ee::s01::OVERRIDE_00144BC0, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_binding_has_process, PV_BINDING_HAS_PROCESS, BINDING_HAS_PROCESS, ssx3_ee::s07::OVERRIDE_0027D2C8, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_cam_set_binding, PV_CAM_SET_BINDING, CAM_SET_BINDING, ssx3_ee::s07::OVERRIDE_0027D688, ssx3_game_base::difftest::fakes::deleted_body),
        (fk_binding_is_bound, PV_BINDING_IS_BOUND, BINDING_IS_BOUND, ssx3_ee::s07::OVERRIDE_00282F80, ssx3_game_base::difftest::fakes::deleted_body),
    }

    /// The virtual calls answer from `ANS_VCALL` / `ANS_VCALL2` (the miss hook cannot answer zero);
    /// the callees that take no float argument are compared without `f12`/`f13` (the register
    /// leftovers of the old bodies), the ones that take one without `f13`.
    fn map(c: &mut Cpu, r: &[u64; 7]) -> Map {
        let mut x = *r;
        match r[0] as u32 {
            t if t == fakes::FAKE => {
                x[5] = 0;
                x[6] = 0;
                Map::AsWith(x, c.bus.read32(ANS_VCALL) as u64)
            }
            t if t == FAKE2 => {
                x[5] = 0;
                x[6] = 0;
                Map::AsWith(x, c.bus.read32(ANS_VCALL2) as u64)
            }
            MATH_ATAN | MATH_PITCH | MATH_SIN_COS | BANK_MONITOR_STOP_HANDLE => {
                x[6] = 0;
                Map::As(x)
            }
            _ => {
                x[5] = 0;
                x[6] = 0;
                Map::As(x)
            }
        }
    }

    /// Boundary run: a scrambled machine at `entry` (the generated twins need `pc`) with the fakes
    /// armed, the pool, the constants and a zeroed stack below `sp`, then `fix`.
    fn run(typed: fn(&mut Cpu), entry: u32, seeds: u32, fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        fakes::boundary_mapped(
            typed,
            seeds,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x5e06_0000 ^ entry as u64, 0);
                c.pc = entry;
                let mut a = SP - 0x800;
                while a < SP {
                    c.bus.write32(a, 0);
                    a += 4;
                }
                arm(c);
                c.bus.write32(SALT, seed);
                pool(c, &mut r);
                constants(c, &mut r);
                fix(c, &mut r, seed);
            },
            map,
            &[],
        );
    }

    /// The vtable `vt`'s method slot at byte offset `off` set to `{ delta, target }` (a random delta).
    fn vslot(c: &mut Cpu, r: &mut Rng, vt: u32, off: u32, target: u32) {
        let delta = pick(r, &[0, 8, 0x10, 0xfff8, 0xffe0, 0x7ffc]);
        c.bus.write16(vt + off, delta as u16);
        put32(c, vt + off + 4, target);
    }

    // --- Tests. ----------------------------------------------------------------------------------

    /// The engine's two vtable words, the two callees with the flags (0, 1, 3, -1) and the live
    /// pointer cleared.
    #[test]
    fn script_db_dtor_boundary() {
        run(a_script_db_dtor, 0x0028_1ed8, SEEDS, &|c, r, _| {
            let live = r.next_u32();
            put32(c, GAME_GP + GP_DATABASE_LIVE, live);
            noise(c, r, F + 0x2a0, 4);
            let flags = pick(r, &[0, 1, 3, 0xffff_ffff]);
            args(c, &[F, flags]);
        });
    }

    /// Four triggers with ids (-1, 0, 1, 7, 0x80000000) and stop requests (0, 1, 2): none (id < 0),
    /// stopped now (fade 0.0, target -1), still playing (the instance is found) and ended (cleared);
    /// the speech cue pending or not, the speech instance ready or not.
    #[test]
    fn update_sounds_boundary() {
        const ROOT: u32 = F + 0x200;
        const SND: u32 = F + 0x220;
        const ENG: u32 = F + 0x400;
        run(a_update_sounds, 0x0028_0640, SEEDS, &|c, r, _| {
            noise(c, r, F, 0x40);
            for k in 0..4u32 {
                let t = F + A_TRIGGERS + TRIGGER_SIZE * k;
                let id = pick(r, &[0xffff_ffff, 0, 1, 7, 0x8000_0000]);
                let stop = pick(r, &[0, 1, 2]);
                put32(c, t + TRIGGER_ID, id);
                put32(c, t + TRIGGER_STOP, stop);
            }
            let pending = pick(r, &[0, 0, 1, 5]);
            put32(c, F + A_SPEECH_PENDING, pending);
            put32(c, AUDIO + AUDIO_ROOT, ROOT);
            put32(c, ROOT, SND);
            put32(c, GAME_GP - GP_ENGINE, ENG);
            let list = pick(r, &[0, 1, 2, 5]);
            put32(c, ENG + E_LIST, list);
            args(c, &[F]);
            if half(r) {
                adopt_stale::<ScriptObjEvent>(c, F);
                adopt_stale::<ScriptEngine>(c, ENG);
            }
            if half(r) {
                // The audio system's two virtual-base words on the way to the bank monitor.
                adopt_stale::<VbPtr>(c, AUDIO + AUDIO_ROOT);
                adopt_stale::<VbPtr>(c, ROOT);
            }
        });
    }

    /// Nothing pending (0) or three loads; the filter handle none or set and finished or not; ten
    /// bank slots with no handle or one, finished or not.
    #[test]
    fn poll_async_loads_boundary() {
        run(a_poll_async_loads, 0x0027_8918, SEEDS, &|c, r, _| {
            noise(c, r, F + 0x530, 0x80);
            let pending = pick(r, &[0, 0, 3]);
            put32(c, F + E_PENDING, pending);
            let filter = pick(r, &[0, 0x1234, 0x5678]);
            put32(c, F + E_FILTER, filter);
            for i in 0..BANK_SLOTS {
                let h = pick(r, &[0, 0, 0x100 + i]);
                put32(c, F + E_BANKS + BANK_SLOT_SIZE * i, h);
            }
            args(c, &[F]);
            if half(r) {
                adopt_stale::<ScriptEngine>(c, F);
                for i in 0..BANK_SLOTS {
                    adopt_stale::<ScriptBankInfo>(c, bank_slot_at(F, i));
                }
            }
        });
    }

    /// The movie at `+0x500` handed on.
    #[test]
    fn toggle_movie_pause_boundary() {
        run(a_toggle_movie_pause, 0x0027_89c0, SEEDS, &|c, r, _| {
            let engine = pick(r, &[F, 0x0010_0000, 0x0020_0010]);
            args(c, &[engine]);
        });
    }

    /// The list index 2 (1 returned), the skip delay set (0), the list that cannot be skipped (0), the
    /// list in play state 3 (0) and another (1); the array base random.
    #[test]
    fn is_hud_allowed_boundary() {
        store_v0!(t, a_is_hud_allowed);
        run(t, 0x0027_92e0, SEEDS, &|c, r, _| {
            noise(c, r, F + 0x540, 0x10);
            let list = pick(r, &[2, 0, 1, 3, 4]);
            put32(c, F + E_LIST, list);
            let delay = pick(r, &[0, 0, 5]);
            put32(c, F + E_SKIP_DELAY, delay);
            let base = pick(r, &[0x0001_0000, 0x0008_0000, 0]);
            put32(c, F + E_LISTS, base);
            args(c, &[F]);
            if half(r) {
                adopt_stale::<ScriptEngine>(c, F);
            }
        });
    }

    /// The jump table of `GetTargetPose` (ids 1..60 to their blocks), written from the game's.
    fn pose_table(c: &mut Cpu) {
        for id in 1..=60u32 {
            let t: u32 = match id {
                1..=18 => 0x27a194,
                19 => 0x27a338,
                20..=22 => 0x27a348,
                23 => 0x27a404,
                24 => 0x27a458,
                25 => 0x27a1c8,
                26 => 0x27a21c,
                27 => 0x27a22c,
                28 => 0x27a23c,
                29 => 0x27a24c,
                30 => 0x27a280,
                31 => 0x27a2b4,
                32 => 0x27a2c4,
                33 => 0x27a2e0,
                34..=36 => 0x27a2fc,
                37..=39 => 0x27a30c,
                _ => 0x27a160,
            };
            put32(c, 0x0048_1d00 + 4 * (id - 1), t);
        }
    }

    /// Ids 0..63: out of range (0 and 61..63: only the clears), the rider poses (1..18, 40..60: the
    /// rider found or not), the locators (19..39: with and without the ground drop, category 50 or
    /// 43 by the header byte, the offset table built or already there, 25's lowering), the probe
    /// hit or miss.
    #[test]
    fn get_target_pose_boundary() {
        const OBJ: u32 = F + 0x100;
        const POS: u32 = F + 0x200;
        const FLAG: u32 = F + 0x210;
        const PITCH: u32 = F + 0x214;
        const YAW: u32 = F + 0x218;
        const APP: u32 = F + 0x300;
        const GAME: u32 = F + 0x400;
        run(a_get_target_pose, 0x0027_a0d8, SEEDS, &|c, r, _| {
            pose_table(c);
            noise(c, r, POS, 8);
            put32(c, GAME_GP - GP_APP, APP);
            put32(c, APP + 0x84, GAME);
            let nash = r.next_u32();
            put32(c, GAME + 0x20, nash);
            let init = pick(r, &[0, 1]);
            put32(c, GAME_GP + GP_POSE_INIT, init);
            edges(c, r, POSE_OFFSETS + 0xf0, 9);
            let l1 = nf(r.next_u32() as u64);
            put32(c, GAME_GP - GP_LIT_NEG_275, l1);
            let l2 = nf(r.next_u32() as u64);
            put32(c, GAME_GP - GP_LIT_POS_275, l2);
            c.bus.write8(POOL, (r.next_u32() & 1) as u8);
            let id = r.next_u32() % 64;
            args(c, &[F, id, OBJ, POS, FLAG, PITCH, YAW]);
        });
    }

    /// Twelve reads of nine tracks: the value pointer's word (also one inside the typed track),
    /// the end word and the float words.
    #[test]
    fn rider_read_fields_boundary() {
        const CHANNEL: u32 = F;
        const TRACK: u32 = F + 0x40;
        const TRACK_VT: u32 = F + 0x80;
        const OUT: u32 = F + 0x200;
        run(a_rider_read_fields, 0x0027_c9b0, SEEDS, &|c, r, _| {
            put32(c, ANS_TRACK, TRACK);
            noise(c, r, TRACK, 4);
            put32(c, TRACK + T_VTABLE, TRACK_VT);
            vslot(c, r, TRACK_VT, T_SLOT_VALUE, fakes::FAKE);
            vslot(c, r, TRACK_VT, T_SLOT_END, fakes::FAKE);
            // The value pointer: somewhere else, or the track's own current key value.
            let val = pick(r, &[F + 0x100, TRACK + 0x1c]);
            noise(c, r, val, 4);
            put32(c, ANS_VCALL, val);
            noise(c, r, OUT, 12);
            noise(c, r, CHANNEL, 8);
            args(c, &[CHANNEL, OUT]);
            if half(r) {
                adopt_stale::<ScriptPlayerEntity>(c, CHANNEL);
                adopt_stale::<ScriptChannelSpline>(c, TRACK);
            }
        });
    }

    /// The channel ids 0 (manual), 1 (target), 2 (subject), 3 (algorithmic), 4 and -1 (nothing): the
    /// header, the local matrix, the pose, the rotations; the algorithmic mode without its final X
    /// rotation (the generated body stops there, see the module comment).
    #[test]
    fn build_matrix_boundary() {
        const CAM: u32 = F;
        const ARG: u32 = F + 0x100;
        const OWNER: u32 = F + 0x140;
        run(a_build_matrix, 0x0027_d970, SEEDS, &|c, r, _| {
            noise(c, r, CAM, 0x20);
            put32(c, ARG + 8, OWNER);
            noise(c, r, OWNER, 4);
            put32(c, GAME_GP - GP_ENGINE, F + 0x500);
            for (k, id) in [0u32, 1, 2, 3, 4, 0xffff_ffff].into_iter().enumerate() {
                put32(c, ID_TABLE + 4 * k as u32, id);
            }
            args(c, &[CAM, ARG]);
            if half(r) {
                adopt_stale::<ScriptObjCamera>(c, CAM);
                adopt_stale::<ScriptPlayerEntity>(c, OWNER);
            }
        });
    }

    /// The base object activated, the header's offset and angles, the anchor pose and the two
    /// bank lookups (random headers, the anchor byte random).
    #[test]
    fn rider_activate_boundary() {
        const RIDER: u32 = F;
        const OBJ: u32 = F + 0x100;
        run(a_rider_activate, 0x0027_f9f8, SEEDS, &|c, r, _| {
            noise(c, r, RIDER, 0x20);
            put32(c, RIDER + O_ENTITY, OBJ);
            noise(c, r, OBJ, 8);
            put32(c, GAME_GP - GP_ENGINE, F + 0x500);
            args(c, &[RIDER]);
            if half(r) {
                adopt_stale::<ScriptPlayerEntity>(c, OBJ);
            }
        });
    }

    /// The extension "scr" (the bank list updated, the script registered), "anm", "snd" (the banks
    /// linked, the sound with the size) or none of them (the three compares answer from the hash).
    #[test]
    fn on_data_added_boundary() {
        const DATA_PTR: u32 = F + 0x300;
        const EXT: u32 = F + 0x310;
        const KIND: u32 = F + 0x320;
        const BANK: u32 = F + 0x324;
        run(a_on_data_added, 0x0027_98c0, SEEDS, &|c, r, _| {
            noise(c, r, F + 0xa40, 8);
            noise(c, r, KIND, 2);
            let size = r.next_u32();
            args(c, &[F, EXT, DATA_PTR, size, KIND, BANK]);
            if half(r) {
                adopt_stale::<ScriptEngine>(c, F);
            }
        });
    }

    /// 0..5 events; type-5 events (the id table) with 0..4 options of random slots (the map has
    /// unmapped entries) and masks (zero, set, matching the flags or not), picking one at random and
    /// consuming its slot's flags; other events with 0..4 variations (the random pick only from two).
    #[test]
    fn v10_boundary() {
        const TABLE: u32 = F + 0x640;
        const SCRIPT: u32 = F + 0x700;
        const HDR: u32 = F + 0x780;
        const PLAYERS: u32 = F + 0x7c0;
        run(a_v10, 0x0027_9a70, SEEDS, &|c, r, _| {
            put32(c, F + E_COUNTS, TABLE);
            noise(c, r, TABLE, 9);
            noise(c, r, PLAYERS, 3);
            put32(c, SCRIPT + 0x10, HDR);
            noise(c, r, HDR, 2);
            c.bus.write8(HDR + 1, (r.next_u32() % 6) as u8);
            put_words(c, SLOT_MAP, &[0xffff_ffff, 0, 7, 20, 0xffff_ffff, 3, 5, 9]);
            let idx = pick(r, &[0, 1, 2]);
            args(c, &[F, SCRIPT, idx, PLAYERS]);
            if half(r) {
                adopt_stale::<ScriptEngine>(c, F);
                adopt_stale::<ScriptMainNode>(c, SCRIPT - NODE_PLAYER);
            }
        });
    }

    /// Object types 0 (nothing more), 1 (a camera: added to its view), 2 (the owner's view asked for
    /// and the transition set) and 3.
    #[test]
    fn v02_boundary() {
        const OBJ: u32 = F + 0x200;
        const VT: u32 = F + 0x300;
        store_v0!(t, a_v02);
        run(t, 0x0027_9d00, SEEDS, &|c, r, _| {
            noise(c, r, OBJ, 0x40);
            let kind = pick(r, &[0, 1, 2, 3]);
            put32(c, OBJ, kind);
            put32(c, OBJ + 0xc, VT);
            vslot(c, r, VT, 0x48, fakes::FAKE);
            let view = pick(r, &[0, 1, 2]);
            put32(c, ANS_VCALL, view);
            let at = pick(r, &[0, 1, 5]);
            put32(c, OBJ + 0x7c, at);
            args(c, &[F, OBJ]);
            if half(r) {
                adopt_stale::<ScriptObjCamera>(c, OBJ);
            }
        });
    }

    /// Object types 1, 2 and others: the three forwards.
    #[test]
    fn v04_boundary() {
        const OBJ: u32 = F + 0x200;
        store_v0!(t, a_v04);
        run(t, 0x0027_9e50, SEEDS, &|c, r, _| {
            noise(c, r, OBJ, 4);
            let kind = pick(r, &[1, 2, 0, 3]);
            put32(c, OBJ, kind);
            put32(c, ANS_OBJ, OBJ);
            let index = pick(r, &[0, 1, 7]);
            let process = r.next_u32();
            args(c, &[F, index, process]);
        });
    }

    /// The jump table of `GetTargetObject` (slots 0..20 to their blocks), written from the game's.
    fn object_table(c: &mut Cpu) {
        let blocks: [u32; 21] = [
            0x279f48, 0x279f68, 0x279f7c, 0x279fac, 0x279fac, 0x279fe8, 0x279fe8, 0x279fe8,
            0x279fe8, 0x279fe8, 0x27a034, 0x27a034, 0x27a034, 0x27a034, 0x27a034, 0x27a098,
            0x27a098, 0x27a098, 0x27a098, 0x27a098, 0x27a098,
        ];
        put_words(c, 0x0048_1ca0, &blocks);
    }

    /// Slots 0..23 (23 and 21 out of range): the player's riders from the instance script (an index
    /// or -1), the object tables with random counts (in and out of range) and entries (set or null),
    /// the rider list.
    #[test]
    fn get_target_object_boundary() {
        const APP: u32 = F;
        const GAME: u32 = F + 0x40;
        const AI: u32 = F + 0x80;
        const OBJS: u32 = F + 0x200;
        store_v0!(t, a_get_target_object);
        run(t, 0x0027_9f18, SEEDS, &|c, r, _| {
            object_table(c);
            put32(c, GAME_GP - GP_APP, APP);
            put32(c, APP + 0x84, GAME);
            put32(c, GAME + 0xc, AI);
            noise(c, r, AI, 0x24);
            for k in 0..8u32 {
                let w = r.next_u32();
                put32(c, OBJS + 0x20 * k + 0x18, w);
            }
            let entries = [0, OBJS, OBJS + 0x20, OBJS + 0x40, OBJS + 0x60];
            for (at, n) in [(0x40u32, 2u32), (0x48, 5), (0x5c, 5)] {
                for k in 0..n {
                    let e = pick(r, &entries);
                    put32(c, AI + at + 4 * k, e);
                }
            }
            for at in [0x78u32, 0x7c, 0x80, 0x84] {
                let n = pick(r, &[0, 1, 2, 3, 4, 5, 6]);
                put32(c, AI + at, n);
            }
            for k in 0..3u32 {
                let i = pick(r, &[0xffff_ffff, 0, 1, 2, 3, 4, 5]);
                put32(c, INSTANCE + 4 * k, i);
            }
            let slot = r.next_u32() % 23;
            let player = r.next_u32();
            args(c, &[F, slot, player]);
            if half(r) {
                // The entries' rider words are typed virtual-base pointers.
                for k in 0..4u32 {
                    adopt_stale::<VbPtr>(c, OBJS + 0x20 * k + 0x18);
                }
            }
        });
    }

    /// A marker with random floats and zero or unit ones (the heading with a zero or negative x, a
    /// zero, positive or negative y; the pitch from a zero hypotenuse or not), a random path id.
    #[test]
    fn get_rider_path_pose_boundary() {
        const RIDER: u32 = F;
        const VT: u32 = F + 0x800;
        const POS: u32 = F + 0x900;
        const ROLL: u32 = F + 0x910;
        const PITCH: u32 = F + 0x914;
        const YAW: u32 = F + 0x918;
        run(a_get_rider_path_pose, 0x0027_b750, SEEDS, &|c, r, _| {
            put32(c, RIDER + 0x6c0, VT);
            vslot(c, r, VT, 0x38, fakes::FAKE);
            let path = r.next_u32() % 4;
            put32(c, ANS_VCALL, path);
            for k in 2..8u32 {
                let v = match r.next_u32() % 4 {
                    0 => 0,
                    1 => pick(r, &[0x3f80_0000, 0xbf80_0000, 0x4020_0000]),
                    _ => r.edge_f32(),
                };
                put32(c, MARKER + 4 * k, v);
            }
            noise(c, r, POS, 8);
            args(c, &[F + 0x40, RIDER, POS, ROLL, PITCH, YAW]);
        });
    }

    /// Category 50 (through the location) or a given one, tables present or null, codes empty (-1) or
    /// set, models present or null, references empty (bone 0) or set; the bone's first row with a zero
    /// or negative x and a zero y (all the heading cases), with an offset (rotated and added) or
    /// without.
    #[test]
    fn get_locator_pose_boundary() {
        const TBL: u32 = F + 0x640;
        const WORLDP: u32 = F + 0x680;
        const WORLD: u32 = F + 0x690;
        const CACHE: u32 = F + 0x6a0;
        const MODEL: u32 = F + 0x6c0;
        const REFS: u32 = F + 0x700;
        const BONE: u32 = F + 0x800;
        const OFFV: u32 = F + 0x900;
        const POS: u32 = F + 0xa00;
        const FLAG: u32 = F + 0xa10;
        const PITCH: u32 = F + 0xa14;
        const YAW: u32 = F + 0xa18;
        run(a_get_locator_pose, 0x0027_bb08, SEEDS, &|c, r, _| {
            for k in 0..16u32 {
                let t = pick(r, &[TBL, TBL, 0]);
                put32(c, F + E_ANCHOR_TABLES + 4 * k, t);
                let code = if r.next_u32() % 4 == 0 {
                    0xffff_ffff
                } else {
                    ((r.next_u32() % 8) << 8) | (r.next_u32() % 4)
                };
                put32(c, TBL + 4 * k, code);
            }
            put32(c, GAME_GP + GP_WORLD, WORLDP);
            put32(c, WORLDP, WORLD);
            hold_live::<World>(c, WORLDP);
            put32(c, WORLD + 8, CACHE);
            for k in 0..4u32 {
                let m = pick(r, &[MODEL, MODEL, 0]);
                put32(c, CACHE + 4 * k, m);
            }
            put32(c, MODEL + 0x1c, REFS);
            for k in 0..8u32 {
                let junk = r.next_u32() & 0xff;
                let w = pick(
                    r,
                    &[
                        ((BONE >> 2) << 8) | junk,
                        ((BONE >> 2) << 8) | junk,
                        0,
                        0x80,
                    ],
                );
                put32(c, REFS + 4 * k, w);
            }
            for k in 0..24u32 {
                let v = match (k, r.next_u32() % 3) {
                    (4 | 5, 0) => 0,
                    _ => r.edge_f32(),
                };
                put32(c, BONE + 4 * k, v);
            }
            edges(c, r, OFFV, 4);
            let id = pick(r, &[0, 1, 2, 3]);
            put32(c, LOCATION, id);
            for k in 0..4u32 {
                let s = pick(r, &[0, 1, 2, 3, 7, 15]);
                put32(c, LOCATION_SECTIONS + 4 * k, s);
            }
            noise(c, r, POS, 8);
            let cat = pick(r, &[0x32, 0x32, 1, 7]);
            let slot = r.next_u32() % 8;
            let off = pick(r, &[0, OFFV]);
            args(c, &[F, slot, POS, FLAG, PITCH, YAW, cat, off]);
            if half(r) {
                adopt_stale::<ScriptEngine>(c, F);
            }
        });
    }

    /// The word at `+0x20`.
    #[test]
    fn cam_get_target_params_boundary() {
        store_v0!(t, a_cam_get_target_params);
        run(t, 0x0027_c2a8, SEEDS, &|c, r, _| {
            noise(c, r, F, 16);
            args(c, &[F]);
            if half(r) {
                adopt_stale::<ScriptPlayerEntity>(c, F);
            }
        });
    }

    /// Slots 0, 1, 5 with the object's binding count 0..3 and the binding bound to the process or not
    /// (found: 1; none: 0).
    #[test]
    fn is_obj_bound_to_process_boundary() {
        const OBJ: u32 = F + 0x700;
        const VT: u32 = F + 0x300;
        const BINDING: u32 = F + 0x400;
        store_v0!(t, a_is_obj_bound_to_process);
        run(t, 0x0027_d210, SEEDS, &|c, r, _| {
            for k in 0..8u32 {
                put32(c, F + 4 * k, OBJ);
            }
            noise(c, r, OBJ, 4);
            put32(c, OBJ + 0xc, VT);
            vslot(c, r, VT, 0x30, fakes::FAKE);
            vslot(c, r, VT, 0x38, FAKE2);
            let count = pick(r, &[0, 1, 2, 3]);
            put32(c, ANS_VCALL, count);
            put32(c, ANS_VCALL2, BINDING);
            noise(c, r, BINDING, 4);
            let idx = pick(r, &[0, 1, 5]);
            let process = r.next_u32();
            args(c, &[F, idx, process]);
            if half(r) {
                adopt_stale::<ScriptEngine>(c, F);
            }
        });
    }

    /// The first free slot at 0 (the key kept at `+0x54` too), 1, 7, 29 or none (30 returned).
    #[test]
    fn add_binding_boundary() {
        const BIND: u32 = F + 0x400;
        store_v0!(t, a_add_binding);
        run(t, 0x0027_d330, SEEDS, &|c, r, _| {
            noise(c, r, F, 0xb2);
            let first_free = pick(r, &[0, 1, 7, 29, 30]);
            for i in 0..BINDING_COUNT {
                let used = pick(r, &[BIND, 0x1234_5678]);
                let v = if i < first_free {
                    used
                } else if i == first_free {
                    0
                } else {
                    pick(r, &[0, used])
                };
                put32(c, F + E_BINDINGS + BINDING_SIZE * i, v);
            }
            noise(c, r, BIND, 4);
            let key = r.next_u32();
            args(c, &[F, key, BIND]);
            if half(r) {
                adopt_stale::<ScriptEngine>(c, F);
            }
        });
    }

    /// Channels 0..3 set (0, 1) or unset (-1, then the first free rig: none, rig 0 or rig 1), the
    /// animation 9 (unbind) or one of the entries' ids (the rig already plays it, the first bound
    /// entry with the id is bound).
    #[test]
    fn bind_cam_slot_boundary() {
        const RIG0: u32 = F + 0x200;
        const RIG1: u32 = F + 0x280;
        const BOUND: u32 = F + 0x300;
        run(a_bind_cam_slot, 0x0028_1ac8, SEEDS, &|c, r, _| {
            noise(c, r, F, 0x40);
            for i in 0..V_ENTRY_COUNT {
                let id = pick(r, &[3, 4, 5, 6]);
                put32(c, F + V_ENTRIES + V_ENTRY_SIZE * i + V_ENTRY_ID, id);
            }
            let rig0 = pick(r, &[RIG0, RIG0, 0]);
            put32(c, F + V_RIGS, rig0);
            let rig1 = pick(r, &[RIG1, RIG1, 0]);
            put32(c, F + V_RIGS + 4, rig1);
            for rig in [RIG0, RIG1] {
                noise(c, r, rig, 8);
                let busy = pick(r, &[0, 1, 0xffff_ffff]);
                put32(c, rig + RIG_BUSY, busy);
                let bound = pick(r, &[0, BOUND]);
                put32(c, rig + RIG_ENTRY, bound);
            }
            let id = pick(r, &[3, 4, 5, 6]);
            put32(c, BOUND + V_ENTRY_ID, id);
            let ch = pick(r, &[0, 1, 2, 3]);
            let chan = pick(r, &[0xffff_ffff, 0xffff_ffff, 0, 1]);
            put32(c, F + V_CHANNELS + 4 * ch, chan);
            let anim = pick(r, &[9, 3, 4, 5, 6, 7]);
            args(c, &[F, ch, anim]);
            if half(r) {
                adopt_stale::<ScriptObjCamMgr>(c, F);
                adopt_stale::<ScriptObjCamera>(c, RIG0);
                adopt_stale::<ScriptObjCamera>(c, RIG1);
            }
        });
    }
}
