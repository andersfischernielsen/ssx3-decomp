//! n18 writer 1: the `FEModule` rider previews (`feridermanager.cpp`), the `FEModule` screen
//! itself (`fereal.cpp`), `cFEStateRewardsRoom`, the `LobbyMenu` page initialisers,
//! `cFEStateLodge_Init`, the `OVScreenBCStart` / `OVScreenTopTimes` overlay screens,
//! `cFELoadHintState` and `WScriptMan_IsMissionType2Active`.
//!
//! Persistent guest layouts (the rider preview objects, the states, the screens, the widgets and
//! the gp-relative globals) keep their addresses and field offsets and are reached through named
//! offsets; every temporary is a Rust local. Calls into code that is not typed here stay address
//! bridges that prepare the argument lanes the old body had defined (a forwarded `a0`, a loaded
//! field, a `li`, the widget a vtable call was made on); trailing lanes the old body only left
//! stale are not reproduced (the boundary oracle accepts that and the argument audit lists them).
//! Same-unit calls stay by address too, so the call logs match until the old bodies are deleted.
//! Read-only scratch (a matrix, a colour, a message word) is lent below `sp` for the duration of
//! one call. Nothing here charges cycles, opens guest stack frames or services kernel objects.
//!
//! Left legacy (reasons in `target/gate/native/n18/festatesmisc/report.txt`): the functions whose
//! callees write a stack buffer that later calls read back. n47 made four of them native
//! (`RequestExtraTextures`, `LoadShapeTextures`, `RequestBoltTextures`, `PollModels`): the texture
//! file name is an owned value (`bolt_texture_name_value`) lent to the one `BoltFile_Acquire`
//! that reads it, the package entry name is its tag word, and the MDF reader is a lent 16-byte
//! buffer driven by the typed `MdfFile` cores. `FEModule_RiderPreviewRender` (0x19ee88) is native too: its
//! 160-byte light set is a Rust value (`IrradianceValue`; `Irradiance_Clear` and
//! `Irradiance_AddScaled` are folded in, the sun term comes from
//! `ssx3_game_render::particle_7::irradiance_add_camera_relative_light_value`) and is lent to the
//! graphics manager's `SetLights` slot, a real virtual boundary.
//!
//! The UTF-16 formatter (`UStr_vsprintf`, the `UStr_sprintf`/`UStr_Sprintf`/
//! `UStr_SprintfAsciiFmt` wrappers and the number field) lives in `ssx3_game_sys::wprintf` on
//! `ssx3_printf::wide`.
//!
//! `TYPED` is empty on purpose: the orchestrator installs after qualification. Authored adapters
//! are listed in the test-only `CANDIDATES`.

use crate::abi;
use crate::call::Unwound;
use crate::ps2f::{FpuF32, VuF32};
use crate::ui_boundaries::str_hash_bytes;
use ssx3_ee_rt::Cpu;
#[cfg(test)]
use ssx3_ee_rt::cpu::reg::{A0, T0};
use ssx3_ee_rt::cpu::reg::{GP, RA, V0};
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_animation::animmodel::{MODEL_LOCAL_POS, MODEL_LOCAL_ROT, set_local_pose_entry};
use ssx3_game_animation::animsequencer::{
    mdf_file_create_model_by_name, mdf_file_ctor, mdf_file_dtor, mdf_file_set_borrowed_data,
};
use ssx3_game_base::anim::{read_database, with_anim, with_database};
use ssx3_game_base::anim_model::read_model;
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};
use ssx3_game_base::profile_bolts::bolt_slot;
use ssx3_game_base::scratch::lend;
use ssx3_game_base::wscript_state::{
    WScriptMan, process_list_head, process_next, read_mission_part, with_wscript_man,
};
use ssx3_game_render::particle_7::{
    IRRADIANCE_SIZE, IrradianceValue, irradiance_add_camera_relative_light_value,
    irradiance_add_scaled_value, read_irradiance, write_irradiance,
};

type R<T> = Result<T, Unwound>;

// ---------------------------------------------------------------------------------------------
// Shared helpers.

/// `base + field` as a guest address.
fn at(base: u64, field: u32) -> u32 {
    (base as u32).wrapping_add(field)
}

/// `addiu`: `base + imm`, sign-extended into a whole register.
fn addi(base: u64, imm: i32) -> u64 {
    sx((base as u32).wrapping_add(imm as u32))
}

/// `addu`: the low words added, sign-extended.
fn add32(a: u64, b: u32) -> u64 {
    sx((a as u32).wrapping_add(b))
}

/// `lui hi; addiu lo`: the address a pair of instructions builds.
const fn la(hi: u32, lo: i32) -> u32 {
    hi.wrapping_add(lo as u32)
}

/// `lw base+field`, sign-extended.
fn rd(c: &mut Cpu, base: u64, field: u32) -> u64 {
    c.lw(at(base, field))
}

/// `sw base+field` of the low word.
fn wr(c: &mut Cpu, base: u64, field: u32, value: u64) {
    c.sw(at(base, field), value);
}

/// `lw gp+offset`, sign-extended.
fn gpw(c: &mut Cpu, offset: i32) -> u64 {
    let address = gp_at(c, offset);
    c.lw(address)
}

/// The address `gp + offset` (a word the game's global base addresses).
fn gp_at(c: &Cpu, offset: i32) -> u32 {
    (c.g[GP][0] as u32).wrapping_add(offset as u32)
}

/// A guest call with whole-register arguments (a0..a3, then t0..t3); unlisted a0..a3 are zero,
/// unlisted t0..t3 stay as they are. Returns the whole `v0`.
fn call(c: &mut Cpu, target: u32, args: &[u64]) -> R<u64> {
    Ok(icall(c, target, &Args::whole_zeroed(args, 4))?.v0)
}

/// A guest call that also hands the callee a float in `f12` (`mtc1 at, f12`).
fn call_f12(c: &mut Cpu, target: u32, args: &[u64], f12: u32) -> R<u64> {
    c.f[12] = f12;
    call(c, target, args)
}

/// The `{ i16 delta; i16; u32 fn }` slot at byte offset `slot` of the table at
/// `object + vtable_field`: the adjusted `this` and the target (table, delta, target read in the
/// order the compiled code reads them).
fn vslot(c: &mut Cpu, object: u64, vtable_field: u32, slot: u32) -> (u64, u32) {
    let table = rd(c, object, vtable_field) as u32;
    let delta = c.lh(table.wrapping_add(slot));
    let target = c.lw(table.wrapping_add(slot + 4)) as u32;
    (sx((object as u32).wrapping_add(delta as u32)), target)
}

/// Call the virtual method at byte offset `slot` of `object`'s table (`this = object + delta`,
/// the table pointer at `object + vtable_field`); `args` follow `this` in a1...
fn vcall(c: &mut Cpu, object: u64, vtable_field: u32, slot: u32, args: &[u64]) -> R<u64> {
    let (receiver, target) = vslot(c, object, vtable_field, slot);
    let mut full = [0u64; 8];
    full[0] = receiver;
    full[1..=args.len()].copy_from_slice(args);
    call(c, target, &full[..=args.len()])
}

/// `StrHash` of a constant string at `address`.
fn hash_of(c: &mut Cpu, address: u32) -> R<u64> {
    call(c, STR_HASH, &[address as u64])
}

// Adapters: read the registers, run the typed function, write `v0` and return.

// ---------------------------------------------------------------------------------------------
// Addresses and layouts.

/// Object layout shared by the UI states, screens and widgets.
const VTABLE: u32 = 0x08;

const STR_HASH: u32 = 0x0031_7670;
const MEM_ALLOC_NAMED: u32 = 0x0031_7d70;

// ---------------------------------------------------------------------------------------------
// FEModule rider previews (feridermanager.cpp). A preview (`cFERider`, stride 0xce0, two of
// them at `FEModule + 0`) keeps its character at `+0`, its profile index at `+4`, the rider
// model at `+8` and the animation controller at `+0xc`.

const P_CHAR: u32 = 0x00;
const P_PROFILE: u32 = 0x04;
const P_MODEL: u32 = 0x08;
const P_ANIM: u32 = 0x0c;
const P_POSED: u32 = 0x14;
const P_TEX_COUNT: u32 = 0x18;
const P_SPEECH_A: u32 = 0xc1c;
const P_SPEECH_B: u32 = 0xc20;
const P_NEXT_A: u32 = 0xc24;
const P_NEXT_B: u32 = 0xc28;
const P_POSE: u32 = 0xc30;
const P_LAYER: u32 = 0xc2c;
const P_OUTFIT: u32 = 0xcd0;
const P_FX_A: u32 = 0xc70;
const P_FX_B: u32 = 0xc74;
const P_BONES: u32 = 0xc7c;
const P_BONE_1: u32 = 0xcac;
const P_BONE_2: u32 = 0xcb0;
const P_MODEL_SETUP: u32 = 0xcb4;
const P_TEXTURES_DONE: u32 = 0xcb8;
const P_MODELS_DONE: u32 = 0xcbc;
const P_MATERIALS_DONE: u32 = 0xcc0;
const P_DIRTY: u32 = 0xcc4;
const P_READY: u32 = 0xcc8;
const P_SINGLE_POSE: u32 = 0xccc;
const P_PENDING: u32 = 0xcd4;
/// The size of one preview and the two previews' end offset.
const P_STRIDE: u32 = 0xce0;
const P_END: u32 = 0x19c0;
/// The graphics manager (`gp - 0x854`): its vtable word, and the fields the previews set.
const GFX_VTABLE: u32 = 0x10d8;
/// The application (`gp - 0x848`), its real-FE pointer (`+0x7c`) and the BoltFile owner inside it.
const APP_REAL_FE: u32 = 0x7c;
const REAL_FE_BOLTS: u32 = 0x1a70;
/// The BoltFile index manager (`gp - 0x1788`).
const GP_BOLT_INDEX: i32 = -0x1788;
const GP_GFX: i32 = -0x854;
const GP_APP: i32 = -0x848;
/// The character profile record: the bolt table (`+0x288`, the pointer to its "Profile Bolts Map",
/// typed state read through `ssx3_game_base::profile_bolts::bolt_slot`), the part count and the
/// parts.
const PROFILE_PART_COUNT: u32 = 0x28c;
const PROFILE_PARTS: u32 = 0x290;
const PROFILE_BOLT_TABLE: u32 = 0x288;
/// The bolt database: the part record table (`+4`), 0x38 bytes a record.
const BOLT_DB_RECORDS: u32 = 0x04;
const BOLT_RECORD_SIZE: u32 = 0x38;

const BELIB_GET_INSTANCE: u32 = 0x0014_dc80;
const BELIB_GET_INTERFACE: u32 = 0x0014_dd58;
const BE_GET_CHAR_PROFILE: u32 = 0x0014_ad28;
const BOLTS_GET_DB: u32 = 0x0014_bdb8;
const BOLTS_GET_CHAR_BOLT_COUNT: u32 = 0x0014_d988;
const BOLTS_GET_CHAR_BOLTS: u32 = 0x0014_d998;
const BOLTS_FIND_BOLT_INDEX: u32 = 0x0014_d448;
const BOLT_INDEX_GET_TEXTURE_SLOT: u32 = 0x0019_cce8;
const BOLT_INDEX_SET_TEXTURE_SLOT: u32 = 0x0019_cd38;
const BOLT_INDEX_GET_MODEL_SLOT: u32 = 0x0019_cbe0;
const BOLT_INDEX_SET_MODEL_SLOT: u32 = 0x0019_cc30;
const BOLT_FILE_RELEASE: u32 = 0x0019_dc20;
const BOLT_FILE_ACQUIRE: u32 = 0x0019_da10;
const BOLT_FILE_PRIORITIZE_MODELS: u32 = 0x0019_df20;
const BOLT_FILE_IS_LOADED: u32 = 0x0019_e238;
const BOLT_FILE_GET_DATA: u32 = 0x0019_e2b0;
const RIDER_MODEL_DTOR: u32 = 0x0030_d540;
const RIDER_MODEL_HIDE_ALL_PARTS: u32 = 0x0030_eb60;
const RIDER_MODEL_SHOW_PART_VARIANT: u32 = 0x0030_ec18;
const RIDER_MODEL_APPLY_POSE: u32 = 0x0031_0200;
const RIDER_MODEL_BUILD_BONE_MATRICES: u32 = 0x0031_03f0;
const RIDER_MODEL_FIND_BONE: u32 = 0x0031_0c48;
const RIDER_MODEL_SETUP: u32 = 0x0030_dbd0;
const GFX_SET_TEXTURE_NAME_CACHE: u32 = 0x0036_9690;
const GFX_SET_SHAPE_BANKS: u32 = 0x0036_9890;
const ANIM_CTOR: u32 = 0x0031_18d0;
const ANIM_PLAY: u32 = 0x0031_28e8;
const ANIM_EVALUATE_POSE: u32 = 0x0031_2598;
const ANIM_LAYER_ID: u32 = 0x0031_2aa0;
const ANIM_LAYER_PROGRESS: u32 = 0x0031_2ab0;
const ANIM_UPDATE: u32 = 0x0031_23c0;
const ANIM_DISPATCH_END_EVENTS: u32 = 0x0031_2490;
const RIDER_ANIM_SET_ACTOR: u32 = 0x0010_4d50;
const EMITTER_FX_UPDATE: u32 = 0x002f_1a08;
const BOLT_ON_FX_UPDATE: u32 = 0x002e_cf78;
const AUDIO_GET_INSTANCE: u32 = 0x0028_b180;
const AUDIO_RIDER_SAY_BC: u32 = 0x002a_16b0;
const AUDIO_RIDER_SAY_BD: u32 = 0x002a_1778;
const GET_RIDER_PREVIEW_2: u32 = 0x001a_0538;
const GET_RIDER_PREVIEW: u32 = 0x001a_0548;
const EA_MEM_SET: u32 = 0x003e_6448;
const STRCMP: u32 = 0x0041_65a8;
const PREVIEW_RENDER: u32 = 0x0019_ee88;
const IRRADIANCE_GET_ENTRY_BY_NAME: u32 = 0x0038_ac20;
const RIDER_MODEL_RENDER: u32 = 0x0031_0640;
const ATTACHED_EMITTER_FX_RENDER: u32 = 0x002f_2088;
const PREVIEW_LOAD_CHAR: u32 = 0x0019_e960;
const PREVIEW_FIND_BONES: u32 = 0x0019_e680;
const PREVIEW_RELEASE_BOLT_FILES: u32 = 0x0019_ec68;
const PREVIEW_SETUP_MODEL: u32 = 0x0019_ed80;
const PREVIEW_APPLY_TRANSFORM: u32 = 0x0019_f2d0;
const PREVIEW_APPLY_BOLT_MATERIALS: u32 = 0x0019_f780;
const PREVIEW_LOAD_SHAPE_TEXTURES: u32 = 0x0019_f908;
const PREVIEW_POLL_TEXTURES: u32 = 0x0019_fd58;
const PREVIEW_POLL_MODELS: u32 = 0x001a_0100;

/// The `RiderModel_FindBone` names (`.rodata` strings) and the second argument each is found with.
const BONE_NAMES: [(u32, u64); 14] = [
    (0x004a_1970, 0),
    (0x004a_1978, 0),
    (0x0046_0a00, 0),
    (0x0046_0a10, 0),
    (0x0046_0a20, 0),
    (0x0046_0a30, 0),
    (0x0046_0a40, 0),
    (0x0046_0a50, 0),
    (0x0046_0a60, 0),
    (0x0046_0a70, 0),
    (0x0046_0a80, 0),
    (0x0046_0a90, 0),
    (0x0046_0aa0, 1),
    (0x0046_0ab0, 1),
];

/// The 4x4 pose matrices the model setup and the single-pose transform copy (`.rodata`).
const POSE_IDENTITY_A: u32 = 0x004f_f230;
const POSE_IDENTITY_B: u32 = 0x004f_f240;
const BONE_RESET_A: u32 = 0x004f_f130;
const BONE_RESET_B: u32 = 0x004f_f220;

/// `FEModule_RiderPreviewFindBones` (0x19e680): the fourteen bone indices of the preview's model
/// (`RiderModel_FindBone(model, bucket, name)`), stored from `+0xc7c`. Returns the last answer.
pub fn rider_preview_find_bones(c: &mut Cpu, this: u64) -> R<u64> {
    let mut v0 = 0;
    for (index, &(name, bucket)) in BONE_NAMES.iter().enumerate() {
        let model = rd(c, this, P_MODEL);
        v0 = call(c, RIDER_MODEL_FIND_BONE, &[model, bucket, name as u64])?;
        wr(c, this, P_BONES + 4 * index as u32, v0);
    }
    Ok(v0)
}
pub fn rider_preview_find_bones_a(c: &mut Cpu) {
    adapt(c, rider_preview_find_bones_a_entry)
}

fn rider_preview_find_bones_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(rider_preview_find_bones(c, this)?))
}

/// `FEModule_RiderPreviewUnload` (0x19eba0): delete the model, the animation controller and the
/// two effect objects (`dtor(object, 3)` through their vtables at `+0x58`, `+0xc4`, `+0xa4`),
/// clear the handles, release the bolt files and mark the preview empty. Returns -1.
pub fn rider_preview_unload(c: &mut Cpu, this: u64) -> R<u64> {
    let model = rd(c, this, P_MODEL);
    if model != 0 {
        call(c, RIDER_MODEL_DTOR, &[model, 3])?;
    }
    for (field, vtable) in [(P_ANIM, 0x58), (P_FX_B, 0xc4), (P_FX_A, 0xa4)] {
        let object = rd(c, this, field);
        if object != 0 {
            vcall(c, object, vtable, 8, &[3])?;
        }
    }
    wr(c, this, P_MODEL, 0);
    wr(c, this, P_ANIM, 0);
    wr(c, this, P_FX_A, 0);
    wr(c, this, P_FX_B, 0);
    call(c, PREVIEW_RELEASE_BOLT_FILES, &[this])?;
    wr(c, this, P_READY, 0);
    wr(c, this, P_PENDING, u64::MAX);
    wr(c, this, P_CHAR, u64::MAX);
    wr(c, this, P_PROFILE, u64::MAX);
    wr(c, this, 0xc78, 0);
    Ok(u64::MAX)
}
pub fn rider_preview_unload_a(c: &mut Cpu) {
    adapt(c, rider_preview_unload_a_entry)
}

fn rider_preview_unload_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(rider_preview_unload(c, this)?))
}

/// `FEModule_RiderPreviewReleaseBoltFiles` (0x19ec68): when the preview has a character and a
/// profile, release the texture and the model BoltFile of each part of its profile record and
/// unmap the slots. Returns the last callee answer, or the word that ended the function early.
pub fn rider_preview_release_bolt_files(c: &mut Cpu, this: u64) -> R<u64> {
    let profile = rd(c, this, P_PROFILE);
    if (profile as i64) < 0 {
        return Ok(profile);
    }
    let character = rd(c, this, P_CHAR);
    if (character as i64) < 0 {
        return Ok(character);
    }
    let instance = call(c, BELIB_GET_INSTANCE, &[])?;
    let interface = call(c, BELIB_GET_INTERFACE, &[instance, 9])?;
    let app = gpw(c, GP_APP);
    let a1 = rd(c, this, P_PROFILE);
    let a2 = rd(c, this, P_CHAR);
    let real_fe = rd(c, app, APP_REAL_FE);
    let owner = addi(real_fe, REAL_FE_BOLTS as i32);
    let mut v0 = call(c, BE_GET_CHAR_PROFILE, &[interface, a1, a2])?;
    let record = v0;
    let count = rd(c, record, PROFILE_PART_COUNT);
    if (count as i64) > 0 {
        for part in 0..count {
            let part_id = c.lh(at(record, PROFILE_PARTS + 4 * part as u32));
            let manager = gpw(c, GP_BOLT_INDEX);
            let profile = rd(c, this, P_PROFILE);
            let slot = call(c, BOLT_INDEX_GET_TEXTURE_SLOT, &[manager, profile, part_id])?;
            if (slot as i64) >= 0 {
                let character = rd(c, this, P_CHAR);
                call(c, BOLT_FILE_RELEASE, &[owner, character, slot])?;
                let manager = gpw(c, GP_BOLT_INDEX);
                let profile = rd(c, this, P_PROFILE);
                call(
                    c,
                    BOLT_INDEX_SET_TEXTURE_SLOT,
                    &[manager, profile, part_id, u64::MAX],
                )?;
            }
            let manager = gpw(c, GP_BOLT_INDEX);
            let profile = rd(c, this, P_PROFILE);
            v0 = call(c, BOLT_INDEX_GET_MODEL_SLOT, &[manager, profile, part_id])?;
            if (v0 as i64) >= 0 {
                let character = rd(c, this, P_CHAR);
                call(c, BOLT_FILE_RELEASE, &[owner, character, v0])?;
                let manager = gpw(c, GP_BOLT_INDEX);
                let profile = rd(c, this, P_PROFILE);
                v0 = call(
                    c,
                    BOLT_INDEX_SET_MODEL_SLOT,
                    &[manager, profile, part_id, u64::MAX],
                )?;
            }
        }
    }
    Ok(v0)
}
pub fn rider_preview_release_bolt_files_a(c: &mut Cpu) {
    adapt(c, rider_preview_release_bolt_files_a_entry)
}

fn rider_preview_release_bolt_files_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(rider_preview_release_bolt_files(c, this)?))
}

/// `FEModule_RiderPreviewSetupModel` (0x19ed80): flag the model set up, give the graphics manager
/// the shape banks and texture name cache, set the rider model up, build the 0x70-byte animation
/// controller (`"RiderAnim"`, vtable 0x458458), attach it, play animation 434 (blend -1.0),
/// evaluate it, apply the identity pose (two copies of the two quads at 0x4ff230 / 0x4ff240,
/// lent as scratch for the call) and look the bones up. Returns the bone lookup's answer.
pub fn rider_preview_setup_model(c: &mut Cpu, this: u64) -> R<u64> {
    wr(c, this, P_MODEL_SETUP, 1);
    let gfx = gpw(c, GP_GFX);
    call(c, GFX_SET_SHAPE_BANKS, &[gfx, 0, 0])?;
    let gfx = gpw(c, GP_GFX);
    let count = rd(c, this, P_TEX_COUNT);
    call(
        c,
        GFX_SET_TEXTURE_NAME_CACHE,
        &[gfx, count, addi(this, 0x1c)],
    )?;
    let model = rd(c, this, P_MODEL);
    call(c, RIDER_MODEL_SETUP, &[model, 1])?;
    let anim = call(
        c,
        MEM_ALLOC_NAMED,
        &[0x70, la(0x0046_0000, 0xb28) as u64, 0, 0],
    )?;
    call(c, ANIM_CTOR, &[anim])?;
    wr(c, this, P_ANIM, anim);
    wr(c, anim, 0x58, la(0x0046_0000, -0x7ba8) as u64);
    with_anim(c, anim as u32, |a| {
        a.rider = 0;
        a.fe_rider = 0;
    });
    call(c, RIDER_ANIM_SET_ACTOR, &[anim, this])?;
    let anim_now = rd(c, this, P_ANIM);
    call_f12(c, ANIM_PLAY, &[anim_now, 0x1b2, 0], 0xbf80_0000)?;
    let anim_now = rd(c, this, P_ANIM);
    call(c, ANIM_EVALUATE_POSE, &[anim_now, 0])?;
    let model = rd(c, this, P_MODEL);
    let a2 = c.ld(POSE_IDENTITY_B);
    lend(c, 0x40, |c, buffer| {
        let first = c.bus.read128(POSE_IDENTITY_A);
        let second = c.bus.read128(POSE_IDENTITY_B);
        c.bus.write128(buffer, first);
        c.bus.write128(buffer + 0x10, second);
        c.bus.write128(buffer + 0x20, first);
        c.bus.write128(buffer + 0x30, second);
        call(c, RIDER_MODEL_APPLY_POSE, &[model, buffer as u64, a2])
    })?;
    call(c, PREVIEW_FIND_BONES, &[this])
}
pub fn rider_preview_setup_model_a(c: &mut Cpu) {
    adapt(c, rider_preview_setup_model_a_entry)
}

fn rider_preview_setup_model_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(rider_preview_setup_model(c, this)?))
}

/// `FEModule_RiderPreviewApplyTransform` (0x19f2d0): pose the preview's model. With the
/// single-pose flag both halves of the pose are the first one; otherwise the pose is the
/// preview's four quads, and the two marked bones of the model's matrix tables are reset to the
/// identity quads at 0x4ff130 / 0x4ff220 first. Then `ApplyPose` and `BuildBoneMatrices`, and
/// the preview is marked posed. The pose copy is scratch lent to `ApplyPose`.
pub fn rider_preview_apply_transform(c: &mut Cpu, this: u64) -> R<u64> {
    let single = rd(c, this, P_SINGLE_POSE);
    let v0 = if single != 0 {
        let first = c.bus.read128(at(this, P_POSE));
        let second = c.bus.read128(at(this, P_POSE + 0x10));
        let model = rd(c, this, P_MODEL);
        lend(c, 0x40, |c, buffer| {
            c.bus.write128(buffer, first);
            c.bus.write128(buffer + 0x10, second);
            c.bus.write128(buffer + 0x20, first);
            c.bus.write128(buffer + 0x30, second);
            call(c, RIDER_MODEL_APPLY_POSE, &[model, buffer as u64])
        })?;
        let model = rd(c, this, P_MODEL);
        call(c, RIDER_MODEL_BUILD_BONE_MATRICES, &[model])?;
        1
    } else {
        let quads = [
            c.bus.read128(at(this, P_POSE)),
            c.bus.read128(at(this, P_POSE + 0x10)),
            c.bus.read128(at(this, P_POSE + 0x20)),
            c.bus.read128(at(this, P_POSE + 0x30)),
        ];
        // The two marked bones' local position / rotation reset to the identity quads, each
        // store reloading the model and the bone (as the old body did).
        for (bone_at, field, reset_at) in [
            (P_BONE_1, MODEL_LOCAL_POS, BONE_RESET_A),
            (P_BONE_1, MODEL_LOCAL_ROT, BONE_RESET_B),
            (P_BONE_2, MODEL_LOCAL_POS, BONE_RESET_A),
            (P_BONE_2, MODEL_LOCAL_ROT, BONE_RESET_B),
        ] {
            let model = rd(c, this, P_MODEL);
            let bone = rd(c, this, bone_at);
            let reset = c.bus.read128(reset_at);
            let entry = [
                reset as u32,
                (reset >> 32) as u32,
                (reset >> 64) as u32,
                (reset >> 96) as u32,
            ];
            if !set_local_pose_entry(c, model as u32, field, bone as u32, entry) {
                (c.hooks.fatal)(
                    c,
                    0x0019_f2d0,
                    "FEModule_RiderPreviewApplyTransform: local pose array missing or bone past its block",
                );
                return Ok(0);
            }
        }
        let model_now = rd(c, this, P_MODEL);
        let table_b = sx(read_model(c, model_now as u32, |m| m.local_rot));
        let model = rd(c, this, P_MODEL);
        lend(c, 0x40, |c, buffer| {
            for (i, quad) in quads.into_iter().enumerate() {
                c.bus.write128(buffer + 0x10 * i as u32, quad);
            }
            // `a2` is the second matrix table, `a3`/`t0` the two reset quads' addresses.
            call(
                c,
                RIDER_MODEL_APPLY_POSE,
                &[
                    model,
                    buffer as u64,
                    table_b,
                    sx(BONE_RESET_A),
                    sx(BONE_RESET_B),
                ],
            )
        })?;
        let model = rd(c, this, P_MODEL);
        call(c, RIDER_MODEL_BUILD_BONE_MATRICES, &[model])?;
        1
    };
    wr(c, this, P_POSED, v0);
    Ok(v0)
}
pub fn rider_preview_apply_transform_a(c: &mut Cpu) {
    adapt(c, rider_preview_apply_transform_a_entry)
}

fn rider_preview_apply_transform_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(rider_preview_apply_transform(c, this)?))
}

/// `FEModule_RiderPreviewGetAnimId` (0x19f740): the animation controller's layer-2 animation id.
pub fn rider_preview_get_anim_id(c: &mut Cpu, this: u64) -> R<u64> {
    let anim = rd(c, this, P_ANIM);
    call(c, ANIM_LAYER_ID, &[anim, 2])
}
pub fn rider_preview_get_anim_id_a(c: &mut Cpu) {
    adapt(c, rider_preview_get_anim_id_a_entry)
}

fn rider_preview_get_anim_id_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(rider_preview_get_anim_id(c, this)?))
}

/// `FEModule_RiderPreviewGetAnimProgress` (0x19f760): layer 2's progress (the float stays in
/// `f0` as the callee left it).
pub fn rider_preview_get_anim_progress(c: &mut Cpu, this: u64) -> R<u64> {
    let anim = rd(c, this, P_ANIM);
    call(c, ANIM_LAYER_PROGRESS, &[anim, 2])
}
pub fn rider_preview_get_anim_progress_a(c: &mut Cpu) {
    adapt(c, rider_preview_get_anim_progress_a_entry)
}

fn rider_preview_get_anim_progress_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(rider_preview_get_anim_progress(c, this)?))
}

/// `FEModule_RiderPreviewApplyBoltMaterials` (0x19f780): hide every part of the model, then show
/// the part variant of each of the character's parts whose flag 0x10 is set and whose bolt record
/// has a variant (`+0x10 >= 0`), and set the word the effect pointer at `+0xc74` points to.
/// Returns 1.
pub fn rider_preview_apply_bolt_materials(c: &mut Cpu, this: u64) -> R<u64> {
    let instance = call(c, BELIB_GET_INSTANCE, &[])?;
    let interface = call(c, BELIB_GET_INTERFACE, &[instance, 9])?;
    let db = call(c, BOLTS_GET_DB, &[])?;
    let profile = rd(c, this, P_PROFILE);
    let character = rd(c, this, P_CHAR);
    let record = call(c, BE_GET_CHAR_PROFILE, &[interface, profile, character])?;
    let model = rd(c, this, P_MODEL);
    let count = rd(c, record, PROFILE_PART_COUNT);
    call(c, RIDER_MODEL_HIDE_ALL_PARTS, &[model])?;
    if (count as i64) > 0 {
        for part in 0..count {
            let entry = addi(record, (PROFILE_PARTS + 4 * part as u32) as i32);
            let flags = c.lhu(at(entry, 2));
            if flags & 0x10 == 0 {
                continue;
            }
            let character = rd(c, this, P_CHAR);
            let part_id = c.lh(at(entry, 0));
            let index = call(c, BOLTS_FIND_BOLT_INDEX, &[db, character, part_id])?;
            let bolt = if (index as i64) >= 0 {
                let table = rd(c, db, BOLT_DB_RECORDS);
                add32(table, (index as u32).wrapping_mul(BOLT_RECORD_SIZE))
            } else {
                0
            };
            let variant = c.lb(at(bolt, 0x10));
            if (variant as i64) < 0 {
                continue;
            }
            let second = c.lb(at(bolt, 1));
            let model = rd(c, this, P_MODEL);
            call(c, RIDER_MODEL_SHOW_PART_VARIANT, &[model, variant, second])?;
        }
    }
    let target = rd(c, this, P_FX_B);
    c.sw(target as u32, 1);
    Ok(1)
}
pub fn rider_preview_apply_bolt_materials_a(c: &mut Cpu) {
    adapt(c, rider_preview_apply_bolt_materials_a_entry)
}

fn rider_preview_apply_bolt_materials_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(rider_preview_apply_bolt_materials(c, this)?))
}

