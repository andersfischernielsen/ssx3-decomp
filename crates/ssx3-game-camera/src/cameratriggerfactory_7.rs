//! `src/camera/trigger/cameratriggerfactory.cpp`, native (cluster n32, list
//! `list-n32-camera-cameratriggerfactory-7`): the cached bound-object and volume readers, the
//! point bound-object reader, the volume field readers, the `cCTObject` field getters, the
//! default-3 destructor and the script-camera algorithm destructors.
//!
//! The constructed bound objects and volumes stay in guest RAM where the register-level code
//! still reads them, through named offsets: their position (`+0`), angles (`+0xc`, `+0x10`,
//! `+0x14`), scale (`+0x18`), method table (`+0x24`) and type word (`+0x28`). The default
//! position vector comes from the image at `0x4ff0d8`, read where the old bodies read it. Calls
//! into code that is still register-level (the serializer reads, the allocator and delete
//! helper, the bound-object readers, the method-table accessors, the base destructor) stay
//! `gcall`s by address, so the call logs match the old bodies'.
//!
//! The two object readers lend one guest word (`scratch::lend`) for the serialized type word
//! the serializer fills through a pointer, and read it back once. The
//! line bound-object path's two-iteration loop writes nothing (it only charges cycles and
//! delivers events) and is omitted.
//!
//! Whole 64-bit call lanes: `CameraBoundObj_GetPosition` copies all of `a0` into `v0`, and the
//! destructors leave their callee's full 64-bit `v0` (or the sign-extended vtable word when no
//! delete is called). The adapters preserve those words.
//!
//! Not reproduced on purpose: cycle charges, event delivery, stack frames, callee-saved spills, and the stale argument registers the
//! old bodies leave for callees that do not read them. Kernel services: none.

use crate::abi::{set_reg, set_ret};
use crate::call::{Unwound, gcall};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt};
use ssx3_game_base::scratch::lend;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. ------------------------------------------------

/// `operator delete(p)`.
const BUILTIN_DELETE: u32 = 0x0031_7e50;
/// `Serialize_ReadU32` (a float word), `Serialize_ReadU32_2` (the type word) and
/// `Serialize_ReadVec3` (three words).
const READ_U32: u32 = 0x002d_2510;
const READ_U32_2: u32 = 0x002d_2558;
const READ_VEC3: u32 = 0x002d_25a0;
/// `ChaseCameraAlgorithm_dtor(this, flags)`.
const CHASE_CAMERA_ALGORITHM_DTOR: u32 = 0x0016_2458;

// --- Guest data. -------------------------------------------------------------------------------

/// The image base the old bodies form string names and vtables from (`0x460000 - offset`).
const TABLE_BASE: u32 = 0x0046_0000;
/// The three default words copied into an object's position (the old body's `0x500000 - 0xf28`).
const DEFAULT_VECTOR: u32 = 0x004f_f0d8;
/// The scale vector's components: `1.0f`.
const ONE_BITS: u32 = 0x3f80_0000;

// A `cCTObject` / bound object / volume: position, Euler angles, scale, method table and type.
const CT_POS: u32 = 0x0;
const CT_HEADING: u32 = 0xc;
const CT_PITCH: u32 = 0x10;
const CT_ROLL: u32 = 0x14;
const CT_SCALE: u32 = 0x18;
const CT_VTABLE: u32 = 0x24;
const CT_TYPE: u32 = 0x28;
/// Camera algorithms keep their method table at `+0x10`, not the bound objects' `+0x24`.
const ALGO_VTABLE: u32 = 0x10;
/// The two extra vectors of a line bound object (`+0x2c` and `+0x38`).
const CT_LINE_POINT_0: u32 = 0x2c;
const CT_LINE_POINT_1: u32 = 0x38;
/// The object shape words: bound objects and volumes share 0 ellipse, 1 box; bound objects also
/// use 2 line and 3 point.
const TYPE_ELLIPSE: u32 = 0;
const TYPE_BOX: u32 = 1;
const TYPE_LINE: u32 = 2;
const TYPE_POINT: u32 = 3;

// String-name offsets from `TABLE_BASE` and vtables.
const ELLIPSE_BOUND_NAME_BACK: u32 = 0x3ef0;
const BOX_BOUND_NAME_BACK: u32 = 0x3ed8;
const LINE_BOUND_NAME_BACK: u32 = 0x3ec0;
const POINT_BOUND_NAME_BACK: u32 = 0x3ea8;
const ELLIPSE_VOLUME_NAME_BACK: u32 = 0x3e78;
const BOX_VOLUME_NAME_BACK: u32 = 0x3e60;
const ELLIPSE_BOUND_VTABLE: u32 = TABLE_BASE - 0x3d58;
const BOX_BOUND_VTABLE: u32 = TABLE_BASE - 0x3d98;
const LINE_BOUND_VTABLE: u32 = TABLE_BASE - 0x3dd8;
const POINT_BOUND_VTABLE: u32 = TABLE_BASE - 0x3e18;
const ELLIPSE_VOLUME_VTABLE: u32 = TABLE_BASE - 0x3cb0;
const BOX_VOLUME_VTABLE: u32 = TABLE_BASE - 0x3d00;
const DEFAULT_3_CHASE_VTABLE: u32 = TABLE_BASE - 0x35c8;
const SCRIPT_ALGORITHM_VTABLE: u32 = TABLE_BASE - 0x4220;

