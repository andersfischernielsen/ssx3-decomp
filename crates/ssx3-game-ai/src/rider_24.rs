//! `src/ai/rider.cpp`, native (cluster n7, list `list-n7-ai-rider-24`): `Rider_AttachToScript`
//! (`cRider::OnStartObjectUse`), `Rider_GetStartPoseAngle`, `Rider_ctor`,
//! `Rider_AddBoltNamesToLoadList` and `Rider_AddBoltFilesToLoadList`.
//!
//! The rider's named fields go through the typed `Rider` (`read_rider`/`with_rider`); its
//! animation-name table, the bolt records and the script objects (`+0x6c0..+0x750`) stay in guest
//! RAM at their layout, through the named offsets below. Every temporary the old bodies parked
//! on their stacks (the pose vector, the quaternions, the loop counters, the iterator and answers
//! of the bolt interface) is a Rust value; only what a register-level callee fills through a
//! pointer is lent guest memory ([`ssx3_game_base::scratch::lend`]) for that call and read back
//! right after (`Rider_AttachToScript`: the 0x30-byte script frame, the Euler quaternion, the
//! sine/cosine pair; `Rider_AddBoltFilesToLoadList`: the 0x100-byte name buffer).
//!
//! Floats: the FPU code (the degree conversion, the angle sums, the axis scaling, the scale
//! angle) goes through [`FpuF32`] in the old operation order; the VU0 macro code (the base matrix
//! times the pose vector, the quaternion product) through [`VuF32`] lane by lane.
//!
//! `f12`/`f13` at the calls: the oracle compares them at every call, so `Rider_AttachToScript`
//! leaves in them what the old body does (`-1.0` for the animation play, `0.0` and the base-
//! rotated Y angle for `Quat_FromEuler`, the half scale angle for `Math_SinCos` and every call
//! after it).
//!
//! Not reproduced on purpose: cycle charges, the old frames' register and FPR saves, VU0
//! register/accumulator/Q leftovers, FCC and FPR leftovers, and the argument registers the old
//! bodies left stale for callees that do not read them (`a1`..`a3` of `BELibrary_GetInstance`,
//! of the matrix and FX calls, of the part show/hide calls past `a2`, of the `Rider_ctor`
//! sub-constructors, ...). Kernel services: none.

use crate::abi::{arg, set_ret};
use crate::call::{JOB_RA, Unwound, call_ptr, gcall};
use crate::ps2f::{FpuF32, VuF32, floats};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::profile_bolts::bolt_slot;
use ssx3_game_base::race::{
    GameModule, IntHint, OverlapList, PathIntersectInfo, read_rider, with_rider,
};
use ssx3_game_base::scratch::lend;

type R<T> = Result<T, Unwound>;

/// Four VU lanes (x, y, z, w), as stored in a quadword.
type V4 = [VuF32; 4];

const NO_ARGS: [u32; 0] = [];

// --- Guest functions still called by address. ------------------------------------------------

/// `BELibrary_GetInstance()` and `BELibrary_GetInterface(be, kind)`.
const BE_GET_INSTANCE: u32 = 0x0014_dc80;
const BE_GET_INTERFACE: u32 = 0x0014_dd58;
/// `float BE_GetRiderSizeScale(iface, character)` (`f0`).
const BE_GET_SCALE: u32 = 0x0014_efa8;
/// `Bolts_GetDB()`, `BEBoltInt_GetRiderProfileData(iface, ai_index)`,
/// `Bolts_GetCharBoltCount(db, identity)`, `Bolts_GetCharBolts(db, identity)`.
const BOLTS_GET_DB: u32 = 0x0014_bdb8;
const BOLT_NAME_LOOKUP: u32 = 0x0014_b988;
const QSORT: u32 = 0x0041_8ef8;
const LOAD_LIST_COMPARE: u32 = 0x0011_b678;
/// `Quat_FromEuler(_, out, x /*f12*/, y /*f13*/, z /*f14*/)` and
/// `Math_SinCos(float* sin, float* cos)` (angle in `f12`).
const QUAT_FROM_EULER: u32 = 0x0012_41c0;
const MATH_SIN_COS: u32 = 0x0031_be50;
/// The script object: `RiderScriptObj_Activate(obj, player)` (`OnStartObjectUse`),
/// `ScriptRider_GetParams(obj)`, `ScriptRider_ReadFields(obj, frame)`.
const SCRIPT_START: u32 = 0x0027_f9f8;
const SCRIPT_GET_PARAMS: u32 = 0x0027_c958;
const SCRIPT_READ_FIELDS: u32 = 0x0027_c9b0;
const SCRIPT_OBJ_RIDER_CTOR: u32 = 0x0027_f968;
const SCRIPT_OBJ_REGISTER: u32 = 0x0028_3298;
const AUDIO_GET_INSTANCE: u32 = 0x0028_b180;
const AUDIO_RIDER_INIT: u32 = 0x0028_9af0;

// --- Rider fields. ---------------------------------------------------------------------------

/// The script object part (`+0x6d0`) and the script player behind it (`+0x6d8`), and the base
/// transform (the 4x4 base matrix) and rotation angles added to the script's: the `cBeing` /
/// `cScriptObjRider` region the typed rider leaves in guest RAM.
const R_SCRIPT_OBJ: u32 = 0x6d0;
const R_SCRIPT_PLAYER: u32 = 0x6d8;
const R_BASE_TRANSFORM: u32 = 0x700;
const R_BASE_ROT_X: u32 = 0x740;
const R_BASE_ROT_Y: u32 = 0x744;
const R_BASE_ROT_Z: u32 = 0x748;
/// The slewed channel that starts at 1.0 (the others at 0).
const SLEW_ONE: usize = 9;

/// The anim-name table: 40 entries of 0x108 bytes (the name, then `-1` at `+0x100` and 0 at
/// `+0x104`), the count of the model names and the count of the texture names after them.
const ENTRY_SIZE: u32 = 0x108;
const ENTRY_LOAD_FLAG: u32 = 0x100;
const ENTRY_LOAD_STATE: u32 = 0x104;
const TABLE_COUNT: u32 = 0x2940;
const TABLE_EXTRA: u32 = 0x2944;
/// The bolt list entry's model-name and texture-name pointers.
const BOLT_MODEL_NAME: u32 = 0x28;
const BOLT_TEXTURE_NAME: u32 = 0x2c;

/// The script actor header (`ScriptRider_GetParams`): the NIS board-FX flag, the "hide bolt-ons"
/// flag, and the "hidden" flag.
const H_BOARD_FX: u32 = 4;
const H_HIDE_BOLTS: u32 = 6;
const H_HIDDEN: u32 = 7;

/// The script frame (`ScriptRider_ReadFields` fills 0x30 bytes): position (`+0x18`), angles in
/// degrees (`+0x24`).
const FRAME_POS: u32 = 0x18;
const FRAME_ROT_X: u32 = 0x24;
const FRAME_ROT_Y: u32 = 0x28;
const FRAME_ROT_Z: u32 = 0x2c;
/// The script frame's size.
const SCRIPT_FRAME: u32 = 0x30;

/// Bolt definition records (0x38 bytes): the model-part id (a signed byte at `+0x10`), the
/// item index (`short` at `+4`) and the flags (`+0x34`, bit 0x40: hides the part while in an
/// NIS). The rider's profile (`db`) maps the item through its "Profile Bolts Map" (`+0x288`,
/// typed state read through `ssx3_game_base::profile_bolts`) onto 4-byte item records (`+0x290`;
/// flags at `+2`, bit 0x10: owned).
const BOLT_DEF_SIZE: u32 = 0x38;
const BD_ITEM: u32 = 4;
const BD_PART: u32 = 0x10;
const BD_FLAGS: u32 = 0x34;
const BD_FLAG_HIDE: u32 = 0x40;
const DB_MAP: u32 = 0x288;
const DB_ITEMS: u32 = 0x290;
const ITEM_FLAGS: u32 = 2;
const ITEM_FLAG_OWNED: u32 = 0x10;

/// `.lit4` words (`gp`-relative): degrees to radians (`pi / 180`), and `pi / 2`; the boost
/// defaults `Rider_ctor` copies (cheat steer alignment, cheat speed lerp).
const LIT_DEG_TO_RAD: u32 = 0x78b0;
const LIT_HALF_PI: u32 = 0x78ac;
const LIT_CHEAT_STEER: u32 = 0x79bc;
const LIT_CHEAT_LERP: u32 = 0x79b8;
/// The game object (`gp - 0x848`): `+0x84` a record whose `+0x20` the list head copies.
const GP_GAME: u32 = 0x848;