/// `FEModule_RiderPreviewFindTexture` (0x19f878): the id of the first of the preview's texture
/// table entries (`+0x1c + 0xc * i`, names at `+0x20`) whose name `strcmp`s equal to `name`, else
/// -1.
pub fn rider_preview_find_texture(c: &mut Cpu, this: u64, name: u64) -> R<u64> {
    let count = rd(c, this, P_TEX_COUNT);
    if (count as i64) <= 0 {
        return Ok(u64::MAX);
    }
    let mut index = 0u64;
    loop {
        let id_at = addi(this, 0x1c + 0xc * index as i32);
        let name_at = addi(this, 0x20 + 0xc * index as i32);
        let equal = call(c, STRCMP, &[name, name_at])?;
        if equal == 0 {
            return Ok(c.lw(id_at as u32));
        }
        index += 1;
        let count = rd(c, this, P_TEX_COUNT);
        if (index as i64) >= (count as i64) {
            return Ok(u64::MAX);
        }
    }
}
pub fn rider_preview_find_texture_a(c: &mut Cpu) {
    adapt(c, rider_preview_find_texture_a_entry)
}

fn rider_preview_find_texture_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let name = a.d(1);
    Ok(Out::raw(rider_preview_find_texture(c, this, name)?))
}

/// `FEModule_RiderPreviewReleaseBoltTextures` (0x19fa78): release the textures of the character's
/// parts (a part of type 6 keeps its texture and clears the done flag) and store the done flag at
/// `+0xcb8`. `record` is the profile record, looked up when it is 0. Returns what the old body
/// left in `v0`.
pub fn rider_preview_release_bolt_textures(c: &mut Cpu, this: u64, record: u64) -> R<u64> {
    let mut record = record;
    let instance = call(c, BELIB_GET_INSTANCE, &[])?;
    let interface = call(c, BELIB_GET_INTERFACE, &[instance, 9])?;
    let db = call(c, BOLTS_GET_DB, &[])?;
    let profile = rd(c, this, P_PROFILE);
    let app = gpw(c, GP_APP);
    let real_fe = rd(c, app, APP_REAL_FE);
    let owner = addi(real_fe, REAL_FE_BOLTS as i32);
    if (profile as i64) < 0 {
        return Ok(app);
    }
    let character = rd(c, this, P_CHAR);
    if (character as i64) < 0 {
        return Ok(app);
    }
    if record == 0 {
        record = call(c, BE_GET_CHAR_PROFILE, &[interface, profile, character])?;
    }
    let character = rd(c, this, P_CHAR);
    let count = call(c, BOLTS_GET_CHAR_BOLT_COUNT, &[db, character])?;
    let character = rd(c, this, P_CHAR);
    let mut part = call(c, BOLTS_GET_CHAR_BOLTS, &[db, character])?;
    let mut done = 1u64;
    let mut v0 = part;
    if (count as i64) > 0 {
        for _ in 0..count {
            // The part's entry in the profile record: halfword index -> table -> parts.
            let part_index = c.lh(at(part, 4));
            let table = rd(c, record, PROFILE_BOLT_TABLE);
            let slot = bolt_slot(c, table as u32, part_index as u32);
            let entry = if slot < 0 {
                0
            } else {
                add32(record, ((slot as u32) << 2).wrapping_add(PROFILE_PARTS))
            };
            let part_id = c.lh(at(entry, 0));
            let manager = gpw(c, GP_BOLT_INDEX);
            let profile = rd(c, this, P_PROFILE);
            let texture = call(c, BOLT_INDEX_GET_TEXTURE_SLOT, &[manager, profile, part_id])?;
            v0 = texture;
            if (texture as i64) >= 0 {
                v0 = c.lb(at(part, 3));
                if v0 == 6 {
                    done = 0;
                } else {
                    let character = rd(c, this, P_CHAR);
                    call(c, BOLT_FILE_RELEASE, &[owner, character, texture])?;
                    let part_id = c.lh(at(entry, 0));
                    let manager = gpw(c, GP_BOLT_INDEX);
                    let profile = rd(c, this, P_PROFILE);
                    v0 = call(
                        c,
                        BOLT_INDEX_SET_TEXTURE_SLOT,
                        &[manager, profile, part_id, u64::MAX],
                    )?;
                }
            }
            part = addi(part, 0x38);
        }
    }
    wr(c, this, P_TEXTURES_DONE, done);
    Ok(v0)
}
pub fn rider_preview_release_bolt_textures_a(c: &mut Cpu) {
    adapt(c, rider_preview_release_bolt_textures_a_entry)
}

fn rider_preview_release_bolt_textures_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let record = a.d(1);
    Ok(Out::raw(rider_preview_release_bolt_textures(
        c, this, record,
    )?))
}

/// `FEModule_RiderPreviewPollTextures` (0x19fd58): once per poll while the textures are not done
/// (`+0xcb8`): ask whether every texture BoltFile of the character's parts is loaded; when all are,
/// hand each file's shape data to `LoadShapeTextures` once (the "used" table is a private value:
/// the old body kept it in 256 stack words it cleared with `EA_MemSet`), release the file and
/// unmap the slot. Returns 1 when the textures were already done or all are loaded, else 0.
pub fn rider_preview_poll_textures(c: &mut Cpu, this: u64) -> R<u64> {
    if rd(c, this, P_TEXTURES_DONE) != 0 {
        return Ok(1);
    }
    let mut loaded = 1u64;
    let instance = call(c, BELIB_GET_INSTANCE, &[])?;
    let interface = call(c, BELIB_GET_INTERFACE, &[instance, 9])?;
    let profile = rd(c, this, P_PROFILE);
    let character = rd(c, this, P_CHAR);
    let record = call(c, BE_GET_CHAR_PROFILE, &[interface, profile, character])?;
    let app = gpw(c, GP_APP);
    let count = rd(c, record, PROFILE_PART_COUNT);
    let real_fe = rd(c, app, APP_REAL_FE);
    let owner = addi(real_fe, REAL_FE_BOLTS as i32);
    if (count as i64) > 0 {
        for part in 0..count {
            let entry = addi(record, (PROFILE_PARTS + 4 * part as u32) as i32);
            let manager = gpw(c, GP_BOLT_INDEX);
            let profile = rd(c, this, P_PROFILE);
            let part_id = c.lh(at(entry, 0));
            let slot = call(c, BOLT_INDEX_GET_TEXTURE_SLOT, &[manager, profile, part_id])?;
            if (slot as i64) >= 0 {
                let character = rd(c, this, P_CHAR);
                let ready = call(c, BOLT_FILE_IS_LOADED, &[owner, character, slot])?;
                if ready == 0 {
                    loaded = 0;
                }
            }
        }
    }
    if loaded != 0 && (count as i64) > 0 {
        // `used[slot]`, keyed by the byte offset the old table was indexed with.
        let mut used = std::collections::HashSet::<u32>::new();
        for part in 0..count {
            let entry = addi(record, (PROFILE_PARTS + 4 * part as u32) as i32);
            let manager = gpw(c, GP_BOLT_INDEX);
            let profile = rd(c, this, P_PROFILE);
            let part_id = c.lh(at(entry, 0));
            let slot = call(c, BOLT_INDEX_GET_TEXTURE_SLOT, &[manager, profile, part_id])?;
            if (slot as i64) < 0 {
                continue;
            }
            let key = (slot as u32) << 2;
            let character = rd(c, this, P_CHAR);
            let data = call(c, BOLT_FILE_GET_DATA, &[owner, character, slot])?;
            if data != 0 && !used.contains(&key) {
                let character = rd(c, this, P_CHAR);
                let data = call(c, BOLT_FILE_GET_DATA, &[owner, character, slot])?;
                let flags = c.lhu(at(entry, 2));
                let variant = (flags & 0x10 != 0) as u64;
                call(c, PREVIEW_LOAD_SHAPE_TEXTURES, &[this, data, variant])?;
            }
            used.insert(key);
            let character = rd(c, this, P_CHAR);
            call(c, BOLT_FILE_RELEASE, &[owner, character, slot])?;
            let manager = gpw(c, GP_BOLT_INDEX);
            let profile = rd(c, this, P_PROFILE);
            let part_id = c.lh(at(entry, 0));
            call(
                c,
                BOLT_INDEX_SET_TEXTURE_SLOT,
                &[manager, profile, part_id, u64::MAX],
            )?;
        }
    }
    Ok(loaded)
}
pub fn rider_preview_poll_textures_a(c: &mut Cpu) {
    adapt(c, rider_preview_poll_textures_a_entry)
}

fn rider_preview_poll_textures_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(rider_preview_poll_textures(c, this)?))
}

/// `FEModule_RiderPreviewRequestBoltModels` (0x19ff00): pass 1 (when `force` is 0) releases the
/// BoltFile of every model part of the character that is not flagged 0x10 and unmaps its slot;
/// pass 2 requests the model BoltFile of every unmapped part when `force` is set or (the part is
/// flagged 0x10 and `prev` is unset or not flagged), recording the slot (or -1 when the bolt
/// record has no file) and clearing the models-done and model-set-up flags; `prev` advances one
/// entry per unmapped part. Ends by prioritising the character's models. `keep` is the fifth
/// argument (`t0`), spilled and reloaded as a word. Returns the answer of that last call.
pub fn rider_preview_request_bolt_models(
    c: &mut Cpu,
    this: u64,
    list: u64,
    prev: u64,
    force: u64,
    keep: u64,
) -> R<u64> {
    let count = rd(c, list, PROFILE_PART_COUNT);
    let keep = sx(keep as u32);
    let db = call(c, BOLTS_GET_DB, &[])?;
    let app = gpw(c, GP_APP);
    let real_fe = rd(c, app, APP_REAL_FE);
    let owner = addi(real_fe, REAL_FE_BOLTS as i32);
    let mut prev = prev;
    if (count as i64) > 0 {
        // Pass 1: release the mapped models of the unflagged parts.
        for part in 0..count {
            let entry = addi(list, (PROFILE_PARTS + 4 * part as u32) as i32);
            if force != 0 || c.lhu(at(entry, 2)) & 0x10 != 0 {
                continue;
            }
            let manager = gpw(c, GP_BOLT_INDEX);
            let profile = rd(c, this, P_PROFILE);
            let part_id = c.lh(at(entry, 0));
            let mapped = call(c, BOLT_INDEX_GET_MODEL_SLOT, &[manager, profile, part_id])?;
            if (mapped as i64) < 0 {
                continue;
            }
            let manager = gpw(c, GP_BOLT_INDEX);
            let profile = rd(c, this, P_PROFILE);
            let part_id = c.lh(at(entry, 0));
            let slot = call(c, BOLT_INDEX_GET_MODEL_SLOT, &[manager, profile, part_id])?;
            let character = rd(c, this, P_CHAR);
            call(c, BOLT_FILE_RELEASE, &[owner, character, slot])?;
            let manager = gpw(c, GP_BOLT_INDEX);
            let profile = rd(c, this, P_PROFILE);
            let part_id = c.lh(at(entry, 0));
            call(
                c,
                BOLT_INDEX_SET_MODEL_SLOT,
                &[manager, profile, part_id, u64::MAX],
            )?;
        }
    }
    if (count as i64) > 0 {
        // Pass 2: request the models of the unmapped parts.
        for part in 0..count {
            let entry = addi(list, (PROFILE_PARTS + 4 * part as u32) as i32);
            let manager = gpw(c, GP_BOLT_INDEX);
            let profile = rd(c, this, P_PROFILE);
            let part_id = c.lh(at(entry, 0));
            let mapped = call(c, BOLT_INDEX_GET_MODEL_SLOT, &[manager, profile, part_id])?;
            if (mapped as i64) >= 0 {
                continue;
            }
            let load = if force != 0 {
                true
            } else if c.lhu(at(entry, 2)) & 0x10 == 0 {
                false
            } else {
                prev == 0 || c.lhu(at(prev, 2)) & 0x10 == 0
            };
            if load {
                let character = rd(c, this, P_CHAR);
                let part_id = c.lh(at(entry, 0));
                let index = call(c, BOLTS_FIND_BOLT_INDEX, &[db, character, part_id])?;
                let record = if (index as i64) >= 0 {
                    let table = rd(c, db, BOLT_DB_RECORDS);
                    add32(table, (index as u32).wrapping_mul(BOLT_RECORD_SIZE))
                } else {
                    0
                };
                let file = rd(c, record, 0x28);
                if file != 0 {
                    let character = rd(c, this, P_CHAR);
                    let slot = call(c, BOLT_FILE_ACQUIRE, &[owner, character, file, 8, keep, 1])?;
                    let manager = gpw(c, GP_BOLT_INDEX);
                    let profile = rd(c, this, P_PROFILE);
                    let part_id = c.lh(at(entry, 0));
                    call(
                        c,
                        BOLT_INDEX_SET_MODEL_SLOT,
                        &[manager, profile, part_id, slot],
                    )?;
                    wr(c, this, P_MODELS_DONE, 0);
                    wr(c, this, P_MODEL_SETUP, 0);
                } else {
                    let manager = gpw(c, GP_BOLT_INDEX);
                    let profile = rd(c, this, P_PROFILE);
                    let part_id = c.lh(at(entry, 0));
                    call(
                        c,
                        BOLT_INDEX_SET_MODEL_SLOT,
                        &[manager, profile, part_id, u64::MAX],
                    )?;
                }
            }
            if prev != 0 {
                prev = addi(prev, 4);
            }
        }
    }
    let character = rd(c, this, P_CHAR);
    call(c, BOLT_FILE_PRIORITIZE_MODELS, &[owner, character])
}
pub fn rider_preview_request_bolt_models_a(c: &mut Cpu) {
    adapt(c, rider_preview_request_bolt_models_a_entry)
}

fn rider_preview_request_bolt_models_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let list = a.d(1);
    let prev = a.d(2);
    let force = a.d(3);
    let keep = a.d(4);
    Ok(Out::raw(rider_preview_request_bolt_models(
        c, this, list, prev, force, keep,
    )?))
}

// ---------------------------------------------------------------------------------------------
// n47: the preview loads that used callee-written stack scratch (a texture file name, a package
// entry name, the MDF archive reader).

/// The bolt database (`D_004A6750`): `BEBoltInt_GetBoltTextureName` always asks it, whatever
/// database the caller holds.
const BOLT_DB: u32 = 0x004a_6750;
/// A bolt entry (0x38 bytes): its group byte, its key halfword and its texture name pointer.
const BOLT_ENTRY_GROUP: u32 = 0x03;
const BOLT_ENTRY_KEY: u32 = 0x04;
const BOLT_ENTRY_NAME: u32 = 0x2c;
/// The bolt record's model name pointer (`+0x18`) and the part's slot byte (`+1`).
const BOLT_RECORD_NAME: u32 = 0x18;
const BOLT_RECORD_SLOT: u32 = 0x01;
/// A profile item's flag halfword (`+2`) and its "owned" bit.
const ITEM_FLAGS: u32 = 0x02;
const ITEM_OWNED: u64 = 0x10;
/// The package header's entry count and the entries (tag word at `+0x10`, data offset at `+0x14`,
/// eight bytes each) of a shape package.
const PKG_COUNT: u32 = 0x08;
const PKG_ENTRY_TAG: u32 = 0x10;
const PKG_ENTRY_OFFSET: u32 = 0x14;
/// The texture table of a preview: id at `+0x1c`, name at `+0x20`, twelve bytes an entry.
const TEX_ID: u32 = 0x1c;
const TEX_NAME: u32 = 0x20;
const TEX_STRIDE: u32 = 0xc;
const TEX_ENTRIES: u32 = 0x100;
/// The graphics manager's slots used by the shape texture loader.
const GFX_SLOT_ADD_SHAPE: u32 = 0x170;
const GFX_SLOT_REPLACE_SHAPE: u32 = 0x180;
/// `.rodata` argument of the add-shape slot (`D_004A19B0`).
const SHAPE_ADD_NAME: u64 = 0x004a_19b0;
const STRCPY: u32 = 0x0041_66f4;
const PREVIEW_FIND_TEXTURE: u32 = 0x0019_f878;
const PREVIEW_RELEASE_BOLT_TEXTURES: u32 = 0x0019_fa78;
const BOLT_FILE_PRIORITIZE_TEXTURES: u32 = 0x0019_e070;
const RIDER_MODEL_ADD_PART: u32 = 0x0030_d8b8;

/// Owned core of `BEBoltInt_GetBoltTextureName(this, profile, character, entry, out)` (0x14b988):
/// the texture file name of bolt `entry` as bytes (with the closing NUL), or `None` where the old
/// body answered 0 (no group, no name). The name starts as `entry`'s name; each `$` in it is
/// filled from the same offset of the name of another bolt of the group (a different key) that
/// the profile owns, the way the old body walked the character's bolts. The queries the old body
/// made on the way (library, interface, profile record, bolt count and array) are made again, in
/// order; `strcpy`, `strchr` and the in-place substitution are plain Rust on the returned bytes.
fn bolt_texture_name_value(
    c: &mut Cpu,
    profile: u64,
    character: u64,
    entry: u64,
) -> R<Option<Vec<u8>>> {
    let e0 = entry as u32;
    let group = c.lb(e0.wrapping_add(BOLT_ENTRY_GROUP)) as i8;
    if group == -1 {
        return Ok(None);
    }
    if c.lw(e0.wrapping_add(BOLT_ENTRY_NAME)) == 0 {
        return Ok(None);
    }
    let instance = call(c, BELIB_GET_INSTANCE, &[0; 8])?;
    let interface = call(c, BELIB_GET_INTERFACE, &[instance, 9, 0, 0, 0, 0, 0, 0])?;
    let record = call(
        c,
        BE_GET_CHAR_PROFILE,
        &[interface, profile, character, 0, 0, 0, 0, 0],
    )?;
    let name = c.lw(e0.wrapping_add(BOLT_ENTRY_NAME)) as u32;
    // `strcpy(out, name)` into the old frame's 0x100-byte buffer.
    let mut out = Vec::new();
    while out.len() < 0xff {
        let byte = c.lbu(name.wrapping_add(out.len() as u32)) as u8;
        if byte == 0 {
            break;
        }
        out.push(byte);
    }
    out.push(0);
    // `strchr(out, '$')`.
    let Some(mut cursor) = out.iter().position(|&b| b == b'$' || b == 0) else {
        return Ok(Some(out));
    };
    if out[cursor] != b'$' {
        return Ok(Some(out));
    }
    let count = call(
        c,
        BOLTS_GET_CHAR_BOLT_COUNT,
        &[BOLT_DB as u64, character, 0, 0, 0, 0, 0, 0],
    )? as i64;
    let bolts = call(
        c,
        BOLTS_GET_CHAR_BOLTS,
        &[BOLT_DB as u64, character, 0, 0, 0, 0, 0, 0],
    )?;
    if count <= 0 {
        return Ok(Some(out));
    }
    let record = record as u32;
    let byte_at = |text: &[u8], index: usize| text.get(index).copied().unwrap_or(0);
    let mut other = bolts as u32;
    for _ in 0..count {
        'bolt: {
            if c.lb(other.wrapping_add(BOLT_ENTRY_GROUP)) as i8 != group {
                break 'bolt;
            }
            let other_name = c.lw(other.wrapping_add(BOLT_ENTRY_NAME)) as u32;
            if other_name == 0 {
                break 'bolt;
            }
            let other_key = c.lh(other.wrapping_add(BOLT_ENTRY_KEY));
            let own_key = c.lh(e0.wrapping_add(BOLT_ENTRY_KEY));
            if other_key == own_key {
                break 'bolt;
            }
            let table = c.lw(record.wrapping_add(PROFILE_BOLT_TABLE)) as u32;
            let item_index = bolt_slot(c, table, other_key as u32);
            let item = if item_index < 0 {
                0
            } else {
                record
                    .wrapping_add(PROFILE_PARTS)
                    .wrapping_add((item_index as u32).wrapping_shl(2))
            };
            if c.lhu(item.wrapping_add(ITEM_FLAGS)) & ITEM_OWNED == 0 {
                break 'bolt;
            }
            // Fill the `$`s from the other name, from the cursor to the next `.` or the end.
            let mut at = cursor;
            let first = byte_at(&out, cursor);
            if first != 0 && first != b'.' {
                loop {
                    let source = c.lbu(other_name.wrapping_add(at as u32)) as u8;
                    if source != b'$' && byte_at(&out, at) == b'$' {
                        out[at] = source;
                    }
                    at += 1;
                    let next = byte_at(&out, at);
                    if next == 0 || next == b'.' {
                        break;
                    }
                }
            }
            // Step to the next `$` (or stop at the end or the extension).
            let mut term = byte_at(&out, cursor);
            while term != 0 && term != b'$' && term != b'.' {
                cursor += 1;
                term = byte_at(&out, cursor);
            }
            if term != b'$' {
                return Ok(Some(out));
            }
        }
        other = other.wrapping_add(0x38);
    }
    Ok(Some(out))
}

/// Lends `text` (a file name with its NUL) in a 0x100-byte buffer for one call: the old frame's
/// buffer size.
fn with_text<T>(c: &mut Cpu, text: &[u8], f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    lend(c, 0x100, |c, buffer| {
        for (i, &byte) in text.iter().enumerate() {
            c.sb(buffer.wrapping_add(i as u32), byte as u64);
        }
        f(c, buffer)
    })
}

/// The profile record's entry for a bolt (`record + 0x290 + 4 * table[bolt.+4]`), or 0 when the
/// table maps it to a negative index.
fn profile_entry(c: &mut Cpu, record: u64, bolt: u64) -> u64 {
    let part_index = c.lh(at(bolt, BOLT_ENTRY_KEY));
    let table = rd(c, record, PROFILE_BOLT_TABLE);
    let slot = bolt_slot(c, table as u32, part_index as u32);
    if slot < 0 {
        0
    } else {
        add32(record, ((slot as u32) << 2).wrapping_add(PROFILE_PARTS))
    }
}

/// Request the texture file of bolt `bolt` for `entry` when its name builds: acquire it and map
/// the texture slot. `keep` is the fifth argument of the acquire; the result is what the last
/// call left in `v0` (0 when there is no name).
fn request_bolt_texture(
    c: &mut Cpu,
    this: u64,
    owner: u64,
    bolt: u64,
    entry: u64,
    keep: u64,
) -> R<u64> {
    let profile = rd(c, this, P_PROFILE);
    let character = rd(c, this, P_CHAR);
    let Some(name) = bolt_texture_name_value(c, profile, character, bolt)? else {
        return Ok(0);
    };
    let character = rd(c, this, P_CHAR);
    // The name is a buffer typed code filled, lent to the one call that reads it.
    let slot = with_text(c, &name, |c, buffer| {
        call(
            c,
            BOLT_FILE_ACQUIRE,
            &[owner, character, sx(buffer), 0xb, keep, 1],
        )
    })?;
    let part_id = c.lh(at(entry, 0));
    let manager = gpw(c, GP_BOLT_INDEX);
    let profile = rd(c, this, P_PROFILE);
    call(
        c,
        BOLT_INDEX_SET_TEXTURE_SLOT,
        &[manager, profile, part_id, slot],
    )
}

/// `FEModule_RiderPreviewRequestExtraTextures` (0x19e7f0): clear the textures-done flag, then
/// for every bolt of the character of type 6 whose texture is not mapped yet, request its
/// texture file (`keep` = 1). Returns what the old body left in `v0`: the bolt count when there
/// are none, else the last bolt's (type byte, slot, 0 for "no name" or the slot-map answer).
pub fn rider_preview_request_extra_textures(c: &mut Cpu, this: u64) -> R<u64> {
    let app = gpw(c, GP_APP);
    let real_fe = rd(c, app, APP_REAL_FE);
    let owner = addi(real_fe, REAL_FE_BOLTS as i32);
    let instance = call(c, BELIB_GET_INSTANCE, &[])?;
    let interface = call(c, BELIB_GET_INTERFACE, &[instance, 9])?;
    let db = call(c, BOLTS_GET_DB, &[])?;
    let character = rd(c, this, P_CHAR);
    let profile = rd(c, this, P_PROFILE);
    let list = call(c, BE_GET_CHAR_PROFILE, &[interface, profile, character])?;
    let character = rd(c, this, P_CHAR);
    let mut bolt = call(c, BOLTS_GET_CHAR_BOLTS, &[db, character])?;
    let character = rd(c, this, P_CHAR);
    let count = call(c, BOLTS_GET_CHAR_BOLT_COUNT, &[db, character])?;
    wr(c, this, P_TEXTURES_DONE, 0);
    let mut v0 = count;
    if (count as i64) > 0 {
        for _ in 0..count as u32 {
            v0 = c.lb(at(bolt, BOLT_ENTRY_GROUP));
            if v0 == 6 {
                let entry = profile_entry(c, list, bolt);
                let manager = gpw(c, GP_BOLT_INDEX);
                let profile = rd(c, this, P_PROFILE);
                let part_id = c.lh(at(entry, 0));
                let texture = call(c, BOLT_INDEX_GET_TEXTURE_SLOT, &[manager, profile, part_id])?;
                v0 = texture;
                if (texture as i64) < 0 {
                    v0 = request_bolt_texture(c, this, owner, bolt, entry, 1)?;
                }
            }
            bolt = addi(bolt, 0x38);
        }
    }
    Ok(v0)
}
pub fn rider_preview_request_extra_textures_a(c: &mut Cpu) {
    adapt(c, rider_preview_request_extra_textures_a_entry)
}

fn rider_preview_request_extra_textures_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(rider_preview_request_extra_textures(c, this)?))
}

/// `FEModule_RiderPreviewRequestBoltTextures` (0x19fbe0): release the textures
/// (`ReleaseBoltTextures(this, list)`), clear the textures-done and materials-done flags, then
/// for every bolt of the character whose texture is not mapped yet and whose profile entry is
/// flagged 0x10, request its texture file (`keep` = the fourth argument). Ends by prioritising
/// the character's textures and returns that call's answer.
pub fn rider_preview_request_bolt_textures(c: &mut Cpu, this: u64, list: u64, keep: u64) -> R<u64> {
    let instance = call(c, BELIB_GET_INSTANCE, &[])?;
    // The old body fetched the interface and handed it on to the name builder, which asks again.
    let _interface = call(c, BELIB_GET_INTERFACE, &[instance, 9])?;
    let db = call(c, BOLTS_GET_DB, &[])?;
    let app = gpw(c, GP_APP);
    let real_fe = rd(c, app, APP_REAL_FE);
    let owner = addi(real_fe, REAL_FE_BOLTS as i32);
    call(c, PREVIEW_RELEASE_BOLT_TEXTURES, &[this, list])?;
    wr(c, this, P_TEXTURES_DONE, 0);
    wr(c, this, P_MATERIALS_DONE, 0);
    let character = rd(c, this, P_CHAR);
    let count = call(c, BOLTS_GET_CHAR_BOLT_COUNT, &[db, character])?;
    let character = rd(c, this, P_CHAR);
    let mut bolt = call(c, BOLTS_GET_CHAR_BOLTS, &[db, character])?;
    if (count as i64) > 0 {
        for _ in 0..count as u32 {
            let entry = profile_entry(c, list, bolt);
            let manager = gpw(c, GP_BOLT_INDEX);
            let profile = rd(c, this, P_PROFILE);
            let part_id = c.lh(at(entry, 0));
            let texture = call(c, BOLT_INDEX_GET_TEXTURE_SLOT, &[manager, profile, part_id])?;
            if (texture as i64) < 0 && c.lhu(at(entry, ITEM_FLAGS)) & ITEM_OWNED != 0 {
                request_bolt_texture(c, this, owner, bolt, entry, keep)?;
            }
            bolt = addi(bolt, 0x38);
        }
    }
    let character = rd(c, this, P_CHAR);
    call(c, BOLT_FILE_PRIORITIZE_TEXTURES, &[owner, character])
}
pub fn rider_preview_request_bolt_textures_a(c: &mut Cpu) {
    adapt(c, rider_preview_request_bolt_textures_a_entry)
}

fn rider_preview_request_bolt_textures_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let list = a.d(1);
    let keep = a.d(3);
    Ok(Out::raw(rider_preview_request_bolt_textures(
        c, this, list, keep,
    )?))
}

/// `FEModule_RiderPreviewLoadShapeTextures` (0x19f908): for every entry of the shape package
/// `pkg`, take its four-byte tag as the entry name (the old body cleared an eight-byte buffer
/// and let `SHPS_GetEntryName` store the tag in it: the name is that tag and four zero bytes),
/// find the texture of that name in the preview's table, and: a new name is copied into the
/// table and added to the graphics manager (slot 0x170), its id stored and the count bumped; a
/// known name is replaced in the graphics manager (slot 0x180) when `replace` is set. The name
/// is a buffer typed code filled and lends to `FindTexture` and `strcpy`. Returns `None` when
/// the package is empty (the old body left `v0` alone), else 0.
pub fn rider_preview_load_shape_textures(
    c: &mut Cpu,
    this: u64,
    pkg: u64,
    replace: u64,
) -> R<Option<u64>> {
    let count = rd(c, pkg, PKG_COUNT);
    if (count as i64) <= 0 {
        return Ok(None);
    }
    let mut index = 0u32;
    loop {
        let offset = c.lw(at(pkg, PKG_ENTRY_OFFSET + 8 * index));
        let data = add32(pkg, offset as u32);
        let tag = c.lw(at(pkg, PKG_ENTRY_TAG + 8 * index)) as u32;
        let mut name = [0u8; 8];
        name[..4].copy_from_slice(&tag.to_le_bytes());
        lend(c, 8, |c, buffer| -> R<()> {
            for (i, &byte) in name.iter().enumerate() {
                c.sb(buffer.wrapping_add(i as u32), byte as u64);
            }
            let id = call(c, PREVIEW_FIND_TEXTURE, &[this, sx(buffer)])?;
            if (id as i64) < 0 {
                let known = rd(c, this, P_TEX_COUNT);
                // The speech words follow the last entry.
                if known as u32 >= TEX_ENTRIES {
                    return Ok(());
                }
                let entry = add32(this, (known as u32).wrapping_mul(TEX_STRIDE));
                call(c, STRCPY, &[addi(entry, TEX_NAME as i32), sx(buffer)])?;
                let gfx = gpw(c, GP_GFX);
                let new_id = vcall(
                    c,
                    gfx,
                    GFX_VTABLE,
                    GFX_SLOT_ADD_SHAPE,
                    &[data, SHAPE_ADD_NAME, 0, 1, u64::MAX],
                )?;
                let known = rd(c, this, P_TEX_COUNT);
                let entry = add32(this, (known as u32).wrapping_mul(TEX_STRIDE));
                c.sw(at(entry, TEX_ID), new_id);
                let known = rd(c, this, P_TEX_COUNT);
                wr(c, this, P_TEX_COUNT, add32(known, 1));
            } else if replace != 0 {
                let gfx = gpw(c, GP_GFX);
                vcall(c, gfx, GFX_VTABLE, GFX_SLOT_REPLACE_SHAPE, &[id, data, 1])?;
            }
            Ok(())
        })?;
        index += 1;
        if (index as i64) >= (count as i64) {
            return Ok(Some(0));
        }
    }
}
pub fn rider_preview_load_shape_textures_a(c: &mut Cpu) {
    adapt(c, rider_preview_load_shape_textures_a_entry)
}

fn rider_preview_load_shape_textures_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let pkg = a.d(1);
    let replace = a.d(2);
    Ok(rider_preview_load_shape_textures(c, this, pkg, replace)?.map_or(Out::VOID, Out::raw))
}