/// The method-table slot offsets of the five `cCTObject` field accessors, in the old reader's
/// order, with the serializer read called on each returned pointer.
const VOLUME_FIELDS: [(u32, u32); 5] = [
    (0x08, READ_VEC3),
    (0x28, READ_VEC3),
    (0x10, READ_U32),
    (0x18, READ_U32),
    (0x20, READ_U32),
];

// --- Helpers. ----------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// `Serialize_ReadU32_2(reader, &word)`: the serializer fills the type word through a pointer,
/// so it is one lent guest word, read back once. Returns (bytes read, type word).
fn read_type_word(c: &mut Cpu, reader: u32) -> R<(u32, u32)> {
    lend(c, 0x10, |c, word| -> R<(u32, u32)> {
        let n = gcall(c, READ_U32_2, [reader, word])?;
        Ok((n, rd32(c, word)))
    })
}

/// `EA_MemAllocNamed(size, name, 0, 0)`, where the name is the image string at
/// `TABLE_BASE - back`.
fn alloc_block(c: &mut Cpu, size: u32, back: u32) -> R<u32> {
    ssx3_game_mem::allocate::call_ea_mem_alloc_named_a(c, size, TABLE_BASE.wrapping_sub(back), 0, 0)
}

/// Copy the three default words at `DEFAULT_VECTOR` into `dst`.
fn copy_default_vector(c: &mut Cpu, dst: u32) {
    for i in 0..3u32 {
        let word = rd32(c, DEFAULT_VECTOR.wrapping_add(4 * i));
        wr32(c, dst.wrapping_add(4 * i), word);
    }
}

/// Build the common `cCTObject` fields: position from the default vector, zero angles, unit
/// scale, the class method table and the type word.
fn init_ct_object(c: &mut Cpu, obj: u32, vtable: u32, kind: u32) {
    copy_default_vector(c, obj.wrapping_add(CT_POS));
    wr32(c, obj.wrapping_add(CT_HEADING), 0);
    wr32(c, obj.wrapping_add(CT_PITCH), 0);
    wr32(c, obj.wrapping_add(CT_ROLL), 0);
    wr32(c, obj.wrapping_add(CT_SCALE), ONE_BITS);
    wr32(c, obj.wrapping_add(CT_SCALE + 4), ONE_BITS);
    wr32(c, obj.wrapping_add(CT_SCALE + 8), ONE_BITS);
    wr32(c, obj.wrapping_add(CT_VTABLE), vtable);
    wr32(c, obj.wrapping_add(CT_TYPE), kind);
}

/// The five field reads shared by the ellipse and box volume readers: set the type word, then
/// for each method-table slot read the method table afresh, call the accessor with the
/// adjusted `this`, pass its result to the serializer read and sum the byte counts.
fn read_volume_fields(c: &mut Cpu, reader: u32, obj: u32, kind: u32) -> R<u32> {
    wr32(c, obj.wrapping_add(CT_TYPE), kind);
    let mut total = 0u32;
    for (i, &(slot, read)) in VOLUME_FIELDS.iter().enumerate() {
        let vt = rd32(c, obj.wrapping_add(CT_VTABLE));
        let delta = c.lh(vt.wrapping_add(slot)) as u32;
        let method = rd32(c, vt.wrapping_add(slot + 4));
        let this = obj.wrapping_add(delta);
        let field = gcall(c, method, [this])?;
        let n = gcall(c, read, [reader, field])?;
        total = if i == 0 { n } else { total.wrapping_add(n) };
    }
    Ok(total)
}

/// Call `target` with `args` and keep the callee's whole 64-bit `v0`.
fn call_u64(c: &mut Cpu, target: u32, args: &[u32]) -> R<u64> {
    gcall(c, target, args)?;
    Ok(c.g[V0][0])
}

// --- The bound-object and volume readers. ------------------------------------------------------