/// The world axis the script angle is turned about (`t4vect_ZAxis`), the zero vector
/// (`t4vect_Zero`), and the 8-byte key `Rider_ctor` copies.
const ZAXIS: u32 = 0x004f_f160;
const ZERO_VEC: u32 = 0x004f_f120;
const RIDER_KEY: u32 = 0x004a_5960;

const HALF: FpuF32 = FpuF32(0x3f00_0000);
const NINETY: FpuF32 = FpuF32(0x42b4_0000);
const MINUS_ONE: u32 = 0xbf80_0000;

// --- Helpers. --------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

fn rdf(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(rd32(c, a))
}

fn lit(c: &mut Cpu, off: u32) -> FpuF32 {
    let gp = c.g[GP][0] as u32;
    rdf(c, gp.wrapping_sub(off))
}

/// A quadword (`lq`/`lqc2`: the low four address bits are ignored).
fn rdq(c: &mut Cpu, a: u32) -> V4 {
    let q = c.bus.read128(a);
    [
        VuF32(q as u32),
        VuF32((q >> 32) as u32),
        VuF32((q >> 64) as u32),
        VuF32((q >> 96) as u32),
    ]
}

/// `opmula` then `opmsub` (`vf4 = a`, `vf5 = b`): the cross product `a x b` (`w = 0`).
fn vcross(a: V4, b: V4) -> V4 {
    let acc = [a[1] * b[2], a[2] * b[0], a[0] * b[1]];
    [
        VuF32::msub(acc[0], b[1], a[2]),
        VuF32::msub(acc[1], b[2], a[0]),
        VuF32::msub(acc[2], b[0], a[1]),
        VuF32::ZERO,
    ]
}

/// The quaternion product `a (x) b` the old body builds in `vf8` (`vf4 = a`, `vf5 = b`): the
/// vector part is `a.xyz * b.w + b.xyz * a.w + a.xyz x b.xyz` (accumulated in that order), `w` is
/// `a.w b.w - a.x b.x - a.y b.y - a.z b.z`.
fn qmul(a: V4, b: V4) -> V4 {
    let one = VuF32::ONE;
    let prod = [a[0] * b[0], a[1] * b[1], a[2] * b[2], a[3] * b[3]];
    let cross = vcross(a, b);
    let mut out = [VuF32::ZERO; 4];
    for i in 0..3 {
        let acc = a[i] * b[3];
        let acc = VuF32::madd(acc, b[i], a[3]);
        out[i] = VuF32::madd(acc, cross[i], one);
    }
    let acc = prod[3] - prod[0];
    let acc = VuF32::msub(acc, one, prod[1]);
    out[3] = VuF32::msub(acc, one, prod[2]);
    out
}

/// `m * v` (`vmulax`, `vmadday`, `vmaddaz`, `vmaddw`): the rows of `m` scaled by the lanes of
/// `v` and summed in that order.
fn mat_mul_vec(m: [V4; 4], v: V4) -> V4 {
    let mut out = [VuF32::ZERO; 4];
    for (l, o) in out.iter_mut().enumerate() {
        let acc = m[0][l] * v[0];
        let acc = VuF32::madd(acc, m[1][l], v[1]);
        let acc = VuF32::madd(acc, m[2][l], v[2]);
        *o = VuF32::madd(acc, m[3][l], v[3]);
    }
    out
}