/// `FEModule_RiderPreviewPollModels` (0x1a0100): once per poll while the models are not done
/// (`+0xcbc`): ask whether every model BoltFile of the character's parts is loaded (returns 0
/// when one is not). When all are, take each mapped model file in turn: open its MDF archive on
/// the file's data (a 16-byte reader typed code constructs in a lent buffer, fed and read only
/// by the typed archive cores and the one register-level `MdfFile_CreateModel` they call),
/// and for every part that maps the same slot: add the model its bolt record names to the
/// preview's model, release the file and unmap the slot. Returns 1.
pub fn rider_preview_poll_models(c: &mut Cpu, this: u64) -> R<u64> {
    if rd(c, this, P_MODELS_DONE) != 0 {
        return Ok(1);
    }
    let instance = call(c, BELIB_GET_INSTANCE, &[])?;
    let interface = call(c, BELIB_GET_INTERFACE, &[instance, 9])?;
    let profile = rd(c, this, P_PROFILE);
    let character = rd(c, this, P_CHAR);
    let record = sx(call(c, BE_GET_CHAR_PROFILE, &[interface, profile, character])? as u32);
    let app = gpw(c, GP_APP);
    let count = rd(c, record, PROFILE_PART_COUNT);
    let real_fe = rd(c, app, APP_REAL_FE);
    let owner = addi(real_fe, REAL_FE_BOLTS as i32);
    let mut loaded = true;
    if (count as i64) > 0 {
        let mut entry = addi(record, PROFILE_PARTS as i32);
        for _ in 0..count as u32 {
            let manager = gpw(c, GP_BOLT_INDEX);
            let profile = rd(c, this, P_PROFILE);
            let part_id = c.lh(at(entry, 0));
            let slot = call(c, BOLT_INDEX_GET_MODEL_SLOT, &[manager, profile, part_id])?;
            if (slot as i64) >= 0 {
                let character = rd(c, this, P_CHAR);
                let ready = call(c, BOLT_FILE_IS_LOADED, &[owner, character, slot])?;
                if ready == 0 {
                    loaded = false;
                }
            }
            entry = addi(entry, 4);
        }
    }
    if !loaded {
        return Ok(0);
    }
    let mut index = 0u64;
    while (index as i64) < (count as i64) {
        let entry = addi(record, (PROFILE_PARTS + 4 * index as u32) as i32);
        let manager = gpw(c, GP_BOLT_INDEX);
        let profile = rd(c, this, P_PROFILE);
        let part_id = c.lh(at(entry, 0));
        let model_slot = call(c, BOLT_INDEX_GET_MODEL_SLOT, &[manager, profile, part_id])?;
        if (model_slot as i64) >= 0 {
            poll_model_slot(c, this, owner, count, index, entry, model_slot)?;
        }
        index += 1;
    }
    Ok(1)
}

/// One mapped model slot of `PollModels`: its archive reader, then every part from `entry` on
/// that maps the same slot.
fn poll_model_slot(
    c: &mut Cpu,
    this: u64,
    owner: u64,
    count: u64,
    index: u64,
    entry: u64,
    model_slot: u64,
) -> R<()> {
    // The reader: buffer, header, model records, second section (`MdfFile`, 16 bytes).
    lend(c, 0x10, |c, reader| {
        mdf_file_ctor(c, reader);
        let character = rd(c, this, P_CHAR);
        let data = call(c, BOLT_FILE_GET_DATA, &[owner, character, model_slot])?;
        if data != 0 {
            mdf_file_set_borrowed_data(c, reader, data as u32)?;
        }
        if (index as i64) < (count as i64) {
            let mut remaining = (count as u32).wrapping_sub(index as u32);
            let mut part = entry;
            loop {
                let manager = gpw(c, GP_BOLT_INDEX);
                let profile = rd(c, this, P_PROFILE);
                let part_id = c.lh(at(part, 0));
                let slot = call(c, BOLT_INDEX_GET_MODEL_SLOT, &[manager, profile, part_id])?;
                if slot != model_slot {
                    remaining = remaining.wrapping_sub(1);
                } else {
                    if data != 0 {
                        let db = call(c, BOLTS_GET_DB, &[])?;
                        let character = rd(c, this, P_CHAR);
                        let part_id = c.lh(at(part, 0));
                        let found = call(c, BOLTS_FIND_BOLT_INDEX, &[db, character, part_id])?;
                        let bolt = if (found as i64) >= 0 {
                            let table = rd(c, db, BOLT_DB_RECORDS);
                            add32(table, (found as u32).wrapping_mul(BOLT_RECORD_SIZE))
                        } else {
                            0
                        };
                        let name = rd(c, bolt, BOLT_RECORD_NAME);
                        if name != 0 {
                            let model = mdf_file_create_model_by_name(c, reader, name as u32)?;
                            if model != 0 {
                                let slot_byte = c.lb(at(bolt, BOLT_RECORD_SLOT));
                                let target = rd(c, this, P_MODEL);
                                call(
                                    c,
                                    RIDER_MODEL_ADD_PART,
                                    &[target, 0, model as u64, slot_byte],
                                )?;
                            }
                        }
                    }
                    let character = rd(c, this, P_CHAR);
                    call(c, BOLT_FILE_RELEASE, &[owner, character, model_slot])?;
                    let manager = gpw(c, GP_BOLT_INDEX);
                    let profile = rd(c, this, P_PROFILE);
                    let part_id = c.lh(at(part, 0));
                    call(
                        c,
                        BOLT_INDEX_SET_MODEL_SLOT,
                        &[manager, profile, part_id, u64::MAX],
                    )?;
                    remaining = remaining.wrapping_sub(1);
                }
                part = addi(part, 4);
                if remaining == 0 {
                    break;
                }
            }
        }
        mdf_file_dtor(c, reader, 2)
    })
}
pub fn rider_preview_poll_models_a(c: &mut Cpu) {
    adapt(c, rider_preview_poll_models_a_entry)
}

fn rider_preview_poll_models_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(rider_preview_poll_models(c, this)?))
}

/// `FEModule_RiderPreviewPlayPendingSpeech` (0x1a0358): the first pending speech handle
/// (`+0xc1c`) is said with `*this` and cleared, else the second (`+0xc20`). Returns the speech
/// call's answer, or the word read when none was pending.
pub fn rider_preview_play_pending_speech(c: &mut Cpu, this: u64) -> R<u64> {
    let first = rd(c, this, P_SPEECH_A);
    if first != 0 {
        let audio = call(c, AUDIO_GET_INSTANCE, &[])?;
        let who = rd(c, this, P_CHAR);
        let v0 = call(c, AUDIO_RIDER_SAY_BD, &[audio, who])?;
        wr(c, this, P_SPEECH_A, 0);
        return Ok(v0);
    }
    let second = rd(c, this, P_SPEECH_B);
    if second == 0 {
        return Ok(second);
    }
    let audio = call(c, AUDIO_GET_INSTANCE, &[])?;
    let who = rd(c, this, P_CHAR);
    let v0 = call(c, AUDIO_RIDER_SAY_BC, &[audio, who])?;
    wr(c, this, P_SPEECH_B, 0);
    Ok(v0)
}
pub fn rider_preview_play_pending_speech_a(c: &mut Cpu) {
    adapt(c, rider_preview_play_pending_speech_a_entry)
}

fn rider_preview_play_pending_speech_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(rider_preview_play_pending_speech(c, this)?))
}

/// `FEModule_SetRiderPreviewIndices` (0x1a0498): number the two previews' `+4` words 0 and 1
/// (leaves the loop's last compare, 0, in `v0`).
pub fn set_rider_preview_indices(c: &mut Cpu, this: u64) -> u64 {
    for index in 0..2u64 {
        wr(
            c,
            addi(this, (P_STRIDE * index as u32) as i32),
            P_PROFILE,
            index,
        );
    }
    0
}
pub fn set_rider_preview_indices_a(c: &mut Cpu) {
    adapt(c, set_rider_preview_indices_a_entry)
}

fn set_rider_preview_indices_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(set_rider_preview_indices(c, this)))
}

// ---------------------------------------------------------------------------------------------
// FEModule_RiderPreviewRender (0x19ee88).

/// The irradiance set the preview's lights come from, the weights `Irradiance_AddScaled` uses,
/// the entry name per rider type (the old body's jump table at 0x460b40, in type order; any
/// other type uses `fe_map`) and the name of the root bone.
const IRRADIANCE_SET: u32 = 0x0050_47f8;
const IRRADIANCE_WEIGHTS: u32 = 0x0050_4810;
const PREVIEW_LIGHT_NAMES: [u32; 10] = [
    0x004a_1620,
    0x004a_1628,
    0x004a_1980,
    0x004a_1638,
    0x004a_1640,
    0x004a_1988,
    0x004a_1650,
    0x004a_1990,
    0x004a_1660,
    0x004a_1998,
];
const PREVIEW_LIGHT_NAME_OTHER: u32 = 0x004a_19a0;
const ROOT_BONE_NAME: u32 = 0x004a_1978;
/// The graphics manager's `SetLights(lights, count)` slot, its draw state and the draw state's
/// flag word with the layer in bits 5..9.
const GFX_SLOT_SET_LIGHTS: u32 = 0x228;
const GFX_DRAW_STATE: u32 = 0xe84;
const DRAW_STATE_FLAGS: u32 = 0x8;
const DRAW_LAYER_MASK: u32 = 0x3e0;

/// The irradiance entry a preview of rider type `kind` is lit with: types 7 and 8 (and type 0
/// with the outfit override) use type 6's.
fn preview_light_name(kind: i32, outfit: bool) -> u32 {
    let kind = if (outfit && kind == 0) || kind == 7 || kind == 8 {
        6
    } else {
        kind
    };
    usize::try_from(kind)
        .ok()
        .and_then(|k| PREVIEW_LIGHT_NAMES.get(k))
        .copied()
        .unwrap_or(PREVIEW_LIGHT_NAME_OTHER)
}

/// `void FEModule_RiderPreviewRender(FERiderPreview* self)` (0x19ee88): draw the front-end rider
/// preview once it is loaded and posed: build its light set (the irradiance entry for its type,
/// plus a light relative to the root bone), set it on the graphics manager (the set is lent to
/// that virtual call, a real boundary), draw the model (in the preview's layer, if any) and its
/// attached effects, then restore the draw state's layer field. Returns what the old body left in
/// `v0`: the loaded word of a failed readiness check, 0, or the restored draw-state word.
pub fn rider_preview_render(c: &mut Cpu, this: u64) -> R<u64> {
    let pending = rd(c, this, P_PENDING);
    if (pending as i64) >= 0 {
        return Ok(pending);
    }
    if rd(c, this, P_MODEL) == 0 || rd(c, this, P_POSED) == 0 {
        return Ok(0);
    }

    // The light set: the type's entry scaled by one, then the sun term (the root bone's
    // position as the camera sees it).
    let outfit = rd(c, this, P_OUTFIT) != 0;
    let kind = rd(c, this, P_CHAR) as u32 as i32;
    let entry = call(
        c,
        IRRADIANCE_GET_ENTRY_BY_NAME,
        &[sx(IRRADIANCE_SET), sx(preview_light_name(kind, outfit))],
    )?;
    let entry = read_irradiance(c, entry as u32);
    let weights = [0, 4, 8, 12].map(|o| FpuF32(c.bus.read32(IRRADIANCE_WEIGHTS + o)));
    let mut lights: IrradianceValue = [[FpuF32::ZERO; 4]; 10];
    irradiance_add_scaled_value(&mut lights, &entry, weights, FpuF32::ONE);

    let model = rd(c, this, P_MODEL);
    let bone = call(c, RIDER_MODEL_FIND_BONE, &[model, 0, sx(ROOT_BONE_NAME)])?;
    let model = rd(c, this, P_MODEL);
    let bones = sx(read_model(c, model as u32, |m| m.bones));
    // The skeleton is a typed array: write it back before reading its block.
    c.release_object(bones as u32);
    let position = c
        .bus
        .read128((bone as u32).wrapping_shl(5).wrapping_add(bones as u32));
    let sun = [0, 32, 64, 96].map(|shift| VuF32((position >> shift) as u32));
    irradiance_add_camera_relative_light_value(c, |_| sun, FpuF32::ONE)?.add_to(&mut lights);

    // `GrMan->SetLights(&lights, 1)`: the set is lent to the virtual call.
    let gfx = gpw(c, GP_GFX);
    let (receiver, target) = vslot(c, gfx, GFX_VTABLE, GFX_SLOT_SET_LIGHTS);
    lend(c, IRRADIANCE_SIZE, |c, buffer| {
        write_irradiance(c, buffer, &lights);
        call(c, target, &[receiver, buffer as u64, 1, gfx])
    })?;

    // The draw state's layer field (bits 5..9): the preview's layer for the two draws.
    let gfx = gpw(c, GP_GFX);
    let state = rd(c, gfx, GFX_DRAW_STATE);
    let layer = rd(c, this, P_LAYER);
    let flags = rd(c, state, DRAW_STATE_FLAGS) as u32;
    let saved_layer = (flags & DRAW_LAYER_MASK) >> 5;
    if (layer as i64) >= 0 {
        let word = (flags & !DRAW_LAYER_MASK) | ((layer as u32) << 5 & DRAW_LAYER_MASK);
        wr(c, state, DRAW_STATE_FLAGS, word as u64);
    }
    let model = rd(c, this, P_MODEL);
    call(c, RIDER_MODEL_RENDER, &[model, 0, 0, 0])?;
    let fx = rd(c, this, P_FX_A);
    call(c, ATTACHED_EMITTER_FX_RENDER, &[fx])?;

    let gfx = gpw(c, GP_GFX);
    let state = rd(c, gfx, GFX_DRAW_STATE);
    let flags = rd(c, state, DRAW_STATE_FLAGS);
    let restored = (flags & !(DRAW_LAYER_MASK as u64)) | (saved_layer << 5) as u64;
    wr(c, state, DRAW_STATE_FLAGS, restored);
    Ok(restored)
}
pub fn rider_preview_render_a(c: &mut Cpu) {
    adapt(c, rider_preview_render_a_entry)
}

fn rider_preview_render_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(rider_preview_render(c, this)?))
}

/// `FEModule_RenderRiderPreviews` (0x1a0598): point the graphics manager's render words at 0x2e /
/// 0x2f and its saved word at `+0x1008`, then render each ready preview. Returns 0 (the loop's
/// last compare).
pub fn render_rider_previews(c: &mut Cpu, this: u64) -> R<u64> {
    let gfx = gpw(c, GP_GFX);
    wr(c, gfx, 0x24, 0x2e);
    let end = addi(this, P_END as i32);
    let saved = rd(c, gfx, 0x1008);
    wr(c, gfx, 0x84, 0x2f);
    wr(c, gfx, 0x10a8, saved);
    let mut preview = this;
    let mut ready = rd(c, preview, P_READY);
    loop {
        if ready != 0 {
            call(c, PREVIEW_RENDER, &[preview])?;
        }
        preview = addi(preview, P_STRIDE as i32);
        if (preview as i64) < (end as i64) {
            ready = rd(c, preview, P_READY);
        } else {
            return Ok(0);
        }
    }
}
pub fn render_rider_previews_a(c: &mut Cpu) {
    adapt(c, render_rider_previews_a_entry)
}

fn render_rider_previews_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(render_rider_previews(c, this)?))
}

/// `FEModule_GetRiderPreview_2_Thunk` (0x1dcb70): `FEModule_GetRiderPreview_2(this + 0xb0, index)`
/// (the preview address at `index`; `a1` is forwarded untouched).
pub fn get_rider_preview_2_thunk(c: &mut Cpu, this: u64, index: u64) -> R<u64> {
    call(c, GET_RIDER_PREVIEW_2, &[addi(this, 0xb0), index])
}
pub fn get_rider_preview_2_thunk_a(c: &mut Cpu) {
    adapt(c, get_rider_preview_2_thunk_a_entry)
}

fn get_rider_preview_2_thunk_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let index = a.d(1);
    Ok(Out::raw(get_rider_preview_2_thunk(c, this, index)?))
}

/// `FEModule_GetRiderPreview_Thunk` (0x1dcb90): `FEModule_GetRiderPreview(this + 0xb0, index)`.
pub fn get_rider_preview_thunk(c: &mut Cpu, this: u64, index: u64) -> R<u64> {
    call(c, GET_RIDER_PREVIEW, &[addi(this, 0xb0), index])
}
pub fn get_rider_preview_thunk_a(c: &mut Cpu) {
    adapt(c, get_rider_preview_thunk_a_entry)
}

fn get_rider_preview_thunk_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let index = a.d(1);
    Ok(Out::raw(get_rider_preview_thunk(c, this, index)?))
}

/// `FEModule_RiderPreviewUpdate` (0x19f138): the per-frame update of one preview. While a
/// character load is pending (`+0xcd4 >= 0`) wait until the graphics manager's count (vtable
/// slot `+0x390`) passes the pending index, then restart the load; otherwise, for a valid
/// character (< 10), advance one load stage (models polled `+0xcbc`, textures polled `+0xcb8`,
/// model set up `+0xcb4`, bolt materials applied `+0xcc0`). A ready preview (`+0xcc8`) ticks its
/// animation, applies the transform and updates its two effects. Returns the last `v0`.
pub fn rider_preview_update(c: &mut Cpu, this: u64) -> R<u64> {
    let pending = rd(c, this, P_PENDING);
    let gfx = gpw(c, GP_GFX);
    if (pending as i64) >= 0 {
        let count = vcall(c, gfx, GFX_VTABLE, 0x390, &[gfx])?;
        let pending = rd(c, this, P_PENDING);
        if (pending as i64) < (count as i64) {
            let profile = rd(c, this, P_PROFILE);
            let next_a = rd(c, this, P_NEXT_A);
            let next_b = rd(c, this, P_NEXT_B);
            wr(c, this, P_PENDING, u64::MAX);
            call(c, PREVIEW_LOAD_CHAR, &[this, profile, next_a, next_b])?;
        }
    } else {
        let character = rd(c, this, P_CHAR);
        if (character as u32) >= 10 {
            return Ok(0);
        }
        update_stage(c, this)?;
    }
    let ready = rd(c, this, P_READY);
    if ready == 0 {
        return Ok(0);
    }
    let anim = rd(c, this, P_ANIM);
    if anim != 0 {
        call_f12(c, ANIM_UPDATE, &[anim, 0], 0x3f80_0000)?;
        let anim = rd(c, this, P_ANIM);
        call(c, ANIM_DISPATCH_END_EVENTS, &[anim])?;
    }
    call(c, PREVIEW_APPLY_TRANSFORM, &[this])?;
    let fx = rd(c, this, P_FX_A);
    call(c, EMITTER_FX_UPDATE, &[fx])?;
    let fx = rd(c, this, P_FX_B);
    call(c, BOLT_ON_FX_UPDATE, &[fx])
}
pub fn rider_preview_update_a(c: &mut Cpu) {
    adapt(c, rider_preview_update_a_entry)
}

fn rider_preview_update_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(rider_preview_update(c, this)?))
}

/// One load stage of `FEModule_RiderPreviewUpdate`: poll the models, then the textures (then set
/// the model up), then apply the bolt materials; each stage that has work ends the update step
/// (the caller then looks at the ready flag).
fn update_stage(c: &mut Cpu, this: u64) -> R<()> {
    let mut models_done = rd(c, this, P_MODELS_DONE);
    if models_done == 0 {
        let polled = call(c, PREVIEW_POLL_MODELS, &[this])?;
        if polled != 0 {
            wr(c, this, P_MODELS_DONE, 1);
            return Ok(());
        }
        models_done = rd(c, this, P_MODELS_DONE);
        if models_done == 0 {
            return Ok(());
        }
    }
    let textures_done = rd(c, this, P_TEXTURES_DONE);
    if textures_done != 0 {
        models_done = rd(c, this, P_MODELS_DONE);
    } else {
        let polled = call(c, PREVIEW_POLL_TEXTURES, &[this])?;
        if polled != 0 {
            let set_up = rd(c, this, P_MODEL_SETUP);
            wr(c, this, P_TEXTURES_DONE, 1);
            if set_up == 0 {
                call(c, PREVIEW_SETUP_MODEL, &[this])?;
            }
            return Ok(());
        }
        models_done = rd(c, this, P_MODELS_DONE);
    }
    if models_done == 0 {
        return Ok(());
    }
    if rd(c, this, P_TEXTURES_DONE) == 0 || rd(c, this, P_MODEL_SETUP) == 0 {
        return Ok(());
    }
    if rd(c, this, P_MATERIALS_DONE) != 0 {
        return Ok(());
    }
    call(c, PREVIEW_APPLY_BOLT_MATERIALS, &[this])?;
    let dirty = rd(c, this, P_DIRTY);
    wr(c, this, P_MATERIALS_DONE, 1);
    let ready = if dirty != 0 || rd(c, this, P_READY) != 0 {
        1
    } else {
        0
    };
    wr(c, this, P_READY, ready);
    wr(c, this, P_DIRTY, 0);
    Ok(())
}

const FX_CTOR: u32 = 0x002f_1890;
const BOLT_FX_CTOR: u32 = 0x002e_ca68;
const RIDER_MODEL_CTOR: u32 = 0x0030_d4b8;
const RIDER_MODEL_ALLOC_REFS: u32 = 0x0030_d840;
const FX_SET_MODEL: u32 = 0x002f_19f0;
const PREVIEW_UNLOAD: u32 = 0x0019_eba0;
const PREVIEW_REQUEST_BOLT_MODELS: u32 = 0x0019_ff00;
const PREVIEW_REQUEST_EXTRA_TEXTURES: u32 = 0x0019_e7f0;
const PREVIEW_REQUEST_BOLT_TEXTURES: u32 = 0x0019_fbe0;
const PREVIEW_UPDATE: u32 = 0x0019_f138;
/// The offset of a preview's slot word and its character bit mask.
const P_SLOT: u32 = 0x10;
const P_MASK: u32 = 0xcd8;
/// The character bit masks (`.rodata` jump table 0x460b00: characters 0..=9).
const CHARACTER_MASKS: [u32; 10] = [1, 4, 0x20, 2, 8, 0x100, 0x200, 0x80, 0x10, 0x40];

/// `FEModule_RiderPreviewLoadChar` (0x19e960): load `character` (outfit `slot`) into the preview.
/// Already loaded: 1. Otherwise unload the current one (if any), reset the preview fields, build
/// its two effect objects and the model, request the models, the extra textures (slot != 0) and
/// the textures, update once and record the character's bit mask. Returns 1.
pub fn rider_preview_load_char(
    c: &mut Cpu,
    this: u64,
    profile: u64,
    character: u64,
    slot: u64,
) -> R<u64> {
    let instance = call(c, BELIB_GET_INSTANCE, &[])?;
    let interface = call(c, BELIB_GET_INTERFACE, &[instance, 9])?;
    let mut current = rd(c, this, P_CHAR);
    if current == character {
        if rd(c, this, P_SLOT) == slot {
            return Ok(1);
        }
        current = rd(c, this, P_CHAR);
    }
    if (current as i64) >= 0 {
        call(c, PREVIEW_UNLOAD, &[this])?;
    }
    let dirty = rd(c, this, P_DIRTY);
    let ready = rd(c, this, P_READY);
    wr(c, this, P_SLOT, slot);
    wr(c, this, P_PROFILE, profile);
    wr(c, this, P_CHAR, character);
    wr(c, this, P_NEXT_B, 0);
    wr(c, this, P_POSED, 0);
    wr(c, this, P_READY, 0);
    wr(c, this, P_MODEL_SETUP, 0);
    wr(c, this, P_TEXTURES_DONE, 0);
    wr(c, this, P_MODELS_DONE, 0);
    wr(c, this, P_MATERIALS_DONE, 0);
    wr(c, this, P_NEXT_A, u64::MAX);
    wr(c, this, P_DIRTY, (dirty != 0 || ready != 0) as u64);
    let memory = call(
        c,
        MEM_ALLOC_NAMED,
        &[0xa8, la(0x0046_0000, 0xac0) as u64, 0, 0],
    )?;
    let emitter = call(c, FX_CTOR, &[memory, this])?;
    wr(c, this, P_FX_A, emitter);
    let memory = call(
        c,
        MEM_ALLOC_NAMED,
        &[0xc8, la(0x0046_0000, 0xad8) as u64, 0, 0],
    )?;
    let emitter = rd(c, this, P_FX_A);
    let bolt_on = call(c, BOLT_FX_CTOR, &[memory, this, emitter])?;
    wr(c, this, P_FX_B, bolt_on);
    let memory = call(
        c,
        MEM_ALLOC_NAMED,
        &[0x160, la(0x0046_0000, 0xaf0) as u64, 0, 0],
    )?;
    let model = call(c, RIDER_MODEL_CTOR, &[memory])?;
    wr(c, this, P_MODEL, model);
    call(c, RIDER_MODEL_ALLOC_REFS, &[model, 0x64, 0xf])?;
    let emitter = rd(c, this, P_FX_A);
    let model = rd(c, this, P_MODEL);
    call(c, FX_SET_MODEL, &[emitter, model])?;
    let record = call(c, BE_GET_CHAR_PROFILE, &[interface, profile, character])?;
    let slot_now = rd(c, this, P_SLOT);
    call(
        c,
        PREVIEW_REQUEST_BOLT_MODELS,
        &[this, record, 0, slot_now, 1],
    )?;
    if rd(c, this, P_SLOT) != 0 {
        call(c, PREVIEW_REQUEST_EXTRA_TEXTURES, &[this, record])?;
    }
    call(c, PREVIEW_REQUEST_BOLT_TEXTURES, &[this, record, 0, 1])?;
    call(c, PREVIEW_UPDATE, &[this])?;
    let now = rd(c, this, P_CHAR);
    if (now as u32) < 10 {
        wr(c, this, P_MASK, CHARACTER_MASKS[now as usize] as u64);
    }
    Ok(1)
}
pub fn rider_preview_load_char_a(c: &mut Cpu) {
    adapt(c, rider_preview_load_char_a_entry)
}

fn rider_preview_load_char_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let profile = a.d(1);
    let character = a.d(2);
    let slot = a.d(3);
    Ok(Out::raw(rider_preview_load_char(
        c, this, profile, character, slot,
    )?))
}

// ---------------------------------------------------------------------------------------------
// FEModule (fereal.cpp): the front-end application module.

const UI_STATE_CTOR: u32 = 0x0039_e2a0;
const UI_STATE_MGR_ADD_BACKGROUND_STATE: u32 = 0x0039_f238;
const UI_STATE_MGR_SWITCH_STATE: u32 = 0x0039_f400;
const UI_ENGINE_CREATE_SCREEN: u32 = 0x0039_7cc0;
const UI_SCREEN_START_THREAD: u32 = 0x0039_c870;
const UI_SCREEN_FIND_OBJECT: u32 = 0x0039_d860;
const FE_NET_HOOK2_DTOR: u32 = 0x0026_39b0;
const FE_NET_HOOK_DTOR: u32 = 0x0026_3678;
const FE_MODULE_BASE_DTOR: u32 = 0x0019_57d0;
const BE_RESET_PLAYER_PROFILE: u32 = 0x0014_de28;
const BE_LIBRARY_SET_PHASE: u32 = 0x0014_de68;
const GFX_SNAPSHOT_TEXTURE_TABLE: u32 = 0x0036_9ff8;
const FE_LOCALE_UNLOAD_GAME_TABLES: u32 = 0x0019_5e58;
const FE_FLOW_STATE_INIT: u32 = 0x001a_0648;
const FE_FLOW_STATE_FREE: u32 = 0x001a_06b0;
const APP_MODULE_TRY_EXIT: u32 = 0x0023_1cf0;
const VID_ENGINE_PLAYER_DTOR: u32 = 0x0025_3418;
const FE_MODULE_UNLOAD_RIDER_PREVIEWS: u32 = 0x001a_04c8;
const FE_MODULE_UNLOAD_ANIM_DATA: u32 = 0x001a_2bc0;
const BOLT_FILE_CACHE_SHUTDOWN: u32 = 0x0019_cf40;
const IRRADIANCE_FREE: u32 = 0x0038_adb0;
const AUDIO_UNLOAD_FRONT_END_AUDIO: u32 = 0x0028_6200;
const ANIM_MAP_UNREGISTER_BANK: u32 = 0x0031_4fe8;
const ANIM_DATA_FREE_CHAN_CACHES: u32 = 0x0031_1110;
const ADF_DATA_SOURCE_DTOR: u32 = 0x0031_12c8;
const FE_STATE_TITLE_CTOR: u32 = 0x0019_4738;
const FE_STATE_LODGE_CTOR: u32 = 0x001f_3700;
const FE_STATE_RELOGIN_CTOR: u32 = 0x001d_5038;
const COMM_SYSTEM_CLOSE_CHANNEL: u32 = 0x0025_5cc8;
const VOIP_MAN_DEACTIVATE: u32 = 0x0026_6e88;
const VOIP_MAN_STOP: u32 = 0x0026_6df8;
const LOBBY_MAN_CONNECT: u32 = 0x0025_b6d8;
const BE_RESTORE_PLAYER_SETUP: u32 = 0x0014_eca0;
const FE_MODULE_GET_PLAYER_PAD_MASK: u32 = 0x001a_1cd0;

/// The `FEModule` fields: the UI state manager (`+0xc`), the two cursor words after the
/// 0xb0000 offset and the flow-state frame counter.
const M_MANAGER: u32 = 0x0c;
const M_BIG: u32 = 0xb_0000;
const M_VIDEO: u32 = 0x5ad4;
const M_VIDEO_2: u32 = 0x5ad8;
const M_FRAMES: u32 = 0x5adc;
const GP_FLOW_STATE: i32 = 0x1d90;

/// `FEModule_dtor` (0x1a1d50): restore the base vtable, destroy the two embedded net hooks
/// (flags 2) and run the base destructor with the caller's delete flags.
pub fn fe_module_dtor(c: &mut Cpu, this: u64, flags: u64) -> R<u64> {
    wr(c, this, 0, la(0x0047_0000, -0x2840) as u64);
    call(
        c,
        FE_NET_HOOK2_DTOR,
        &[addi(this, (M_BIG | 0x5abc) as i32), 2],
    )?;
    call(
        c,
        FE_NET_HOOK_DTOR,
        &[addi(this, (M_BIG | 0x5ab0) as i32), 2],
    )?;
    call(c, FE_MODULE_BASE_DTOR, &[this, flags])
}
pub fn fe_module_dtor_a(c: &mut Cpu) {
    adapt(c, fe_module_dtor_a_entry)
}

fn fe_module_dtor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let flags = a.d(1);
    Ok(Out::raw(fe_module_dtor(c, this, flags)?))
}