/// `int CameraTrigger_ReadBoundObj(Reader* reader, void** out)` (0x171690, `get_camboundobj`):
/// read a type word, allocate and construct the matching bound object (0 ellipse, 1 box, 2 line,
/// 3 point), read its fields and store it through `out`. Unknown types leave `out` untouched and
/// return the type word's byte count.
pub fn camera_trigger_read_bound_obj(c: &mut Cpu, reader: u32, out: u32) -> R<u32> {
    let (n, kind) = read_type_word(c, reader)?;
    match kind {
        TYPE_ELLIPSE => {
            let obj = alloc_block(c, 0x2c, ELLIPSE_BOUND_NAME_BACK)?;
            init_ct_object(c, obj, ELLIPSE_BOUND_VTABLE, TYPE_ELLIPSE);
            let bytes =
                crate::cameratriggerfactory_15::call_camera_ellipse_bound_obj_read(c, reader, obj)?;
            wr32(c, out, obj);
            Ok(n.wrapping_add(bytes))
        }
        TYPE_BOX => {
            let obj = alloc_block(c, 0x2c, BOX_BOUND_NAME_BACK)?;
            init_ct_object(c, obj, BOX_BOUND_VTABLE, TYPE_BOX);
            let bytes =
                crate::cameratriggerfactory_15::call_camera_box_bound_obj_read_2(c, reader, obj)?;
            wr32(c, out, obj);
            Ok(n.wrapping_add(bytes))
        }
        TYPE_LINE => {
            let obj = alloc_block(c, 0x44, LINE_BOUND_NAME_BACK)?;
            init_ct_object(c, obj, LINE_BOUND_VTABLE, TYPE_LINE);
            copy_default_vector(c, obj.wrapping_add(CT_LINE_POINT_0));
            copy_default_vector(c, obj.wrapping_add(CT_LINE_POINT_1));
            let bytes =
                crate::cameratriggerfactory_15::call_camera_line_bound_obj_read(c, reader, obj)?;
            wr32(c, out, obj);
            Ok(n.wrapping_add(bytes))
        }
        TYPE_POINT => {
            let obj = alloc_block(c, 0x2c, POINT_BOUND_NAME_BACK)?;
            init_ct_object(c, obj, POINT_BOUND_VTABLE, TYPE_POINT);
            let bytes = call_camera_trigger_read_point_bound_obj(c, reader, obj)?;
            wr32(c, out, obj);
            Ok(n.wrapping_add(bytes))
        }
        _ => Ok(n),
    }
}

/// `int CameraTrigger_ReadSphereTrigger(Reader* reader, void** out)` (0x172e18, `get_camvolume`):
/// read a volume type word: 0 allocates an ellipse volume and reads it, 1 a box volume. Any
/// other type rewinds the reader cursor by the type word's count and returns 0.
pub fn camera_trigger_read_sphere_trigger(c: &mut Cpu, reader: u32, out: u32) -> R<u32> {
    let (n, kind) = read_type_word(c, reader)?;
    match kind {
        TYPE_ELLIPSE => {
            let obj = alloc_block(c, 0x2c, ELLIPSE_VOLUME_NAME_BACK)?;
            init_ct_object(c, obj, ELLIPSE_VOLUME_VTABLE, TYPE_ELLIPSE);
            let bytes = call_camera_trigger_read_sphere_trigger_data(c, reader, obj)?;
            wr32(c, out, obj);
            Ok(n.wrapping_add(bytes))
        }
        TYPE_BOX => {
            let obj = alloc_block(c, 0x2c, BOX_VOLUME_NAME_BACK)?;
            init_ct_object(c, obj, BOX_VOLUME_VTABLE, TYPE_BOX);
            let bytes = call_camera_trigger_read_box_trigger_data_2(c, reader, obj)?;
            wr32(c, out, obj);
            Ok(n.wrapping_add(bytes))
        }
        _ => {
            let cursor = rd32(c, reader);
            wr32(c, reader, cursor.wrapping_sub(n));
            Ok(0)
        }
    }
}

/// `int CameraTrigger_ReadSphereTriggerData(Reader* reader, cCTVolumeEllipse* obj)`
/// (0x172fe0, `get_cCTVolumeEllipse`): mark the volume ellipse and read its five fields through
/// the method table's accessors.
pub fn camera_trigger_read_sphere_trigger_data(c: &mut Cpu, reader: u32, obj: u32) -> R<u32> {
    read_volume_fields(c, reader, obj, TYPE_ELLIPSE)
}

/// `void CameraTrigger_ReadPointBoundObj(Reader* reader, BoundObjPoint* obj)` (0x171d10,
/// `get_cCTBoundObjPoint`): mark the bound object as a point, ask its method-table slot at
/// `+8`/`+0xc` for its position vector and read the three words into it.
pub fn camera_trigger_read_point_bound_obj(c: &mut Cpu, reader: u32, obj: u32) -> R<u32> {
    wr32(c, obj.wrapping_add(CT_TYPE), TYPE_POINT);
    let vt = rd32(c, obj.wrapping_add(CT_VTABLE));
    let delta = c.lh(vt.wrapping_add(0x8)) as u32;
    let method = rd32(c, vt.wrapping_add(0xc));
    let pos = gcall(c, method, [obj.wrapping_add(delta)])?;
    gcall(c, READ_VEC3, [reader, pos])
}