/// Finish a function that made calls (nothing if a callee unwound).
fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_word(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

// --- Rider_GetStartPoseAngle (0x115b08). -----------------------------------------------------

/// `float Rider_GetStartPoseAngle(Rider* r)`: the character's size scale (interface 2 of the BE
/// library, for the character at `+0x86c`) as an angle: `scale * 90 - 90` degrees.
pub fn rider_get_start_pose_angle(c: &mut Cpu, r: u32) -> R<FpuF32> {
    let be = gcall(c, BE_GET_INSTANCE, NO_ARGS)?;
    // Stays on `gcall`: a test's fake records the argument a direct call would drop.
    let iface = gcall(c, BE_GET_INTERFACE, [be, 2])?;
    let character = read_rider(c, r, |x| x.ai_index) as u32;
    // Stays on `gcall`: a test's fake records the argument a direct call would drop.
    gcall(c, BE_GET_SCALE, [iface, character])?;
    let scale = FpuF32(c.f[0]);
    Ok(scale * NINETY - NINETY)
}

fn a_rider_get_start_pose_angle(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = arg(c, 0);
    if let Ok(v) = rider_get_start_pose_angle(c, r) {
        c.f[0] = v.0;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

// --- Rider_ctor (0x11b698). ------------------------------------------------------------------

/// `Rider* Rider_ctor(Rider* self)`: constructs a rider object: the rider state base, the
/// script-object vtables, the default indices (-1) and flags, the named allocations (track and AI
/// path hints, overlap list, attached emitter FX, bolt-on FX, line/wall hints, board shadow), the
/// cleared script/boost fields and the boost defaults (mode 1, source mask 31, max speed 4000.0,
/// cheat steer and speed lerp from `.lit4`). Returns `self`.
pub fn rider_ctor(c: &mut Cpu, this: u32) -> R<u32> {
    let at = |off: u32| this.wrapping_add(off);
    crate::handplantcontrol_6::call_rider_init_data(c, this)?;
    wr32(c, at(0x6c0), 0x0046_0000 - 0x6338);
    gcall(c, SCRIPT_OBJ_RIDER_CTOR, [at(R_SCRIPT_OBJ)])?;
    wr32(c, at(0x6e8), 0x0046_0000 - 0x6430); // script object vtable
    wr32(c, at(0x6c0), 0x0046_0000 - 0x63e8); // rider vtable
    wr32(c, at(R_SCRIPT_OBJ), 0x0046_0000 - 0x6470); // script-object-rider vtable
    // The 8-byte key at 0x4a5960 -> self + 0xaac (an unaligned doubleword).
    let key = [
        f32::from_bits(rd32(c, RIDER_KEY)),
        f32::from_bits(rd32(c, RIDER_KEY + 4)),
    ];
    with_rider(c, this, |r| {
        r.safe_render_tick = -1;
        r.ai_index = -1;
        r.view_index = -1;
        r.ground_material = 0x31;
        r.load_step = 0;
        r.render_flag = 1;
        r.is_human = 0;
        r.is_actor = 0;
        r.is_local = 1;
        r.rider_anim = 0;
        r.anim_model = 0;
        r.sphere_tree = 0;
        r.in_tunnel = 0;
        r.ground_poly_id = u32::MAX;
        r.patch_uv = key;
    });
    // "Track path intersect info" and "AI path intersect info".
    let v =
        ssx3_game_mem::allocate::call_ea_mem_alloc_named_a(c, 0x20, 0x0045_0000 + 0x78a8, 0, 0)?;
    c.object::<PathIntersectInfo>(v);
    with_rider(c, this, |r| r.track_path_hint = v);
    let v =
        ssx3_game_mem::allocate::call_ea_mem_alloc_named_a(c, 0x20, 0x0045_0000 + 0x78c8, 0, 0)?;
    c.object::<PathIntersectInfo>(v);
    with_rider(c, this, |r| r.ai_path_hint = v);
    // "OverlapList", over the cell tree of the game.
    let list = ssx3_game_mem::allocate::call_ea_mem_alloc_named_a(
        c,
        OverlapList::SIZE,
        0x0045_0000 + 0x78e0,
        0,
        0,
    )?;
    let g = (c.g[GP][0] as u32).wrapping_sub(GP_GAME);
    let game = rd32(c, g);
    let world = rd32(c, game.wrapping_add(0x84));
    let grid = c.read_object::<GameModule, _>(world, |g| g.nash);
    c.object::<OverlapList>(list).init(grid);
    with_rider(c, this, |r| r.overlap_list = list);
    // "AttachedEmitterFX" (168 bytes) and its constructor.
    let fx =
        ssx3_game_mem::allocate::call_ea_mem_alloc_named_a(c, 0xa8, 0x0045_0000 + 0x78f0, 0, 0)?;
    let fx = ssx3_game_visualfx::attachedemitterfx::call_attached_emitter_fx_ctor(c, fx, this)?;
    with_rider(c, this, |r| r.attached_emitter_fx = fx);
    // "cBoltOnFXInterface" (200 bytes).
    let bolt_on =
        ssx3_game_mem::allocate::call_ea_mem_alloc_named_a(c, 0xc8, 0x0045_0000 + 0x7908, 0, 0)?;
    let handle = read_rider(c, this, |r| r.attached_emitter_fx);
    let v = ssx3_game_visualfx::lensfx::call_c_bolt_on_fx_interface_ctor(c, bolt_on, this, handle)?;
    with_rider(c, this, |r| r.bolt_on_fx = v);
    // "Line Intersect Hint" and "Wall Intersect Hint" (0x10 bytes each).
    let v =
        ssx3_game_mem::allocate::call_ea_mem_alloc_named_a(c, 0x10, 0x0045_0000 + 0x7920, 0, 0)?;
    c.object::<IntHint>(v);
    with_rider(c, this, |r| r.line_hint = v);
    let v =
        ssx3_game_mem::allocate::call_ea_mem_alloc_named_a(c, 0x10, 0x0045_0000 + 0x7938, 0, 0)?;
    c.object::<IntHint>(v);
    with_rider(c, this, |r| r.wall_hint = v);
    // MEM_fill(self + 0x794, 0, 0x20): `active_lights`, a pointer handed to the callee.
    ssx3_game_libc::mem::call_ea_mem_set(c, at(0x794), 0, 0x20)?;
    with_rider(c, this, |r| {
        r.on_ground_nis = 1;
        r.script_curr_pos_offset = [0.0; 4];
        r.focus_box = 0;
        r.danger_level = 0;
        r.is_in_nis = 0;
        r.has_triggered_speech_events = 0;
        r.hidden_nis = 0;
        r.script_curr_rot_x = 0.0;
        r.script_curr_rot_y = 0.0;
        r.script_curr_rot_z = 0.0;
        r.nis_show_board_visual_fx = 0;
        r.last_speed = 0.0;
        r.sound_handles = [-1; 4];
    });
    // "BoaderShadow" (0x1a0 bytes) and its constructor.
    let shadow =
        ssx3_game_mem::allocate::call_ea_mem_alloc_named_a(c, 0x1a0, 0x0045_0000 + 0x7950, 0, 0)?;
    let shadow = ssx3_game_render::particle_3::call_boader_shadow_ctor(c, shadow)?;
    with_rider(c, this, |r| {
        r.test_surface_type = -1;
        r.shadow_rendered = 0;
        r.is_on_screen = 0;
        r.update_min_anim_only = 0;
        r.shadow = shadow;
    });
    // ScriptObject_InitScriptObject(self + 0x6dc)
    gcall(c, SCRIPT_OBJ_REGISTER, [at(0x6dc)])?;
    with_rider(c, this, |r| {
        r.wipeout_tumble_handle = -1;
        r.wipeout_slide_handle = -1;
    });
    // cSSXAudio_RiderCreated(audio instance, self)
    let audio = gcall(c, AUDIO_GET_INSTANCE, NO_ARGS)?;
    gcall(c, AUDIO_RIDER_INIT, [audio, this])?;
    let steer = lit(c, LIT_CHEAT_STEER);
    let lerp = lit(c, LIT_CHEAT_LERP);
    with_rider(c, this, |r| {
        r.boost_source_mask = 0x1f;
        r.uber_flags = 3;
        r.allow_natural_air = 1;
        r.boost_max_speed = 4000.0;
        r.cheat_steer_align = steer.to_f32();
        r.cheat_speed_lerp = lerp.to_f32();
        r.boost_meter_start = 0.0;
        r.boost_mode = 1;
        r.wipeout_recovery_mode = 1;
        r.start_handicap = 0;
        r.stats_index = 0;
    });
    Ok(this)
}

fn a_rider_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let this = arg(c, 0);
    let v = rider_ctor(c, this);
    done_word(c, ra, v);
}

// --- The anim-name table. --------------------------------------------------------------------

/// The table entry `i` (`table + i * 0x108`).
fn entry(table: u32, i: u32) -> u32 {
    table.wrapping_add(i.wrapping_mul(ENTRY_SIZE))
}

/// Append `name` as the entry `at` of the table (`strcpy`, load state 0, load flag -1) and
/// bump the counter at `table + counter`.
fn append_name(c: &mut Cpu, table: u32, at: u32, name: u32, counter: u32) -> R<()> {
    let e = entry(table, at);
    ssx3_game_libc::mem::call_strcpy(c, e, name)?;
    wr32(c, e.wrapping_add(ENTRY_LOAD_STATE), 0);
    wr32(c, e.wrapping_add(ENTRY_LOAD_FLAG), u32::MAX);
    let n = rd32(c, table.wrapping_add(counter));
    wr32(c, table.wrapping_add(counter), n.wrapping_add(1));
    Ok(())
}

/// Sort the table the load order wants: `qsort(first, n, 0x108, Rider_LoadListCompare)`.
fn sort_table(c: &mut Cpu, first: u32, n: u32) -> R<()> {
    gcall(c, QSORT, [first, n, ENTRY_SIZE, LOAD_LIST_COMPARE])?;
    Ok(())
}

// --- Rider_AddBoltNamesToLoadList (0x11bd60). ------------------------------------------------

/// `void Rider_AddBoltNamesToLoadList(Rider* self, sBoltEntry** list, int n)`: for each of the `n`
/// list entries, take the model name at `entry+0x28`; unless it is null, empty or already among
/// the first `count` entries of `self->mLoadList` (`strcmp`), append it as a new entry
/// (`strcpy`, `+0x100 = -1`, `+0x104 = 0`, count + 1). Then sort the whole table.
pub fn rider_add_bolt_names_to_load_list(c: &mut Cpu, rider: u32, list: u32, n: i32) -> R<()> {
    for i in 0..n.max(0) as u32 {
        let item = rd32(c, list.wrapping_add(i << 2));
        let name = rd32(c, item.wrapping_add(BOLT_MODEL_NAME));
        let table = read_rider(c, rider, |r| r.load_list);
        if name == 0 || c.lb(name) == 0 {
            continue;
        }
        // Look for the name among the existing entries (the count is read again each round).
        let mut count = rd32(c, table.wrapping_add(TABLE_COUNT)) as i32;
        let mut found = false;
        if count > 0 {
            let mut j = 0i32;
            loop {
                if ssx3_game_libc::mem::call_strcmp(c, name, entry(table, j as u32))? == 0 {
                    found = true;
                    break;
                }
                count = rd32(c, table.wrapping_add(TABLE_COUNT)) as i32;
                j = j.wrapping_add(1);
                if j >= count {
                    break;
                }
            }
        }
        if !found {
            append_name(c, table, count as u32, name, TABLE_COUNT)?;
        }
    }
    let table = read_rider(c, rider, |r| r.load_list);
    let count = rd32(c, table.wrapping_add(TABLE_COUNT));
    sort_table(c, table, count)
}

fn a_rider_add_bolt_names_to_load_list(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (rider, list, n) = (arg(c, 0), arg(c, 1), arg(c, 2) as i32);
    let v = rider_add_bolt_names_to_load_list(c, rider, list, n);
    done_void(c, ra, v);
}

// --- Rider_AddBoltFilesToLoadList (0x11be88). ------------------------------------------------

/// Whether `name` is among the entries `first..end` of the table (`strcmp`).
fn texture_known(c: &mut Cpu, table: u32, name: u32, first: u32, end: i32) -> R<bool> {
    let mut j = first as i32;
    if j >= end {
        return Ok(false);
    }
    loop {
        if ssx3_game_libc::mem::call_strcmp(c, name, entry(table, j as u32))? == 0 {
            return Ok(true);
        }
        j = j.wrapping_add(1);
        if j >= end {
            return Ok(false);
        }
    }
}

/// Add `name` to the texture part of the table (`count..count+extra`) unless it is there.
fn add_texture_name(c: &mut Cpu, table: u32, name: u32) -> R<()> {
    let count = rd32(c, table.wrapping_add(TABLE_COUNT));
    let extra = rd32(c, table.wrapping_add(TABLE_EXTRA));
    let end = extra.wrapping_add(count);
    if !texture_known(c, table, name, count, end as i32)? {
        append_name(c, table, end, name, TABLE_EXTRA)?;
    }
    Ok(())
}

/// `void Rider_AddBoltFilesToLoadList(Rider* self, sBoltEntry** list, int n)`: the texture names
/// of the bolt list, appended after the `count` model names (`extra` counts them). With the AI
/// index's flat list (`0x14a0b0`) the names are the entries' `+0x2c` pointers (null and empty
/// ones skipped); otherwise `0x14b988(iface, b, a, entry, buf)` writes the name into a 0x100-byte
/// scratch buffer (and answers 0 when there is none). Then the texture part is sorted.
pub fn rider_add_bolt_files_to_load_list(c: &mut Cpu, rider: u32, list: u32, n: i32) -> R<()> {
    let be = gcall(c, BE_GET_INSTANCE, NO_ARGS)?;
    // Stays on `gcall`: a test's fake records the argument a direct call would drop.
    let iface = gcall(c, BE_GET_INTERFACE, [be, 9])?;
    let ai = read_rider(c, rider, |r| r.ai_index) as u32;
    let a = ssx3_game_be::belibrary::call_beb_bolt_int_get_rider_character(c, ai)?;
    let ai = read_rider(c, rider, |r| r.ai_index) as u32;
    if ssx3_game_be::belibrary_2::call_be_get_rider_alt_character(c, ai)? != 0 {
        for i in 0..n.max(0) as u32 {
            let item = rd32(c, list.wrapping_add(i << 2));
            let name = rd32(c, item.wrapping_add(BOLT_TEXTURE_NAME));
            let table = read_rider(c, rider, |r| r.load_list);
            if name == 0 || c.lb(name) == 0 {
                continue;
            }
            add_texture_name(c, table, name)?;
        }
    } else {
        let ai = read_rider(c, rider, |r| r.ai_index) as u32;
        let b = ssx3_game_be::belibrary::call_beb_bolt_int_get_rider_profile(c, ai)?;
        // The name buffer the lookup fills (lent).
        lend(c, 0x100, |c, buf| {
            for i in 0..n.max(0) as u32 {
                let item = rd32(c, list.wrapping_add(i << 2));
                for (k, v) in [iface, b, a, item].iter().enumerate() {
                    c.g[A0 + k][0] = sx(*v);
                }
                c.g[T0][0] = sx(buf);
                call_ptr(c, BOLT_NAME_LOOKUP, JOB_RA)?;
                if c.g[V0][0] == 0 {
                    continue;
                }
                let first = c.lb(buf);
                let table = read_rider(c, rider, |r| r.load_list);
                if first == 0 {
                    continue;
                }
                add_texture_name(c, table, buf)?;
            }
            Ok(())
        })?;
    }
    let table = read_rider(c, rider, |r| r.load_list);
    let count = rd32(c, table.wrapping_add(TABLE_COUNT));
    let extra = rd32(c, table.wrapping_add(TABLE_EXTRA));
    sort_table(c, entry(table, count), extra)
}

fn a_rider_add_bolt_files_to_load_list(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (rider, list, n) = (arg(c, 0), arg(c, 1), arg(c, 2) as i32);
    let v = rider_add_bolt_files_to_load_list(c, rider, list, n);
    done_void(c, ra, v);
}

// --- Rider_AttachToScript (0x123640). --------------------------------------------------------

/// `void Rider_AttachToScript(Rider* self, int player)` (`cRider::OnStartObjectUse`): puts the
/// rider under script control (the NIS). Starts the script object (`player` goes on), sets sub
/// state 13 and main state 3, resets the rider animation and plays animation 5, records the
/// facing, clears the sound handles, reads the script actor's header (board FX, hidden) and
/// frame (position, three angles in degrees), places the rider (the base matrix times the script
/// position; the Euler quaternion of the script and base angles times the rotation about the
/// Z axis by the script's Z angle minus a quarter turn), rebuilds the world matrix, clears the
/// velocity, the FX and the 19 slewed channels (channel 9 at 1.0), shows the layers 5, 6, 8 and
/// 9 and hides 4 and 7, hides the parts of the rider's owned items the header marks, and ends
/// with `Rider_HandleBoostInput(self, 0, 0)`.
pub fn rider_attach_to_script(c: &mut Cpu, rider: u32, player: u32) -> R<()> {
    let at = |off: u32| rider.wrapping_add(off);
    gcall(c, SCRIPT_START, [at(R_SCRIPT_OBJ), player])?;
    crate::rider_main_state::call_rider_set_sub_state(c, rider, 13)?;
    crate::rider_main_state::call_rider_set_main_state(c, rider, 3)?;
    let anim = read_rider(c, rider, |r| r.rider_anim);
    ssx3_game_animation::anim_layers::call_anim_reset(c, anim)?;
    let anim = read_rider(c, rider, |r| r.rider_anim);
    ssx3_game_animation::anim_play::call_anim_controller_play_anim(c, anim, 5, 0, MINUS_ONE)?;
    with_rider(c, rider, |r| {
        r.is_in_nis = 1;
        r.was_flipped = r.is_riding_fakie;
        r.has_triggered_speech_events = 0;
        r.sound_handles = [-1; 4];
    });

    // The script actor's header: the board-FX and hidden flags.
    let player_obj = rd32(c, at(R_SCRIPT_PLAYER));
    let header = gcall(c, SCRIPT_GET_PARAMS, [player_obj])?;
    let player_obj = rd32(c, at(R_SCRIPT_PLAYER));
    let hidden = c.lb(header.wrapping_add(H_HIDDEN)) != 0;
    let board_fx = c.lb(header.wrapping_add(H_BOARD_FX)) != 0;
    with_rider(c, rider, |r| {
        r.on_ground_nis = 1;
        r.nis_show_board_visual_fx = hidden as i32;
        r.hidden_nis = board_fx as i32;
    });
    // The frame (lent, read back at once): the position, and the three angles in degrees as
    // radians.
    let (frame_pos, frame_rot) = lend(c, SCRIPT_FRAME, |c, buf| {
        gcall(c, SCRIPT_READ_FIELDS, [player_obj, buf])?;
        let pos = [0, 4, 8].map(|k| rd32(c, buf.wrapping_add(FRAME_POS + k)));
        let rot = [FRAME_ROT_X, FRAME_ROT_Y, FRAME_ROT_Z].map(|o| rdf(c, buf.wrapping_add(o)));
        Ok((pos, rot))
    })?;
    let deg = lit(c, LIT_DEG_TO_RAD);
    let rot_z = frame_rot[2] * deg;
    let pos = [
        VuF32(frame_pos[0]),
        VuF32(frame_pos[1]),
        VuF32(frame_pos[2]),
        VuF32::ONE,
    ];
    let rot_x = frame_rot[0] * deg;
    let rot_y = frame_rot[1] * deg;
    with_rider(c, rider, |r| {
        r.script_curr_rot_z = rot_z.to_f32();
        r.script_curr_rot_x = rot_x.to_f32();
        r.script_curr_rot_y = rot_y.to_f32();
        r.script_curr_pos_offset = floats(pos);
    });
    // The position: the base matrix times the script position.
    let base = at(R_BASE_TRANSFORM);
    let m = [
        rdq(c, base),
        rdq(c, base.wrapping_add(0x10)),
        rdq(c, base.wrapping_add(0x20)),
        rdq(c, base.wrapping_add(0x30)),
    ];
    let world = mat_mul_vec(m, pos);
    with_rider(c, rider, |r| r.position = floats(world));

    // The orientation: Euler quaternion (x = 0) times the Z-axis turn of the script angle.
    let base_y = rdf(c, at(R_BASE_ROT_Y));
    let base_x = rdf(c, at(R_BASE_ROT_X));
    let euler_y = rot_y + base_y;
    let euler_x = rot_x + base_x;
    c.f[12] = 0;
    c.f[13] = euler_y.0;
    c.f[14] = euler_x.0;
    let euler = lend(c, 0x10, |c, quat_out| {
        // Stays on `gcall`: a test's fake records the argument a direct call would drop.
        gcall(c, QUAT_FROM_EULER, [rider, quat_out])?;
        Ok(rdq(c, quat_out))
    })?;
    let base_z = rdf(c, at(R_BASE_ROT_Z));
    let half_pi = lit(c, LIT_HALF_PI);
    let angle = (rot_z + base_z - half_pi) * HALF;
    c.f[12] = angle.0;
    let (sin, cos) = lend(c, 0x10, |c, sin_at| {
        gcall(c, MATH_SIN_COS, [sin_at, sin_at.wrapping_add(4)])?;
        Ok((rdf(c, sin_at), rdf(c, sin_at.wrapping_add(4))))
    })?;
    let ax = rdf(c, ZAXIS);
    let ay = rdf(c, ZAXIS + 4);
    let az = rdf(c, ZAXIS + 8);
    let turn = [
        VuF32((sin * ax).0),
        VuF32((sin * ay).0),
        VuF32((sin * az).0),
        VuF32(cos.0),
    ];
    let rotation = qmul(euler, turn);
    with_rider(c, rider, |r| r.rotation = floats(rotation));
    crate::rider_orientation::call_rider_build_world_matrix(c, rider)?;

    // The velocity and the FX.
    let zero = rdq(c, ZERO_VEC);
    let state = with_rider(c, rider, |r| {
        r.last_speed = 0.0;
        r.velocity = floats(zero);
        r.rider_handler
    });
    crate::computer_3::call_rider_base_reset_fx(c, state)?;
    with_rider(c, rider, |r| {
        for (chan, slew) in r.slewed.iter_mut().enumerate() {
            let one = if chan == SLEW_ONE { 1.0 } else { 0.0 };
            slew.cur = one;
            slew.rate = 0.0;
            slew.target = one;
        }
    });

    // The layers: 5, 6, 8, 9 shown, 4 and 7 hidden.
    for part in [5u32, 6, 8, 9] {
        let model = read_rider(c, rider, |r| r.anim_model);
        ssx3_game_animation::animmodel::call_show_part(c, model, part, 0)?;
    }
    for part in [4u32, 7] {
        let model = read_rider(c, rider, |r| r.anim_model);
        ssx3_game_animation::animmodel::call_hide_part(c, model, part, 0)?;
    }
    // The header marks the bolt-ons to hide: the parts of the rider's owned items whose
    // definition has the hide flag, in every channel.
    if c.lb(header.wrapping_add(H_HIDE_BOLTS)) != 0 {
        let be = gcall(c, BE_GET_INSTANCE, NO_ARGS)?;
        // Stays on `gcall`: a test's fake records the argument a direct call would drop.
        let iface = gcall(c, BE_GET_INTERFACE, [be, 9])?;
        let db_table = gcall(c, BOLTS_GET_DB, NO_ARGS)?;
        let ai = read_rider(c, rider, |r| r.ai_index) as u32;
        let db = ssx3_game_be::belibrary::call_beb_bolt_int_get_rider_profile_data(c, iface, ai)?;
        let identity = crate::rider_16::call_rider_get_character(c, rider)?;
        let count =
            ssx3_game_be::belibrary_2::call_bolts_get_char_bolt_count(c, db_table, identity)?
                as i32;
        let mut def = ssx3_game_visualfx::lensfx::call_bolts_get_char_bolts(c, db_table, identity)?;
        for _ in 0..count.max(0) {
            let part = c.lb(def.wrapping_add(BD_PART));
            if (part as i64) >= 0 && rd32(c, def.wrapping_add(BD_FLAGS)) & BD_FLAG_HIDE != 0 {
                let item = c.lh(def.wrapping_add(BD_ITEM)) as u32;
                let map = rd32(c, db.wrapping_add(DB_MAP));
                let slot = bolt_slot(c, map, item);
                let rec = if slot < 0 {
                    0
                } else {
                    db.wrapping_add((slot as i32 as u32) << 2)
                        .wrapping_add(DB_ITEMS)
                };
                if c.lhu(rec.wrapping_add(ITEM_FLAGS)) as u32 & ITEM_FLAG_OWNED != 0 {
                    for channel in 0..4u32 {
                        let model = read_rider(c, rider, |r| r.anim_model);
                        ssx3_game_animation::animmodel::call_hide_part(
                            c,
                            model,
                            part as u32,
                            channel,
                        )?;
                    }
                }
            }
            def = def.wrapping_add(BOLT_DEF_SIZE);
        }
    }
    crate::rider_13::call_rider_handle_boost_input(c, rider, 0, 0)?;
    Ok(())
}

fn a_rider_attach_to_script(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (rider, player) = (arg(c, 0), arg(c, 1));
    let v = rider_attach_to_script(c, rider, player);
    done_void(c, ra, v);
}

/// The replacements of this unit: (address, adapter, name).
/// Rider_GetStartPoseAngle called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_get_start_pose_angle(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00115b08;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_get_start_pose_angle)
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
        let r = x0;
        if let Ok(v) = rider_get_start_pose_angle(c, r) {
            c.f[0] = v.0;
            c.g[RA][0] = ra;
            c.pc = ra as u32;
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Rider_ctor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_ctor(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0011b698;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_ctor)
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
        let this = x0;
        let v = rider_ctor(c, this);
        done_word(c, ra, v);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Rider_AddBoltNamesToLoadList called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_add_bolt_names_to_load_list(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0011bd60;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_add_bolt_names_to_load_list)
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
        let (rider, list, n) = (x0, x1, x2 as i32);
        let v = rider_add_bolt_names_to_load_list(c, rider, list, n);
        done_void(c, ra, v);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Rider_AddBoltFilesToLoadList called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_add_bolt_files_to_load_list(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0011be88;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_add_bolt_files_to_load_list)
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
        let (rider, list, n) = (x0, x1, x2 as i32);
        let v = rider_add_bolt_files_to_load_list(c, rider, list, n);
        done_void(c, ra, v);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0012_3640,
        a_rider_attach_to_script,
        "Rider_AttachToScript",
    ),
    (
        0x0011_5b08,
        a_rider_get_start_pose_angle,
        "Rider_GetStartPoseAngle",
    ),
    (0x0011_b698, a_rider_ctor, "Rider_ctor"),
    (
        0x0011_bd60,
        a_rider_add_bolt_names_to_load_list,
        "Rider_AddBoltNamesToLoadList",
    ),
    (
        0x0011_be88,
        a_rider_add_bolt_files_to_load_list,
        "Rider_AddBoltFilesToLoadList",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, Rng, elf_image};

    /// The gate word of this module's fakes and its magic.
    const GATE: u32 = DATA + 0x64e0;
    const MAGIC: u32 = 0x5e07_004e;
    /// `Rider::load_list`.
    const R_LOAD_LIST: u32 = 0x894;

    // Fixture data lives in `DATA+0x10000..0x40000`.
    const RIDER: u32 = DATA + 0x20000;
    const TABLE: u32 = DATA + 0x24000;
    const LIST: u32 = DATA + 0x28000;
    const BOLT_ENTRY: u32 = DATA + 0x28100;
    const NAME_POOL: u32 = DATA + 0x29000;
    const NAME_STRIDE: u32 = 0x40;
    const POOL_SIZE: u32 = 5;
    /// Scripted fake answers: the scale, the flat-list flag, the lookup script, the frame
    /// words, the Euler quaternion, and the call counters.
    const FX: u32 = DATA + 0x2a000;
    const FX_SCALE: u32 = FX;
    const FX_FLAT: u32 = FX + 4;
    const FX_LOOKUP: u32 = FX + 0x10;
    const FX_LOOKUP_N: u32 = FX + 0x30;
    const FX_ALLOC_N: u32 = FX + 0x34;
    const FX_IDENTITY: u32 = FX + 0x38;
    const FX_COUNT: u32 = FX + 0x3c;
    const FX_FRAME: u32 = FX + 0x40;
    const FX_QUAT: u32 = FX + 0x80;
    const HDR: u32 = DATA + 0x2b000;
    const DB: u32 = DATA + 0x2c000;
    const MAP: u32 = DATA + 0x2d000;
    const DEFS: u32 = DATA + 0x2e000;
    const OUT: u32 = DATA + 0x2f000;
    const GAME: u32 = DATA + 0x2f100;
    const WORLD: u32 = DATA + 0x2f200;
    const ALLOC: u32 = DATA + 0x30000;
    const ALLOC_STRIDE: u32 = 0x1000;
    /// What the fakes write what they were handed to.
    const REC: u32 = DATA + 0x38000;
    const REC_NEXT: u32 = DATA + 0x37ff0;

    fn rec_words(c: &mut Cpu, words: &[u32]) {
        let mut p = c.bus.read32(REC_NEXT);
        if p == 0 {
            p = REC;
        }
        for w in words {
            c.bus.write32(p, *w);
            p += 4;
        }
        c.bus.write32(REC_NEXT, p);
    }

    fn reg32(c: &Cpu, r: usize) -> u32 {
        c.g[r][0] as u32
    }

    fn bump(c: &mut Cpu, at: u32) -> u32 {
        let n = c.bus.read32(at);
        c.bus.write32(at, n + 1);
        n
    }

    fn cstr(c: &mut Cpu, p: u32) -> Vec<u8> {
        let mut v = Vec::new();
        while v.len() < 0x100 {
            let b = c.bus.read8(p + v.len() as u32);
            if b == 0 {
                break;
            }
            v.push(b);
        }
        v
    }

    fn hash(s: &[u8]) -> u32 {
        s.iter().fold(0x811c_9dc5u32, |h, b| {
            (h ^ *b as u32).wrapping_mul(0x0100_0193)
        })
    }

    fn mix(x: u32) -> u32 {
        let mut x = x.wrapping_mul(0x9e37_79b1);
        x ^= x >> 15;
        x = x.wrapping_mul(0x85eb_ca6b);
        x ^ (x >> 13)
    }

    /// A float in `[-1, 1)` from a hash.
    fn unit(x: u32) -> u32 {
        (((mix(x) >> 8) as f32 / 8_388_608.0) - 1.0).to_bits()
    }

    fn pool_name(i: u32) -> u32 {
        NAME_POOL + NAME_STRIDE * i
    }

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident |$c:ident| $body:block)*) => {
            $(
                fn $name($c: &mut Cpu) {
                    if $c.bus.read32(GATE) != MAGIC {
                        return fall_back($c);
                    }
                    let v: u32 = $body;
                    $c.g[V0][0] = sx(v);
                    $c.pc = $c.g[RA][0] as u32;
                }
            )*

            fn arm(c: &mut Cpu) {
                $(hook(ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)), $name);)*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_be_instance s01 OVERRIDE_0014DC80 f_0014dc80__generated |c| {
            rec_words(c, &[1]);
            0x0090_0000
        }
        fake_be_interface s01 OVERRIDE_0014DD58 f_0014dd58__generated |c| {
            let (a0, a1) = (reg32(c, A0), reg32(c, A1));
            rec_words(c, &[2, a0, a1]);
            0x0091_0000 + 16 * a1
        }
        fake_be_scale s01 OVERRIDE_0014EFA8 f_0014efa8__generated |c| {
            let (a0, a1) = (reg32(c, A0), reg32(c, A1));
            rec_words(c, &[3, a0, a1]);
            // The scale depends on the arguments (a1 only moves the low mantissa bits).
            let scale = c.bus.read32(FX_SCALE);
            c.f[0] = scale ^ (a1 & 7);
            0
        }
        fake_query_a s01 OVERRIDE_0014AC30 f_0014ac30__generated |c| {
            let a0 = reg32(c, A0);
            rec_words(c, &[4, a0]);
            0x40 + (a0 & 0xf)
        }
        fake_query_flat s01 OVERRIDE_0014A0B0 f_0014a0b0__generated |c| {
            let a0 = reg32(c, A0);
            rec_words(c, &[5, a0]);
            c.bus.read32(FX_FLAT)
        }
        fake_query_b s01 OVERRIDE_0014AC50 f_0014ac50__generated |c| {
            let a0 = reg32(c, A0);
            rec_words(c, &[6, a0]);
            0x50 + (a0 & 0xf)
        }
        fake_lookup s01 OVERRIDE_0014B988 f_0014b988__generated |c| {
            let (a0, a1, a2, a3, t0) =
                (reg32(c, A0), reg32(c, A1), reg32(c, A2), reg32(c, A3), reg32(c, T0));
            rec_words(c, &[7, a0, a1, a2, a3]);
            // The script word: bit 0 found, bits 1..3 the pool name, bit 4 an empty name.
            let k = bump(c, FX_LOOKUP_N);
            let w = c.bus.read32(FX_LOOKUP + 4 * k.min(7));
            if w & 1 == 0 {
                0
            } else {
                let s = if w & 0x10 != 0 {
                    Vec::new()
                } else {
                    cstr(c, pool_name((w >> 1) % POOL_SIZE))
                };
                for (i, b) in s.iter().enumerate() {
                    c.bus.write8(t0 + i as u32, *b);
                }
                c.bus.write8(t0 + s.len() as u32, 0);
                1
            }
        }
        fake_strcmp s15 OVERRIDE_004165A8 f_004165a8__generated |c| {
            let (a0, a1) = (reg32(c, A0), reg32(c, A1));
            let (x, y) = (cstr(c, a0), cstr(c, a1));
            // The first argument may live on the stack of either side: record its content.
            rec_words(c, &[8, hash(&x), a1]);
            (x.cmp(&y) as i32) as u32
        }
        fake_strcpy s15 OVERRIDE_004166F4 f_004166f4__generated |c| {
            let (a0, a1) = (reg32(c, A0), reg32(c, A1));
            let s = cstr(c, a1);
            rec_words(c, &[9, a0, hash(&s)]);
            for (i, b) in s.iter().enumerate() {
                c.bus.write8(a0 + i as u32, *b);
            }
            c.bus.write8(a0 + s.len() as u32, 0);
            a0
        }
        fake_qsort s15 OVERRIDE_00418EF8 f_00418ef8__generated |c| {
            let (a0, a1, a2, a3) = (reg32(c, A0), reg32(c, A1), reg32(c, A2), reg32(c, A3));
            rec_words(c, &[10, a0, a1, a2, a3]);
            0
        }
        fake_init_data s01 OVERRIDE_00140738 f_00140738__generated |c| {
            let a0 = reg32(c, A0);
            rec_words(c, &[11, a0]);
            a0
        }
        fake_script_ctor s07 OVERRIDE_0027F968 f_0027f968__generated |c| {
            let a0 = reg32(c, A0);
            rec_words(c, &[12, a0]);
            a0
        }
        fake_alloc s10 OVERRIDE_00317D70 f_00317d70__generated |c| {
            let (a0, a1, a2, a3) = (reg32(c, A0), reg32(c, A1), reg32(c, A2), reg32(c, A3));
            rec_words(c, &[13, a0, a1, a2, a3]);
            let k = bump(c, FX_ALLOC_N);
            ALLOC + ALLOC_STRIDE * (k % 7)
        }
        fake_emitter s09 OVERRIDE_002F1850 f_002f1850__generated |c| {
            let (a0, a1) = (reg32(c, A0), reg32(c, A1));
            rec_words(c, &[14, a0, a1]);
            a0 ^ 0x1110
        }
        fake_bolt_on s09 OVERRIDE_002EC9E0 f_002ec9e0__generated |c| {
            let (a0, a1, a2) = (reg32(c, A0), reg32(c, A1), reg32(c, A2));
            rec_words(c, &[15, a0, a1, a2]);
            a0 ^ 0x2220
        }
        fake_memset s14 OVERRIDE_003E6448 f_003e6448__generated |c| {
            let (a0, a1, a2) = (reg32(c, A0), reg32(c, A1), reg32(c, A2));
            rec_words(c, &[16, a0, a1, a2]);
            a0
        }
        fake_shadow s12 OVERRIDE_003758F8 f_003758f8__generated |c| {
            let a0 = reg32(c, A0);
            rec_words(c, &[17, a0]);
            a0 ^ 0x3330
        }
        fake_register s07 OVERRIDE_00283298 f_00283298__generated |c| {
            let a0 = reg32(c, A0);
            rec_words(c, &[18, a0]);
            0
        }
        fake_audio s07 OVERRIDE_0028B180 f_0028b180__generated |c| {
            rec_words(c, &[19]);
            0x00a0_0000
        }
        fake_audio_init s07 OVERRIDE_00289AF0 f_00289af0__generated |c| {
            let (a0, a1) = (reg32(c, A0), reg32(c, A1));
            rec_words(c, &[20, a0, a1]);
            0
        }
        fake_script_start s07 OVERRIDE_0027F9F8 f_0027f9f8__generated |c| {
            let (a0, a1) = (reg32(c, A0), reg32(c, A1));
            rec_words(c, &[21, a0, a1]);
            0
        }
        fake_set_sub s00 OVERRIDE_0011FEC8 f_0011fec8__generated |c| {
            let (a0, a1) = (reg32(c, A0), reg32(c, A1));
            rec_words(c, &[22, a0, a1]);
            0
        }
        fake_set_main s00 OVERRIDE_0011FE78 f_0011fe78__generated |c| {
            let (a0, a1) = (reg32(c, A0), reg32(c, A1));
            rec_words(c, &[23, a0, a1]);
            0
        }
        fake_anim_reset s10 OVERRIDE_00311A50 f_00311a50__generated |c| {
            let a0 = reg32(c, A0);
            rec_words(c, &[24, a0]);
            0
        }
        fake_anim_play s10 OVERRIDE_003128E8 f_003128e8__generated |c| {
            let (a0, a1, a2, f12) = (reg32(c, A0), reg32(c, A1), reg32(c, A2), c.f[12]);
            rec_words(c, &[25, a0, a1, a2, f12]);
            0
        }
        fake_get_params s07 OVERRIDE_0027C958 f_0027c958__generated |c| {
            let a0 = reg32(c, A0);
            rec_words(c, &[26, a0]);
            HDR
        }
        fake_read_fields s07 OVERRIDE_0027C9B0 f_0027c9b0__generated |c| {
            let (a0, a1) = (reg32(c, A0), reg32(c, A1));
            rec_words(c, &[27, a0]);
            for i in 0..12 {
                let w = c.bus.read32(FX_FRAME + 4 * i);
                c.bus.write32(a1 + 4 * i, w);
            }
            0
        }
        fake_euler s00 OVERRIDE_001241C0 f_001241c0__generated |c| {
            let (a0, a1) = (reg32(c, A0), reg32(c, A1));
            let (f12, f13, f14) = (c.f[12], c.f[13], c.f[14]);
            rec_words(c, &[28, a0, f12, f13, f14]);
            for i in 0..4 {
                let w = c.bus.read32(FX_QUAT + 4 * i);
                c.bus.write32(a1 + 4 * i, w);
            }
            0
        }
        fake_sin_cos s10 OVERRIDE_0031BE50 f_0031be50__generated |c| {
            let (a0, a1, f12) = (reg32(c, A0), reg32(c, A1), c.f[12]);
            rec_words(c, &[29, f12]);
            c.bus.write32(a0, unit(f12));
            c.bus.write32(a1, unit(f12 ^ 0x1234));
            0
        }
        fake_world_matrix s00 OVERRIDE_0011E098 f_0011e098__generated |c| {
            let a0 = reg32(c, A0);
            rec_words(c, &[30, a0]);
            0
        }
        fake_reset_fx s00 OVERRIDE_00111890 f_00111890__generated |c| {
            let a0 = reg32(c, A0);
            rec_words(c, &[31, a0]);
            0
        }
        fake_show_part s10 OVERRIDE_0030E9E0 f_0030e9e0__generated |c| {
            let (a0, a1, a2) = (reg32(c, A0), reg32(c, A1), reg32(c, A2));
            rec_words(c, &[32, a0, a1, a2]);
            0
        }
        fake_hide_part s10 OVERRIDE_0030EA80 f_0030ea80__generated |c| {
            let (a0, a1, a2) = (reg32(c, A0), reg32(c, A1), reg32(c, A2));
            rec_words(c, &[33, a0, a1, a2]);
            0
        }
        fake_get_db s01 OVERRIDE_0014BDB8 f_0014bdb8__generated |c| {
            rec_words(c, &[34]);
            0x00b0_0000
        }
        fake_profile s01 OVERRIDE_0014AD50 f_0014ad50__generated |c| {
            let (a0, a1) = (reg32(c, A0), reg32(c, A1));
            rec_words(c, &[35, a0, a1]);
            DB
        }
        fake_get_character s00 OVERRIDE_00123128 f_00123128__generated |c| {
            let a0 = reg32(c, A0);
            rec_words(c, &[36, a0]);
            c.bus.read32(FX_IDENTITY)
        }
        fake_char_count s01 OVERRIDE_0014D988 f_0014d988__generated |c| {
            let (a0, a1) = (reg32(c, A0), reg32(c, A1));
            rec_words(c, &[37, a0, a1]);
            c.bus.read32(FX_COUNT)
        }
        fake_char_bolts s01 OVERRIDE_0014D998 f_0014d998__generated |c| {
            let (a0, a1) = (reg32(c, A0), reg32(c, A1));
            rec_words(c, &[38, a0, a1]);
            DEFS
        }
        fake_boost_input s00 OVERRIDE_00114130 f_00114130__generated |c| {
            let (a0, a1, a2) = (reg32(c, A0), reg32(c, A1), reg32(c, A2));
            rec_words(c, &[39, a0, a1, a2]);
            0
        }
    }

    /// The machine every test starts from: scrambled registers, the game image (the `.lit4` and
    /// data words the bodies read), the fakes armed, and a return address that depends on the
    /// seed. The rider region is filled with floats of every kind.
    fn setup_machine(c: &mut Cpu, seed: u32, salt: u64) -> Rng {
        let mut r = fakes::machine(c, seed, 0x5e07_004e_0000 ^ salt, 0);
        elf_image(c);
        arm(c);
        c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
        for off in (0..0xb40).step_by(4) {
            let w = if r.next_u32() % 2 == 0 {
                r.edge_f32()
            } else {
                r.next_u32()
            };
            c.bus.write32(RIDER + off, w);
        }
        // Low RAM is read when a null item record is dereferenced.
        let w = r.next_u32() as u16;
        c.bus.write16(2, w);
        r
    }

    fn put_name(c: &mut Cpu, i: u32) {
        // Pool names: a few distinct short names; the last one is empty.
        let s: &[u8] = match i % POOL_SIZE {
            0 => b"alpha",
            1 => b"beta",
            2 => b"alpine",
            3 => b"alpha2",
            _ => b"",
        };
        let at = pool_name(i);
        for (k, b) in s.iter().enumerate() {
            c.bus.write8(at + k as u32, *b);
        }
        c.bus.write8(at + s.len() as u32, 0);
    }

    fn put_table_entry(c: &mut Cpu, table: u32, i: u32, name_ix: u32) {
        let s = cstr(c, pool_name(name_ix));
        let e = table + ENTRY_SIZE * i;
        for (k, b) in s.iter().enumerate() {
            c.bus.write8(e + k as u32, *b);
        }
        c.bus.write8(e + s.len() as u32, 0);
    }

    fn store_v0(c: &mut Cpu) {
        let v = c.g[V0][0] as u32;
        c.bus.write32(OUT, v);
    }

    fn store_f0(c: &mut Cpu) {
        let v = c.f[0];
        c.bus.write32(OUT, v);
    }

    // --- Rider_GetStartPoseAngle. ---

    fn new_pose(c: &mut Cpu) {
        a_rider_get_start_pose_angle(c);
        store_f0(c);
    }

    /// `Rider_GetStartPoseAngle`: the scale of every kind (edge floats: zero, denormal, huge,
    /// negative; the answer depends on the character index through the low mantissa bits), a
    /// random character index. The only path.
    #[test]
    fn rider_get_start_pose_angle_boundary() {
        fakes::boundary_mapped(
            new_pose,
            200,
            &|c, seed| {
                c.pc = 0x0011_5b08;
                let mut r = setup_machine(c, seed, 0x115b08);
                let scale = if r.next_u32() % 3 == 0 {
                    r.edge_f32()
                } else {
                    r.f32(3.0)
                };
                c.bus.write32(FX_SCALE, scale);
                c.g[A0][0] = sx(RIDER);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- Rider_ctor. ---

    fn new_ctor(c: &mut Cpu) {
        a_rider_ctor(c);
        store_v0(c);
    }

    /// `Rider_ctor`: the straight-line body with every sub-constructor and allocation faked
    /// (the allocator answers seven different blocks, the constructors answer their argument
    /// mixed); random rider contents (every written field must be overwritten), random game
    /// object chain, key and `.lit4` words. The only path.
    #[test]
    fn rider_ctor_boundary() {
        fakes::boundary_mapped(
            new_ctor,
            120,
            &|c, seed| {
                c.pc = 0x0011_b698;
                let mut r = setup_machine(c, seed, 0x11b698);
                let gp = c.g[GP][0] as u32;
                c.bus.write32(gp.wrapping_sub(GP_GAME), GAME);
                c.bus.write32(GAME + 0x84, WORLD);
                let grid = r.next_u32();
                c.bus.write32(WORLD + 0x20, grid);
                let (s, l) = (r.next_u32(), r.next_u32());
                c.bus.write32(gp.wrapping_sub(LIT_CHEAT_STEER), s);
                c.bus.write32(gp.wrapping_sub(LIT_CHEAT_LERP), l);
                let (k0, k1) = (r.next_u32(), r.next_u32());
                c.bus.write32(RIDER_KEY, k0);
                c.bus.write32(RIDER_KEY + 4, k1);
                c.g[A0][0] = sx(RIDER);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- The load lists. ---

    /// A random load list: `n` entries (also `n <= 0`) whose model/texture name pointers are
    /// null, empty or real; and a table of `count` model names and `extra` texture names.
    fn load_list_fixture(c: &mut Cpu, r: &mut Rng, seed: u32) -> i32 {
        for i in 0..POOL_SIZE {
            put_name(c, i);
        }
        let n: i32 = match seed % 9 {
            0 => 0,
            1 => -1 - (r.next_u32() % 3) as i32,
            _ => 1 + (r.next_u32() % 4) as i32,
        };
        c.bus.write32(RIDER + R_LOAD_LIST, TABLE);
        let count = r.next_u32() % 4;
        let extra = r.next_u32() % 4;
        c.bus.write32(TABLE + TABLE_COUNT, count);
        c.bus.write32(TABLE + TABLE_EXTRA, extra);
        for i in 0..count + extra {
            let ix = r.next_u32() % POOL_SIZE;
            put_table_entry(c, TABLE, i, ix);
        }
        for i in 0..4u32 {
            let item = BOLT_ENTRY + 0x40 * i;
            c.bus.write32(LIST + 4 * i, item);
            for off in [BOLT_MODEL_NAME, BOLT_TEXTURE_NAME] {
                let p = match r.next_u32() % 6 {
                    0 => 0,
                    k => pool_name(k % POOL_SIZE),
                };
                c.bus.write32(item + off, p);
            }
        }
        n
    }

    fn new_names(c: &mut Cpu) {
        a_rider_add_bolt_names_to_load_list(c);
    }

    /// `Rider_AddBoltNamesToLoadList`: lists of 0..4 entries and `n <= 0`, with null, empty,
    /// known and new model names, tables of 0..3 model names (the search finds the name or
    /// not, including a repeated new name in the same list). `strcmp` and `strcpy` really
    /// compare and copy, so duplicates in one list are found. Not reachable: none.
    #[test]
    fn rider_add_bolt_names_to_load_list_boundary() {
        fakes::boundary_mapped(
            new_names,
            600,
            &|c, seed| {
                c.pc = 0x0011_bd60;
                let mut r = setup_machine(c, seed, 0x11bd60);
                let n = load_list_fixture(c, &mut r, seed);
                c.g[A0][0] = sx(RIDER);
                c.g[A1][0] = sx(LIST);
                c.g[A2][0] = sx(n as u32);
            },
            fakes::kernel_map,
            &[],
        );
    }

    fn new_files(c: &mut Cpu) {
        a_rider_add_bolt_files_to_load_list(c);
    }

    /// `Rider_AddBoltFilesToLoadList`: both arms. Flat list (query answers nonzero or not by
    /// seed): null, empty, known and new texture names against `count..count+extra`; other arm:
    /// the lookup answers 0, a name, or an empty name per call (scripted), writing it into the
    /// buffer the typed side passes in `t0`. Lists of 0..4 entries and `n <= 0`. Not
    /// reachable: none.
    #[test]
    fn rider_add_bolt_files_to_load_list_boundary() {
        fakes::boundary_mapped(
            new_files,
            800,
            &|c, seed| {
                c.pc = 0x0011_be88;
                let mut r = setup_machine(c, seed, 0x11be88);
                let n = load_list_fixture(c, &mut r, seed);
                let flat = if seed % 2 == 0 { r.next_u32() | 1 } else { 0 };
                c.bus.write32(FX_FLAT, flat);
                for k in 0..8 {
                    let w = r.next_u32();
                    c.bus.write32(FX_LOOKUP + 4 * k, w);
                }
                c.g[A0][0] = sx(RIDER);
                c.g[A1][0] = sx(LIST);
                c.g[A2][0] = sx(n as u32);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- Rider_AttachToScript. ---

    fn new_attach(c: &mut Cpu) {
        a_rider_attach_to_script(c);
    }

    fn header_byte(r: &mut Rng) -> u8 {
        match r.next_u32() % 5 {
            0 => 0,
            1 => 1,
            2 => 0x80,
            3 => 0xff,
            _ => r.next_u32() as u8,
        }
    }

    /// `Rider_AttachToScript`: header flags (board FX, hidden, hide bolt-ons) zero, one, -128,
    /// -1 or random (the byte tests are `!= 0`), random frame floats (edge values included),
    /// random base matrix, base angles, `.lit4` constants, Euler quaternion and axis; the
    /// bolt-on block (hide flag set): 0..4 bolt definitions, negative and non-negative part ids,
    /// the hide flag set or clear, item indices through a map with negative (null record, read
    /// at address 2) and valid slots, the map typed (half of the seeds) or guest halfwords,
    /// owned flag set or clear, character count negative or zero. The rider region is random, so every written field must be overwritten. Not
    /// reachable: none.
    #[test]
    fn rider_attach_to_script_boundary() {
        fakes::boundary_mapped(
            new_attach,
            1200,
            &|c, seed| {
                c.pc = 0x0012_3640;
                let mut r = setup_machine(c, seed, 0x123640);
                let gp = c.g[GP][0] as u32;
                if r.next_u32() % 4 == 0 {
                    let w = r.f32(0.05);
                    c.bus.write32(gp.wrapping_sub(LIT_DEG_TO_RAD), w);
                }
                if r.next_u32() % 4 == 0 {
                    let w = r.f32(3.0);
                    c.bus.write32(gp.wrapping_sub(LIT_HALF_PI), w);
                }
                if r.next_u32() % 4 == 0 {
                    for k in 0..3 {
                        let w = r.f32(1.0);
                        c.bus.write32(ZAXIS + 4 * k, w);
                    }
                }
                for k in 0..12 {
                    let w = if r.next_u32() % 4 == 0 {
                        r.edge_f32()
                    } else {
                        r.f32(200.0)
                    };
                    c.bus.write32(FX_FRAME + 4 * k, w);
                }
                for k in 0..4 {
                    let w = if r.next_u32() % 4 == 0 {
                        r.edge_f32()
                    } else {
                        r.f32(1.0)
                    };
                    c.bus.write32(FX_QUAT + 4 * k, w);
                }
                // The header.
                for off in [H_BOARD_FX, H_HIDE_BOLTS, H_HIDDEN] {
                    let b = header_byte(&mut r);
                    c.bus.write8(HDR + off, b);
                }
                if seed % 3 == 0 {
                    c.bus.write8(HDR + H_HIDE_BOLTS, 0);
                } else if seed % 3 == 1 {
                    c.bus.write8(HDR + H_HIDE_BOLTS, 1);
                }
                // The bolt-on block.
                let count: i32 = match r.next_u32() % 6 {
                    0 => -1 - (r.next_u32() % 2) as i32,
                    1 => 0,
                    _ => 1 + (r.next_u32() % 4) as i32,
                };
                c.bus.write32(FX_COUNT, count as u32);
                let identity = r.next_u32();
                c.bus.write32(FX_IDENTITY, identity);
                c.bus.write32(DB + DB_MAP, MAP);
                for k in 0..8u32 {
                    let slot: i16 = if r.next_u32() % 3 == 0 {
                        -1
                    } else {
                        (r.next_u32() % 4) as i16
                    };
                    c.bus.write16(MAP + 2 * k, slot as u16);
                }
                // Half of the seeds read the map from a live typed "Profile Bolts Map".
                if (seed / 3) % 2 == 1 {
                    c.note_block(MAP, 0x10);
                    ssx3_game_base::profile_bolts::adopt_profile_bolts_map(c, MAP);
                }
                for k in 0..4u32 {
                    let owned = if r.next_u32() % 2 == 0 {
                        ITEM_FLAG_OWNED
                    } else {
                        0
                    };
                    let flags = (r.next_u32() & 0xffef) | owned;
                    c.bus
                        .write16(DB + DB_ITEMS + 4 * k + ITEM_FLAGS, flags as u16);
                }
                for k in 0..4u32 {
                    let d = DEFS + BOLT_DEF_SIZE * k;
                    let part = match r.next_u32() % 4 {
                        0 => 0xffu8,
                        1 => 0x80,
                        _ => (r.next_u32() % 20) as u8,
                    };
                    c.bus.write8(d + BD_PART, part);
                    let item = r.next_u32() % 8;
                    c.bus.write16(d + BD_ITEM, item as u16);
                    let hide = if r.next_u32() % 3 == 0 {
                        0
                    } else {
                        BD_FLAG_HIDE
                    };
                    let flags = (r.next_u32() & !BD_FLAG_HIDE) | hide;
                    c.bus.write32(d + BD_FLAGS, flags);
                }
                c.g[A0][0] = sx(RIDER);
                let player = r.next_u32();
                c.g[A1][0] = sx(player);
            },
            fakes::kernel_map,
            &[],
        );
    }
}