/// `FEModule_Enter` (0x1a1dc0): when the profile reset flag (`gp - 0x1738`) is set, reset the three
/// player profiles and clear its table; then clear the module's counters, reset the phase, snapshot
/// the texture table, unload the game locale tables, clear three globals, send the graphics
/// manager (vtable slot `+0x78`) a zero vector (scratch lent for the call), initialise the flow
/// state and call the module's own virtual method at slot `+0x40`. Returns that call's answer.
pub fn fe_module_enter(c: &mut Cpu, this: u64) -> R<u64> {
    let reset = gpw(c, -0x1738);
    if reset != 0 {
        for player in 0..3 {
            let instance = call(c, BELIB_GET_INSTANCE, &[])?;
            call(c, BE_RESET_PLAYER_PROFILE, &[instance, player])?;
        }
        call(c, EA_MEM_SET, &[0x0053_08b8, 0, 0x20])?;
        let address = gp_at(c, -0x1738);
        c.sw(address, 0);
    }
    let base = addi(this, M_BIG as i32);
    wr(c, base, M_FRAMES, 0);
    wr(c, base, M_VIDEO_2, 0);
    call(c, BE_LIBRARY_SET_PHASE, &[0])?;
    let gfx = gpw(c, GP_GFX);
    call(c, GFX_SNAPSHOT_TEXTURE_TABLE, &[gfx])?;
    let app = gpw(c, GP_APP);
    let locale = rd(c, app, 0x8c);
    call(c, FE_LOCALE_UNLOAD_GAME_TABLES, &[locale])?;
    for offset in [0x1234, 0x14e8, 0x12d8] {
        let address = gp_at(c, offset);
        c.sw(address, 0);
    }
    let gfx = gpw(c, GP_GFX);
    lend(c, 0x10, |c, vector| {
        for word in 0..3 {
            c.sw(vector + 4 * word, 0);
        }
        vcall(c, gfx, GFX_VTABLE, 0x78, &[vector as u64])
    })?;
    let flow = sx(gp_at(c, GP_FLOW_STATE));
    call(c, FE_FLOW_STATE_INIT, &[flow, 0x56])?;
    vcall(c, this, 0, 0x40, &[])
}
pub fn fe_module_enter_a(c: &mut Cpu) {
    adapt(c, fe_module_enter_a_entry)
}

fn fe_module_enter_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(fe_module_enter(c, this)?))
}

/// `FEModule_TryExit` (0x1a2128): when the application module may exit, destroy the video player
/// (flags 3), clear the cursor words and `gp - 0x1724`, free the flow state. Returns 1, else 0.
pub fn fe_module_try_exit(c: &mut Cpu, this: u64) -> R<u64> {
    let may_exit = call(c, APP_MODULE_TRY_EXIT, &[this])?;
    if may_exit == 0 {
        return Ok(0);
    }
    let base = addi(this, M_BIG as i32);
    let player = rd(c, base, M_VIDEO);
    if player != 0 {
        call(c, VID_ENGINE_PLAYER_DTOR, &[player, 3])?;
        wr(c, base, M_VIDEO, 0);
    }
    wr(c, base, M_VIDEO_2, 0);
    let address = gp_at(c, -0x1724);
    c.sw(address, 0);
    wr(c, base, M_FRAMES, 0);
    let flow = sx(gp_at(c, GP_FLOW_STATE));
    call(c, FE_FLOW_STATE_FREE, &[flow])?;
    Ok(1)
}
pub fn fe_module_try_exit_a(c: &mut Cpu) {
    adapt(c, fe_module_try_exit_a_entry)
}

fn fe_module_try_exit_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(fe_module_try_exit(c, this)?))
}

/// `FEModule_Unload` (0x1a2190): the graphics manager's slot `+0x98`, the animation data, the rider
/// previews (`this + 0xb0`), the BoltFile cache (`this + 0x1a70`), the irradiance set, the
/// application's two module words, and the front-end audio. Returns the audio unload's answer.
pub fn fe_module_unload(c: &mut Cpu, this: u64) -> R<u64> {
    let gfx = gpw(c, GP_GFX);
    vcall(c, gfx, GFX_VTABLE, 0x98, &[gfx])?;
    call(c, FE_MODULE_UNLOAD_ANIM_DATA, &[this])?;
    call(c, FE_MODULE_UNLOAD_RIDER_PREVIEWS, &[addi(this, 0xb0)])?;
    call(c, BOLT_FILE_CACHE_SHUTDOWN, &[addi(this, 0x1a70)])?;
    call(c, IRRADIANCE_FREE, &[0x0050_47f8])?;
    let app = gpw(c, GP_APP);
    wr(c, app, 0x80, 0);
    wr(c, app, 0x7c, 0);
    let audio = call(c, AUDIO_GET_INSTANCE, &[])?;
    call(c, AUDIO_UNLOAD_FRONT_END_AUDIO, &[audio])
}
pub fn fe_module_unload_a(c: &mut Cpu) {
    adapt(c, fe_module_unload_a_entry)
}

fn fe_module_unload_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(fe_module_unload(c, this)?))
}

/// `FEModule_UnloadAnimData` (0x1a2bc0): unload the one animation bank in `gp + 0xd08`'s table:
/// unregister it, clear its slot, free its channel caches and destroy it (flags 3). Returns the
/// table pointer when the slot was empty, else the destructor's answer.
pub fn fe_module_unload_anim_data(c: &mut Cpu) -> R<u64> {
    let table = gpw(c, 0xd08);
    // The bank pointer as `lw` loads it (sign-extended).
    let bank = read_database(c, table as u32, |d| d.data_sources[0]) as i32 as i64 as u64;
    if bank == 0 {
        return Ok(table);
    }
    let registry = gpw(c, 0xd8c);
    call(c, ANIM_MAP_UNREGISTER_BANK, &[registry, bank])?;
    let table = gpw(c, 0xd08);
    with_database(c, table as u32, |d| d.data_sources[0] = 0);
    call(c, ANIM_DATA_FREE_CHAN_CACHES, &[table, bank])?;
    call(c, ADF_DATA_SOURCE_DTOR, &[bank, 3])
}
pub fn fe_module_unload_anim_data_a(c: &mut Cpu) {
    adapt(c, fe_module_unload_anim_data_a_entry)
}

fn fe_module_unload_anim_data_a_entry(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::raw(fe_module_unload_anim_data(c)?))
}

/// `FEModule_v08` (0x1a2c40, `cFERealFE_LoadStartState`): build the base UI state (0x48 bytes, the
/// static vtable at 0x46bc58 and its slot-0x20 method), add it as the manager's background state
/// and, by the start mode in `gp - 0x172c` (0: title, 0x27: lodge, 0x34: relogin), create and
/// switch to that state. Returns what the old body left in `v0`.
pub fn fe_module_load_start_state(c: &mut Cpu, this: u64) -> R<u64> {
    let state = call(
        c,
        MEM_ALLOC_NAMED,
        &[0x48, la(0x0046_0000, 0x1358) as u64, 0, 0],
    )?;
    let manager = rd(c, this, M_MANAGER);
    call(c, UI_STATE_CTOR, &[state, manager])?;
    let table = la(0x0047_0000, -0x43a8) as u64;
    let delta = c.lh(at(table, 0x20));
    let method = c.lw(at(table, 0x24)) as u32;
    wr(c, state, VTABLE, table);
    call(c, method, &[add32(state, delta as u32), manager])?;
    let manager = rd(c, this, M_MANAGER);
    call(
        c,
        UI_STATE_MGR_ADD_BACKGROUND_STATE,
        &[addi(manager, 0x18), state],
    )?;
    let mode = gpw(c, -0x172c);
    if mode == 0x34 {
        return relogin_start(c, this);
    }
    if (mode as i64) >= 53 {
        return Ok(0);
    }
    if mode == 0 {
        let address = gp_at(c, -0x1718);
        c.sw(address, 0);
        let memory = call(
            c,
            MEM_ALLOC_NAMED,
            &[0x4c, la(0x0046_0000, -0x1d70) as u64, 0, 0],
        )?;
        let manager = rd(c, this, M_MANAGER);
        let title = call(c, FE_STATE_TITLE_CTOR, &[memory, manager])?;
        let manager = rd(c, this, M_MANAGER);
        return call(c, UI_STATE_MGR_SWITCH_STATE, &[addi(manager, 0x18), title]);
    }
    if mode == 0x27 {
        let address = gp_at(c, -0x1718);
        c.sw(address, 1);
        let memory = call(
            c,
            MEM_ALLOC_NAMED,
            &[0x58, la(0x0046_0000, 0x1188) as u64, 0, 0],
        )?;
        let manager = rd(c, this, M_MANAGER);
        let lodge = call(c, FE_STATE_LODGE_CTOR, &[memory, manager])?;
        let manager = rd(c, this, M_MANAGER);
        let v0 = call(c, UI_STATE_MGR_SWITCH_STATE, &[addi(manager, 0x18), lodge])?;
        let address = gp_at(c, -0x172c);
        c.sw(address, 0);
        return Ok(v0);
    }
    Ok(0x27)
}
pub fn fe_module_load_start_state_a(c: &mut Cpu) {
    adapt(c, fe_module_load_start_state_a_entry)
}

fn fe_module_load_start_state_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(fe_module_load_start_state(c, this)?))
}

/// The relogin start (`gp - 0x172c == 0x34`): the relogin state (0x6d4 bytes) is created and
/// switched to, the comm channel, the voip manager and the lobby are wound down, the profile
/// restored and the first two players reset. Returns the last reset's answer.
fn relogin_start(c: &mut Cpu, this: u64) -> R<u64> {
    let address = gp_at(c, -0x1718);
    c.sw(address, 0);
    let memory = call(
        c,
        MEM_ALLOC_NAMED,
        &[0x6d4, la(0x0046_0000, 0x1370) as u64, 0, 0],
    )?;
    let manager = rd(c, this, M_MANAGER);
    let state = call(c, FE_STATE_RELOGIN_CTOR, &[memory, manager])?;
    let manager = rd(c, this, M_MANAGER);
    call(c, UI_STATE_MGR_SWITCH_STATE, &[addi(manager, 0x18), state])?;
    let comm = gpw(c, -0x204);
    let channel = gpw(c, -0x238);
    let field = rd(c, comm, 0x6c);
    call(c, COMM_SYSTEM_CLOSE_CHANNEL, &[channel, field])?;
    let voip = gpw(c, 0x304);
    call(c, VOIP_MAN_DEACTIVATE, &[voip])?;
    let voip = gpw(c, 0x304);
    call(c, VOIP_MAN_STOP, &[voip])?;
    let lobby = gpw(c, -0xc8);
    call(c, LOBBY_MAN_CONNECT, &[lobby, 1])?;
    let app = gpw(c, GP_APP);
    let interface_owner = rd(c, app, 0x78);
    let interface = call(c, BELIB_GET_INTERFACE, &[interface_owner, 7])?;
    call(c, BE_RESTORE_PLAYER_SETUP, &[interface, 0])?;
    let instance = call(c, BELIB_GET_INSTANCE, &[])?;
    call(c, BE_RESET_PLAYER_PROFILE, &[instance, 1])?;
    let instance = call(c, BELIB_GET_INSTANCE, &[])?;
    let v0 = call(c, BE_RESET_PLAYER_PROFILE, &[instance, 2])?;
    let address = gp_at(c, -0x172c);
    c.sw(address, 0);
    Ok(v0)
}

// ---------------------------------------------------------------------------------------------
// cFEStateRewardsRoom (festatetrophyroom.cpp).

const RR_ENGINE: u32 = 0x10;
const RR_SCREEN: u32 = 0x40;
const RR_PLAYER: u32 = 0x44;
const RR_REWARDS: u32 = 0x48;
const RR_USER: u32 = 0x4c;
const RR_PAD_MASK: u32 = 0x15;
const BE_NEW_PLAYER_GET_CHARACTER_BY_SLOT: u32 = 0x0014_7488;
const AUDIO_SET_FE_MUSIC_SCREEN: u32 = 0x0028_f140;
const REWARDS_ROOM_SET_COUNT_TEXT: u32 = 0x001d_4f90;

/// `cFEStateRewardsRoom_ctor` (0x1d4bc8): the UI state constructor with the caller's lanes, the
/// state constant 0x2e at `+0xc`, the rewards-room vtable, the player (a2's low byte,
/// sign-extended) at `+0x44`, its pad mask and user word, and the player's character by slot.
/// Returns `this`.
pub fn rewards_room_ctor(c: &mut Cpu, this: u64, a1: u64, a2: u64, a3: u64) -> R<u64> {
    let player = (a2 as u8 as i8) as i64 as u64;
    call(c, UI_STATE_CTOR, &[this, a1, a2, a3])?;
    wr(c, this, 0x0c, 0x2e);
    wr(c, this, VTABLE, la(0x0047_0000, -0x6a18) as u64);
    c.sb(at(this, RR_PLAYER), player);
    let engine = rd(c, this, RR_ENGINE);
    let first = rd(c, engine, 0);
    let mask = call(c, FE_MODULE_GET_PLAYER_PAD_MASK, &[first, player])?;
    wr(c, this, RR_USER, a3);
    c.sb(at(this, RR_PAD_MASK), mask);
    let instance = call(c, BELIB_GET_INSTANCE, &[])?;
    let interface = call(c, BELIB_GET_INTERFACE, &[instance, 1])?;
    let slot = c.lb(at(this, RR_PLAYER));
    let character = call(c, BE_NEW_PLAYER_GET_CHARACTER_BY_SLOT, &[interface, slot])?;
    wr(c, this, RR_REWARDS, character);
    Ok(this)
}
pub fn rewards_room_ctor_a(c: &mut Cpu) {
    adapt(c, rewards_room_ctor_a_entry)
}

fn rewards_room_ctor_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(rewards_room_ctor(c, this, a1, a2, a3)?))
}

/// `cFEStateRewardsRoom_Init` (0x1d4c60): create and start the `"128rewardsroom"` screen on the
/// state's engine and point the front-end music at it (screen 6). Returns the music call's answer.
pub fn rewards_room_init(c: &mut Cpu, this: u64) -> R<u64> {
    let engine = rd(c, this, RR_ENGINE);
    let name = hash_of(c, la(0x0046_0000, 0x7738))?;
    let screen = call(c, UI_ENGINE_CREATE_SCREEN, &[engine, this, name, 0])?;
    wr(c, this, RR_SCREEN, screen);
    if screen != 0 {
        call(c, UI_SCREEN_START_THREAD, &[screen, 0, 0])?;
    }
    let audio = call(c, AUDIO_GET_INSTANCE, &[])?;
    call(c, AUDIO_SET_FE_MUSIC_SCREEN, &[audio, 6])
}
pub fn rewards_room_init_a(c: &mut Cpu) {
    adapt(c, rewards_room_init_a_entry)
}

fn rewards_room_init_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(rewards_room_init(c, this)?))
}

/// `cFEStateRewardsRoom_OnWidgetCreated` (0x1d4cd8): by the new widget's name hash, set its id
/// (art 5, video 6, poster 3, toys 7, trading cards 4, cheat character 8), or fill the count text
/// of the `txtmdl_N` labels. Returns the id, the text call's answer or the last hash.
pub fn rewards_room_on_widget_created(c: &mut Cpu, this: u64, widget: u64) -> R<u64> {
    let name = rd(c, widget, 0x38);
    let mut hash = 0;
    for (string, id) in [
        (la(0x004a_0000, 0x2000), 5),
        (la(0x004a_0000, 0x2008), 6),
        (la(0x004a_0000, 0x2010), 3),
        (la(0x004a_0000, 0x2018), 7),
        (la(0x0046_0000, 0x7748), 4),
        (la(0x0046_0000, 0x7758), 8),
    ] {
        hash = hash_of(c, string)?;
        if name == hash {
            wr(c, widget, 0x18, id);
            return Ok(id);
        }
    }
    for (string, index) in [
        (la(0x0046_0000, 0x74a8), 5),
        (la(0x0046_0000, 0x74b8), 3),
        (la(0x0046_0000, 0x74c8), 7),
        (la(0x0046_0000, 0x74d8), 4),
        (la(0x0046_0000, 0x74e8), 8),
        (la(0x0046_0000, 0x7768), 6),
    ] {
        hash = hash_of(c, string)?;
        if name == hash {
            return call(c, REWARDS_ROOM_SET_COUNT_TEXT, &[this, index, widget]);
        }
    }
    Ok(hash)
}
pub fn rewards_room_on_widget_created_a(c: &mut Cpu) {
    adapt(c, rewards_room_on_widget_created_a_entry)
}

fn rewards_room_on_widget_created_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let widget = a.d(1);
    Ok(Out::raw(rewards_room_on_widget_created(c, this, widget)?))
}

/// `cFEStateRewardsRoom_OnWidgetAction` (0x1d4ea8): for actions 5 and 6 on a widget, ask the
/// state's first engine object (virtual slot `+0x20` / `+0x28` of its table at `+4`) for the next
/// state, with the widget's `+0x18` word, and switch to it. Returns the answer; other actions
/// return 1 (below 6) or 6; no widget leaves `v0` alone.
pub fn rewards_room_on_widget_action(
    c: &mut Cpu,
    this: u64,
    widget: u64,
    action: u64,
) -> R<Option<u64>> {
    if widget == 0 {
        return Ok(None);
    }
    if action != 5 {
        if action < 6 {
            return Ok(Some(1));
        }
        if action != 6 {
            return Ok(Some(6));
        }
    }
    let engine = rd(c, this, RR_ENGINE);
    let value = rd(c, widget, 0x18);
    let object = rd(c, engine, 0);
    let slot = if action == 5 { 0x20 } else { 0x28 };
    let next = vcall(c, object, 4, slot, &[this, value, object])?;
    if action == 6 && next == 0 {
        return Ok(Some(next));
    }
    let engine = rd(c, this, RR_ENGINE);
    Ok(Some(call(
        c,
        UI_STATE_MGR_SWITCH_STATE,
        &[addi(engine, 0x18), next],
    )?))
}
pub fn rewards_room_on_widget_action_a(c: &mut Cpu) {
    adapt(c, rewards_room_on_widget_action_a_entry)
}

fn rewards_room_on_widget_action_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let widget = a.d(1);
    let action = a.d(2);
    Ok(rewards_room_on_widget_action(c, this, widget, action)?.map_or(Out::VOID, Out::raw))
}

// ---------------------------------------------------------------------------------------------
// LobbyMenu pages (festatenethelppopup.cpp): `MenuSysPage` objects built in place. Each page
// constructor runs the page base constructor, stores its vtable (`+0x12c`) and the first word of
// its data object (`+0x130`), constructs the items inside the page object and inserts them.

const MENU_PAGE_CTOR: u32 = 0x002c_aa58;
const MENU_LABEL_ITEM_CTOR: u32 = 0x002c_d2a0;
const MENU_SPACER_ITEM_CTOR: u32 = 0x002c_d350;
const MENU_TEXT_EDIT_ITEM_CTOR: u32 = 0x002c_e418;
const MENU_ACTION_ITEM_CTOR_3: u32 = 0x002c_cf98;
const MENU_BACK_ITEM_CTOR: u32 = 0x002c_cdf0;
const MENU_PAGE_INSERT_ITEM: u32 = 0x002c_bcc8;
const MENU_SUBMENU_ITEM_CTOR: u32 = 0x002c_ccc8;
const MENU_ACTION_ITEM_CTOR: u32 = 0x002c_cf08;
const STRNCAT: u32 = 0x0041_6958;
const LOBBY_CREATE_ACCOUNT_PAGE: u32 = 0x001d_a648;
const LOBBY_LOGIN_PAGE: u32 = 0x001d_a7e8;
const LOBBY_CREATE_PERSONA_PAGE: u32 = 0x001d_aac8;
const LOBBY_DELETE_PERSONA_PAGE: u32 = 0x001d_abd0;
const LM_VTABLE: u32 = 0x12c;
const LM_DATA: u32 = 0x130;
const LM_EMPTY_STRING: u32 = 0x004a_1408;

/// The page base constructor, the page's vtable and the first word of its data object.
fn page_start(c: &mut Cpu, this: u64, vtable: u32, data: u64, data_slot: u32) -> R<()> {
    call(c, MENU_PAGE_CTOR, &[this])?;
    wr(c, this, LM_VTABLE, vtable as u64);
    let word = rd(c, data, 0);
    wr(c, this, data_slot, word);
    Ok(())
}

/// Insert each item at the end of the page (`MenuSysPage_InsertItem(page, item, -1)`).
fn insert_items(c: &mut Cpu, this: u64, items: &[u64]) -> R<()> {
    for &item in items {
        call(c, MENU_PAGE_INSERT_ITEM, &[this, item, u64::MAX])?;
    }
    Ok(())
}

/// The account page (create account and login share it): a label, a spacer, two text edits, an
/// action (named `name`) and a back item, then the user and password strings copied from the
/// application. Returns `this`.
fn account_page(c: &mut Cpu, this: u64, data: u64, name: u64, vtable: u32) -> R<u64> {
    let label = addi(this, 0x134);
    let spacer = addi(this, 0x150);
    let user = addi(this, 0x168);
    let password = addi(this, 0x194);
    let action = addi(this, 0x1c0);
    let back = addi(this, 0x1e4);
    page_start(c, this, vtable, data, LM_DATA)?;
    call(
        c,
        MENU_LABEL_ITEM_CTOR,
        &[label, la(0x0046_0000, 0x7a20) as u64],
    )?;
    call(c, MENU_SPACER_ITEM_CTOR, &[spacer, 0xa])?;
    let empty = LM_EMPTY_STRING as u64;
    call(
        c,
        MENU_TEXT_EDIT_ITEM_CTOR,
        &[user, la(0x0046_0000, 0x7a30) as u64, empty],
    )?;
    call(
        c,
        MENU_TEXT_EDIT_ITEM_CTOR,
        &[password, la(0x0046_0000, 0x7a40) as u64, empty],
    )?;
    call(c, MENU_ACTION_ITEM_CTOR_3, &[action, 0, name, 0])?;
    call(
        c,
        MENU_BACK_ITEM_CTOR,
        &[back, la(0x0046_0000, 0x7a50) as u64],
    )?;
    insert_items(c, this, &[label, spacer, user, password, action, back])?;
    for (field, source) in [(0x180, 0xc4), (0x1ac, 0xc8)] {
        let app = gpw(c, GP_APP);
        let text = rd(c, app, source);
        c.sb(at(this, field), 0);
        call(c, STRNCAT, &[addi(this, field as i32), text, 0xf])?;
    }
    Ok(this)
}

/// `LobbyMenu_InitCreateAccountPage` (0x1da648): the account page with the create-account vtable;
/// `name` is the action's text.
pub fn lobby_init_create_account_page(c: &mut Cpu, this: u64, data: u64, name: u64) -> R<u64> {
    account_page(c, this, data, name, la(0x0047_0000, -0x2970))
}
pub fn lobby_init_create_account_page_a(c: &mut Cpu) {
    adapt(c, lobby_init_create_account_page_a_entry)
}

fn lobby_init_create_account_page_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let data = a.d(1);
    let name = a.d(2);
    Ok(Out::raw(lobby_init_create_account_page(
        c, this, data, name,
    )?))
}

/// `LobbyMenu_InitLoginPage` (0x1da7e8): the account page with the login vtable.
pub fn lobby_init_login_page(c: &mut Cpu, this: u64, data: u64, name: u64) -> R<u64> {
    account_page(c, this, data, name, la(0x0047_0000, -0x2918))
}
pub fn lobby_init_login_page_a(c: &mut Cpu) {
    adapt(c, lobby_init_login_page_a_entry)
}

fn lobby_init_login_page_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let data = a.d(1);
    let name = a.d(2);
    Ok(Out::raw(lobby_init_login_page(c, this, data, name)?))
}

/// `LobbyMenu_InitLoginMethodPage` (0x1da988): the create-account page at `+0x130` (data `a1`),
/// the login page at `+0x32c` (data `a2`), a label, a spacer and two submenu items. Returns `this`.
pub fn lobby_init_login_method_page(
    c: &mut Cpu,
    this: u64,
    create_data: u64,
    login_data: u64,
) -> R<u64> {
    let login = addi(this, 0x32c);
    let spacer = addi(this, 0x544);
    let to_create = addi(this, 0x55c);
    let to_login = addi(this, 0x578);
    let create = addi(this, 0x130);
    call(c, MENU_PAGE_CTOR, &[this])?;
    wr(c, this, LM_VTABLE, la(0x0047_0000, -0x29c8) as u64);
    let create_name = la(0x0046_0000, 0x7a20) as u64;
    call(
        c,
        LOBBY_CREATE_ACCOUNT_PAGE,
        &[create, create_data, create_name],
    )?;
    let login_name = la(0x0046_0000, 0x7a58) as u64;
    call(c, LOBBY_LOGIN_PAGE, &[login, login_data, login_name])?;
    let label = addi(this, 0x528);
    call(
        c,
        MENU_LABEL_ITEM_CTOR,
        &[label, la(0x0046_0000, 0x7a60) as u64],
    )?;
    call(c, MENU_SPACER_ITEM_CTOR, &[spacer, 0xa])?;
    call(c, MENU_SUBMENU_ITEM_CTOR, &[to_create, create, create_name])?;
    call(c, MENU_SUBMENU_ITEM_CTOR, &[to_login, login, login_name])?;
    insert_items(c, this, &[label, spacer, to_create, to_login])?;
    Ok(this)
}
pub fn lobby_init_login_method_page_a(c: &mut Cpu) {
    adapt(c, lobby_init_login_method_page_a_entry)
}

fn lobby_init_login_method_page_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let create_data = a.d(1);
    let login_data = a.d(2);
    Ok(Out::raw(lobby_init_login_method_page(
        c,
        this,
        create_data,
        login_data,
    )?))
}

/// `LobbyMenu_InitCreatePersonaPage` (0x1daac8): a label, a spacer, a text edit and an action.
pub fn lobby_init_create_persona_page(c: &mut Cpu, this: u64, data: u64) -> R<u64> {
    let label = addi(this, 0x134);
    let spacer = addi(this, 0x150);
    let edit = addi(this, 0x168);
    let action = addi(this, 0x194);
    call(c, MENU_PAGE_CTOR, &[this])?;
    wr(c, this, LM_VTABLE, la(0x0047_0000, -0x2a78) as u64);
    let word = rd(c, data, 0);
    wr(c, this, LM_DATA, word);
    call(
        c,
        MENU_LABEL_ITEM_CTOR,
        &[label, la(0x0046_0000, 0x7a70) as u64],
    )?;
    call(c, MENU_SPACER_ITEM_CTOR, &[spacer, 0xe])?;
    call(
        c,
        MENU_TEXT_EDIT_ITEM_CTOR,
        &[edit, la(0x0046_0000, 0x7a80) as u64, LM_EMPTY_STRING as u64],
    )?;
    call(
        c,
        MENU_ACTION_ITEM_CTOR_3,
        &[action, 0, la(0x0046_0000, 0x7a90) as u64, 0],
    )?;
    insert_items(c, this, &[label, spacer, edit, action])?;
    Ok(this)
}
pub fn lobby_init_create_persona_page_a(c: &mut Cpu) {
    adapt(c, lobby_init_create_persona_page_a_entry)
}

fn lobby_init_create_persona_page_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let data = a.d(1);
    Ok(Out::raw(lobby_init_create_persona_page(c, this, data)?))
}

/// A page of a label, a spacer and `count` action items (`+0x168`, 0x24 bytes each): the delete
/// persona and select room pages.
fn list_page(c: &mut Cpu, this: u64, data: u64, vtable: u32, text: u32, count: u32) -> R<u64> {
    let label = addi(this, 0x134);
    let spacer = addi(this, 0x150);
    let first = addi(this, 0x168);
    call(c, MENU_PAGE_CTOR, &[this])?;
    wr(c, this, LM_VTABLE, vtable as u64);
    let word = rd(c, data, 0);
    wr(c, this, LM_DATA, word);
    call(c, MENU_LABEL_ITEM_CTOR, &[label, text as u64])?;
    call(c, MENU_SPACER_ITEM_CTOR, &[spacer, 0xe])?;
    for index in 0..count {
        call(
            c,
            MENU_ACTION_ITEM_CTOR,
            &[addi(first, (0x24 * index) as i32)],
        )?;
    }
    insert_items(c, this, &[label, spacer])?;
    for index in 0..count {
        insert_items(c, this, &[addi(first, (0x24 * index) as i32)])?;
    }
    Ok(this)
}

/// `LobbyMenu_InitDeletePersonaPage` (0x1dabd0): label, spacer, four actions.
pub fn lobby_init_delete_persona_page(c: &mut Cpu, this: u64, data: u64) -> R<u64> {
    list_page(
        c,
        this,
        data,
        la(0x0047_0000, -0x2a20),
        la(0x0046_0000, 0x7a98),
        4,
    )
}
pub fn lobby_init_delete_persona_page_a(c: &mut Cpu) {
    adapt(c, lobby_init_delete_persona_page_a_entry)
}

fn lobby_init_delete_persona_page_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let data = a.d(1);
    Ok(Out::raw(lobby_init_delete_persona_page(c, this, data)?))
}

/// `LobbyMenu_InitSelectRoomPage` (0x1dae20): label, spacer, twelve actions.
pub fn lobby_init_select_room_page(c: &mut Cpu, this: u64, data: u64) -> R<u64> {
    list_page(
        c,
        this,
        data,
        la(0x0047_0000, -0x2b28),
        la(0x0046_0000, 0x7ab8),
        12,
    )
}
pub fn lobby_init_select_room_page_a(c: &mut Cpu) {
    adapt(c, lobby_init_select_room_page_a_entry)
}

fn lobby_init_select_room_page_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let data = a.d(1);
    Ok(Out::raw(lobby_init_select_room_page(c, this, data)?))
}

/// `LobbyMenu_InitSelectPersonaPage` (0x1dacb8): the create-persona page at `+0x130` (data `a2`),
/// the delete-persona page at `+0x2e8` (data `a3`), a label (data word of `a1` at `+0x4e0`), a
/// spacer, four actions and two submenu items. Returns `this`.
pub fn lobby_init_select_persona_page(
    c: &mut Cpu,
    this: u64,
    data: u64,
    create_data: u64,
    delete_data: u64,
) -> R<u64> {
    let actions = addi(this, 0x518);
    call(c, MENU_PAGE_CTOR, &[this])?;
    wr(c, this, LM_VTABLE, la(0x0047_0000, -0x2ad0) as u64);
    let create = addi(this, 0x130);
    let delete = addi(this, 0x2e8);
    call(c, LOBBY_CREATE_PERSONA_PAGE, &[create, create_data])?;
    call(c, LOBBY_DELETE_PERSONA_PAGE, &[delete, delete_data])?;
    let word = rd(c, data, 0);
    wr(c, this, 0x4e0, word);
    let label = addi(this, 0x4e4);
    let spacer = addi(this, 0x500);
    call(
        c,
        MENU_LABEL_ITEM_CTOR,
        &[label, la(0x0046_0000, 0x7aa8) as u64],
    )?;
    call(c, MENU_SPACER_ITEM_CTOR, &[spacer, 0xe])?;
    for index in 0..4 {
        call(c, MENU_ACTION_ITEM_CTOR, &[addi(actions, 0x24 * index)])?;
    }
    let to_create = addi(this, 0x5a8);
    let to_delete = addi(this, 0x5c4);
    call(
        c,
        MENU_SUBMENU_ITEM_CTOR,
        &[to_create, create, la(0x0046_0000, 0x7a70) as u64],
    )?;
    call(
        c,
        MENU_SUBMENU_ITEM_CTOR,
        &[to_delete, delete, la(0x0046_0000, 0x7a98) as u64],
    )?;
    insert_items(c, this, &[label, spacer])?;
    for index in 0..4 {
        insert_items(c, this, &[addi(actions, 0x24 * index)])?;
    }
    insert_items(c, this, &[to_create, to_delete])?;
    Ok(this)
}
pub fn lobby_init_select_persona_page_a(c: &mut Cpu) {
    adapt(c, lobby_init_select_persona_page_a_entry)
}

fn lobby_init_select_persona_page_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let data = a.d(1);
    let create_data = a.d(2);
    let delete_data = a.d(3);
    Ok(Out::raw(lobby_init_select_persona_page(
        c,
        this,
        data,
        create_data,
        delete_data,
    )?))
}