/// `int CameraTrigger_ReadBoxTriggerData(Reader* reader, cCTVolume* obj)` (0x1730d0,
/// `get_cCTVolumeBox`): mark the volume box and read its five fields through the method
/// table's accessors.
pub fn camera_trigger_read_box_trigger_data_2(c: &mut Cpu, reader: u32, obj: u32) -> R<u32> {
    read_volume_fields(c, reader, obj, TYPE_BOX)
}

// --- The `cCTObject` field getters. ------------------------------------------------------------

/// `t3Vector& CameraBoundObj_GetPosition(CameraBoundObj* self)` (0x176440): the position vector
/// is the object's first member, so it returns `self` (the whole register, as the old body did).
pub fn camera_bound_obj_get_position(this: u64) -> u64 {
    this
}

/// `float& CameraBoundObj_GetField14(CameraBoundObj* self)` (0x176458, `cCTObject::roll`):
/// returns `this + 0x14`.
pub fn camera_bound_obj_get_field14(this: u32) -> u32 {
    this.wrapping_add(CT_ROLL)
}

/// `t3Vector& CameraBoundObj_GetScale(CameraBoundObj* self)` (0x176460, `cCTObject::scale`):
/// returns `this + 0x18`.
pub fn camera_bound_obj_get_scale(this: u32) -> u32 {
    this.wrapping_add(CT_SCALE)
}

/// `float& CameraBoundObj_GetRotX(CameraBoundObj* self)` (0x176448, `cCTObject::heading`):
/// returns `this + 0xc`.
pub fn camera_bound_obj_get_rot_x(this: u32) -> u32 {
    this.wrapping_add(CT_HEADING)
}

/// `float& CameraBoundObj_GetRotY(CameraBoundObj* self)` (0x176450, `cCTObject::pitch`):
/// returns `this + 0x10`.
pub fn camera_bound_obj_get_rot_y(this: u32) -> u32 {
    this.wrapping_add(CT_PITCH)
}

// --- The destructors. --------------------------------------------------------------------------

/// `void Default_3ChaseCameraAlgorithm_dtor(this, flags)` (0x176da8): install the class method
/// table at `+0x10`, then chain to the chase-camera base destructor with the same flags. Leaves
/// the base destructor's whole 64-bit `v0`.
pub fn default_3_chase_camera_algorithm_dtor(c: &mut Cpu, this: u32, flags: u32) -> R<u64> {
    wr32(c, this.wrapping_add(ALGO_VTABLE), DEFAULT_3_CHASE_VTABLE);
    call_u64(c, CHASE_CAMERA_ALGORITHM_DTOR, &[this, flags])
}

/// A script-camera algorithm scalar destructor: install the shared script-algorithm method
/// table at `+0x10`; when bit 0 of `flags` is set call `operator delete(this)`. With no delete
/// the old body leaves the sign-extended vtable word in `v0`; with a delete it leaves the
/// helper's whole 64-bit `v0`.
fn deleting_script_camera_algo_dtor(c: &mut Cpu, this: u32, flags: u32) -> R<u64> {
    wr32(c, this.wrapping_add(ALGO_VTABLE), SCRIPT_ALGORITHM_VTABLE);
    if flags & 1 == 0 {
        return Ok(sx(SCRIPT_ALGORITHM_VTABLE));
    }
    call_u64(c, BUILTIN_DELETE, &[this, 1])
}

/// `void ManualScriptCameraAlgo_dtor(this, flags)` (0x176368).
pub fn manual_script_camera_algo_dtor(c: &mut Cpu, this: u32, flags: u32) -> R<u64> {
    deleting_script_camera_algo_dtor(c, this, flags)
}

/// `void TargetScriptCameraAlgo_dtor(this, flags)` (0x176398).
pub fn target_script_camera_algo_dtor(c: &mut Cpu, this: u32, flags: u32) -> R<u64> {
    deleting_script_camera_algo_dtor(c, this, flags)
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        set_reg(c, V0, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_camera_trigger_read_bound_obj(c: &mut Cpu) {
    adapt(c, e_camera_trigger_read_bound_obj)
}

fn e_camera_trigger_read_bound_obj(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(camera_trigger_read_bound_obj(c, a.w(0), a.w(1))?))
}

fn a_camera_trigger_read_sphere_trigger(c: &mut Cpu) {
    adapt(c, e_camera_trigger_read_sphere_trigger)
}

fn e_camera_trigger_read_sphere_trigger(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(camera_trigger_read_sphere_trigger(
        c,
        a.w(0),
        a.w(1),
    )?))
}

fn a_camera_trigger_read_sphere_trigger_data(c: &mut Cpu) {
    adapt(c, e_camera_trigger_read_sphere_trigger_data)
}

fn e_camera_trigger_read_sphere_trigger_data(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(camera_trigger_read_sphere_trigger_data(
        c,
        a.w(0),
        a.w(1),
    )?))
}

fn a_camera_trigger_read_point_bound_obj(c: &mut Cpu) {
    adapt(c, e_camera_trigger_read_point_bound_obj)
}

fn e_camera_trigger_read_point_bound_obj(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(camera_trigger_read_point_bound_obj(
        c,
        a.w(0),
        a.w(1),
    )?))
}

fn a_camera_trigger_read_box_trigger_data_2(c: &mut Cpu) {
    adapt(c, e_camera_trigger_read_box_trigger_data_2)
}

fn e_camera_trigger_read_box_trigger_data_2(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(camera_trigger_read_box_trigger_data_2(
        c,
        a.w(0),
        a.w(1),
    )?))
}

fn a_camera_bound_obj_get_position(c: &mut Cpu) {
    adapt(c, e_camera_bound_obj_get_position)
}

fn e_camera_bound_obj_get_position(c: &mut Cpu, a: &Args) -> Done {
    let v = camera_bound_obj_get_position(a.d(0));
    set_reg(c, V0, v);
    Ok(Out::VOID)
}

fn a_camera_bound_obj_get_field14(c: &mut Cpu) {
    adapt(c, e_camera_bound_obj_get_field14)
}

fn e_camera_bound_obj_get_field14(c: &mut Cpu, a: &Args) -> Done {
    let v = camera_bound_obj_get_field14(a.w(0));
    set_ret(c, v);
    Ok(Out::VOID)
}

fn a_camera_bound_obj_get_scale(c: &mut Cpu) {
    adapt(c, e_camera_bound_obj_get_scale)
}

fn e_camera_bound_obj_get_scale(c: &mut Cpu, a: &Args) -> Done {
    let v = camera_bound_obj_get_scale(a.w(0));
    set_ret(c, v);
    Ok(Out::VOID)
}

fn a_camera_bound_obj_get_rot_x(c: &mut Cpu) {
    adapt(c, e_camera_bound_obj_get_rot_x)
}

fn e_camera_bound_obj_get_rot_x(c: &mut Cpu, a: &Args) -> Done {
    let v = camera_bound_obj_get_rot_x(a.w(0));
    set_ret(c, v);
    Ok(Out::VOID)
}

fn a_camera_bound_obj_get_rot_y(c: &mut Cpu) {
    adapt(c, e_camera_bound_obj_get_rot_y)
}

fn e_camera_bound_obj_get_rot_y(c: &mut Cpu, a: &Args) -> Done {
    let v = camera_bound_obj_get_rot_y(a.w(0));
    set_ret(c, v);
    Ok(Out::VOID)
}

fn a_default_3_chase_camera_algorithm_dtor(c: &mut Cpu) {
    adapt(c, e_default_3_chase_camera_algorithm_dtor)
}

fn e_default_3_chase_camera_algorithm_dtor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(default_3_chase_camera_algorithm_dtor(
        c,
        a.w(0),
        a.w(1),
    )?))
}

fn a_manual_script_camera_algo_dtor(c: &mut Cpu) {
    adapt(c, e_manual_script_camera_algo_dtor)
}

fn e_manual_script_camera_algo_dtor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(manual_script_camera_algo_dtor(c, a.w(0), a.w(1))?))
}

fn a_target_script_camera_algo_dtor(c: &mut Cpu) {
    adapt(c, e_target_script_camera_algo_dtor)
}

fn e_target_script_camera_algo_dtor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(target_script_camera_algo_dtor(c, a.w(0), a.w(1))?))
}