/// `LobbyMenu_InitRoomOccupantsPage` (0x1daf08): label (data words of `a1` and `a2` at `+0x130`
/// and `+0x134`), spacer, 24 actions and one action with id -2. Returns `this`.
pub fn lobby_init_room_occupants_page(c: &mut Cpu, this: u64, first: u64, second: u64) -> R<u64> {
    let label = addi(this, 0x138);
    let spacer = addi(this, 0x154);
    let actions = addi(this, 0x16c);
    let last = addi(this, 0x4cc);
    call(c, MENU_PAGE_CTOR, &[this])?;
    wr(c, this, LM_VTABLE, la(0x0047_0000, -0x2b80) as u64);
    let word = rd(c, first, 0);
    wr(c, this, LM_DATA, word);
    let word = rd(c, second, 0);
    wr(c, this, 0x134, word);
    call(
        c,
        MENU_LABEL_ITEM_CTOR,
        &[label, la(0x0046_0000, 0x7ac8) as u64],
    )?;
    call(c, MENU_SPACER_ITEM_CTOR, &[spacer, 0xe])?;
    for index in 0..24 {
        call(c, MENU_ACTION_ITEM_CTOR, &[addi(actions, 0x24 * index)])?;
    }
    call(
        c,
        MENU_ACTION_ITEM_CTOR_3,
        &[last, u64::MAX - 1, la(0x0046_0000, 0x7ad8) as u64, 0],
    )?;
    insert_items(c, this, &[label, spacer])?;
    for index in 0..24 {
        insert_items(c, this, &[addi(actions, 0x24 * index)])?;
    }
    insert_items(c, this, &[last])?;
    Ok(this)
}
pub fn lobby_init_room_occupants_page_a(c: &mut Cpu) {
    adapt(c, lobby_init_room_occupants_page_a_entry)
}

fn lobby_init_room_occupants_page_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let first = a.d(1);
    let second = a.d(2);
    Ok(Out::raw(lobby_init_room_occupants_page(
        c, this, first, second,
    )?))
}

/// `LobbyMenu_InitChatPage` (0x1db028): label, spacer, text edit, fourteen actions whose index
/// (`+8`) and text word (`+0x14`, from the 14-word table at 0x467d70) are set before each is
/// inserted. Returns `this`.
pub fn lobby_init_chat_page(c: &mut Cpu, this: u64, data: u64) -> R<u64> {
    let label = addi(this, 0x134);
    let spacer = addi(this, 0x150);
    let edit = addi(this, 0x168);
    let actions = addi(this, 0x194);
    call(c, MENU_PAGE_CTOR, &[this])?;
    wr(c, this, LM_VTABLE, la(0x0047_0000, -0x2bd8) as u64);
    let word = rd(c, data, 0);
    wr(c, this, LM_DATA, word);
    call(
        c,
        MENU_LABEL_ITEM_CTOR,
        &[label, la(0x0046_0000, 0x7ae0) as u64],
    )?;
    call(c, MENU_SPACER_ITEM_CTOR, &[spacer, 0xe])?;
    call(
        c,
        MENU_TEXT_EDIT_ITEM_CTOR,
        &[edit, la(0x0046_0000, 0x7af0) as u64, LM_EMPTY_STRING as u64],
    )?;
    for index in 0..14 {
        call(c, MENU_ACTION_ITEM_CTOR, &[addi(actions, 0x24 * index)])?;
    }
    insert_items(c, this, &[label, spacer])?;
    for index in 0..14u32 {
        let item = addi(actions, 0x24 * index as i32);
        wr(c, item, 8, index as u64);
        let text = c.lw(la(0x0046_0000, 0x7d70) + 4 * index);
        wr(c, item, 0x14, text);
        insert_items(c, this, &[item])?;
    }
    Ok(this)
}
pub fn lobby_init_chat_page_a(c: &mut Cpu) {
    adapt(c, lobby_init_chat_page_a_entry)
}

fn lobby_init_chat_page_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let data = a.d(1);
    Ok(Out::raw(lobby_init_chat_page(c, this, data)?))
}

// ---------------------------------------------------------------------------------------------
// cFEStateLodge, the OVScreenBCStart / OVScreenTopTimes overlay screens, cFELoadHintState and
// the two small library helpers.

const STATE_SCREEN: u32 = 0x40;
const STATE_ENGINE: u32 = 0x10;
const STATE_PLAYER: u32 = 0x44;
const STATE_REWARDS: u32 = 0x48;
const BE_NEW_PLAYER_GET_ALT_CHARACTER_BY_SLOT: u32 = 0x0014_74c8;
const BE_MISSION_GET_TEXT1: u32 = 0x0015_3c88;
const BE_MISSION_GET_TEXT3: u32 = 0x0015_3d28;
const UI_TEXT_SET_WIDE_STRING: u32 = 0x003a_0e90;
const UI_TEXT_SET_WRAPPED_WIDE_STRING: u32 = 0x003a_0d00;
const UI_TEXT_SET_TEXT_ID: u32 = 0x003a_1000;
const OVERLAY_PLAY_OBJECT_ANIM: u32 = 0x0020_a6f0;
const WSCRIPT_REQUEST_MISSION_START: u32 = 0x0030_b540;
const WSCRIPT_REQUEST_MISSION_CANCEL: u32 = 0x0030_b658;
const WSCRIPT_REQUEST_MISSION_RESTART: u32 = 0x0030_b6f8;
const AUDIO_SET_MISSION_MENU_FLAG: u32 = 0x0029_d6d0;
const UI_STATE_ON_ACTIVATE: u32 = 0x0039_e4c0;

/// `cFEStateLodge_Init` (0x1f3790): create and start the `"28lodge"` screen, look up the alternate
/// character of the state's player (the interface-1 slot query), clear a lodge static, point the
/// music at screen 1 and reset the state's three counters (`+0x4c`, `+0x50` = 0x12, `+0x54`).
/// Returns 0x12.
pub fn lodge_init(c: &mut Cpu, this: u64) -> R<u64> {
    let engine = rd(c, this, STATE_ENGINE);
    let name = hash_of(c, la(0x004a_0000, 0x2318))?;
    let screen = call(c, UI_ENGINE_CREATE_SCREEN, &[engine, this, name, 0])?;
    wr(c, this, STATE_SCREEN, screen);
    if screen != 0 {
        call(c, UI_SCREEN_START_THREAD, &[screen, 0, 0])?;
    }
    let instance = call(c, BELIB_GET_INSTANCE, &[])?;
    let interface = call(c, BELIB_GET_INTERFACE, &[instance, 1])?;
    let slot = c.lb(at(this, STATE_PLAYER));
    let character = call(
        c,
        BE_NEW_PLAYER_GET_ALT_CHARACTER_BY_SLOT,
        &[interface, slot],
    )?;
    wr(c, this, STATE_REWARDS, character);
    c.sw(la(0x0044_0000, 0x1b14), 0);
    let audio = call(c, AUDIO_GET_INSTANCE, &[])?;
    call(c, AUDIO_SET_FE_MUSIC_SCREEN, &[audio, 1])?;
    wr(c, this, 0x54, 0);
    wr(c, this, 0x50, 0x12);
    wr(c, this, 0x4c, 0);
    Ok(0x12)
}
pub fn lodge_init_a(c: &mut Cpu) {
    adapt(c, lodge_init_a_entry)
}

fn lodge_init_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(lodge_init(c, this)?))
}

/// `OVScreenBCStart_TransitionIn` (0x1f7418): with the transition flag set, put the challenge
/// name (`"chalname"`, mission text 1 of the state's mission at `+0x9c`) and the objective
/// (`"ObjText"`, text 3, wrapped) into their widgets. Returns 0.
pub fn bcstart_transition_in(c: &mut Cpu, this: u64, flag: u64) -> R<u64> {
    if flag == 0 {
        return Ok(0);
    }
    let instance = call(c, BELIB_GET_INSTANCE, &[])?;
    let interface = call(c, BELIB_GET_INTERFACE, &[instance, 0xa])?;
    let name = hash_of(c, la(0x0047_0000, -0xb10))?;
    let screen = rd(c, this, STATE_SCREEN);
    let widget = call(c, UI_SCREEN_FIND_OBJECT, &[screen, name])?;
    if widget != 0 {
        let mission = rd(c, this, 0x9c);
        let text = call(c, BE_MISSION_GET_TEXT1, &[interface, mission])?;
        call(c, UI_TEXT_SET_WIDE_STRING, &[widget, text])?;
    }
    let name = hash_of(c, la(0x004a_0000, 0x23f0))?;
    let screen = rd(c, this, STATE_SCREEN);
    let widget = call(c, UI_SCREEN_FIND_OBJECT, &[screen, name])?;
    if widget != 0 {
        let mission = rd(c, this, 0x9c);
        let text = call(c, BE_MISSION_GET_TEXT3, &[interface, mission])?;
        call(c, UI_TEXT_SET_WRAPPED_WIDE_STRING, &[widget, text])?;
    }
    Ok(0)
}
pub fn bcstart_transition_in_a(c: &mut Cpu) {
    adapt(c, bcstart_transition_in_a_entry)
}

fn bcstart_transition_in_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let flag = a.d(1);
    Ok(Out::raw(bcstart_transition_in(c, this, flag)?))
}

/// The mission list cursor words the BCStart action tail updates (`gp - 0x69c`, `-0x6a0`,
/// `-0x9f4`): step the cursor down, look the mission up in the table at 0x5366e8 and the record
/// at 0x4428f0. Returns the record address (the old body's `v0`).
fn bcstart_cursor_tail(c: &mut Cpu) -> u64 {
    let cursor = gpw(c, -0x69c);
    let cursor = add32(cursor, 0xffff_ffff);
    let entry = add32(cursor << 2, 0x0053_66e8);
    let address = gp_at(c, -0x9f4);
    c.sw(address, 3);
    let id = c.lw(entry as u32);
    let address = gp_at(c, -0x69c);
    c.sw(address, cursor);
    let record = add32(id << 2, 0x0044_28f0);
    let word = c.lw(record as u32);
    let address = gp_at(c, -0x6a0);
    c.sw(address, word);
    record
}

/// `TheWScriptMan->LocalMissionId = mission` (the request the mission calls then act on).
fn set_local_mission(c: &mut Cpu, manager: u64, mission: u64) {
    with_wscript_man(c, manager as u32, |m| m.local_mission_id = mission as u32);
}

/// `OVScreenBCStart_OnWidgetAction` (0x1f75a0): action 5 starts (or, when a mission of type 2 is
/// active, restarts) the mission, unless the widget's `+0x18` word is set, in which case it and
/// action 6 cancel it; the cursor tail then runs (and the mission-menu flag is set after a start).
/// Other actions return 6; no widget leaves `v0` alone.
pub fn bcstart_on_widget_action(
    c: &mut Cpu,
    this: u64,
    widget: u64,
    action: u64,
) -> R<Option<u64>> {
    if widget == 0 {
        return Ok(None);
    }
    if action == 5 {
        let cancel = rd(c, widget, 0x18);
        if cancel == 0 {
            let manager = gpw(c, 0xce8);
            let active = call(c, WSCRIPT_IS_MISSION_TYPE2_ACTIVE, &[manager])?;
            if active == 0 {
                let mission = rd(c, this, 0x9c);
                let manager = gpw(c, 0xce8);
                set_local_mission(c, manager, mission);
                call(c, WSCRIPT_REQUEST_MISSION_START, &[manager])?;
            } else {
                let manager = gpw(c, 0xce8);
                call(c, WSCRIPT_REQUEST_MISSION_RESTART, &[manager])?;
            }
            bcstart_cursor_tail(c);
            let audio = call(c, AUDIO_GET_INSTANCE, &[])?;
            return Ok(Some(call(c, AUDIO_SET_MISSION_MENU_FLAG, &[audio])?));
        }
    } else if action != 6 {
        return Ok(Some(6));
    }
    let mission = rd(c, this, 0x9c);
    let manager = gpw(c, 0xce8);
    set_local_mission(c, manager, mission);
    call(c, WSCRIPT_REQUEST_MISSION_CANCEL, &[manager])?;
    Ok(Some(bcstart_cursor_tail(c)))
}
pub fn bcstart_on_widget_action_a(c: &mut Cpu) {
    adapt(c, bcstart_on_widget_action_a_entry)
}

fn bcstart_on_widget_action_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let widget = a.d(1);
    let action = a.d(2);
    Ok(bcstart_on_widget_action(c, this, widget, action)?.map_or(Out::VOID, Out::raw))
}

const WSCRIPT_IS_MISSION_TYPE2_ACTIVE: u32 = 0x0030_b8c0;

/// `WScriptMan_IsMissionType2Active` (0x30b8c0): walk the manager's active process list
/// (`ActiveList`, linked by `Next`) and count the processes whose virtual query (table at `+0x5c`,
/// slot `+0x18`: is a mission) is true and whose mission `Scope` is 2. Returns 1 when there is
/// one, else 0.
pub fn wscript_is_mission_type2_active(c: &mut Cpu, this: u64) -> R<u64> {
    let mut count = 0u64;
    let mut node = process_list_head(c, at(this, WScriptMan::ACTIVE_LIST));
    while node != 0 {
        let hit = vcall(c, sx(node), 0x5c, 0x18, &[])?;
        if hit != 0 && read_mission_part(c, node, |m| m.scope) == 2 {
            count += 1;
        }
        node = process_next(c, node);
    }
    Ok((count > 0) as u64)
}
pub fn wscript_is_mission_type2_active_a(c: &mut Cpu) {
    adapt(c, wscript_is_mission_type2_active_a_entry)
}

fn wscript_is_mission_type2_active_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(wscript_is_mission_type2_active(c, this)?))
}

/// `OVScreenTopTimes_OnWidgetAction` (0x1f80d8): action 5 on a widget calls the screen's own
/// virtual method at slot `+0xd0` (table at `+8`) with the widget, the action and itself; other
/// actions return 5; no widget leaves `v0` alone.
pub fn top_times_on_widget_action(
    c: &mut Cpu,
    this: u64,
    widget: u64,
    action: u64,
) -> R<Option<u64>> {
    if widget == 0 {
        return Ok(None);
    }
    if action != 5 {
        return Ok(Some(5));
    }
    Ok(Some(vcall(c, this, VTABLE, 0xd0, &[widget, action, this])?))
}
pub fn top_times_on_widget_action_a(c: &mut Cpu) {
    adapt(c, top_times_on_widget_action_a_entry)
}

fn top_times_on_widget_action_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let widget = a.d(1);
    let action = a.d(2);
    Ok(top_times_on_widget_action(c, this, widget, action)?.map_or(Out::VOID, Out::raw))
}

/// `cFELoadHintState_Init` (0x245950): create and start the hint screen, pick the next hint
/// number (the byte counter at `gp - 0x4b8`: skipped past 11, wrapped at 15), put the
/// `kT_FEHINTTitle%d` / `kT_FEHINTDES%d` text ids into the title and body widgets and the
/// character's bitmap into the picture widget. The two ids are private text hashed natively.
/// Returns the picture widget lookup's answer.
pub fn load_hint_init(c: &mut Cpu, this: u64) -> R<u64> {
    let engine = rd(c, this, STATE_ENGINE);
    let name = hash_of(c, la(0x0048_0000, -0x4228))?;
    let screen = call(c, UI_ENGINE_CREATE_SCREEN, &[engine, this, name, 0])?;
    wr(c, this, STATE_SCREEN, screen);
    if screen != 0 {
        call(c, UI_SCREEN_START_THREAD, &[screen, 0, 0])?;
    }
    let counter_at = gp_at(c, -0x4b8);
    let mut number = (c.lb(counter_at) as i32).wrapping_add(1);
    if number == 12 {
        let next = (c.lbu(counter_at) as u32).wrapping_add(1);
        c.sb(counter_at, next as u64);
        number = (next as u8 as i8 as i32).wrapping_add(1);
    }
    let title = sx(str_hash_bytes(format!("kT_FEHINTTitle{number}").as_bytes()));
    let body = sx(str_hash_bytes(format!("kT_FEHINTDES{number}").as_bytes()));
    let next = ((c.lb(counter_at) as i32).wrapping_add(1) % 15) as u8;
    c.sb(counter_at, next as u64);
    for (name, text) in [
        (la(0x0048_0000, -0x41f0), title),
        (la(0x0048_0000, -0x41e0), body),
    ] {
        let id = hash_of(c, name)?;
        let screen = rd(c, this, STATE_SCREEN);
        let widget = call(c, UI_SCREEN_FIND_OBJECT, &[screen, id])?;
        if widget != 0 {
            call(c, UI_TEXT_SET_TEXT_ID, &[widget, text])?;
        }
    }
    let id = hash_of(c, la(0x0048_0000, -0x41d0))?;
    let screen = rd(c, this, STATE_SCREEN);
    let widget = call(c, UI_SCREEN_FIND_OBJECT, &[screen, id])?;
    if widget != 0 {
        let rewards = rd(c, this, STATE_REWARDS);
        if rewards != 0 {
            let picture = rd(c, rewards, 0x10);
            if picture != 0 {
                wr(c, widget, 0x78, picture);
                wr(c, widget, 0x7c, 0);
            }
        }
    }
    Ok(widget)
}
pub fn load_hint_init_a(c: &mut Cpu) {
    adapt(c, load_hint_init_a_entry)
}

fn load_hint_init_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(load_hint_init(c, this)?))
}

/// `OVScreenTopTimes_OnActivate` (0x1f7f08): the base activation, then, for the best-time entry
/// (`interface 8 + 0x18`) and, when the second-mode flag (`0x535c11`) is 2, the second entry
/// (`+0x1c`), play the four overlay animations `0N`, `name0N`, `with0N`, `time0N` (`N` = entry + 1,
/// formatted natively and lent to the animation call as scratch) with `"@TextPulseWhiteOrange"`.
/// Returns what the old body left in `v0`.
pub fn top_times_on_activate(c: &mut Cpu, this: u64, a1: u64, a2: u64, a3: u64) -> R<u64> {
    call(c, UI_STATE_ON_ACTIVATE, &[this, a1, a2, a3])?;
    let instance = call(c, BELIB_GET_INSTANCE, &[])?;
    let interface = call(c, BELIB_GET_INTERFACE, &[instance, 8])?;
    let instance = call(c, BELIB_GET_INSTANCE, &[])?;
    call(c, BELIB_GET_INTERFACE, &[instance, 0])?;
    let first = rd(c, interface, 0x18);
    if (first as i64) >= 0 {
        top_times_animations(c, this, (first as i32).wrapping_add(1))?;
    }
    let mode = c.lb(0x0053_5c11);
    if mode != 2 {
        return Ok(0x0053_0000);
    }
    let second = rd(c, interface, 0x1c);
    if (second as i64) < 0 {
        return Ok(second);
    }
    top_times_animations(c, this, (second as i32).wrapping_add(1))
}
pub fn top_times_on_activate_a(c: &mut Cpu) {
    adapt(c, top_times_on_activate_a_entry)
}

fn top_times_on_activate_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let a1 = a.d(1);
    let a2 = a.d(2);
    let a3 = a.d(3);
    Ok(Out::raw(top_times_on_activate(c, this, a1, a2, a3)?))
}

/// The four animation names of one best-time entry, each formatted into scratch and played.
fn top_times_animations(c: &mut Cpu, this: u64, number: i32) -> R<u64> {
    let mut v0 = 0;
    for prefix in ["", "name", "with", "time"] {
        let text = format!("{prefix}0{number}");
        v0 = lend(c, 0x20, |c, buffer| {
            for (i, &byte) in text.as_bytes().iter().enumerate() {
                c.sb(buffer + i as u32, byte as u64);
            }
            c.sb(buffer + text.len() as u32, 0);
            call(
                c,
                OVERLAY_PLAY_OBJECT_ANIM,
                &[this, buffer as u64, la(0x0047_0000, -0x1b18) as u64],
            )
        })?;
    }
    Ok(v0)
}

/// `cFELoadHintState_TransitionIn` (0x245ae0): put the loading percentage (`"%3d%%"` of the float at
/// `gp + 0x2a74 -> +0x38`, truncated by `cvt.w.s`) into the `"%"` widget as a wide string (the text is
/// formatted natively and lent to the text call as scratch). Returns 0.
pub fn load_hint_transition_in(c: &mut Cpu, this: u64) -> R<u64> {
    let name = hash_of(c, la(0x004a_0000, 0x2bc8))?;
    let screen = rd(c, this, STATE_SCREEN);
    let widget = call(c, UI_SCREEN_FIND_OBJECT, &[screen, name])?;
    let progress = gpw(c, 0x2a74);
    if widget != 0 {
        let percent = FpuF32(c.lw(at(progress, 0x38)) as u32).to_i32();
        let text = format!("{percent:>3}%");
        lend(c, 0x20, |c, buffer| {
            for (i, unit) in text.encode_utf16().chain([0]).enumerate() {
                c.sh(buffer + 2 * i as u32, unit as u64);
            }
            call(c, UI_TEXT_SET_WIDE_STRING, &[widget, buffer as u64])
        })?;
    }
    Ok(0)
}
pub fn load_hint_transition_in_a(c: &mut Cpu) {
    adapt(c, load_hint_transition_in_a_entry)
}

fn load_hint_transition_in_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(load_hint_transition_in(c, this)?))
}

const BE_REWARD_GET_TYPE_COUNT: u32 = 0x0015_7210;
const BE_REWARD_COUNT_UNLOCKED: u32 = 0x0015_7518;
const UI_TEXT_SET_STRING: u32 = 0x003a_0c50;

/// `cFEStateRewardsRoom_SetCountText` (0x1d4f90): the `"%d / %d"` text (unlocked count / total of
/// reward type `kind`, formatted natively and lent as scratch) for the count label `widget`.
/// Returns the text call's answer.
pub fn rewards_room_set_count_text(c: &mut Cpu, this: u64, kind: u64, widget: u64) -> R<u64> {
    let instance = call(c, BELIB_GET_INSTANCE, &[])?;
    let interface = call(c, BELIB_GET_INTERFACE, &[instance, 0xd])?;
    let total = call(c, BE_REWARD_GET_TYPE_COUNT, &[interface, kind])?;
    let player = c.lb(at(this, RR_PLAYER));
    let rewards = rd(c, this, RR_REWARDS);
    let unlocked = call(
        c,
        BE_REWARD_COUNT_UNLOCKED,
        &[interface, player, rewards, kind],
    )?;
    let text = format!("{} / {}", unlocked as u32 as i32, total as u32 as i32);
    lend(c, 0x40, |c, buffer| {
        for (i, byte) in text.bytes().chain([0]).enumerate() {
            c.sb(buffer + i as u32, byte as u64);
        }
        call(c, UI_TEXT_SET_STRING, &[widget, buffer as u64])
    })
}
pub fn rewards_room_set_count_text_a(c: &mut Cpu) {
    adapt(c, rewards_room_set_count_text_a_entry)
}

fn rewards_room_set_count_text_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let kind = a.d(1);
    let widget = a.d(2);
    Ok(Out::raw(rewards_room_set_count_text(
        c, this, kind, widget,
    )?))
}

// ---------------------------------------------------------------------------------------------
// Candidates.

/// Nothing is installed yet: the orchestrator registers the entries of `CANDIDATES` after
/// qualification.
/// WScriptMan_IsMissionType2Active called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_wscript_is_mission_type2_active_a(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0030b8c0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(wscript_is_mission_type2_active_a)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [ssx3_ee_rt::cpu::sx(x0), 0, 0, 0, 0, 0, 0, 0]);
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
        let this = ssx3_ee_rt::cpu::sx(x0);
        if let Ok(value) = wscript_is_mission_type2_active(c, this) {
            c.g[V0][0] = value;
            c.g[RA][0] = ra;
            abi::ret(c);
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// FEModule_SetRiderPreviewIndices called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_set_rider_preview_indices_a(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x001a0498;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(set_rider_preview_indices_a)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [ssx3_ee_rt::cpu::sx(x0), 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let this = ssx3_ee_rt::cpu::sx(x0);
        let value = set_rider_preview_indices(c, this);
        c.g[V0][0] = value;
        abi::ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0019_e680,
        rider_preview_find_bones_a,
        "FEModule_RiderPreviewFindBones",
    ),
    (
        0x0019_e960,
        rider_preview_load_char_a,
        "FEModule_RiderPreviewLoadChar",
    ),
    (
        0x0019_eba0,
        rider_preview_unload_a,
        "FEModule_RiderPreviewUnload",
    ),
    (
        0x0019_ec68,
        rider_preview_release_bolt_files_a,
        "FEModule_RiderPreviewReleaseBoltFiles",
    ),
    (
        0x0019_ed80,
        rider_preview_setup_model_a,
        "FEModule_RiderPreviewSetupModel",
    ),
    (
        0x0019_ee88,
        rider_preview_render_a,
        "FEModule_RiderPreviewRender",
    ),
    (
        0x0019_f138,
        rider_preview_update_a,
        "FEModule_RiderPreviewUpdate",
    ),
    (
        0x0019_f2d0,
        rider_preview_apply_transform_a,
        "FEModule_RiderPreviewApplyTransform",
    ),
    (
        0x0019_f740,
        rider_preview_get_anim_id_a,
        "FEModule_RiderPreviewGetAnimId",
    ),
    (
        0x0019_f760,
        rider_preview_get_anim_progress_a,
        "FEModule_RiderPreviewGetAnimProgress",
    ),
    (
        0x0019_f780,
        rider_preview_apply_bolt_materials_a,
        "FEModule_RiderPreviewApplyBoltMaterials",
    ),
    (
        0x0019_f878,
        rider_preview_find_texture_a,
        "FEModule_RiderPreviewFindTexture",
    ),
    (
        0x0019_fa78,
        rider_preview_release_bolt_textures_a,
        "FEModule_RiderPreviewReleaseBoltTextures",
    ),
    (
        0x0019_fd58,
        rider_preview_poll_textures_a,
        "FEModule_RiderPreviewPollTextures",
    ),
    (
        0x0019_e7f0,
        rider_preview_request_extra_textures_a,
        "FEModule_RiderPreviewRequestExtraTextures",
    ),
    (
        0x0019_f908,
        rider_preview_load_shape_textures_a,
        "FEModule_RiderPreviewLoadShapeTextures",
    ),
    (
        0x0019_fbe0,
        rider_preview_request_bolt_textures_a,
        "FEModule_RiderPreviewRequestBoltTextures",
    ),
    (
        0x001a_0100,
        rider_preview_poll_models_a,
        "FEModule_RiderPreviewPollModels",
    ),
    (
        0x0019_ff00,
        rider_preview_request_bolt_models_a,
        "FEModule_RiderPreviewRequestBoltModels",
    ),
    (
        0x001a_0358,
        rider_preview_play_pending_speech_a,
        "FEModule_RiderPreviewPlayPendingSpeech",
    ),
    (
        0x001a_0498,
        set_rider_preview_indices_a,
        "FEModule_SetRiderPreviewIndices",
    ),
    (
        0x001a_0598,
        render_rider_previews_a,
        "FEModule_RenderRiderPreviews",
    ),
    (0x001a_1d50, fe_module_dtor_a, "FEModule_dtor"),
    (0x001a_1dc0, fe_module_enter_a, "FEModule_Enter"),
    (0x001a_2128, fe_module_try_exit_a, "FEModule_TryExit"),
    (0x001a_2190, fe_module_unload_a, "FEModule_Unload"),
    (
        0x001a_2bc0,
        fe_module_unload_anim_data_a,
        "FEModule_UnloadAnimData",
    ),
    (0x001a_2c40, fe_module_load_start_state_a, "FEModule_v08"),
    (0x001d_4bc8, rewards_room_ctor_a, "cFEStateRewardsRoom_ctor"),
    (0x001d_4c60, rewards_room_init_a, "cFEStateRewardsRoom_Init"),
    (
        0x001d_4cd8,
        rewards_room_on_widget_created_a,
        "cFEStateRewardsRoom_OnWidgetCreated",
    ),
    (
        0x001d_4ea8,
        rewards_room_on_widget_action_a,
        "cFEStateRewardsRoom_OnWidgetAction",
    ),
    (
        0x001d_4f90,
        rewards_room_set_count_text_a,
        "cFEStateRewardsRoom_SetCountText",
    ),
    (
        0x001d_a648,
        lobby_init_create_account_page_a,
        "LobbyMenu_InitCreateAccountPage",
    ),
    (
        0x001d_a7e8,
        lobby_init_login_page_a,
        "LobbyMenu_InitLoginPage",
    ),
    (
        0x001d_a988,
        lobby_init_login_method_page_a,
        "LobbyMenu_InitLoginMethodPage",
    ),
    (
        0x001d_aac8,
        lobby_init_create_persona_page_a,
        "LobbyMenu_InitCreatePersonaPage",
    ),
    (
        0x001d_abd0,
        lobby_init_delete_persona_page_a,
        "LobbyMenu_InitDeletePersonaPage",
    ),
    (
        0x001d_acb8,
        lobby_init_select_persona_page_a,
        "LobbyMenu_InitSelectPersonaPage",
    ),
    (
        0x001d_ae20,
        lobby_init_select_room_page_a,
        "LobbyMenu_InitSelectRoomPage",
    ),
    (
        0x001d_af08,
        lobby_init_room_occupants_page_a,
        "LobbyMenu_InitRoomOccupantsPage",
    ),
    (
        0x001d_b028,
        lobby_init_chat_page_a,
        "LobbyMenu_InitChatPage",
    ),
    (
        0x001d_cb70,
        get_rider_preview_2_thunk_a,
        "FEModule_GetRiderPreview_2_Thunk",
    ),
    (
        0x001d_cb90,
        get_rider_preview_thunk_a,
        "FEModule_GetRiderPreview_Thunk",
    ),
    (0x001f_3790, lodge_init_a, "cFEStateLodge_Init"),
    (
        0x001f_7418,
        bcstart_transition_in_a,
        "OVScreenBCStart_TransitionIn",
    ),
    (
        0x001f_75a0,
        bcstart_on_widget_action_a,
        "OVScreenBCStart_OnWidgetAction",
    ),
    (
        0x001f_7f08,
        top_times_on_activate_a,
        "OVScreenTopTimes_OnActivate",
    ),
    (
        0x001f_80d8,
        top_times_on_widget_action_a,
        "OVScreenTopTimes_OnWidgetAction",
    ),
    (0x0024_5950, load_hint_init_a, "cFELoadHintState_Init"),
    (
        0x0024_5ae0,
        load_hint_transition_in_a,
        "cFELoadHintState_TransitionIn",
    ),
    (
        0x0030_b8c0,
        wscript_is_mission_type2_active_a,
        "WScriptMan_IsMissionType2Active",
    ),
];

// ---------------------------------------------------------------------------------------------
// Boundary tests: every candidate against its generated twin (the old body), with the callees
// faked at their override slots (a gated fake per callee) and the virtual methods answered by the
// `miss` hook (the generic vtable). Fixture range 0x01600000..0x0160f000, gate word 0x0160f000,
// magic 0x4e313801 (n18 writer 1). The fakes journal what the consumers of the lent scratch read
// (matrices, text, the va save area) at call time, so the scratch the typed side lends is
// compared with the old frame's contents, not just the pointer values. The private stack text the
// typed side folds into native Rust (`sprintf`, `StrHash`, `EA_MemSet` of a stack buffer) is
// answered by the fakes without counting, logging or unwinding, and the test's `map` drops the
// old body's traced calls on it.