/// The replacements of this unit: (address, adapter, name).
/// CameraTrigger_ReadPointBoundObj called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_camera_trigger_read_point_bound_obj(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00171d10;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_camera_trigger_read_point_bound_obj)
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
        let r = camera_trigger_read_point_bound_obj(c, x0, x1);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// CameraTrigger_ReadSphereTriggerData called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_camera_trigger_read_sphere_trigger_data(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00172fe0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_camera_trigger_read_sphere_trigger_data)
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
        let r = camera_trigger_read_sphere_trigger_data(c, x0, x1);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// CameraTrigger_ReadBoxTriggerData called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_camera_trigger_read_box_trigger_data_2(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x001730d0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_camera_trigger_read_box_trigger_data_2)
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
        let r = camera_trigger_read_box_trigger_data_2(c, x0, x1);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Default_3ChaseCameraAlgorithm_dtor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_default_3_chase_camera_algorithm_dtor(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00176da8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_default_3_chase_camera_algorithm_dtor)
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
        let r = default_3_chase_camera_algorithm_dtor(c, x0, x1);
        done_u64(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0017_1690,
        a_camera_trigger_read_bound_obj,
        "CameraTrigger_ReadBoundObj",
    ),
    (
        0x0017_2e18,
        a_camera_trigger_read_sphere_trigger,
        "CameraTrigger_ReadSphereTrigger",
    ),
    (
        0x0017_2fe0,
        a_camera_trigger_read_sphere_trigger_data,
        "CameraTrigger_ReadSphereTriggerData",
    ),
    (
        0x0017_1d10,
        a_camera_trigger_read_point_bound_obj,
        "CameraTrigger_ReadPointBoundObj",
    ),
    (
        0x0017_30d0,
        a_camera_trigger_read_box_trigger_data_2,
        "CameraTrigger_ReadBoxTriggerData",
    ),
    (
        0x0017_6440,
        a_camera_bound_obj_get_position,
        "CameraBoundObj_GetPosition",
    ),
    (
        0x0017_6458,
        a_camera_bound_obj_get_field14,
        "CameraBoundObj_GetField14",
    ),
    (
        0x0017_6460,
        a_camera_bound_obj_get_scale,
        "CameraBoundObj_GetScale",
    ),
    (
        0x0017_6448,
        a_camera_bound_obj_get_rot_x,
        "CameraBoundObj_GetRotX",
    ),
    (
        0x0017_6450,
        a_camera_bound_obj_get_rot_y,
        "CameraBoundObj_GetRotY",
    ),
    (
        0x0017_6da8,
        a_default_3_chase_camera_algorithm_dtor,
        "Default_3ChaseCameraAlgorithm_dtor",
    ),
    (
        0x0017_6368,
        a_manual_script_camera_algo_dtor,
        "ManualScriptCameraAlgo_dtor",
    ),
    (
        0x0017_6398,
        a_target_script_camera_algo_dtor,
        "TargetScriptCameraAlgo_dtor",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, FAKE, fall_back, hook};
    use crate::difftest::{DATA, Rng, fill};
    use ssx3_ee_rt::cpu::sx;

    const SEEDS: u32 = 120;
    /// This module's gate word and magic (`target/gate/native/n32/gates.tsv` row
    /// `cameratriggerfactory_7`).
    const GATE: u32 = DATA + 0x47b0;
    const MAGIC: u32 = 0x5e32_000c;
    /// Private fixture range: `DATA + 0x174_0000 .. DATA + 0x178_0000`.
    const FIX: u32 = DATA + 0x174_0000;
    const RES: u32 = FIX;
    const OBJ: u32 = FIX + 0x1000;
    const ALLOC: u32 = FIX + 0x2000;
    const OUT: u32 = FIX + 0x3000;
    const READER: u32 = FIX + 0x4000;
    const VT: u32 = FIX + 0x5000;
    const TYPE_CTRL: u32 = FIX + 0x6000;

    fn answer(c: &mut Cpu, v: u32) {
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    fn answer64(c: &mut Cpu, v: u64) {
        c.g[V0][0] = v;
        c.pc = c.g[RA][0] as u32;
    }

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident |$c:ident| $body:expr;)*) => {
            $(
                fn $name($c: &mut Cpu) {
                    if $c.bus.read32(GATE) != MAGIC {
                        return fall_back($c);
                    }
                    $body
                }
            )*

            /// Hook the fakes into the override slots (once per process) and open this machine's
            /// gate.
            fn arm(c: &mut Cpu) {
                $(hook(ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)), $name);)*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_read_type s09 OVERRIDE_002D2558 f_002d2558__generated |c| {
            let at = c.g[A1][0] as u32;
            let v = c.bus.read32(TYPE_CTRL);
            c.bus.write32(at, v);
            answer(c, 4)
        };
        fake_read_vec3 s09 OVERRIDE_002D25A0 f_002d25a0__generated |c| answer(c, 12);
        fake_read_u32 s09 OVERRIDE_002D2510 f_002d2510__generated |c| answer(c, 4);
        fake_alloc s10 OVERRIDE_00317D70 f_00317d70__generated |c| answer(c, ALLOC);
        fake_delete s10 OVERRIDE_00317E50 f_00317e50__generated |c| {
            answer64(c, 0x8877_6655_4433_2211)
        };
        fake_chase_dtor s01 OVERRIDE_00162458 f_00162458__generated |c| {
            answer64(c, 0x1122_3344_5566_7788)
        };
        fake_read_bound_ellipse s02 OVERRIDE_00171A20 f_00171a20__generated |c| answer(c, 0x24);
        fake_read_bound_box s02 OVERRIDE_00171B10 f_00171b10__generated |c| answer(c, 0x28);
        fake_read_bound_line s02 OVERRIDE_00171C00 f_00171c00__generated |c| answer(c, 0x44);
        fake_read_bound_point s02 OVERRIDE_00171D10 f_00171d10__generated |c| answer(c, 0x18);
        fake_read_volume_ellipse s02 OVERRIDE_00172FE0 f_00172fe0__generated |c| answer(c, 0x30);
        fake_read_volume_box s02 OVERRIDE_001730D0 f_001730d0__generated |c| answer(c, 0x34);
    }

    macro_rules! pair_v0 {
        ($typed:ident, $typed_fn:expr) => {
            fn $typed(c: &mut Cpu) {
                $typed_fn(c);
                let v = c.g[V0][0];
                c.bus.write64(RES, v);
            }
        };
    }

    pair_v0!(bound_obj_typed, a_camera_trigger_read_bound_obj);
    pair_v0!(sphere_trigger_typed, a_camera_trigger_read_sphere_trigger);
    pair_v0!(
        sphere_trigger_data_typed,
        a_camera_trigger_read_sphere_trigger_data
    );
    pair_v0!(point_bound_obj_typed, a_camera_trigger_read_point_bound_obj);
    pair_v0!(
        box_trigger_data_typed,
        a_camera_trigger_read_box_trigger_data_2
    );
    pair_v0!(get_position_typed, a_camera_bound_obj_get_position);
    pair_v0!(get_field14_typed, a_camera_bound_obj_get_field14);
    pair_v0!(get_scale_typed, a_camera_bound_obj_get_scale);
    pair_v0!(get_rot_x_typed, a_camera_bound_obj_get_rot_x);
    pair_v0!(get_rot_y_typed, a_camera_bound_obj_get_rot_y);
    pair_v0!(default3_dtor_typed, a_default_3_chase_camera_algorithm_dtor);
    pair_v0!(manual_dtor_typed, a_manual_script_camera_algo_dtor);
    pair_v0!(target_dtor_typed, a_target_script_camera_algo_dtor);

    /// Boundary run: a scrambled machine at `entry`, this module's fakes armed, then `fix`.
    fn run(typed: fn(&mut Cpu), entry: u32, seeds: u32, fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        fakes::boundary_mapped(
            typed,
            seeds,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
                c.pc = entry;
                c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
                c.bus.write64(RES, 0);
                arm(c);
                fix(c, &mut r, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    fn seed_constants(c: &mut Cpu, r: &mut Rng) {
        for i in 0..3u32 {
            c.bus.write32(DEFAULT_VECTOR + 4 * i, r.next_u32());
        }
    }

    /// Bound-object reader fixture: type words 0..3 and both unknown paths (4 and -1).
    fn fixture_bound_object(c: &mut Cpu, r: &mut Rng, seed: u32) {
        const TYPES: [u32; 6] = [
            TYPE_ELLIPSE,
            TYPE_BOX,
            TYPE_LINE,
            TYPE_POINT,
            4,
            0xffff_ffff,
        ];
        c.bus
            .write32(TYPE_CTRL, TYPES[(seed as usize) % TYPES.len()]);
        fill(c, r, ALLOC, 0x40);
        fill(c, r, OUT, 0x10);
        fill(c, r, READER, 0x10);
        seed_constants(c, r);
        c.g[A0][0] = sx(READER);
        c.g[A1][0] = sx(OUT);
    }

    /// Sphere-trigger reader fixture: volume types 0, 1 and unknown (2 and -1).
    fn fixture_sphere_trigger(c: &mut Cpu, r: &mut Rng, seed: u32) {
        const TYPES: [u32; 4] = [TYPE_ELLIPSE, TYPE_BOX, 2, 0xffff_ffff];
        c.bus
            .write32(TYPE_CTRL, TYPES[(seed as usize) % TYPES.len()]);
        fill(c, r, ALLOC, 0x40);
        fill(c, r, OUT, 0x10);
        fill(c, r, READER, 0x10);
        let cursor = FIX + 0x4100 + 4 * (r.next_u32() % 16);
        c.bus.write32(READER, cursor);
        seed_constants(c, r);
        c.g[A0][0] = sx(READER);
        c.g[A1][0] = sx(OUT);
    }

    /// Volume / point-object fixture: five method-table slots (first two vector reads, last three
    /// word reads) with zero, small, negative and sign-extended deltas.
    fn fixture_volume_fields(c: &mut Cpu, r: &mut Rng, seed: u32) {
        const SLOTS: [u32; 5] = [0x8, 0x28, 0x10, 0x18, 0x20];
        const DELTAS: [i16; 8] = [0, 4, -4, 0x10, -0x10, 0x3ffc, i16::MIN, 0x100];
        fill(c, r, OBJ, 0x30);
        fill(c, r, VT, 0x20);
        fill(c, r, READER, 0x10);
        for (i, slot) in SLOTS.iter().enumerate() {
            let delta = DELTAS[(seed as usize / 2 + i) % DELTAS.len()];
            c.bus.write16(VT + slot, delta as u16);
            c.bus.write32(VT + slot + 4, FAKE + 0x10 * i as u32);
        }
        c.bus.write32(OBJ + CT_VTABLE, VT);
        c.bus.write32(OBJ + CT_TYPE, r.next_u32());
        c.g[A0][0] = sx(READER);
        c.g[A1][0] = sx(OBJ);
    }

    /// Destructor fixture: random object, flags alternating odd (delete) and even (no delete).
    fn fixture_dtor(c: &mut Cpu, r: &mut Rng, seed: u32) {
        fill(c, r, OBJ, 0x20);
        let flags = if seed % 2 == 0 {
            r.next_u32() & !1
        } else {
            r.next_u32() | 1
        };
        c.g[A0][0] = sx(OBJ);
        c.g[A1][0] = sx(flags);
    }

    /// No branches: type words 0 (ellipse), 1 (box), 2 (line) and 3 (point) allocate, build and
    /// call their reader; 4 and -1 leave `out` untouched and return the type word's count.
    #[test]
    fn camera_trigger_read_bound_obj_boundary() {
        run(bound_obj_typed, 0x0017_1690, SEEDS, &fixture_bound_object);
    }

    /// Type 0 (ellipse) and 1 (box) allocate, read and sum; 2 and -1 rewind the reader cursor by
    /// the read count and return 0 without touching `out`.
    #[test]
    fn camera_trigger_read_sphere_trigger_boundary() {
        run(
            sphere_trigger_typed,
            0x0017_2e18,
            SEEDS,
            &fixture_sphere_trigger,
        );
    }

    /// Straight-line five field reads (two vector, three word), clearing the type word first;
    /// method-table pointer reread before each accessor; deltas positive, negative and extreme.
    #[test]
    fn camera_trigger_read_sphere_trigger_data_boundary() {
        run(
            sphere_trigger_data_typed,
            0x0017_2fe0,
            SEEDS,
            &fixture_volume_fields,
        );
    }

    /// Straight-line: writes type 3, calls the method-table slot at +8/+0xc on the adjusted
    /// object with zero, positive and negative deltas, then the real `Serialize_ReadVec3` call
    /// (faked here); `out` is not used.
    #[test]
    fn camera_trigger_read_point_bound_obj_boundary() {
        run(
            point_bound_obj_typed,
            0x0017_1d10,
            SEEDS,
            &fixture_volume_fields,
        );
    }

    /// Straight-line five field reads for the box volume, setting the type word to 1 first; the
    /// method-table pointer is reread before each accessor, deltas positive/negative/extreme.
    #[test]
    fn camera_trigger_read_box_trigger_data_boundary() {
        run(
            box_trigger_data_typed,
            0x0017_30d0,
            SEEDS,
            &fixture_volume_fields,
        );
    }

    /// Leaf: returns its argument, whole 64-bit register included.
    #[test]
    fn camera_bound_obj_get_position_boundary() {
        run(get_position_typed, 0x0017_6440, SEEDS, &|_, _, _| {});
    }

    /// Leaf: returns `this + 0x14` (sign-extended low word).
    #[test]
    fn camera_bound_obj_get_field14_boundary() {
        run(get_field14_typed, 0x0017_6458, SEEDS, &|_, _, _| {});
    }

    /// Leaf: returns `this + 0x18` (sign-extended low word).
    #[test]
    fn camera_bound_obj_get_scale_boundary() {
        run(get_scale_typed, 0x0017_6460, SEEDS, &|_, _, _| {});
    }

    /// Leaf: returns `this + 0xc` (sign-extended low word).
    #[test]
    fn camera_bound_obj_get_rot_x_boundary() {
        run(get_rot_x_typed, 0x0017_6448, SEEDS, &|_, _, _| {});
    }

    /// Leaf: returns `this + 0x10` (sign-extended low word).
    #[test]
    fn camera_bound_obj_get_rot_y_boundary() {
        run(get_rot_y_typed, 0x0017_6450, SEEDS, &|_, _, _| {});
    }

    /// No branches: installs vtable `0x45ca38` at `+0x10` and forwards `(this, flags)` to the
    /// chase-camera base destructor; even/odd flags and the 64-bit answer are kept.
    #[test]
    fn default_3_chase_camera_algorithm_dtor_boundary() {
        run(default3_dtor_typed, 0x0017_6da8, SEEDS, &fixture_dtor);
    }

    /// Both flag branches: even flags only store vtable `0x45bde0` (leaving it in `v0`); odd
    /// flags also call `operator delete(this)` with `a1 = 1`.
    #[test]
    fn manual_script_camera_algo_dtor_boundary() {
        run(manual_dtor_typed, 0x0017_6368, SEEDS, &fixture_dtor);
    }

    /// Both flag branches, same shape as the manual script-algorithm destructor.
    #[test]
    fn target_script_camera_algo_dtor_boundary() {
        run(target_dtor_typed, 0x0017_6398, SEEDS, &fixture_dtor);
    }

    fakes::child_callees! { no_callees: }

    /// The base destructor unwinds.
    #[test]
    fn default_3_chase_camera_algorithm_dtor_unwinds() {
        fakes::in_child(
            module_path!(),
            "default_3_chase_camera_algorithm_dtor_unwinds",
            || {
                fakes::boundary_unwinding(default3_dtor_typed, 100, &|c, seed| {
                    c.pc = 0x0017_6da8;
                    fakes::machine(c, seed, 0x17_6da8, 1);
                    no_callees();
                    c.g[A0][0] = (DATA + 0x4_0100) as u64;
                });
            },
        );
    }
}