/// The authored adapters (address, adapter, name): every one has a boundary test below.
#[cfg(test)]
pub const CANDIDATES: &[(u32, GuestFn, &'static str)] = &[
    (
        0x0019_e680,
        rider_preview_find_bones_a,
        "FEModule_RiderPreviewFindBones",
    ),
    (
        0x0019_e960,
        rider_preview_load_char_a,
        "FEModule_RiderPreviewLoadChar",
    ),
    (
        0x0019_eba0,
        rider_preview_unload_a,
        "FEModule_RiderPreviewUnload",
    ),
    (
        0x0019_ec68,
        rider_preview_release_bolt_files_a,
        "FEModule_RiderPreviewReleaseBoltFiles",
    ),
    (
        0x0019_ed80,
        rider_preview_setup_model_a,
        "FEModule_RiderPreviewSetupModel",
    ),
    (
        0x0019_ee88,
        rider_preview_render_a,
        "FEModule_RiderPreviewRender",
    ),
    (
        0x0019_f138,
        rider_preview_update_a,
        "FEModule_RiderPreviewUpdate",
    ),
    (
        0x0019_f2d0,
        rider_preview_apply_transform_a,
        "FEModule_RiderPreviewApplyTransform",
    ),
    (
        0x0019_f740,
        rider_preview_get_anim_id_a,
        "FEModule_RiderPreviewGetAnimId",
    ),
    (
        0x0019_f760,
        rider_preview_get_anim_progress_a,
        "FEModule_RiderPreviewGetAnimProgress",
    ),
    (
        0x0019_f780,
        rider_preview_apply_bolt_materials_a,
        "FEModule_RiderPreviewApplyBoltMaterials",
    ),
    (
        0x0019_f878,
        rider_preview_find_texture_a,
        "FEModule_RiderPreviewFindTexture",
    ),
    (
        0x0019_fa78,
        rider_preview_release_bolt_textures_a,
        "FEModule_RiderPreviewReleaseBoltTextures",
    ),
    (
        0x0019_fd58,
        rider_preview_poll_textures_a,
        "FEModule_RiderPreviewPollTextures",
    ),
    (
        0x0019_e7f0,
        rider_preview_request_extra_textures_a,
        "FEModule_RiderPreviewRequestExtraTextures",
    ),
    (
        0x0019_f908,
        rider_preview_load_shape_textures_a,
        "FEModule_RiderPreviewLoadShapeTextures",
    ),
    (
        0x0019_fbe0,
        rider_preview_request_bolt_textures_a,
        "FEModule_RiderPreviewRequestBoltTextures",
    ),
    (
        0x001a_0100,
        rider_preview_poll_models_a,
        "FEModule_RiderPreviewPollModels",
    ),
    (
        0x0019_ff00,
        rider_preview_request_bolt_models_a,
        "FEModule_RiderPreviewRequestBoltModels",
    ),
    (
        0x001a_0358,
        rider_preview_play_pending_speech_a,
        "FEModule_RiderPreviewPlayPendingSpeech",
    ),
    (
        0x001a_0498,
        set_rider_preview_indices_a,
        "FEModule_SetRiderPreviewIndices",
    ),
    (
        0x001a_0598,
        render_rider_previews_a,
        "FEModule_RenderRiderPreviews",
    ),
    (
        0x001d_cb70,
        get_rider_preview_2_thunk_a,
        "FEModule_GetRiderPreview_2_Thunk",
    ),
    (
        0x001d_cb90,
        get_rider_preview_thunk_a,
        "FEModule_GetRiderPreview_Thunk",
    ),
    (0x001a_1d50, fe_module_dtor_a, "FEModule_dtor"),
    (0x001a_1dc0, fe_module_enter_a, "FEModule_Enter"),
    (0x001a_2128, fe_module_try_exit_a, "FEModule_TryExit"),
    (0x001a_2190, fe_module_unload_a, "FEModule_Unload"),
    (
        0x001a_2bc0,
        fe_module_unload_anim_data_a,
        "FEModule_UnloadAnimData",
    ),
    (0x001a_2c40, fe_module_load_start_state_a, "FEModule_v08"),
    (0x001d_4bc8, rewards_room_ctor_a, "cFEStateRewardsRoom_ctor"),
    (0x001d_4c60, rewards_room_init_a, "cFEStateRewardsRoom_Init"),
    (
        0x001d_4cd8,
        rewards_room_on_widget_created_a,
        "cFEStateRewardsRoom_OnWidgetCreated",
    ),
    (
        0x001d_4ea8,
        rewards_room_on_widget_action_a,
        "cFEStateRewardsRoom_OnWidgetAction",
    ),
    (
        0x001d_4f90,
        rewards_room_set_count_text_a,
        "cFEStateRewardsRoom_SetCountText",
    ),
    (
        0x001d_a648,
        lobby_init_create_account_page_a,
        "LobbyMenu_InitCreateAccountPage",
    ),
    (
        0x001d_a7e8,
        lobby_init_login_page_a,
        "LobbyMenu_InitLoginPage",
    ),
    (
        0x001d_a988,
        lobby_init_login_method_page_a,
        "LobbyMenu_InitLoginMethodPage",
    ),
    (
        0x001d_aac8,
        lobby_init_create_persona_page_a,
        "LobbyMenu_InitCreatePersonaPage",
    ),
    (
        0x001d_abd0,
        lobby_init_delete_persona_page_a,
        "LobbyMenu_InitDeletePersonaPage",
    ),
    (
        0x001d_acb8,
        lobby_init_select_persona_page_a,
        "LobbyMenu_InitSelectPersonaPage",
    ),
    (
        0x001d_ae20,
        lobby_init_select_room_page_a,
        "LobbyMenu_InitSelectRoomPage",
    ),
    (
        0x001d_af08,
        lobby_init_room_occupants_page_a,
        "LobbyMenu_InitRoomOccupantsPage",
    ),
    (
        0x001d_b028,
        lobby_init_chat_page_a,
        "LobbyMenu_InitChatPage",
    ),
    (0x001f_3790, lodge_init_a, "cFEStateLodge_Init"),
    (
        0x001f_7418,
        bcstart_transition_in_a,
        "OVScreenBCStart_TransitionIn",
    ),
    (
        0x001f_75a0,
        bcstart_on_widget_action_a,
        "OVScreenBCStart_OnWidgetAction",
    ),
    (
        0x001f_7f08,
        top_times_on_activate_a,
        "OVScreenTopTimes_OnActivate",
    ),
    (
        0x001f_80d8,
        top_times_on_widget_action_a,
        "OVScreenTopTimes_OnWidgetAction",
    ),
    (0x0024_5950, load_hint_init_a, "cFELoadHintState_Init"),
    (
        0x0024_5ae0,
        load_hint_transition_in_a,
        "cFELoadHintState_TransitionIn",
    ),
    (
        0x0030_b8c0,
        wscript_is_mission_type2_active_a,
        "WScriptMan_IsMissionType2Active",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::{self, fakes};
    use ssx3_ee_rt::cpu::reg::{A1, A2, A3, T1, T2, T3};
    use ssx3_game_base::profile_bolts::adopt_profile_bolts_map;
    use ssx3_game_base::wscript_state::{
        ProcessList, WScriptMissionPart, WScriptProcess, adopt_wscript_man,
    };

    /// `cAnimModel::bones`: the bone matrix table (32 bytes a bone, the position quad first).
    const MODEL_BONE_TABLE: u32 = 0x2c;

    const DATA: u32 = 0x0160_0000;
    const GATE: u32 = 0x0160_f000;
    const MAGIC: u32 = 0x4e31_3801;
    const GAME_GP: u32 = crate::difftest::GAME_GP;

    const COUNT: u32 = DATA;
    const UNWIND_AT: u32 = DATA + 4;
    const SEED: u32 = DATA + 8;
    const RESULT: u32 = DATA + 0x10;
    const ANSWERS: u32 = DATA + 0x100;
    /// The object under test (rider previews, states, pages: 0x2000 bytes).
    const THIS: u32 = DATA + 0x1000;
    const APP_OBJ: u32 = DATA + 0x3000;
    const REAL_FE: u32 = DATA + 0x3200;
    const GFX_OBJ: u32 = DATA + 0x3400;
    const RSTATE: u32 = DATA + 0x4500;
    const BOLT_INDEX: u32 = DATA + 0x4600;
    const IFACE_OBJ: u32 = DATA + 0x4700;
    const PROFILE_OBJ: u32 = DATA + 0x4800;
    const PROFILE_TABLE: u32 = DATA + 0x4b00;
    const DB_OBJ: u32 = DATA + 0x4b40;
    const DB_RECORDS: u32 = DATA + 0x4b80;
    const PARTS_OBJ: u32 = DATA + 0x4d80;
    const SCREEN_OBJ: u32 = DATA + 0x4f00;
    const ENGINE_OBJ: u32 = DATA + 0x5000;
    const AUDIO_OBJ: u32 = DATA + 0x5100;
    const WIDGETS: u32 = DATA + 0x5200;
    /// Twelve objects with a vtable behind every vtable field the typed bodies use.
    const POOL: u32 = DATA + 0x6200;
    const GVT: u32 = DATA + 0x9200;
    const GVT_BYTES: u32 = 0x400;
    /// The `FEModule` object (its low 0x2000 bytes; the 0xb5xxx words are filled in `setup_module`).
    const MODULE: u32 = DATA + 0x9600;
    const JOURNAL: u32 = DATA + 0xb600;
    const MAX_CALLS: u32 = 100;
    /// The MDF archives `BoltFile_GetData` answers with and the shape package of the
    /// `LoadShapeTextures` test (0x200 bytes each), and the file name strings (0x20 bytes each).
    const MDF_A: u32 = DATA + 0xe800;
    const MDF_B: u32 = DATA + 0xea00;
    const TEXT: u32 = DATA + 0xec00;

    fn widget(k: u32) -> u32 {
        WIDGETS + 0x100 * (k % 16)
    }

    fn pool(k: u32) -> u32 {
        POOL + 0x400 * (k % 12)
    }

    /// A pointer with its upper half as compiled 64-bit code could leave it.
    fn wide(pointer: u32, seed: u32) -> u64 {
        match seed % 3 {
            0 => pointer as u64,
            1 => 0x1234_5678_0000_0000 | pointer as u64,
            _ => 0xffff_ffff_0000_0000 | pointer as u64,
        }
    }

    /// A word biased to the values the bodies compare with: zero, one, small counts, negative
    /// one, pointers into the fixture and, now and then, a larger offset.
    fn word(rng: &mut difftest::Rng) -> u32 {
        let r = rng.next_u32();
        match r % 20 {
            0..=4 => 0,
            5..=6 => 1,
            7..=10 => (r >> 8) % 16,
            11 => u32::MAX,
            12..=14 => pool(r >> 8),
            15 => widget(r >> 8),
            16 => 0x20 | (r >> 8) % 64,
            17 => (r >> 8) % 0x100 * 4,
            18 => 0x4000 + (r >> 8) % 0x1000,
            _ => (r >> 8) % 6,
        }
    }

    /// The pick `h` makes from `values`.
    fn pick<T: Copy>(h: u64, values: &[T]) -> T {
        values[(h % values.len() as u64) as usize]
    }

    /// An independent pseudo-random digit `< n` for choice `k` of fixture `seed`.
    fn digit(seed: u32, k: u32, n: usize) -> usize {
        (fakes::mix((seed as u64) << 8 | k as u64) % n as u64) as usize
    }

    /// A private stack buffer the typed side folds into native Rust or lends: the old body's
    /// `StrHash`, `sprintf` and `EA_MemSet` on it are internal, so the fake neither counts nor
    /// logs them and the `map` drops the entry the generated function's own profiling hook
    /// recorded.
    fn on_stack(address: u32) -> bool {
        address >= difftest::SP - 0x4000 && address < difftest::SP
    }

    /// The calls on a private stack buffer the typed side does without.
    fn private(target: u32, a0: u32) -> bool {
        matches!(
            target,
            STR_HASH | SPRINTF | USTR_SPRINTF_ASCII | EA_MEM_SET | STRCHR | MEMSET | STRCPY
        ) && on_stack(a0)
    }

    const IRRADIANCE_ROTATE: u32 = 0x0038_9840;
    const IRRADIANCE_ADD_SCALED_W: u32 = 0x0038_9620;
    const MATH_SIN_COS: u32 = 0x0031_be50;
    const MATH_ASIN: u32 = 0x0031_c128;
    const MATH_ATAN: u32 = 0x0031_c228;
    const SPRINTF: u32 = 0x0041_7828;
    const USTR_SPRINTF_ASCII: u32 = 0x002c_27c0;
    const STRCHR: u32 = 0x0041_6404;
    const MEMSET: u32 = 0x0041_6210;
    /// The producers the typed side folds into Rust (n47): the texture name builder, the package
    /// entry name, and the four `MdfFile` entry points it calls as typed cores (whose callees
    /// are still compared).
    const BOLT_TEXTURE_NAME: u32 = 0x0014_b988;
    const SHPS_GET_ENTRY_NAME: u32 = 0x003b_3d00;
    const MDF_CTOR: u32 = 0x0031_4978;
    const MDF_DTOR: u32 = 0x0031_4988;
    const MDF_SET_BORROWED_DATA: u32 = 0x0031_4a40;
    const MDF_CREATE_BY_NAME: u32 = 0x0031_4c00;
    const MDF_FILE_CREATE_MODEL: u32 = 0x0031_4cb0;

    /// The test's `map`: every call is compared as it is, except those on private stack buffers
    /// and the entry points of the folded producers.
    fn keep(_c: &mut Cpu, call: &[u64; 7]) -> fakes::Map {
        let target = call[0] as u32;
        // The sun term's rotation and add are Rust values on the typed side (the old
        // `Irradiance_AddCameraRelativeLight` runs them for real); the math leaves read `f12`
        // only, so `f13` (a stale temporary of the old body) is not compared for them.
        if matches!(target, IRRADIANCE_ROTATE | IRRADIANCE_ADD_SCALED_W) {
            return fakes::Map::Drop(0);
        }
        if matches!(target, MATH_SIN_COS | MATH_ASIN | MATH_ATAN) {
            let mut x = *call;
            x[6] = 0;
            return fakes::Map::As(x);
        }
        // Integer-only callees (`FindBone(model, 0, name)`, `SetLights(gfx, set, 1, gfx)`, the
        // model and emitter renders): after
        // the old body's real float code (`Irradiance_*` run inside `fold`) `f12`/`f13` hold
        // whatever that code left, while the typed side's values are the last fake's: stale
        // float lanes the callee never reads, so they are not compared.
        if matches!(
            target,
            RIDER_MODEL_FIND_BONE
                | SET_LIGHTS_TARGET
                | CAMERA_VIEW_TARGET
                | RIDER_MODEL_RENDER
                | ATTACHED_EMITTER_FX_RENDER
        ) {
            let mut x = *call;
            x[5] = 0;
            x[6] = 0;
            return fakes::Map::As(x);
        }
        if private(target, call[1] as u32)
            || matches!(
                target,
                BOLT_TEXTURE_NAME
                    | SHPS_GET_ENTRY_NAME
                    | MDF_CTOR
                    | MDF_DTOR
                    | MDF_SET_BORROWED_DATA
                    | MDF_CREATE_BY_NAME
            )
        {
            fakes::Map::Drop(0)
        } else {
            fakes::Map::Keep
        }
    }

    macro_rules! fake_slots {
        ($(($name:ident, $module:ident, $slot:ident, $old:ident, $target:expr)),* $(,)?) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fakes::fall_back(c);
                    }
                    fake(c, $target);
                }
            )*

            fn install_fakes() {
                $(fakes::hook(
                    ssx3_game_base::ports::named(stringify!(ee::$module::$slot)), $name);)*
            }
        };
    }

    fake_slots!(
        (
            fake_00104d50,
            s00,
            OVERRIDE_00104D50,
            f_00104d50__generated,
            0x0010_4d50
        ),
        (
            fake_00147488,
            s01,
            OVERRIDE_00147488,
            f_00147488__generated,
            0x0014_7488
        ),
        (
            fake_001474c8,
            s01,
            OVERRIDE_001474C8,
            f_001474c8__generated,
            0x0014_74c8
        ),
        (
            fake_0014ad28,
            s01,
            OVERRIDE_0014AD28,
            f_0014ad28__generated,
            0x0014_ad28
        ),
        (
            fake_0014bdb8,
            s01,
            OVERRIDE_0014BDB8,
            f_0014bdb8__generated,
            0x0014_bdb8
        ),
        (
            fake_0014d448,
            s01,
            OVERRIDE_0014D448,
            f_0014d448__generated,
            0x0014_d448
        ),
        (
            fake_0014d988,
            s01,
            OVERRIDE_0014D988,
            f_0014d988__generated,
            0x0014_d988
        ),
        (
            fake_0014d998,
            s01,
            OVERRIDE_0014D998,
            f_0014d998__generated,
            0x0014_d998
        ),
        (
            fake_0014dc80,
            s01,
            OVERRIDE_0014DC80,
            f_0014dc80__generated,
            0x0014_dc80
        ),
        (
            fake_0014dd58,
            s01,
            OVERRIDE_0014DD58,
            f_0014dd58__generated,
            0x0014_dd58
        ),
        (
            fake_0014de28,
            s01,
            OVERRIDE_0014DE28,
            f_0014de28__generated,
            0x0014_de28
        ),
        (
            fake_0014de68,
            s01,
            OVERRIDE_0014DE68,
            f_0014de68__generated,
            0x0014_de68
        ),
        (
            fake_0014eca0,
            s01,
            OVERRIDE_0014ECA0,
            f_0014eca0__generated,
            0x0014_eca0
        ),
        (
            fake_00153c88,
            s01,
            OVERRIDE_00153C88,
            f_00153c88__generated,
            0x0015_3c88
        ),
        (
            fake_00153d28,
            s01,
            OVERRIDE_00153D28,
            f_00153d28__generated,
            0x0015_3d28
        ),
        (
            fake_00157210,
            s01,
            OVERRIDE_00157210,
            f_00157210__generated,
            0x0015_7210
        ),
        (
            fake_00157518,
            s01,
            OVERRIDE_00157518,
            f_00157518__generated,
            0x0015_7518
        ),
        (
            fake_00194738,
            s02,
            OVERRIDE_00194738,
            f_00194738__generated,
            0x0019_4738
        ),
        (
            fake_001957d0,
            s02,
            OVERRIDE_001957D0,
            f_001957d0__generated,
            0x0019_57d0
        ),
        (
            fake_00195e58,
            s02,
            OVERRIDE_00195E58,
            f_00195e58__generated,
            0x0019_5e58
        ),
        (
            fake_0019cbe0,
            s03,
            OVERRIDE_0019CBE0,
            f_0019cbe0__generated,
            0x0019_cbe0
        ),
        (
            fake_0019cc30,
            s03,
            OVERRIDE_0019CC30,
            f_0019cc30__generated,
            0x0019_cc30
        ),
        (
            fake_0019cce8,
            s03,
            OVERRIDE_0019CCE8,
            f_0019cce8__generated,
            0x0019_cce8
        ),
        (
            fake_0019cd38,
            s03,
            OVERRIDE_0019CD38,
            f_0019cd38__generated,
            0x0019_cd38
        ),
        (
            fake_0019cf40,
            s03,
            OVERRIDE_0019CF40,
            f_0019cf40__generated,
            0x0019_cf40
        ),
        (
            fake_0019da10,
            s03,
            OVERRIDE_0019DA10,
            f_0019da10__generated,
            0x0019_da10
        ),
        (
            fake_0019dc20,
            s03,
            OVERRIDE_0019DC20,
            f_0019dc20__generated,
            0x0019_dc20
        ),
        (
            fake_0019df20,
            s03,
            OVERRIDE_0019DF20,
            f_0019df20__generated,
            0x0019_df20
        ),
        (
            fake_0019e070,
            s03,
            OVERRIDE_0019E070,
            f_0019e070__generated,
            0x0019_e070
        ),
        (
            fake_0019e238,
            s03,
            OVERRIDE_0019E238,
            f_0019e238__generated,
            0x0019_e238
        ),
        (
            fake_0019e2b0,
            s03,
            OVERRIDE_0019E2B0,
            f_0019e2b0__generated,
            0x0019_e2b0
        ),
        (
            fake_0019e680,
            s03,
            OVERRIDE_0019E680,
            f_0019e680__generated,
            0x0019_e680
        ),
        (
            fake_0019e7f0,
            s03,
            OVERRIDE_0019E7F0,
            f_0019e7f0__generated,
            0x0019_e7f0
        ),
        (
            fake_0019e960,
            s03,
            OVERRIDE_0019E960,
            f_0019e960__generated,
            0x0019_e960
        ),
        (
            fake_0019eba0,
            s03,
            OVERRIDE_0019EBA0,
            f_0019eba0__generated,
            0x0019_eba0
        ),
        (
            fake_0019ec68,
            s03,
            OVERRIDE_0019EC68,
            f_0019ec68__generated,
            0x0019_ec68
        ),
        (
            fake_0019ed80,
            s03,
            OVERRIDE_0019ED80,
            f_0019ed80__generated,
            0x0019_ed80
        ),
        (
            fake_0019ee88,
            s03,
            OVERRIDE_0019EE88,
            f_0019ee88__generated,
            0x0019_ee88
        ),
        (
            fake_0019f138,
            s03,
            OVERRIDE_0019F138,
            f_0019f138__generated,
            0x0019_f138
        ),
        (
            fake_0019f2d0,
            s03,
            OVERRIDE_0019F2D0,
            f_0019f2d0__generated,
            0x0019_f2d0
        ),
        (
            fake_0019f780,
            s03,
            OVERRIDE_0019F780,
            f_0019f780__generated,
            0x0019_f780
        ),
        (
            fake_0019f908,
            s03,
            OVERRIDE_0019F908,
            f_0019f908__generated,
            0x0019_f908
        ),
        (
            fake_0019fbe0,
            s03,
            OVERRIDE_0019FBE0,
            f_0019fbe0__generated,
            0x0019_fbe0
        ),
        (
            fake_0019fd58,
            s03,
            OVERRIDE_0019FD58,
            f_0019fd58__generated,
            0x0019_fd58
        ),
        (
            fake_0019ff00,
            s03,
            OVERRIDE_0019FF00,
            f_0019ff00__generated,
            0x0019_ff00
        ),
        (
            fake_001a0100,
            s03,
            OVERRIDE_001A0100,
            f_001a0100__generated,
            0x001a_0100
        ),
        (
            fake_001a04c8,
            s03,
            OVERRIDE_001A04C8,
            f_001a04c8__generated,
            0x001a_04c8
        ),
        (
            fake_001a0538,
            s03,
            OVERRIDE_001A0538,
            f_001a0538__generated,
            0x001a_0538
        ),
        (
            fake_001a0548,
            s03,
            OVERRIDE_001A0548,
            f_001a0548__generated,
            0x001a_0548
        ),
        (
            fake_001a0648,
            s03,
            OVERRIDE_001A0648,
            f_001a0648__generated,
            0x001a_0648
        ),
        (
            fake_001a06b0,
            s03,
            OVERRIDE_001A06B0,
            f_001a06b0__generated,
            0x001a_06b0
        ),
        (
            fake_001a1cd0,
            s03,
            OVERRIDE_001A1CD0,
            f_001a1cd0__generated,
            0x001a_1cd0
        ),
        (
            fake_001a2bc0,
            s03,
            OVERRIDE_001A2BC0,
            f_001a2bc0__generated,
            0x001a_2bc0
        ),
        (
            fake_001d4f90,
            s04,
            OVERRIDE_001D4F90,
            f_001d4f90__generated,
            0x001d_4f90
        ),
        (
            fake_001d5038,
            s04,
            OVERRIDE_001D5038,
            f_001d5038__generated,
            0x001d_5038
        ),
        (
            fake_001da648,
            s04,
            OVERRIDE_001DA648,
            f_001da648__generated,
            0x001d_a648
        ),
        (
            fake_001da7e8,
            s04,
            OVERRIDE_001DA7E8,
            f_001da7e8__generated,
            0x001d_a7e8
        ),
        (
            fake_001daac8,
            s04,
            OVERRIDE_001DAAC8,
            f_001daac8__generated,
            0x001d_aac8
        ),
        (
            fake_001dabd0,
            s04,
            OVERRIDE_001DABD0,
            f_001dabd0__generated,
            0x001d_abd0
        ),
        (
            fake_001f3700,
            s04,
            OVERRIDE_001F3700,
            f_001f3700__generated,
            0x001f_3700
        ),
        (
            fake_0020a6f0,
            s05,
            OVERRIDE_0020A6F0,
            f_0020a6f0__generated,
            0x0020_a6f0
        ),
        (
            fake_00231cf0,
            s06,
            OVERRIDE_00231CF0,
            f_00231cf0__generated,
            0x0023_1cf0
        ),
        (
            fake_00253418,
            s06,
            OVERRIDE_00253418,
            f_00253418__generated,
            0x0025_3418
        ),
        (
            fake_00255cc8,
            s06,
            OVERRIDE_00255CC8,
            f_00255cc8__generated,
            0x0025_5cc8
        ),
        (
            fake_0025b6d8,
            s06,
            OVERRIDE_0025B6D8,
            f_0025b6d8__generated,
            0x0025_b6d8
        ),
        (
            fake_00263678,
            s07,
            OVERRIDE_00263678,
            f_00263678__generated,
            0x0026_3678
        ),
        (
            fake_002639b0,
            s07,
            OVERRIDE_002639B0,
            f_002639b0__generated,
            0x0026_39b0
        ),
        (
            fake_00266df8,
            s07,
            OVERRIDE_00266DF8,
            f_00266df8__generated,
            0x0026_6df8
        ),
        (
            fake_00266e88,
            s07,
            OVERRIDE_00266E88,
            f_00266e88__generated,
            0x0026_6e88
        ),
        (
            fake_00286200,
            s07,
            OVERRIDE_00286200,
            f_00286200__generated,
            0x0028_6200
        ),
        (
            fake_0028b180,
            s07,
            OVERRIDE_0028B180,
            f_0028b180__generated,
            0x0028_b180
        ),
        (
            fake_0028f140,
            s07,
            OVERRIDE_0028F140,
            f_0028f140__generated,
            0x0028_f140
        ),
        (
            fake_0029d6d0,
            s08,
            OVERRIDE_0029D6D0,
            f_0029d6d0__generated,
            0x0029_d6d0
        ),
        (
            fake_002a16b0,
            s08,
            OVERRIDE_002A16B0,
            f_002a16b0__generated,
            0x002a_16b0
        ),
        (
            fake_002a1778,
            s08,
            OVERRIDE_002A1778,
            f_002a1778__generated,
            0x002a_1778
        ),
        (
            fake_002c27c0,
            s08,
            OVERRIDE_002C27C0,
            f_002c27c0__generated,
            0x002c_27c0
        ),
        (
            fake_002caa58,
            s09,
            OVERRIDE_002CAA58,
            f_002caa58__generated,
            0x002c_aa58
        ),
        (
            fake_002cbcc8,
            s09,
            OVERRIDE_002CBCC8,
            f_002cbcc8__generated,
            0x002c_bcc8
        ),
        (
            fake_002cccc8,
            s09,
            OVERRIDE_002CCCC8,
            f_002cccc8__generated,
            0x002c_ccc8
        ),
        (
            fake_002ccdf0,
            s09,
            OVERRIDE_002CCDF0,
            f_002ccdf0__generated,
            0x002c_cdf0
        ),
        (
            fake_002ccf08,
            s09,
            OVERRIDE_002CCF08,
            f_002ccf08__generated,
            0x002c_cf08
        ),
        (
            fake_002ccf98,
            s09,
            OVERRIDE_002CCF98,
            f_002ccf98__generated,
            0x002c_cf98
        ),
        (
            fake_002cd2a0,
            s09,
            OVERRIDE_002CD2A0,
            f_002cd2a0__generated,
            0x002c_d2a0
        ),
        (
            fake_002cd350,
            s09,
            OVERRIDE_002CD350,
            f_002cd350__generated,
            0x002c_d350
        ),
        (
            fake_002ce418,
            s09,
            OVERRIDE_002CE418,
            f_002ce418__generated,
            0x002c_e418
        ),
        (
            fake_002eca68,
            s09,
            OVERRIDE_002ECA68,
            f_002eca68__generated,
            0x002e_ca68
        ),
        (
            fake_002ecf78,
            s09,
            OVERRIDE_002ECF78,
            f_002ecf78__generated,
            0x002e_cf78
        ),
        (
            fake_002f1890,
            s09,
            OVERRIDE_002F1890,
            f_002f1890__generated,
            0x002f_1890
        ),
        (
            fake_002f19f0,
            s09,
            OVERRIDE_002F19F0,
            f_002f19f0__generated,
            0x002f_19f0
        ),
        (
            fake_002f1a08,
            s09,
            OVERRIDE_002F1A08,
            f_002f1a08__generated,
            0x002f_1a08
        ),
        (
            fake_0030b540,
            s10,
            OVERRIDE_0030B540,
            f_0030b540__generated,
            0x0030_b540
        ),
        (
            fake_0030b658,
            s10,
            OVERRIDE_0030B658,
            f_0030b658__generated,
            0x0030_b658
        ),
        (
            fake_0030b6f8,
            s10,
            OVERRIDE_0030B6F8,
            f_0030b6f8__generated,
            0x0030_b6f8
        ),
        (
            fake_0030b8c0,
            s10,
            OVERRIDE_0030B8C0,
            f_0030b8c0__generated,
            0x0030_b8c0
        ),
        (
            fake_0030d4b8,
            s10,
            OVERRIDE_0030D4B8,
            f_0030d4b8__generated,
            0x0030_d4b8
        ),
        (
            fake_0030d540,
            s10,
            OVERRIDE_0030D540,
            f_0030d540__generated,
            0x0030_d540
        ),
        (
            fake_0030d840,
            s10,
            OVERRIDE_0030D840,
            f_0030d840__generated,
            0x0030_d840
        ),
        (
            fake_0030dbd0,
            s10,
            OVERRIDE_0030DBD0,
            f_0030dbd0__generated,
            0x0030_dbd0
        ),
        (
            fake_0030eb60,
            s10,
            OVERRIDE_0030EB60,
            f_0030eb60__generated,
            0x0030_eb60
        ),
        (
            fake_0030ec18,
            s10,
            OVERRIDE_0030EC18,
            f_0030ec18__generated,
            0x0030_ec18
        ),
        (
            fake_00310200,
            s10,
            OVERRIDE_00310200,
            f_00310200__generated,
            0x0031_0200
        ),
        (
            fake_003103f0,
            s10,
            OVERRIDE_003103F0,
            f_003103f0__generated,
            0x0031_03f0
        ),
        (
            fake_00310c48,
            s10,
            OVERRIDE_00310C48,
            f_00310c48__generated,
            0x0031_0c48
        ),
        (
            fake_00310640,
            s10,
            OVERRIDE_00310640,
            f_00310640__generated,
            0x0031_0640
        ),
        (
            fake_002f2088,
            s09,
            OVERRIDE_002F2088,
            f_002f2088__generated,
            0x002f_2088
        ),
        (
            fake_0038ac20,
            s12,
            OVERRIDE_0038AC20,
            f_0038ac20__generated,
            0x0038_ac20
        ),
        (
            fake_00311110,
            s10,
            OVERRIDE_00311110,
            f_00311110__generated,
            0x0031_1110
        ),
        (
            fake_003112c8,
            s10,
            OVERRIDE_003112C8,
            f_003112c8__generated,
            0x0031_12c8
        ),
        (
            fake_003118d0,
            s10,
            OVERRIDE_003118D0,
            f_003118d0__generated,
            0x0031_18d0
        ),
        (
            fake_003123c0,
            s10,
            OVERRIDE_003123C0,
            f_003123c0__generated,
            0x0031_23c0
        ),
        (
            fake_00312490,
            s10,
            OVERRIDE_00312490,
            f_00312490__generated,
            0x0031_2490
        ),
        (
            fake_00312598,
            s10,
            OVERRIDE_00312598,
            f_00312598__generated,
            0x0031_2598
        ),
        (
            fake_003128e8,
            s10,
            OVERRIDE_003128E8,
            f_003128e8__generated,
            0x0031_28e8
        ),
        (
            fake_00312aa0,
            s10,
            OVERRIDE_00312AA0,
            f_00312aa0__generated,
            0x0031_2aa0
        ),
        (
            fake_00312ab0,
            s10,
            OVERRIDE_00312AB0,
            f_00312ab0__generated,
            0x0031_2ab0
        ),
        (
            fake_0030d8b8,
            s10,
            OVERRIDE_0030D8B8,
            f_0030d8b8__generated,
            0x0030_d8b8
        ),
        (
            fake_00314cb0,
            s10,
            OVERRIDE_00314CB0,
            f_00314cb0__generated,
            0x0031_4cb0
        ),
        (
            fake_00314fe8,
            s10,
            OVERRIDE_00314FE8,
            f_00314fe8__generated,
            0x0031_4fe8
        ),
        (
            fake_00317670,
            s10,
            OVERRIDE_00317670,
            f_00317670__generated,
            0x0031_7670
        ),
        (
            fake_00317d70,
            s10,
            OVERRIDE_00317D70,
            f_00317d70__generated,
            0x0031_7d70
        ),
        (
            fake_00369690,
            s12,
            OVERRIDE_00369690,
            f_00369690__generated,
            0x0036_9690
        ),
        (
            fake_00369890,
            s12,
            OVERRIDE_00369890,
            f_00369890__generated,
            0x0036_9890
        ),
        (
            fake_00369ff8,
            s12,
            OVERRIDE_00369FF8,
            f_00369ff8__generated,
            0x0036_9ff8
        ),
        (
            fake_0038adb0,
            s12,
            OVERRIDE_0038ADB0,
            f_0038adb0__generated,
            0x0038_adb0
        ),
        (
            fake_00397cc0,
            s13,
            OVERRIDE_00397CC0,
            f_00397cc0__generated,
            0x0039_7cc0
        ),
        (
            fake_0039c870,
            s13,
            OVERRIDE_0039C870,
            f_0039c870__generated,
            0x0039_c870
        ),
        (
            fake_0039d860,
            s13,
            OVERRIDE_0039D860,
            f_0039d860__generated,
            0x0039_d860
        ),
        (
            fake_0039e2a0,
            s13,
            OVERRIDE_0039E2A0,
            f_0039e2a0__generated,
            0x0039_e2a0
        ),
        (
            fake_0039e4c0,
            s13,
            OVERRIDE_0039E4C0,
            f_0039e4c0__generated,
            0x0039_e4c0
        ),
        (
            fake_0039f238,
            s13,
            OVERRIDE_0039F238,
            f_0039f238__generated,
            0x0039_f238
        ),
        (
            fake_0039f400,
            s13,
            OVERRIDE_0039F400,
            f_0039f400__generated,
            0x0039_f400
        ),
        (
            fake_003a0c50,
            s13,
            OVERRIDE_003A0C50,
            f_003a0c50__generated,
            0x003a_0c50
        ),
        (
            fake_003a0d00,
            s13,
            OVERRIDE_003A0D00,
            f_003a0d00__generated,
            0x003a_0d00
        ),
        (
            fake_003a0e90,
            s13,
            OVERRIDE_003A0E90,
            f_003a0e90__generated,
            0x003a_0e90
        ),
        (
            fake_003a1000,
            s13,
            OVERRIDE_003A1000,
            f_003a1000__generated,
            0x003a_1000
        ),
        (
            fake_003dc450,
            s14,
            OVERRIDE_003DC450,
            f_003dc450__generated,
            0x003d_c450
        ),
        (
            fake_003e6448,
            s14,
            OVERRIDE_003E6448,
            f_003e6448__generated,
            0x003e_6448
        ),
        (
            fake_004165a8,
            s15,
            OVERRIDE_004165A8,
            f_004165a8__generated,
            0x0041_65a8
        ),
        (
            fake_00416958,
            s15,
            OVERRIDE_00416958,
            f_00416958__generated,
            0x0041_6958
        ),
        (
            fake_00417828,
            s15,
            OVERRIDE_00417828,
            f_00417828__generated,
            0x0041_7828
        ),
    );

    /// The floats the fake float getters answer with (PS2-valid: no NaN or infinity).
    const FLOATS: [u32; 8] = [
        0x0000_0000,
        0x3f80_0000,
        0xbf80_0000,
        0x42c8_0000,
        0x3f00_0000,
        0xc2c8_0000,
        0x43b4_0000,
        0x4120_0000,
    ];

    /// The graphics manager's slot-0x390 query (a count): the generic vtable's fake target.
    const GFX_COUNT_TARGET: u32 = fakes::FAKE + 0x10 * (0x390 / 8);

    fn fake_miss(c: &mut Cpu, target: u32) {
        fake(c, target);
    }

    /// The text a `sprintf`-family format produces for two integer arguments (`%d`, `%3d`, `%%`).
    fn format_guest(c: &mut Cpu, format: u32, args: [u64; 2]) -> String {
        let mut text = String::new();
        let mut next = 0;
        let mut at = format;
        loop {
            let byte = c.lbu(at) as u8;
            at += 1;
            match byte {
                0 => break,
                b'%' => {
                    let mut width = 0usize;
                    loop {
                        let spec = c.lbu(at) as u8;
                        at += 1;
                        match spec {
                            b'0'..=b'9' => width = width * 10 + (spec - b'0') as usize,
                            b'd' => {
                                let value = args[next] as u32 as i32;
                                next += 1;
                                text.push_str(&format!("{value:>width$}"));
                                break;
                            }
                            b'%' => {
                                text.push('%');
                                break;
                            }
                            _ => panic!("fixture format {format:#x} has an unhandled conversion"),
                        }
                    }
                }
                other => text.push(other as char),
            }
        }
        text
    }

    /// What the fake sees at pointer `address` when a consumer is called: the record for call `n`.
    fn journal(c: &mut Cpu, n: u32, target: u32) {
        let a1 = c.g[A1][0] as u32;
        let a2 = c.g[A2][0] as u32;
        let record = JOURNAL + 0x80 * n;
        c.bus.write32(record, target);
        // The light set lent to `SetLights` (a real virtual boundary): its bytes at call time.
        if target == SET_LIGHTS_TARGET {
            for i in 0..IRRADIANCE_SIZE {
                let byte = c.lbu(a1 + i) as u8;
                c.bus.write8(LIGHTS_JOURNAL + i, byte);
            }
            return;
        }
        let (source, bytes, text) = match target {
            RIDER_MODEL_APPLY_POSE => (a1, 0x40, false),
            OVERLAY_PLAY_OBJECT_ANIM | UI_TEXT_SET_STRING | UI_TEXT_SET_WIDE_STRING
                if on_stack(a1) =>
            {
                (a1, 0x40, true)
            }
            // The texture file name the acquire reads from the lent buffer.
            BOLT_FILE_ACQUIRE if on_stack(a2) => (a2, 0x40, true),
            _ => return,
        };
        let mut done = false;
        for i in 0..bytes {
            let byte = if done { 0 } else { c.lbu(source + i) as u8 };
            // A string ends at its first NUL (wide strings at their first zero halfword).
            if text
                && byte == 0
                && (target != UI_TEXT_SET_WIDE_STRING || i % 2 == 1 && c.lbu(source + i - 1) == 0)
            {
                done = true;
            }
            c.bus.write8(record + 4 + i, byte);
        }
    }

    /// The answer a callee gives, by target: the fixture's objects for the lookups, bounded small
    /// values for the slots and counts, otherwise (`None`) the per-seed table.
    fn special(target: u32, n: u32, h: u64) -> Option<u64> {
        Some(match target {
            BELIB_GET_INSTANCE => APP_OBJ as u64,
            BELIB_GET_INTERFACE => IFACE_OBJ as u64,
            BE_GET_CHAR_PROFILE => PROFILE_OBJ as u64,
            BOLTS_GET_DB => DB_OBJ as u64,
            BOLTS_GET_CHAR_BOLT_COUNT => pick(h, &[0, 1, 2, 3, 4, 4]),
            BOLTS_GET_CHAR_BOLTS => PARTS_OBJ as u64,
            BOLTS_FIND_BOLT_INDEX => pick(h, &[u64::MAX, 0, 1, 2, 3, 0x1_0000_0001]),
            BOLT_INDEX_GET_TEXTURE_SLOT | BOLT_INDEX_GET_MODEL_SLOT => {
                pick(h, &[u64::MAX, 0, 1, 2, 3, 3, 5, 0x1_0000_0003])
            }
            BOLT_FILE_ACQUIRE => pick(h, &[u64::MAX, 0, 3, 7, 0x1_0000_0002]),
            BOLT_FILE_GET_DATA => pick(h, &[0, MDF_A as u64, MDF_B as u64]),
            MDF_FILE_CREATE_MODEL => pick(h, &[0, pool(2) as u64, pool(4) as u64]),
            BOLT_FILE_IS_LOADED => pick(h, &[0, 1, 1, 1, 0x1_0000_0000]),
            UI_SCREEN_FIND_OBJECT => {
                if h & 3 == 0 {
                    0
                } else {
                    widget((h >> 8) as u32) as u64
                }
            }
            UI_ENGINE_CREATE_SCREEN => {
                if h % 5 == 0 {
                    0
                } else {
                    SCREEN_OBJ as u64
                }
            }
            MEM_ALLOC_NAMED => pool(n + 1) as u64,
            AUDIO_GET_INSTANCE => AUDIO_OBJ as u64,
            GFX_COUNT_TARGET => pick(h, &[0, 1, 2, 3, 5]),
            _ => return None,
        })
    }

    /// The graphics manager's `SetLights` slot (generic vtable entry 0x228 / 8) and the camera's
    /// view-matrix slot (entry 35), their fake targets; the journal of the lent light set; the
    /// word that switches the `RiderPreviewRender` answers on; its view matrix, bone table and
    /// irradiance entries.
    const SET_LIGHTS_TARGET: u32 = fakes::FAKE + 0x10 * (0x228 / 8);
    const CAMERA_VIEW_TARGET: u32 = fakes::FAKE + 0x10 * 35;
    const LIGHTS_JOURNAL: u32 = DATA + 0x1_0000;
    const RENDER_FLAG: u32 = DATA + 0xc;
    const VIEW_MATRIX: u32 = DATA + 0x1_0200;
    const BONE_TABLE: u32 = DATA + 0x1_0400;
    const ENTRIES: u32 = DATA + 0x1_0800;

    /// The answers of the `RiderPreviewRender` fixture: bounded bone indices, the irradiance
    /// entries and the camera's view matrix (all in float-filled areas).
    fn render_special(target: u32, h: u64) -> Option<u64> {
        Some(match target {
            IRRADIANCE_GET_ENTRY_BY_NAME => pick(
                h,
                &[ENTRIES as u64, ENTRIES as u64 + 0x10, ENTRIES as u64 + 0x40],
            ),
            RIDER_MODEL_FIND_BONE => pick(h, &[0, 1, 2, 5, 9]),
            CAMERA_VIEW_TARGET => VIEW_MATRIX as u64,
            _ => return None,
        })
    }

    fn fake(c: &mut Cpu, target: u32) {
        let a0 = c.g[A0][0];
        if private(target, a0 as u32) {
            // The private stack text: produced (or hashed) here so the consumers read the same.
            let a1 = c.g[A1][0] as u32;
            match target {
                STR_HASH => {
                    let hash = crate::ui_boundaries::str_hash(c, a0 as u32);
                    c.g[V0][0] = sx(hash);
                }
                SPRINTF => {
                    let args = [c.g[A2][0], c.g[A3][0]];
                    let text = format_guest(c, a1, args);
                    for (i, byte) in text.bytes().enumerate() {
                        c.sb(a0 as u32 + i as u32, byte as u64);
                    }
                    c.sb(a0 as u32 + text.len() as u32, 0);
                    c.g[V0][0] = text.len() as u64;
                }
                USTR_SPRINTF_ASCII => {
                    let args = [c.g[A2][0], c.g[A3][0]];
                    let text = format_guest(c, a1, args);
                    for (i, unit) in text.encode_utf16().chain([0]).enumerate() {
                        c.sh(a0 as u32 + 2 * i as u32, unit as u64);
                    }
                }
                _ => {}
            }
            c.pc = c.g[RA][0] as u32;
            return;
        }
        let n = c.bus.read32(COUNT);
        assert!(n < MAX_CALLS, "unbounded fixture");
        c.bus.write32(COUNT, n + 1);
        let seed = c.bus.read32(SEED);
        let h = fakes::mix((n as u64) << 32 ^ seed as u64 ^ target as u64);
        journal(c, n, target);
        let hash = if target == STR_HASH {
            sx(crate::ui_boundaries::str_hash(c, a0 as u32))
        } else {
            0
        };
        fakes::fake_call(c, target);
        let mut answer = c.bus.read64(ANSWERS + 8 * n);
        if target == STR_HASH {
            answer = hash;
        }
        if let Some(special) = special(target, n, h) {
            answer = special;
        }
        if c.bus.read32(RENDER_FLAG) != 0 {
            if let Some(special) = render_special(target, h) {
                answer = special;
            }
        }
        c.g[V0][0] = answer;
        c.f[0] = FLOATS[(fakes::mix((n as u64) << 8 ^ target as u64) % 8) as usize];
        if n == c.bus.read32(UNWIND_AT) {
            c.pc = 0xdead_0000 | n << 4;
        }
    }

    fn fill_words(c: &mut Cpu, rng: &mut difftest::Rng, base: u32, bytes: u32) {
        for offset in (0..bytes).step_by(4) {
            let value = word(rng);
            c.bus.write32(base + offset, value);
        }
    }

    /// The generic vtable: `{ delta, 0, FAKE + 0x10 * entry }` for every 8-byte entry.
    fn fill_vtable(c: &mut Cpu, rng: &mut difftest::Rng, base: u32) {
        for entry in 0..GVT_BYTES / 8 {
            let delta = (rng.next_u32() % 9) * 4;
            c.bus.write16(base + 8 * entry, delta as u16);
            c.bus.write16(base + 8 * entry + 2, 0);
            c.bus
                .write32(base + 8 * entry + 4, fakes::FAKE + 0x10 * (entry % 0x100));
        }
    }

    /// The machine every test starts from: the objects the bodies reach, biased random contents,
    /// the generic vtable behind every object that has one, the callee answers, the gp globals
    /// and the argument lanes (the first a wide state pointer). The stack window is zero.
    fn setup(c: &mut Cpu, seed: u32, entry: u32) -> difftest::Rng {
        let mut rng = fakes::machine(c, seed, 0x4e31_3801_0000_0000 ^ entry as u64, 0);
        difftest::elf_image(c);
        install_fakes();
        c.hooks.miss = fake_miss;
        c.bus.write32(GATE, MAGIC);
        c.pc = entry;
        c.bus.write32(COUNT, 0);
        c.bus.write32(SEED, seed);
        c.bus
            .write32(UNWIND_AT, if seed < 12 { u32::MAX } else { seed % 7 });
        for offset in (0..0x1000u32).step_by(4) {
            c.bus.write32(difftest::SP - 0x1000 + offset, 0);
        }
        for (base, bytes) in [
            (THIS, 0x2000),
            (APP_OBJ, 0x200),
            (REAL_FE, 0x200),
            (GFX_OBJ, 0x1100),
            (RSTATE, 0x100),
            (BOLT_INDEX, 0x100),
            (IFACE_OBJ, 0x100),
            (PROFILE_OBJ, 0x300),
            (PROFILE_TABLE, 0x40),
            (DB_OBJ, 0x20),
            (DB_RECORDS, 0x200),
            (PARTS_OBJ, 0x180),
            (SCREEN_OBJ, 0x100),
            (ENGINE_OBJ, 0x100),
            (AUDIO_OBJ, 0x100),
            (WIDGETS, 0x1000),
            (POOL, 0x3000),
        ] {
            fill_words(c, &mut rng, base, bytes);
        }
        fill_vtable(c, &mut rng, GVT);
        // The object graph.
        c.bus.write32(GAME_GP.wrapping_sub(0x848), APP_OBJ);
        c.bus.write32(GAME_GP.wrapping_sub(0x854), GFX_OBJ);
        c.bus.write32(GAME_GP.wrapping_sub(0x1788), BOLT_INDEX);
        c.bus.write32(
            APP_OBJ + 0x7c,
            [REAL_FE, REAL_FE, 0, REAL_FE][seed as usize % 4],
        );
        c.bus.write32(APP_OBJ + 0x78, pool(seed));
        c.bus.write32(APP_OBJ + 0xc4, widget(seed + 1));
        c.bus.write32(APP_OBJ + 0xc8, widget(seed + 2));
        c.bus.write32(GFX_OBJ + 0x10d8, GVT);
        c.bus.write32(GFX_OBJ + 0xe84, RSTATE);
        c.bus.write32(PROFILE_OBJ + 0x288, PROFILE_TABLE);
        c.bus
            .write32(PROFILE_OBJ + 0x28c, [0, 1, 2, 3, 4, 3][seed as usize % 6]);
        for index in 0..32u32 {
            c.bus.write16(
                PROFILE_TABLE + 2 * index,
                [0xffffu16, 0, 1, 2, 3, 1][digit(seed, index, 6)],
            );
        }
        c.bus.write32(DB_OBJ + BOLT_DB_RECORDS, DB_RECORDS);
        for index in 0..8u32 {
            let record = DB_RECORDS + 0x38 * index;
            c.bus.write32(
                record + 0x28,
                [0, pool(index), 0, pool(index + 4)][digit(seed, index + 40, 4)],
            );
            c.bus.write8(
                record + 0x10,
                [0xff, 0, 3, 0x7f][digit(seed, index + 50, 4)],
            );
        }
        for index in 0..6u32 {
            let part = PARTS_OBJ + 0x38 * index;
            c.bus
                .write8(part + 3, [6, 0, 1, 6, 2][digit(seed, index + 60, 5)]);
            c.bus.write16(part + 4, digit(seed, index + 70, 4) as u16);
        }
        for index in 0..12u32 {
            for field in [0x04, 0x08, 0x58, 0x5c, 0xa4, 0xc4] {
                c.bus.write32(pool(index) + field, GVT);
            }
        }
        for index in 0..16 {
            c.bus.write32(widget(index) + VTABLE, GVT);
        }
        c.bus.write32(IFACE_OBJ + VTABLE, GVT);
        // The callee answers: zero, one, pointers, wide and negative words.
        for n in 0..128u32 {
            let value: u64 = match rng.next_u32() % 9 {
                0 | 1 => 0,
                2 => 1,
                3 | 4 => wide(widget(rng.next_u32()), rng.next_u32()),
                5 => u64::MAX,
                6 => 0x1_0000_0000 | rng.next_u32() as u64,
                7 => (rng.next_u32() % 16) as u64,
                _ => rng.next_u32() as u64,
            };
            c.bus.write64(ANSWERS + 8 * n, value);
        }
        // Argument lanes: whole registers, the first a (wide) object pointer.
        let random = (rng.next_u32() as u64) << 32 | rng.next_u32() as u64;
        c.g[A0][0] = wide(THIS, seed);
        c.g[A1][0] = wide(widget(rng.next_u32()), rng.next_u32());
        c.g[A2][0] = random.rotate_left(17);
        c.g[A3][0] = random.rotate_left(33);
        c.g[T0][0] = random.rotate_left(5);
        c.g[T1][0] = random.rotate_left(9);
        c.g[T2][0] = random.rotate_left(21);
        c.g[T3][0] = random.rotate_left(27);
        c.f[12] = rng.next_u32();
        c.f[13] = rng.next_u32();
        rng
    }

    macro_rules! boundary_test {
        ($name:ident, $entry:expr, $old:path, $new:path, $seeds:expr) => {
            boundary_test!($name, $entry, $old, $new, $seeds, |_c, _seed, _rng| {});
        };
        ($name:ident, $entry:expr, $old:path, $new:path, $seeds:expr, $tweak:expr) => {
            #[test]
            fn $name() {
                fn new(c: &mut Cpu) {
                    $new(c);
                    c.bus.write64(RESULT, c.g[V0][0]);
                }
                let tweak: fn(&mut Cpu, u32, &mut difftest::Rng) = $tweak;
                fakes::boundary_mapped(
                    new,
                    $seeds,
                    &|c, seed| {
                        let mut rng = setup(c, seed, $entry);
                        tweak(c, seed, &mut rng);
                    },
                    keep,
                    &[],
                );
            }
        };
    }

    // -----------------------------------------------------------------------------------------
    // `RiderPreviewRender`: the old body's `Irradiance_Clear` and `Irradiance_AddScaled` are Rust
    // values on the typed side, so on the old side they run real code inside `fold` (their RAM
    // effects stay in the diff, their entries and subtree are not compared; the gate is off
    // inside so the real `strcmp` and friends run). `Irradiance_AddCameraRelativeLight` is
    // typed as a core that makes the same guest calls (camera view slot, math leaves), so only
    // its own entry is removed here and its inner calls stay in the comparison.

    fn fold_real(c: &mut Cpu, body: fn(&mut Cpu)) {
        c.bus.write32(GATE, 0);
        fakes::fold(c, body);
        c.bus.write32(GATE, MAGIC);
    }

    fn fake_irradiance_clear(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fakes::fall_back(c);
        }
        fold_real(c, ssx3_game_base::difftest::fakes::deleted_body);
    }

    fn fake_irradiance_add_scaled(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fakes::fall_back(c);
        }
        fold_real(c, ssx3_game_base::difftest::fakes::deleted_body);
    }

    fn fake_irradiance_camera_light(c: &mut Cpu) {
        if c.bus.read32(GATE) == MAGIC {
            // The trace recorded this entry before the override ran: the typed core is not a
            // guest call.
            ssx3_ee_rt::prof::trace::pop_last();
        }
        fakes::fall_back(c);
    }

    fn install_render_fakes() {
        fakes::hook(0x0038_9260, fake_irradiance_clear);
        fakes::hook(0x0038_9590, fake_irradiance_add_scaled);
        fakes::hook(0x0038_9cb8, fake_irradiance_camera_light);
    }

    /// Float-filled areas and the camera/constants the sun term reads: the view matrix, the bone
    /// table, the irradiance entries, the camera (the graphics object, whose method table has
    /// the view slot) and the image's constant vectors, matrices and the axis-swap static.
    fn render_scene(c: &mut Cpu, seed: u32, rng: &mut difftest::Rng) {
        install_render_fakes();
        c.bus.write32(RENDER_FLAG, 1);
        let quad = |rng: &mut difftest::Rng, range: f32| {
            [
                rng.f32(range),
                rng.f32(range),
                rng.f32(range),
                rng.f32(range),
            ]
        };
        let overhead = seed % 5 == 0;
        for i in 0..4 {
            let view = if overhead { [0; 4] } else { quad(rng, 2.0) };
            difftest::put_vec(c, VIEW_MATRIX + 0x10 * i, view);
        }
        for i in 0..32 {
            let bone = quad(rng, 100.0);
            difftest::put_vec(c, BONE_TABLE + 0x10 * i, bone);
        }
        if overhead {
            // The sun straight above the camera: no horizontal part.
            for k in 0..32u32 {
                difftest::put_vec(c, BONE_TABLE + 0x20 * k, [0, 0, 0x4000_0000, 0x3f80_0000]);
            }
        }
        for i in 0..40 {
            let word = rng.f32(2.0);
            c.bus.write32(ENTRIES + 4 * i, word);
        }
        for model in [pool(1), pool(2)] {
            c.bus.write32(model + MODEL_BONE_TABLE, BONE_TABLE);
        }
        c.bus.write32(GAME_GP + 0x2a90, GFX_OBJ);
        let pole = match seed % 7 {
            1 => [0; 4],
            2 | 4 => quad(rng, 1e25),
            _ => quad(rng, 1.0),
        };
        difftest::put_vec(c, 0x004f_f140, pole);
        for at in [0x004f_f150, 0x004f_f160, 0x004f_f130] {
            let v = quad(rng, 1.0);
            difftest::put_vec(c, at, v);
        }
        for i in 0..4 {
            let frame = quad(rng, 2.0);
            difftest::put_vec(c, 0x004f_f1a0 + 0x10 * i, frame);
            let swap = quad(rng, 2.0);
            difftest::put_vec(c, 0x0050_0c60 + 0x10 * i, swap);
        }
        c.bus.write32(GAME_GP + 0x28b4, seed & 1);
        // The preview: pending (negative = loaded), model, posed, type, outfit, layer.
        put(
            c,
            P_PENDING,
            [u32::MAX, u32::MAX, u32::MAX, u32::MAX, 0, 1][digit(seed, 100, 6)],
        );
        put(
            c,
            P_MODEL,
            [pool(1), pool(2), pool(1), 0][digit(seed, 101, 4)],
        );
        put(c, P_POSED, [1, 1, 1, 0, 2][digit(seed, 102, 5)]);
        put(
            c,
            P_CHAR,
            [u32::MAX, 0, 0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 12][digit(seed, 103, 14)],
        );
        put(c, P_OUTFIT, [0, 1, 0, 7][digit(seed, 104, 4)]);
        put(
            c,
            P_LAYER,
            [u32::MAX, 0, 3, 31, 40, 0x8000_0000, 1][digit(seed, 105, 7)],
        );
        c.g[A0][0] = wide(THIS, seed);
    }

    // -----------------------------------------------------------------------------------------
    // The FEModule rider previews. `rider` draws the fields the bodies branch on: the character
    // and profile (negative, small, out of range), the model, animation and effect objects (null or
    // pool objects whose vtables answer), the stage flags, the pending load and the pose words.

    fn put(c: &mut Cpu, field: u32, value: u32) {
        c.bus.write32(THIS + field, value);
    }

    fn rider(c: &mut Cpu, seed: u32) {
        put(c, P_CHAR, [u32::MAX, 0, 3, 9, 12, 5][digit(seed, 1, 6)]);
        put(c, P_PROFILE, [u32::MAX, 0, 1, 2, 7][digit(seed, 2, 5)]);
        put(
            c,
            P_MODEL,
            [0, pool(1), pool(2), pool(1)][digit(seed, 3, 4)],
        );
        put(c, P_ANIM, [0, pool(3), pool(4), pool(3)][digit(seed, 4, 4)]);
        put(c, P_FX_A, [0, pool(5), pool(6)][digit(seed, 5, 3)]);
        put(c, P_FX_B, [0, pool(7), pool(8), pool(7)][digit(seed, 6, 4)]);
        for model in [pool(1), pool(2)] {
            c.bus.write32(model + 0x24, pool(9));
            c.bus.write32(model + 0x28, pool(10));
        }
        c.note_block(pool(9), 0x400);
        c.note_block(pool(10), 0x400);
        put(c, P_BONE_1, [0, 1, 2, 7, 15, 31][digit(seed, 7, 6)]);
        put(c, P_BONE_2, [3, 0, 5, 9, 15, 30][digit(seed, 8, 6)]);
        for (k, field) in [
            P_MODEL_SETUP,
            P_TEXTURES_DONE,
            P_MODELS_DONE,
            P_MATERIALS_DONE,
            P_DIRTY,
            P_READY,
        ]
        .into_iter()
        .enumerate()
        {
            put(c, field, [0, 1, 0, 1, 2][digit(seed, 10 + k as u32, 5)]);
        }
        put(c, P_SINGLE_POSE, [0, 1, 7][digit(seed, 20, 3)]);
        put(
            c,
            P_PENDING,
            [u32::MAX, u32::MAX, 0, 1, 3, 5][digit(seed, 21, 6)],
        );
        put(c, P_SLOT, [0, 0, 1, 2][digit(seed, 22, 4)]);
        put(c, P_TEX_COUNT, [0, 1, 2, 4][digit(seed, 23, 4)]);
        put(c, P_SPEECH_A, [0, 1, 3][digit(seed, 24, 3)]);
        put(c, P_SPEECH_B, [0, 2, 0][digit(seed, 25, 3)]);
        // The profile record's parts: ids and the 0x10 flag.
        for index in 0..8u32 {
            let part = PROFILE_OBJ + 0x290 + 4 * index;
            c.bus.write16(part, (index * 3 + 1) as u16);
            c.bus.write16(
                part + 2,
                [0x10u16, 0, 0x10, 0x11, 0x20][digit(seed, 30 + index, 5)],
            );
        }
        c.g[A0][0] = wide(THIS, seed);
    }

    boundary_test!(
        find_bones_boundary,
        0x0019_e680,
        ssx3_game_base::difftest::fakes::deleted_body,
        rider_preview_find_bones_a,
        24,
        |c, seed, _rng| rider(c, seed)
    );
    boundary_test!(
        unload_boundary,
        0x0019_eba0,
        ssx3_game_base::difftest::fakes::deleted_body,
        rider_preview_unload_a,
        120,
        |c, seed, _rng| rider(c, seed)
    );
    boundary_test!(
        release_bolt_files_boundary,
        0x0019_ec68,
        ssx3_game_base::difftest::fakes::deleted_body,
        rider_preview_release_bolt_files_a,
        160,
        |c, seed, _rng| rider(c, seed)
    );
    boundary_test!(
        setup_model_boundary,
        0x0019_ed80,
        ssx3_game_base::difftest::fakes::deleted_body,
        rider_preview_setup_model_a,
        48,
        |c, seed, _rng| rider(c, seed)
    );
    boundary_test!(
        apply_transform_boundary,
        0x0019_f2d0,
        ssx3_game_base::difftest::fakes::deleted_body,
        rider_preview_apply_transform_a,
        120,
        |c, seed, _rng| {
            rider(c, seed);
            // A preview without a model never reaches the reset (halts in the typed body).
            if c.bus.read32(THIS + P_MODEL) == 0 {
                put(c, P_MODEL, pool(1));
            }
        }
    );
    // The render: not loaded (pending, no model, not posed) or drawn for every rider type with
    // and without the outfit override (types 0, 7, 8 and the rest, a negative and an
    // out-of-table one), with and without a layer, the camera sun directly overhead (no
    // azimuth), a zero pole (tiny length product), a huge pole (both clamps), either sign of
    // the sun's `y`, and the swap matrix built or not. The light set is compared through the
    // bytes the `SetLights` fake sees. Not reproduced on purpose: the old stack scratch
    // (`Irradiance_Clear`'s zeroed set, the sun quad and the lobe), whose contents the
    // typed side keeps as values.
    boundary_test!(
        render_boundary,
        0x0019_ee88,
        ssx3_game_base::difftest::fakes::deleted_body,
        rider_preview_render_a,
        400,
        |c, seed, rng| {
            rider(c, seed);
            render_scene(c, seed, rng);
        }
    );
    /// The root bone is read from the typed skeleton: its block still holds the old poses until
    /// the render writes it back.
    #[test]
    fn render_writes_the_typed_skeleton_back() {
        use ssx3_game_animation::animmodel::SkelPoses;
        let mut c = difftest::fresh();
        let mut rng = setup(&mut c, 1, 0x0019_ee88);
        render_scene(&mut c, 1, &mut rng);
        put(&mut c, P_PENDING, u32::MAX);
        put(&mut c, P_MODEL, pool(1));
        put(&mut c, P_POSED, 1);
        c.note_block(BONE_TABLE, 0x400);
        let moved = |k: u32| {
            [
                0x4000_0000 | k,
                0x4100_0000,
                0x4200_0000,
                0x3f80_0000,
                0,
                0,
                0,
                0,
            ]
        };
        for k in 0..32u32 {
            assert!(c.array::<SkelPoses>(BONE_TABLE).unwrap().set(k, moved(k)));
        }
        rider_preview_render_a(&mut c);
        for k in 0..32u32 {
            let block = [0, 4, 8, 12].map(|o| c.bus.read32(BONE_TABLE + 0x20 * k + o));
            assert_eq!(
                block,
                [moved(k)[0], moved(k)[1], moved(k)[2], moved(k)[3]],
                "bone {k}"
            );
        }
    }
    /// The skeleton's typed array has moved on from its block: the light goes where the bone is.
    #[test]
    fn preview_light_is_at_the_typed_root_bone() {
        use ssx3_game_animation::animmodel::SkelPoses;
        fakes::boundary_mapped(
            rider_preview_render_a,
            60,
            &|c, seed| {
                let mut rng = setup(c, seed, 0x0019_ee88);
                rider(c, seed);
                render_scene(c, seed, &mut rng);
                c.note_block(BONE_TABLE, 0x400);
                c.array::<SkelPoses>(BONE_TABLE).unwrap();
                for i in 0..64 {
                    c.bus.write32(BONE_TABLE + 0x10 * i, rng.f32(100.0));
                }
            },
            keep,
            &[],
        );
    }
    boundary_test!(
        get_anim_id_boundary,
        0x0019_f740,
        ssx3_game_base::difftest::fakes::deleted_body,
        rider_preview_get_anim_id_a,
        24,
        |c, seed, _rng| rider(c, seed)
    );
    boundary_test!(
        get_anim_progress_boundary,
        0x0019_f760,
        ssx3_game_base::difftest::fakes::deleted_body,
        rider_preview_get_anim_progress_a,
        24,
        |c, seed, _rng| rider(c, seed)
    );
    boundary_test!(
        apply_bolt_materials_boundary,
        0x0019_f780,
        ssx3_game_base::difftest::fakes::deleted_body,
        rider_preview_apply_bolt_materials_a,
        160,
        |c, seed, _rng| rider(c, seed)
    );
    boundary_test!(
        find_texture_boundary,
        0x0019_f878,
        ssx3_game_base::difftest::fakes::deleted_body,
        rider_preview_find_texture_a,
        120,
        |c, seed, _rng| {
            rider(c, seed);
            c.g[A1][0] = wide(widget(seed), seed / 3);
        }
    );
    /// Half of the seeds read the profile's bolt table from a live typed "Profile Bolts Map" (the
    /// fixture's 32 slots), adopted after every raw write.
    fn adopt_bolts_map_on_half(c: &mut Cpu, seed: u32) {
        if (seed / 5) % 2 == 1 {
            c.note_block(PROFILE_TABLE, 0x40);
            adopt_profile_bolts_map(c, PROFILE_TABLE);
        }
    }
    boundary_test!(
        release_bolt_textures_boundary,
        0x0019_fa78,
        ssx3_game_base::difftest::fakes::deleted_body,
        rider_preview_release_bolt_textures_a,
        200,
        |c, seed, _rng| {
            rider(c, seed);
            c.g[A1][0] = [0, PROFILE_OBJ as u64, 0, wide(PROFILE_OBJ, seed)][digit(seed, 90, 4)];
            adopt_bolts_map_on_half(c, seed);
        }
    );
    boundary_test!(
        poll_textures_boundary,
        0x0019_fd58,
        ssx3_game_base::difftest::fakes::deleted_body,
        rider_preview_poll_textures_a,
        240,
        |c, seed, _rng| {
            rider(c, seed);
            put(c, P_TEXTURES_DONE, [0, 0, 0, 1][digit(seed, 91, 4)]);
        }
    );
    boundary_test!(
        request_bolt_models_boundary,
        0x0019_ff00,
        ssx3_game_base::difftest::fakes::deleted_body,
        rider_preview_request_bolt_models_a,
        240,
        |c, seed, rng| {
            rider(c, seed);
            c.g[A1][0] = wide(PROFILE_OBJ, seed);
            c.g[A2][0] = [
                0,
                (PROFILE_OBJ + 0x290) as u64,
                (PROFILE_OBJ + 0x294) as u64,
            ][digit(seed, 92, 3)];
            c.g[A3][0] = [0, 0, 1, 5, 0x1_0000_0000][digit(seed, 93, 5)];
            c.g[T0][0] = (rng.next_u32() as u64) << 32 | rng.next_u32() as u64;
        }
    );
    /// The file name strings the bolt entries and bolt records point at (`TEXT + 0x20 * k`): no
    /// placeholder, one and two groups of `$`, a name that is all placeholders, a `$` before the
    /// extension, and a name that matches the archive's first model (case-insensitively).
    const NAME_STRINGS: [&[u8]; 6] = [
        b"plain.bin\0",
        b"a$$b.bin\0",
        b"x$y$z.bin\0",
        b"$$\0",
        b"k.$$.bin\0",
        b"abcdef.rgb\0",
    ];

    fn text(k: usize) -> u32 {
        TEXT + 0x20 * k as u32
    }

    fn write_strings(c: &mut Cpu) {
        for (k, string) in NAME_STRINGS.iter().enumerate() {
            for (i, &byte) in string.iter().enumerate() {
                c.bus.write8(text(k) + i as u32, byte);
            }
        }
    }

    /// The bolt entries of `BoltsDB_GetCharBolts` (`PARTS_OBJ`, 0x38 bytes each): the group byte
    /// (type 6 for the extra textures; -1 is the entry without a group) and the name pointer
    /// (none, or one of the strings).
    fn bolt_names(c: &mut Cpu, seed: u32) {
        write_strings(c);
        for index in 0..6u32 {
            let part = PARTS_OBJ + 0x38 * index;
            c.bus
                .write8(part + 3, [6, 6, 6, 0xff, 1, 6][digit(seed, index + 100, 6)]);
            let name = [0, text(0), text(1), text(2), text(3), text(4), text(1)]
                [digit(seed, index + 110, 7)];
            c.bus.write32(part + 0x2c, name);
        }
    }

    boundary_test!(
        request_extra_textures_boundary,
        0x0019_e7f0,
        ssx3_game_base::difftest::fakes::deleted_body,
        rider_preview_request_extra_textures_a,
        240,
        |c, seed, _rng| {
            rider(c, seed);
            bolt_names(c, seed);
        }
    );
    // Branches the fixtures reach: no bolts (count 0), a part of another type, a mapped texture
    // slot, an entry with no name or no group (the name builder answers 0), a name without `$`
    // (taken as it is), and `$` names filled from the other owned bolts of the group (the
    // fixture's owned flag, group and key words vary per seed). Which of the substitution
    // endings (the extension, the end, a second `$`) each seed reaches is not controlled.
    boundary_test!(
        request_bolt_textures_boundary,
        0x0019_fbe0,
        ssx3_game_base::difftest::fakes::deleted_body,
        rider_preview_request_bolt_textures_a,
        240,
        |c, seed, _rng| {
            rider(c, seed);
            bolt_names(c, seed);
            c.g[A1][0] = wide(PROFILE_OBJ, seed);
            c.g[A3][0] = [0, 1, 5, 0x1_0000_0001][digit(seed, 94, 4)];
            adopt_bolts_map_on_half(c, seed);
        }
    );

    /// A shape package at `MDF_A`: the entry count (none, one to three, a negative count) and
    /// per entry a tag and a data offset.
    fn shape_package(c: &mut Cpu, seed: u32) {
        let count = [0u32, 1, 2, 3, 3, u32::MAX][digit(seed, 95, 6)];
        c.bus.write32(MDF_A + PKG_COUNT, count);
        for index in 0..4u32 {
            let tag = 0x6161_6100 | (digit(seed, 96 + index, 6) as u32 + 0x30);
            c.bus.write32(MDF_A + PKG_ENTRY_TAG + 8 * index, tag);
            c.bus
                .write32(MDF_A + PKG_ENTRY_OFFSET + 8 * index, 0x40 * (index + 1));
        }
        c.g[A1][0] = wide(MDF_A, seed);
        c.g[A2][0] = [0, 1, 0x1_0000_0000, 7][digit(seed, 100, 4)];
    }

    // Branches: an empty or negative-count package (the old body leaves `v0`), a name the
    // texture table does not know (copied, added through slot 0x170, the id and the count
    // stored) and a known one with and without `replace` (slot 0x180 or nothing); `FindTexture`
    // and `strcmp` answer per seed, so both outcomes occur.
    boundary_test!(
        load_shape_textures_boundary,
        0x0019_f908,
        ssx3_game_base::difftest::fakes::deleted_body,
        rider_preview_load_shape_textures_a,
        240,
        |c, seed, _rng| {
            rider(c, seed);
            shape_package(c, seed);
        }
    );

    /// The preview's table takes its last entry and no more: the speech words follow it.
    #[test]
    fn a_full_preview_table_takes_no_more_textures() {
        let mut filled = 0;
        for (seed, start) in (0..120).map(|k| (k / 2, TEX_ENTRIES - k % 2)) {
            let mut c = difftest::fresh();
            setup(&mut c, seed, 0x0019_f908);
            shape_package(&mut c, seed);
            c.bus.write32(UNWIND_AT, u32::MAX);
            put(&mut c, P_TEX_COUNT, start);
            let speech = [P_SPEECH_A, P_SPEECH_B].map(|field| c.bus.read32(THIS + field));
            rider_preview_load_shape_textures_a(&mut c);
            let used = c.bus.read32(THIS + P_TEX_COUNT);
            assert!(used <= TEX_ENTRIES);
            assert_eq!(
                [P_SPEECH_A, P_SPEECH_B].map(|field| c.bus.read32(THIS + field)),
                speech
            );
            filled += (used != start) as u32;
        }
        assert!(filled > 0);
    }

    /// The MDF archives `BoltFile_GetData` answers with (`MDF_A`, `MDF_B`: header, model records
    /// at `+0x40`, 0x60 bytes each, the name first) and the bolt records' model names.
    fn mdf_archives(c: &mut Cpu, seed: u32) {
        write_strings(c);
        for (base, salt) in [(MDF_A, 0u32), (MDF_B, 1)] {
            let models = digit(seed, 150 + salt, 3) as u16;
            c.bus.write16(base + 4, models);
            c.bus.write16(base + 6, 0x40);
            c.bus.write32(base + 8, 0x80);
            for (i, string) in [&b"ABCDEF.RGB\0"[..], &b"other.rgb\0"[..]]
                .iter()
                .enumerate()
            {
                for (k, &byte) in string.iter().enumerate() {
                    c.bus.write8(base + 0x40 + 0x60 * i as u32 + k as u32, byte);
                }
            }
        }
        for index in 0..8u32 {
            let record = DB_RECORDS + 0x38 * index;
            c.bus.write32(
                record + 0x18,
                [0, text(5), text(1), text(5)][digit(seed, index + 160, 4)],
            );
        }
    }

    // Branches: models done (returns 1), a model file not loaded (0), no parts, a part with no
    // slot, a file with no data, a file with data whose parts' bolt records name a model that
    // the archive has (added to the preview's model), has not, or that has no name, and the
    // parts that share the slot (released and unmapped).
    boundary_test!(
        poll_models_boundary,
        0x001a_0100,
        ssx3_game_base::difftest::fakes::deleted_body,
        rider_preview_poll_models_a,
        240,
        |c, seed, _rng| {
            rider(c, seed);
            put(c, P_MODELS_DONE, [0, 0, 0, 1][digit(seed, 140, 4)]);
            mdf_archives(c, seed);
        }
    );

    boundary_test!(
        play_pending_speech_boundary,
        0x001a_0358,
        ssx3_game_base::difftest::fakes::deleted_body,
        rider_preview_play_pending_speech_a,
        64,
        |c, seed, _rng| rider(c, seed)
    );
    boundary_test!(
        set_rider_preview_indices_boundary,
        0x001a_0498,
        ssx3_game_base::difftest::fakes::deleted_body,
        set_rider_preview_indices_a,
        16,
        |c, seed, _rng| rider(c, seed)
    );
    boundary_test!(
        render_rider_previews_boundary,
        0x001a_0598,
        ssx3_game_base::difftest::fakes::deleted_body,
        render_rider_previews_a,
        48,
        |c, seed, _rng| {
            rider(c, seed);
            put(c, P_READY, [0, 1, 4][digit(seed, 94, 3)]);
            put(c, P_STRIDE + P_READY, [1, 0, 2][digit(seed, 95, 3)]);
        }
    );
    boundary_test!(
        get_rider_preview_2_thunk_boundary,
        0x001d_cb70,
        ssx3_game_base::difftest::fakes::deleted_body,
        get_rider_preview_2_thunk_a,
        16
    );
    boundary_test!(
        get_rider_preview_thunk_boundary,
        0x001d_cb90,
        ssx3_game_base::difftest::fakes::deleted_body,
        get_rider_preview_thunk_a,
        16
    );
    boundary_test!(
        update_boundary,
        0x0019_f138,
        ssx3_game_base::difftest::fakes::deleted_body,
        rider_preview_update_a,
        400,
        |c, seed, _rng| rider(c, seed)
    );
    boundary_test!(
        load_char_boundary,
        0x0019_e960,
        ssx3_game_base::difftest::fakes::deleted_body,
        rider_preview_load_char_a,
        240,
        |c, seed, _rng| {
            rider(c, seed);
            // Already loaded (same character and slot), same character in another slot, a fresh
            // load with a negative or a valid current character; characters 0..=9 and beyond.
            let character =
                [0u32, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 12, u32::MAX][digit(seed, 96, 13)];
            put(c, P_CHAR, character);
            c.g[A2][0] = match digit(seed, 97, 4) {
                0 | 1 => sx(character),
                2 => wide(character & 0xf, seed),
                _ => sx(character.wrapping_add(1)),
            };
            let slot = [0u32, 1, 2][digit(seed, 98, 3)];
            put(
                c,
                P_SLOT,
                if digit(seed, 99, 3) == 0 {
                    slot
                } else {
                    slot + 1
                },
            );
            c.g[A3][0] = sx(slot);
            c.g[A1][0] = wide(digit(seed, 100, 4) as u32, seed);
        }
    );

    // -----------------------------------------------------------------------------------------
    // FEModule, cFEStateRewardsRoom and the other states. `module` and `state` draw the fields
    // the bodies branch on; the `gp` globals are written where a body reads them.

    fn module(c: &mut Cpu, seed: u32, rng: &mut difftest::Rng) {
        fill_words(c, rng, MODULE, 0x2000);
        fill_words(c, rng, MODULE + 0xb_5a00, 0x200);
        c.bus.write32(MODULE, GVT);
        c.bus.write32(MODULE + M_MANAGER, ENGINE_OBJ);
        c.bus.write32(
            MODULE + 0xb_5ad4,
            [0, pool(2), 0, pool(6)][digit(seed, 40, 4)],
        );
        c.g[A0][0] = wide(MODULE, seed);
    }

    fn gp_word(c: &mut Cpu, offset: i32, value: u32) {
        c.bus.write32(GAME_GP.wrapping_add(offset as u32), value);
    }

    /// A state object: its vtable, engine (whose first word is a pool object), screen, player,
    /// rewards (a pool object with a picture pointer) and mission words.
    fn state(c: &mut Cpu, seed: u32) {
        c.bus.write32(THIS + VTABLE, GVT);
        c.bus.write32(THIS + STATE_ENGINE, ENGINE_OBJ);
        c.bus.write32(ENGINE_OBJ, pool(2));
        c.bus.write32(
            THIS + STATE_SCREEN,
            [0, SCREEN_OBJ, SCREEN_OBJ][digit(seed, 41, 3)],
        );
        c.bus.write8(
            THIS + STATE_PLAYER,
            [0u8, 1, 0xff, 0x82, 3][digit(seed, 42, 5)],
        );
        c.bus.write32(
            THIS + STATE_REWARDS,
            [0, pool(3), pool(3), 5][digit(seed, 43, 4)],
        );
        c.bus
            .write32(pool(3) + 0x10, [0, pool(5), pool(5)][digit(seed, 44, 3)]);
        c.bus.write32(THIS + 0x9c, [0, 1, 7][digit(seed, 45, 3)]);
        c.g[A0][0] = wide(THIS, seed);
    }

    boundary_test!(
        fe_module_dtor_boundary,
        0x001a_1d50,
        ssx3_game_base::difftest::fakes::deleted_body,
        fe_module_dtor_a,
        24,
        |c, seed, rng| module(c, seed, rng)
    );
    boundary_test!(
        fe_module_enter_boundary,
        0x001a_1dc0,
        ssx3_game_base::difftest::fakes::deleted_body,
        fe_module_enter_a,
        120,
        |c, seed, rng| {
            module(c, seed, rng);
            gp_word(c, -0x1738, [0, 1, 5][digit(seed, 46, 3)]);
        }
    );
    boundary_test!(
        fe_module_try_exit_boundary,
        0x001a_2128,
        ssx3_game_base::difftest::fakes::deleted_body,
        fe_module_try_exit_a,
        120,
        |c, seed, rng| module(c, seed, rng)
    );
    boundary_test!(
        fe_module_unload_boundary,
        0x001a_2190,
        ssx3_game_base::difftest::fakes::deleted_body,
        fe_module_unload_a,
        64,
        |c, seed, rng| module(c, seed, rng)
    );
    boundary_test!(
        fe_module_unload_anim_data_boundary,
        0x001a_2bc0,
        ssx3_game_base::difftest::fakes::deleted_body,
        fe_module_unload_anim_data_a,
        96,
        |c, seed, rng| {
            module(c, seed, rng);
            gp_word(c, 0xd08, pool(11));
            c.bus
                .write32(pool(11), [0, pool(4), 0, pool(9)][digit(seed, 47, 4)]);
            gp_word(c, 0xd8c, pool(7));
        }
    );
    boundary_test!(
        fe_module_load_start_state_boundary,
        0x001a_2c40,
        ssx3_game_base::difftest::fakes::deleted_body,
        fe_module_load_start_state_a,
        200,
        |c, seed, rng| {
            module(c, seed, rng);
            // The static vtable the base state gets: slot 0x20 is a fake method.
            c.bus.write16(0x0046_bc58 + 0x20, 8);
            c.bus.write32(0x0046_bc58 + 0x24, fakes::FAKE + 0x10 * 5);
            gp_word(
                c,
                -0x172c,
                [0, 0x27, 0x34, 0x35, 7, 100, u32::MAX, 0x34, 0, 0x27][digit(seed, 48, 10)],
            );
        }
    );

    boundary_test!(
        rewards_room_ctor_boundary,
        0x001d_4bc8,
        ssx3_game_base::difftest::fakes::deleted_body,
        rewards_room_ctor_a,
        120,
        |c, seed, _rng| {
            state(c, seed);
            c.g[A2][0] =
                [0u64, 1, 0x7f, 0x80, 0xff, 0x1_0000_0002, 3, 0xffff_ff01][digit(seed, 49, 8)];
        }
    );
    boundary_test!(
        rewards_room_init_boundary,
        0x001d_4c60,
        ssx3_game_base::difftest::fakes::deleted_body,
        rewards_room_init_a,
        96,
        |c, seed, _rng| state(c, seed)
    );
    boundary_test!(
        rewards_room_on_widget_action_boundary,
        0x001d_4ea8,
        ssx3_game_base::difftest::fakes::deleted_body,
        rewards_room_on_widget_action_a,
        200,
        |c, seed, _rng| {
            state(c, seed);
            c.g[A1][0] = if digit(seed, 50, 6) == 0 {
                0
            } else {
                wide(widget(seed), seed)
            };
            c.g[A2][0] = [0u64, 1, 4, 5, 6, 6, 7, 5, 0x1_0000_0005, u64::MAX][digit(seed, 51, 10)];
        }
    );
    boundary_test!(
        rewards_room_on_widget_created_boundary,
        0x001d_4cd8,
        ssx3_game_base::difftest::fakes::deleted_body,
        rewards_room_on_widget_created_a,
        260,
        |c, seed, _rng| {
            state(c, seed);
            let w = widget(seed);
            c.g[A1][0] = wide(w, seed);
            // The widget's name hash: each of the twelve names' hashes, or a random word.
            let names = [
                0x004a_2000u32,
                0x004a_2008,
                0x004a_2010,
                0x004a_2018,
                0x0046_7748,
                0x0046_7758,
                0x0046_74a8,
                0x0046_74b8,
                0x0046_74c8,
                0x0046_74d8,
                0x0046_74e8,
                0x0046_7768,
            ];
            let hash = match digit(seed, 52, 14) {
                k @ 0..=11 => crate::ui_boundaries::str_hash_bytes(&string_at(c, names[k])),
                _ => word_of(seed),
            };
            c.bus.write32(w + 0x38, hash);
            // The fake `StrHash` answers the real hash of the string it is asked for.
        }
    );
    boundary_test!(
        rewards_room_set_count_text_boundary,
        0x001d_4f90,
        ssx3_game_base::difftest::fakes::deleted_body,
        rewards_room_set_count_text_a,
        160,
        |c, seed, _rng| {
            state(c, seed);
            // The count format the old body hands `sprintf` (the typed side formats it natively).
            difftest::put_c_str(c, 0x004a_2020, "%d / %d");
            c.g[A1][0] = [0u64, 3, 5, 8, u64::MAX, 0x1_0000_0004][digit(seed, 53, 6)];
            c.g[A2][0] = wide(widget(seed), seed);
        }
    );

    /// The bytes of the guest string at `address` (without the NUL).
    fn string_at(c: &mut Cpu, address: u32) -> Vec<u8> {
        let mut bytes = Vec::new();
        loop {
            let byte = c.lbu(address + bytes.len() as u32) as u8;
            if byte == 0 {
                return bytes;
            }
            bytes.push(byte);
        }
    }

    /// An arbitrary 32-bit word for choice `seed`.
    fn word_of(seed: u32) -> u32 {
        fakes::mix(seed as u64 ^ 0x5eed) as u32
    }

    boundary_test!(
        lodge_init_boundary,
        0x001f_3790,
        ssx3_game_base::difftest::fakes::deleted_body,
        lodge_init_a,
        120,
        |c, seed, _rng| state(c, seed)
    );
    boundary_test!(
        bcstart_transition_in_boundary,
        0x001f_7418,
        ssx3_game_base::difftest::fakes::deleted_body,
        bcstart_transition_in_a,
        160,
        |c, seed, _rng| {
            state(c, seed);
            c.g[A1][0] = [0u64, 1, 5, 0x1_0000_0000, 0][digit(seed, 54, 5)];
        }
    );
    boundary_test!(
        bcstart_on_widget_action_boundary,
        0x001f_75a0,
        ssx3_game_base::difftest::fakes::deleted_body,
        bcstart_on_widget_action_a,
        300,
        |c, seed, _rng| {
            state(c, seed);
            c.g[A1][0] = if digit(seed, 55, 6) == 0 {
                0
            } else {
                wide(widget(seed), seed)
            };
            c.bus
                .write32(widget(seed) + 0x18, [0, 0, 1, 7][digit(seed, 56, 4)]);
            c.g[A2][0] = [0u64, 5, 5, 5, 6, 6, 7, 0x1_0000_0005, u64::MAX][digit(seed, 57, 9)];
            gp_word(c, 0xce8, pool(4));
            gp_word(c, -0x69c, [0, 1, 2, 5, 40, u32::MAX][digit(seed, 58, 6)]);
            // Half of the seeds write `LocalMissionId` into a live typed manager. It is adopted
            // as it is (not stale): its extent reaches into the next pool object, whose method
            // table words the type-2 walk may still read raw.
            if digit(seed, 72, 2) == 1 {
                adopt_wscript_man(c, pool(4));
            }
        }
    );
    boundary_test!(
        top_times_on_widget_action_boundary,
        0x001f_80d8,
        ssx3_game_base::difftest::fakes::deleted_body,
        top_times_on_widget_action_a,
        120,
        |c, seed, _rng| {
            state(c, seed);
            c.g[A1][0] = if digit(seed, 59, 5) == 0 {
                0
            } else {
                wide(widget(seed), seed)
            };
            c.g[A2][0] = [5u64, 5, 6, 0, 0x1_0000_0005, u64::MAX][digit(seed, 60, 6)];
        }
    );
    boundary_test!(
        top_times_on_activate_boundary,
        0x001f_7f08,
        ssx3_game_base::difftest::fakes::deleted_body,
        top_times_on_activate_a,
        200,
        |c, seed, _rng| {
            state(c, seed);
            // The four animation name formats the old body hands `sprintf` (into a 0x20-byte
            // stack buffer, below its saved `ra`): on hash words the text runs over it.
            for (at, format) in [
                (0x004a_2440, "0%d"),
                (0x004a_2428, "name0%d"),
                (0x004a_2430, "with0%d"),
                (0x004a_2438, "time0%d"),
            ] {
                difftest::put_c_str(c, at, format);
            }
            difftest::put_c_str(c, 0x0046_e4e8, "@TextPulseWhiteOrange");
            c.bus.write32(
                IFACE_OBJ + 0x18,
                [u32::MAX, 0, 3, 11, 0, 99][digit(seed, 61, 6)],
            );
            c.bus.write32(
                IFACE_OBJ + 0x1c,
                [u32::MAX, 1, 0, 7, 5, 2][digit(seed, 62, 6)],
            );
            c.bus
                .write8(0x0053_5c11, [2u8, 0, 2, 1, 2][digit(seed, 63, 5)]);
        }
    );
    boundary_test!(
        load_hint_init_boundary,
        0x0024_5950,
        ssx3_game_base::difftest::fakes::deleted_body,
        load_hint_init_a,
        200,
        |c, seed, _rng| {
            state(c, seed);
            // The two text id formats the old body hands `sprintf` (stack buffers at `sp` and
            // `sp + 0x40`, below its saved `ra`): on hash words the text runs over them.
            difftest::put_c_str(c, 0x0047_bde8, "kT_FEHINTTitle%d");
            difftest::put_c_str(c, 0x0047_be00, "kT_FEHINTDES%d");
            c.bus.write8(
                GAME_GP.wrapping_sub(0x4b8),
                [0u8, 10, 11, 11, 14, 0xff, 5, 0x7f, 0x80][digit(seed, 64, 9)],
            );
        }
    );
    boundary_test!(
        load_hint_transition_in_boundary,
        0x0024_5ae0,
        ssx3_game_base::difftest::fakes::deleted_body,
        load_hint_transition_in_a,
        200,
        |c, seed, rng| {
            state(c, seed);
            // The widget name and the percentage format the old body hands
            // `UStr_SprintfAscii` (a stack buffer below its saved `ra`).
            difftest::put_c_str(c, 0x004a_2bc8, "%");
            difftest::put_c_str(c, 0x004a_2bd0, "%3d%%");
            gp_word(c, 0x2a74, pool(7));
            let percent =
                [0.0f32, 1.0, 50.5, 99.9, 100.0, -3.7, 1e20, 12345.0, 7.0][digit(seed, 65, 9)];
            c.bus.write32(pool(7) + 0x38, percent.to_bits());
            let _ = rng;
        }
    );
    boundary_test!(
        wscript_is_mission_type2_active_boundary,
        0x0030_b8c0,
        ssx3_game_base::difftest::fakes::deleted_body,
        wscript_is_mission_type2_active_a,
        200,
        |c, seed, _rng| {
            // A finite chain of up to four nodes (pool objects: vtable at +0x5c), the kind words
            // 2 or not.
            let nodes = [pool(1), pool(2), pool(3), pool(4)];
            let length = digit(seed, 66, 5);
            c.bus
                .write32(THIS + 0x2b8, if length == 0 { 0 } else { nodes[0] });
            for (k, &node) in nodes.iter().enumerate() {
                c.bus
                    .write32(node + 0x18, if k + 1 < length { nodes[k + 1] } else { 0 });
                c.bus.write32(
                    node + 0x60,
                    [2u32, 0, 2, 3, 2][digit(seed, 67 + k as u32, 5)],
                );
            }
            c.g[A0][0] = wide(THIS, seed);
            // Half of the seeds walk a live typed list, processes and mission parts (stale
            // guest bytes; the method table word at `+0x5c` stays raw).
            if digit(seed, 71, 2) == 1 {
                difftest::adopt_stale::<ProcessList>(c, THIS + WScriptMan::ACTIVE_LIST);
                for node in nodes {
                    difftest::adopt_stale::<WScriptProcess>(c, node);
                    difftest::adopt_stale::<WScriptMissionPart>(c, node);
                }
            }
        }
    );

    // -----------------------------------------------------------------------------------------
    // The LobbyMenu pages: the page object is `THIS` (0x2000 bytes of biased random words); the
    // data objects the pages copy a word from are pool objects. The page constructors have no
    // branches: the callee answers, the unwinds from seed 12 on and the lanes vary, and each data
    // object is null in a quarter of the seeds.

    fn page(c: &mut Cpu, seed: u32) {
        c.g[A0][0] = wide(THIS, seed);
        for (i, lane) in [3, 5, 7].into_iter().enumerate() {
            c.g[A1 + i][0] = if seed / 2 % 4 == i as u32 {
                0
            } else {
                wide(pool(seed + i as u32), seed / lane)
            };
        }
    }

    boundary_test!(
        create_account_page_boundary,
        0x001d_a648,
        ssx3_game_base::difftest::fakes::deleted_body,
        lobby_init_create_account_page_a,
        60,
        |c, seed, _rng| page(c, seed)
    );
    boundary_test!(
        login_page_boundary,
        0x001d_a7e8,
        ssx3_game_base::difftest::fakes::deleted_body,
        lobby_init_login_page_a,
        60,
        |c, seed, _rng| page(c, seed)
    );
    boundary_test!(
        login_method_page_boundary,
        0x001d_a988,
        ssx3_game_base::difftest::fakes::deleted_body,
        lobby_init_login_method_page_a,
        60,
        |c, seed, _rng| page(c, seed)
    );
    boundary_test!(
        create_persona_page_boundary,
        0x001d_aac8,
        ssx3_game_base::difftest::fakes::deleted_body,
        lobby_init_create_persona_page_a,
        60,
        |c, seed, _rng| page(c, seed)
    );
    boundary_test!(
        delete_persona_page_boundary,
        0x001d_abd0,
        ssx3_game_base::difftest::fakes::deleted_body,
        lobby_init_delete_persona_page_a,
        60,
        |c, seed, _rng| page(c, seed)
    );
    boundary_test!(
        select_persona_page_boundary,
        0x001d_acb8,
        ssx3_game_base::difftest::fakes::deleted_body,
        lobby_init_select_persona_page_a,
        60,
        |c, seed, _rng| page(c, seed)
    );
    boundary_test!(
        select_room_page_boundary,
        0x001d_ae20,
        ssx3_game_base::difftest::fakes::deleted_body,
        lobby_init_select_room_page_a,
        60,
        |c, seed, _rng| page(c, seed)
    );
    boundary_test!(
        room_occupants_page_boundary,
        0x001d_af08,
        ssx3_game_base::difftest::fakes::deleted_body,
        lobby_init_room_occupants_page_a,
        60,
        |c, seed, _rng| page(c, seed)
    );
    boundary_test!(
        chat_page_boundary,
        0x001d_b028,
        ssx3_game_base::difftest::fakes::deleted_body,
        lobby_init_chat_page_a,
        60,
        |c, seed, _rng| page(c, seed)
    );
}
