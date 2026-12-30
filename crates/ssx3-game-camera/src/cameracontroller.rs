//! `src/camera/cameracontroller.cpp`, native (`docs/plans/single-loop.md`, cluster n6, list
//! `list-n6-camera-cameracontroller-1`): the camera controller (`CamController`: an algorithm
//! list, a camera, a method table) and the manual controller derived from it, plus the chase
//! controller's "set algorithm immediately" entry.
//!
//! The controller stays in guest RAM where the register-level camera code reads it, through
//! named offsets: `+0x0`/`+0x4` (zeroed by the constructor), `+0x8` the `AlgorithmList*`, `+0xc`
//! (zeroed), `+0x10` the `GameCamera*` (the constructor's argument), `+0x14` the method-table
//! pointer (the base and the manual one are constants in the image), and for the manual
//! controller `+0x18`/`+0x1c` its two algorithms (manual and editor). A list is
//! `{ Node* head; int count }`, a node `{ obj (+0); ...; next (+0x14) }`; an object's method
//! table is the word at `+0x10`, a slot is `{ i16 delta; i16; fn }`.
//!
//! Calls into code that is still register-level (the allocator, the list functions, the
//! algorithm constructors, the controllers' own entry points, the virtual methods) stay `gcall`s
//! by address, so the call logs match the old bodies'. The loops over the algorithm list are
//! plain Rust walks; the per-node virtual call passes only `this` (and the rider where the
//! method takes it): the stale `a1` the old body left (the object) is not a real argument.
//!
//! Not reproduced on purpose: cycle charges, event delivery inside the list walks, frames and
//! callee-saved spills, the scratch register values.

use crate::abi::set_ret;
use crate::call::{Unwound, gcall};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt};

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. ------------------------------------------------

const SPLASH_RESET_FOR_CAMERA: u32 = 0x002f_41a8;

// --- Guest data. -------------------------------------------------------------------------------

// The controller (`CamController`).
const CC_FIELD0: u32 = 0x0;
const CC_FIELD4: u32 = 0x4;
const CC_ALGORITHMS: u32 = 0x8;
const CC_FIELD_C: u32 = 0xc;
const CC_CAMERA: u32 = 0x10;
const CC_VTABLE: u32 = 0x14;
// The manual controller's two algorithms.
const MC_MANUAL_ALGO: u32 = 0x18;
const MC_EDITOR_ALGO: u32 = 0x1c;

/// The method tables of the two controller classes (words in the image).
const CC_VTABLE_BASE: u32 = 0x0045_b938;
const CC_VTABLE_MANUAL: u32 = 0x0045_b8d8;
/// The allocation tags (`0x460000 - back`).
const ALGO_LIST_TAG: u32 = 0x0045_b220;
const MANUAL_ALGO_TAG: u32 = 0x0046_0000 - 0x4dd0;
const EDITOR_ALGO_TAG: u32 = 0x0046_0000 - 0x4dc0;
const ALLOC_FLAGS: u32 = 0x2000_0000;
/// An `AlgorithmList` is 8 bytes; a manual algorithm block is 0x40.
const ALGO_LIST_SIZE: u32 = 8;
const MC_ALGO_SIZE: u32 = 0x40;
/// The algorithm kind the manual controller selects after building.
const MANUAL_KIND: u32 = 0x51;

// List nodes: the object and the next node.
const NODE_OBJECT: u32 = 0x0;
const NODE_NEXT: u32 = 0x14;

// Objects: the method table word and the slots used here.
const OBJ_VTABLE: u32 = 0x10;
/// The deleting destructor (`{delta; fn}` at `+0x8`/`+0xc`), flags argument 3.
const VT_DTOR: u32 = 0x8;
const DTOR_FLAGS: u32 = 3;
/// A controller algorithm's `reset` (`+0x20`) and `resetForRider(rider)` (`+0x18`).
const VT_RESET: u32 = 0x20;
const VT_RESET_FOR_RIDER: u32 = 0x18;
/// `1.0f`, the blend of the immediate set.
const ONE_BITS: u32 = 0x3f80_0000;

// --- Helpers. ----------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// The method of `obj`'s table (the word at `obj + OBJ_VTABLE`) in slot `off`
/// (`{ i16 delta; i16; fn }`): the adjusted `this` and the function.
fn method(c: &mut Cpu, obj: u32, off: u32) -> (u32, u32) {
    let vt = rd32(c, obj.wrapping_add(OBJ_VTABLE));
    let delta = c.lh(vt.wrapping_add(off)) as u32;
    let func = rd32(c, vt.wrapping_add(off + 4));
    (obj.wrapping_add(delta), func)
}

/// The objects of the algorithm list `ctl + 0x8` walk: calls `each(obj)` for the head's object
/// and every following node's.
fn for_each_algorithm(
    c: &mut Cpu,
    ctl: u32,
    mut each: impl FnMut(&mut Cpu, u32) -> R<()>,
) -> R<()> {
    let list = rd32(c, ctl + CC_ALGORITHMS);
    let mut node = rd32(c, list);
    while node != 0 {
        let obj = rd32(c, node + NODE_OBJECT);
        each(c, obj)?;
        node = rd32(c, node + NODE_NEXT);
    }
    Ok(())
}

/// Reset the controller's camera: `GameCamera_ResetDefaultChase(camera)`, then the splash
/// manager's reset for it (the camera word is read again for each).
fn reset_camera(c: &mut Cpu, ctl: u32) -> R<()> {
    let cam = rd32(c, ctl + CC_CAMERA);
    crate::chase_view::call_reset_default_chase(c, cam)?;
    let cam = rd32(c, ctl + CC_CAMERA);
    gcall(c, SPLASH_RESET_FOR_CAMERA, [cam])?;
    Ok(())
}

/// Run the deleting destructor of the object `obj` (not null) with the delete flags.
fn delete_owned(c: &mut Cpu, obj: u32) -> R<()> {
    let (this, dtor) = method(c, obj, VT_DTOR);
    gcall(c, dtor, [this, DTOR_FLAGS, obj])?;
    Ok(())
}

// --- CamController. ----------------------------------------------------------------------------

/// `CamController* CamController_ctor(CamController* this, GameCamera* camera)` (0x15cba0):
/// set the method table, build the algorithm list, clear the fields. Returns `this`.
pub fn cam_controller_ctor(c: &mut Cpu, this: u32, camera: u32) -> R<u32> {
    wr32(c, this + CC_VTABLE, CC_VTABLE_BASE);
    let mem = ssx3_game_mem::allocate::call_ea_mem_alloc_named_a(
        c,
        ALGO_LIST_SIZE,
        ALGO_LIST_TAG,
        ALLOC_FLAGS,
        0,
    )?;
    let list = ssx3_game_be::bedbreward::call_algorithm_list_ctor(c, mem)?;
    wr32(c, this + CC_ALGORITHMS, list);
    wr32(c, this + CC_CAMERA, camera);
    wr32(c, this + CC_FIELD_C, 0);
    wr32(c, this + CC_FIELD0, 0);
    wr32(c, this + CC_FIELD4, 0);
    Ok(this)
}

/// `void CamController_dtor(CamController* this, int flags)` (0x15cc10): restore the base method
/// table, destroy the algorithm list, and free the object when `flags & 1`.
pub fn cam_controller_dtor(c: &mut Cpu, this: u32, flags: u32) -> R<()> {
    wr32(c, this + CC_VTABLE, CC_VTABLE_BASE);
    let list = rd32(c, this + CC_ALGORITHMS);
    if list != 0 {
        ssx3_game_be::bedbreward::call_algorithm_list_dtor(c, list, 3)?;
    }
    if flags & 1 != 0 {
        ssx3_game_mem::delete::call_builtin_delete_a(c, this)?;
    }
    Ok(())
}

/// `void CamController_Reset(CamController* this)` (0x15ccf0): reset every algorithm of the list
/// (slot `+0x20`), then the camera.
pub fn cam_controller_reset(c: &mut Cpu, this: u32) -> R<()> {
    for_each_algorithm(c, this, |c, obj| {
        let (that, func) = method(c, obj, VT_RESET);
        gcall(c, func, [that])?;
        Ok(())
    })?;
    reset_camera(c, this)
}

/// `void CamController_ResetForRider(CamController* this, int rider)` (0x15cc70): the same walk
/// with the rider-aware method (slot `+0x18`), then the camera.
pub fn cam_controller_reset_for_rider(c: &mut Cpu, this: u32, rider: u32) -> R<()> {
    for_each_algorithm(c, this, |c, obj| {
        let (that, func) = method(c, obj, VT_RESET_FOR_RIDER);
        gcall(c, func, [that, rider])?;
        Ok(())
    })?;
    reset_camera(c, this)
}

/// `void CamController_ClearAlgorithms(CamController* this)` (0x15cd60): clear the list. Leaves
/// the callee's `v0` (a tail call).
pub fn cam_controller_clear_algorithms(c: &mut Cpu, this: u32) -> R<u32> {
    let list = rd32(c, this + CC_ALGORITHMS);
    crate::cameraalgolist::call_algorithm_list_clear(c, list)
}

/// `void CamController_SetAlgorithm(CamController* this, void* algo, void* arg)` (0x15cf28):
/// clear the list and push the one algorithm with blend 1.0.
pub fn cam_controller_set_algorithm(c: &mut Cpu, this: u32, algo: u32, arg: u32) -> R<()> {
    call_cam_controller_clear_algorithms(c, this)?;
    let list = rd32(c, this + CC_ALGORITHMS);
    crate::cameraalgolist::call_algorithm_list_push(c, list, algo, arg, ONE_BITS)?;
    Ok(())
}

// --- ManualCamController. ----------------------------------------------------------------------

/// `ManualCamController* ManualCamController_ctor(this, GameCamera* camera)` (0x15cd80): build
/// the base controller, switch to the manual method table, build the manual and editor
/// algorithms and select the manual one. Returns `this`.
pub fn manual_cam_controller_ctor(c: &mut Cpu, this: u32, camera: u32) -> R<u32> {
    call_cam_controller_ctor(c, this, camera)?;
    wr32(c, this + CC_VTABLE, CC_VTABLE_MANUAL);
    wr32(c, this + CC_FIELD0, 1);
    let mem = ssx3_game_mem::allocate::call_ea_mem_alloc_named_a(
        c,
        MC_ALGO_SIZE,
        MANUAL_ALGO_TAG,
        ALLOC_FLAGS,
        0,
    )?;
    let manual = crate::camera::call_manual_cam_algo_ctor(c, mem)?;
    wr32(c, this + MC_MANUAL_ALGO, manual);
    let mem = ssx3_game_mem::allocate::call_ea_mem_alloc_named_a(
        c,
        MC_ALGO_SIZE,
        EDITOR_ALGO_TAG,
        ALLOC_FLAGS,
        0,
    )?;
    let editor = crate::camera::call_editor_cam_algo_ctor(c, mem)?;
    wr32(c, this + MC_EDITOR_ALGO, editor);
    crate::camera::call_manual_cam_controller_select_algorithm(c, this, MANUAL_KIND)?;
    Ok(this)
}

/// `void ManualCamController_dtor(this, int flags)` (0x15ce10): switch back to the manual method
/// table, destroy the manual and editor algorithms (when set) and run the base destructor.
pub fn manual_cam_controller_dtor(c: &mut Cpu, this: u32, flags: u32) -> R<()> {
    wr32(c, this + CC_VTABLE, CC_VTABLE_MANUAL);
    let manual = rd32(c, this + MC_MANUAL_ALGO);
    if manual != 0 {
        delete_owned(c, manual)?;
    }
    let editor = rd32(c, this + MC_EDITOR_ALGO);
    if editor != 0 {
        delete_owned(c, editor)?;
    }
    call_cam_controller_dtor(c, this, flags)?;
    Ok(())
}

/// `void ManualCamController_ResetForRider(this, int rider)` (0x15ce98): reset the base
/// controller for the rider and tell the manual algorithm (slot `+0x18`).
pub fn manual_cam_controller_reset_for_rider(c: &mut Cpu, this: u32, rider: u32) -> R<()> {
    call_cam_controller_reset_for_rider(c, this, rider)?;
    let algo = rd32(c, this + MC_MANUAL_ALGO);
    let (that, func) = method(c, algo, VT_RESET_FOR_RIDER);
    gcall(c, func, [that, rider])?;
    Ok(())
}

/// `void ManualCamController_Reset(this)` (0x15cee8): reset the base controller, then the manual
/// algorithm (slot `+0x20`).
pub fn manual_cam_controller_reset(c: &mut Cpu, this: u32) -> R<()> {
    call_cam_controller_reset(c, this)?;
    let algo = rd32(c, this + MC_MANUAL_ALGO);
    let (that, func) = method(c, algo, VT_RESET);
    gcall(c, func, [that])?;
    Ok(())
}

// --- The chase controller. ---------------------------------------------------------------------

/// `void ChaseCamController_SetAlgorithmImmediate(ctrl, int kind, void* ctx)` (0x15d050):
/// `SetAlgorithm(ctrl, kind, ctx, 1.0f)`.
pub fn chase_cam_controller_set_algorithm_immediate(
    c: &mut Cpu,
    ctrl: u32,
    kind: u32,
    ctx: u32,
) -> R<()> {
    crate::cameraalgorithms::call_chase_cam_controller_set_algorithm(c, ctrl, kind, ctx, ONE_BITS)?;
    Ok(())
}

// --- Adapters. ---------------------------------------------------------------------------------

/// Finish a function that made calls: put the result and the caller's return address back
/// (nothing if a callee unwound).
fn done(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// [`done`] for a function without a result.
fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_cam_controller_ctor(c: &mut Cpu) {
    adapt(c, e_cam_controller_ctor)
}

fn e_cam_controller_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(cam_controller_ctor(c, a.w(0), a.w(1))?))
}

fn a_cam_controller_dtor(c: &mut Cpu) {
    adapt(c, e_cam_controller_dtor)
}

fn e_cam_controller_dtor(c: &mut Cpu, a: &Args) -> Done {
    cam_controller_dtor(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_cam_controller_reset(c: &mut Cpu) {
    adapt(c, e_cam_controller_reset)
}

fn e_cam_controller_reset(c: &mut Cpu, a: &Args) -> Done {
    cam_controller_reset(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_manual_cam_controller_ctor(c: &mut Cpu) {
    adapt(c, e_manual_cam_controller_ctor)
}

fn e_manual_cam_controller_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(manual_cam_controller_ctor(c, a.w(0), a.w(1))?))
}

fn a_manual_cam_controller_dtor(c: &mut Cpu) {
    adapt(c, e_manual_cam_controller_dtor)
}

fn e_manual_cam_controller_dtor(c: &mut Cpu, a: &Args) -> Done {
    manual_cam_controller_dtor(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_manual_cam_controller_reset_for_rider(c: &mut Cpu) {
    adapt(c, e_manual_cam_controller_reset_for_rider)
}

fn e_manual_cam_controller_reset_for_rider(c: &mut Cpu, a: &Args) -> Done {
    manual_cam_controller_reset_for_rider(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_manual_cam_controller_reset(c: &mut Cpu) {
    adapt(c, e_manual_cam_controller_reset)
}

fn e_manual_cam_controller_reset(c: &mut Cpu, a: &Args) -> Done {
    manual_cam_controller_reset(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_cam_controller_set_algorithm(c: &mut Cpu) {
    adapt(c, e_cam_controller_set_algorithm)
}

fn e_cam_controller_set_algorithm(c: &mut Cpu, a: &Args) -> Done {
    cam_controller_set_algorithm(c, a.w(0), a.w(1), a.w(2))?;
    Ok(Out::VOID)
}

fn a_chase_cam_controller_set_algorithm_immediate(c: &mut Cpu) {
    adapt(c, e_chase_cam_controller_set_algorithm_immediate)
}

fn e_chase_cam_controller_set_algorithm_immediate(c: &mut Cpu, a: &Args) -> Done {
    chase_cam_controller_set_algorithm_immediate(c, a.w(0), a.w(1), a.w(2))?;
    Ok(Out::VOID)
}

fn a_cam_controller_reset_for_rider(c: &mut Cpu) {
    adapt(c, e_cam_controller_reset_for_rider)
}

fn e_cam_controller_reset_for_rider(c: &mut Cpu, a: &Args) -> Done {
    cam_controller_reset_for_rider(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_cam_controller_clear_algorithms(c: &mut Cpu) {
    adapt(c, e_cam_controller_clear_algorithms)
}

fn e_cam_controller_clear_algorithms(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(cam_controller_clear_algorithms(c, a.w(0))?))
}

/// The replacements of this unit: (address, adapter, name).
/// CamController_ctor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_cam_controller_ctor(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0015cba0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_cam_controller_ctor)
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
        let r = cam_controller_ctor(c, x0, x1);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// CamController_dtor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_cam_controller_dtor(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0015cc10;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_cam_controller_dtor)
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
        let r = cam_controller_dtor(c, x0, x1);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// CamController_ResetForRider called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_cam_controller_reset_for_rider(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0015cc70;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_cam_controller_reset_for_rider)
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
        let r = cam_controller_reset_for_rider(c, x0, x1);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// CamController_Reset called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_cam_controller_reset(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0015ccf0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_cam_controller_reset)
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
        let r = cam_controller_reset(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// CamController_ClearAlgorithms called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_cam_controller_clear_algorithms(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0015cd60;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_cam_controller_clear_algorithms)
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
        let r = cam_controller_clear_algorithms(c, x0);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ManualCamController_ctor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_manual_cam_controller_ctor(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0015cd80;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_manual_cam_controller_ctor)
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
        let r = manual_cam_controller_ctor(c, x0, x1);
        done(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// CamController_SetAlgorithm called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_cam_controller_set_algorithm(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0015cf28;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_cam_controller_set_algorithm)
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
        let r = cam_controller_set_algorithm(c, x0, x1, x2);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ChaseCamController_SetAlgorithmImmediate called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_chase_cam_controller_set_algorithm_immediate(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0015d050;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_chase_cam_controller_set_algorithm_immediate)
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
        let r = chase_cam_controller_set_algorithm_immediate(c, x0, x1, x2);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0015_cba0, a_cam_controller_ctor, "CamController_ctor"),
    (0x0015_cc10, a_cam_controller_dtor, "CamController_dtor"),
    (0x0015_ccf0, a_cam_controller_reset, "CamController_Reset"),
    (
        0x0015_cd80,
        a_manual_cam_controller_ctor,
        "ManualCamController_ctor",
    ),
    (
        0x0015_ce10,
        a_manual_cam_controller_dtor,
        "ManualCamController_dtor",
    ),
    (
        0x0015_ce98,
        a_manual_cam_controller_reset_for_rider,
        "ManualCamController_ResetForRider",
    ),
    (
        0x0015_cee8,
        a_manual_cam_controller_reset,
        "ManualCamController_Reset",
    ),
    (
        0x0015_cf28,
        a_cam_controller_set_algorithm,
        "CamController_SetAlgorithm",
    ),
    (
        0x0015_d050,
        a_chase_cam_controller_set_algorithm_immediate,
        "ChaseCamController_SetAlgorithmImmediate",
    ),
    (
        0x0015_cc70,
        a_cam_controller_reset_for_rider,
        "CamController_ResetForRider",
    ),
    (
        0x0015_cd60,
        a_cam_controller_clear_algorithms,
        "CamController_ClearAlgorithms",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, Rng};
    use ssx3_ee_rt::cpu::sx;

    const SEEDS: u32 = 200;
    /// The gate word of the fakes, the allocator's call counter, where the wrapper stores `v0`.
    const GATE: u32 = DATA + 0x5000;
    const MAGIC: u32 = 0xca13_0001;
    const ALLOC_N: u32 = DATA + 0x5004;
    const RES: u32 = DATA + 0x5100;
    /// The blocks the faked allocator hands out (0x100 apart).
    const NEWMEM: u32 = DATA + 0x4000;
    /// The controller, the algorithm list, the nodes (0x40 apart), the objects (0x40 apart),
    /// their method tables.
    const THIS: u32 = DATA + 0x100;
    const LIST: u32 = DATA + 0x200;
    const NODES: u32 = DATA + 0x300;
    const OBJS: u32 = DATA + 0x1000;
    const VTABLES: u32 = DATA + 0x2000;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn args(c: &mut Cpu, a: &[u32]) {
        for (i, v) in a.iter().enumerate() {
            c.g[[A0, A1, A2, A3, T0, T1, T2, T3][i]][0] = sx(*v);
        }
    }

    fn pick(r: &mut Rng, of: &[u32]) -> u32 {
        of[r.next_u32() as usize % of.len()]
    }

    /// Store `v0` after the call: the wrappers of the functions that return a value.
    macro_rules! store_v0 {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                ($f)(c);
                let v = c.g[V0][0] as u32;
                c.bus.write32(RES, v);
            }
        };
    }

    /// Boundary run: a scrambled machine at `entry`, the fakes armed, then `fix`.
    fn run(typed: fn(&mut Cpu), entry: u32, seeds: u32, fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        fakes::boundary_mapped(
            typed,
            seeds,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0xca13_0000 ^ entry as u64, 0);
                c.pc = entry;
                arm(c);
                fix(c, &mut r, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- Fake callees (gated by `GATE`: the real bodies run when it is off). --------------------

    fn answer(c: &mut Cpu, v: u32) {
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident |$c:ident| $body:expr;)*) => {
            $(
                fn $name($c: &mut Cpu) {
                    if $c.bus.read32(GATE) != MAGIC {
                        return fall_back($c);
                    }
                    let v: u32 = $body;
                    answer($c, v);
                }
            )*

            /// Hook the fakes into the override slots (once per process) and open the gate for
            /// this machine.
            fn arm(c: &mut Cpu) {
                $(hook(ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)), $name);)*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_alloc s10 OVERRIDE_00317D70 f_00317d70__generated |c| {
            let n = c.bus.read32(ALLOC_N);
            c.bus.write32(ALLOC_N, n + 1);
            NEWMEM + 0x100 * (n % 4)
        };
        fake_delete s10 OVERRIDE_00317E50 f_00317e50__generated |c| 0;
        fake_list_ctor s01 OVERRIDE_0015C930 f_0015c930__generated |c| c.g[A0][0] as u32;
        fake_list_dtor s01 OVERRIDE_0015C940 f_0015c940__generated |c| 0;
        fake_list_push s01 OVERRIDE_0015C988 f_0015c988__generated |c| 0;
        fake_list_clear s01 OVERRIDE_0015CB08 f_0015cb08__generated |c| 0;
        fake_ctl_ctor s01 OVERRIDE_0015CBA0 f_0015cba0__generated |c| c.g[A0][0] as u32;
        fake_ctl_dtor s01 OVERRIDE_0015CC10 f_0015cc10__generated |c| 0;
        fake_ctl_reset s01 OVERRIDE_0015CCF0 f_0015ccf0__generated |c| 0;
        fake_ctl_reset_rider s01 OVERRIDE_0015CC70 f_0015cc70__generated |c| 0;
        fake_ctl_clear s01 OVERRIDE_0015CD60 f_0015cd60__generated |c| 0;
        fake_manual_algo s01 OVERRIDE_0015FD08 f_0015fd08__generated |c| c.g[A0][0] as u32;
        fake_editor_algo s01 OVERRIDE_0015FFB0 f_0015ffb0__generated |c| c.g[A0][0] as u32;
        fake_select s01 OVERRIDE_0015CF80 f_0015cf80__generated |c| 0;
        fake_set_algo s01 OVERRIDE_0015D078 f_0015d078__generated |c| 0;
        fake_reset_chase s01 OVERRIDE_0015E030 f_0015e030__generated |c| 0;
        fake_splash s09 OVERRIDE_002F41A8 f_002f41a8__generated |c| 0;
    }

    /// An object at `OBJS + 0x40 * i` whose method table has `{delta, FAKE + 0x10 * i}` in each
    /// of the slots `offs` (the same fake: the call log tells slots apart by the adjusted
    /// `this`).
    fn object(c: &mut Cpu, r: &mut Rng, i: u32, offs: &[u32]) -> u32 {
        let obj = OBJS + 0x40 * i;
        let vt = VTABLES + 0x80 * i;
        for &off in offs {
            let delta = (r.next_u32() as i16 as i32 & !3) as u32;
            c.bus.write16(vt + off, delta as u16);
            c.bus.write32(vt + off + 4, fakes::FAKE + 0x10 * i);
        }
        c.bus.write32(obj + OBJ_VTABLE, vt);
        obj
    }

    /// The controller at `THIS` with an algorithm list of `n` nodes (objects with method slots
    /// `offs`) and a camera word.
    fn controller(c: &mut Cpu, r: &mut Rng, n: u32, offs: &[u32]) {
        put32(c, THIS + CC_ALGORITHMS, LIST);
        put32(c, THIS + CC_CAMERA, DATA + 0x700);
        let mut next = 0;
        for i in (0..n).rev() {
            let node = NODES + 0x40 * i;
            let obj = object(c, r, i, offs);
            put32(c, node + NODE_OBJECT, obj);
            put32(c, node + NODE_NEXT, next);
            next = node;
        }
        put32(c, LIST, next);
    }

    store_v0!(ctor_typed, a_cam_controller_ctor);

    /// Allocation, list constructor, fields; any camera word; the object starts random.
    #[test]
    fn cam_controller_ctor_boundary() {
        run(ctor_typed, 0x0015_cba0, SEEDS, &|c, r, _| {
            crate::difftest::fill(c, r, THIS, 8);
            let cam = r.next_u32();
            args(c, &[THIS, cam]);
        });
    }

    /// A list or none; flags 0..3 (the free only when bit 0 is set).
    #[test]
    fn cam_controller_dtor_boundary() {
        run(a_cam_controller_dtor, 0x0015_cc10, SEEDS, &|c, r, seed| {
            crate::difftest::fill(c, r, THIS, 8);
            put32(
                c,
                THIS + CC_ALGORITHMS,
                if seed % 3 == 0 { 0 } else { LIST },
            );
            args(c, &[THIS, seed % 4]);
        });
    }

    /// An empty list, one to three algorithms (the reset fake with an adjusted `this`).
    #[test]
    fn cam_controller_reset_boundary() {
        run(a_cam_controller_reset, 0x0015_ccf0, SEEDS, &|c, r, seed| {
            controller(c, r, seed % 4, &[VT_RESET]);
            args(c, &[THIS]);
        });
    }

    /// The same walk with the rider-aware method and a rider argument.
    #[test]
    fn cam_controller_reset_for_rider_boundary() {
        run(
            a_cam_controller_reset_for_rider,
            0x0015_cc70,
            SEEDS,
            &|c, r, seed| {
                controller(c, r, seed % 4, &[VT_RESET_FOR_RIDER]);
                let rider = pick(r, &[0, 1, 3, 0xffff_ffff]);
                args(c, &[THIS, rider]);
            },
        );
    }

    store_v0!(clear_typed, a_cam_controller_clear_algorithms);

    #[test]
    fn cam_controller_clear_algorithms_boundary() {
        run(clear_typed, 0x0015_cd60, 60, &|c, r, _| {
            let list = pick(r, &[0, LIST]);
            put32(c, THIS + CC_ALGORITHMS, list);
            args(c, &[THIS]);
        });
    }

    #[test]
    fn cam_controller_set_algorithm_boundary() {
        run(
            a_cam_controller_set_algorithm,
            0x0015_cf28,
            SEEDS,
            &|c, r, _| {
                put32(c, THIS + CC_ALGORITHMS, LIST);
                let (algo, extra) = (r.next_u32(), r.next_u32());
                args(c, &[THIS, algo, extra]);
            },
        );
    }

    store_v0!(mctor_typed, a_manual_cam_controller_ctor);

    /// Two allocations (distinct blocks by call index), two algorithm constructors, select.
    #[test]
    fn manual_cam_controller_ctor_boundary() {
        run(mctor_typed, 0x0015_cd80, SEEDS, &|c, r, _| {
            crate::difftest::fill(c, r, THIS, 8);
            let cam = r.next_u32();
            args(c, &[THIS, cam]);
        });
    }

    /// Neither, one or both algorithms set; flags 0..3.
    #[test]
    fn manual_cam_controller_dtor_boundary() {
        run(
            a_manual_cam_controller_dtor,
            0x0015_ce10,
            SEEDS,
            &|c, r, seed| {
                let manual = if seed % 3 == 0 {
                    0
                } else {
                    object(c, r, 0, &[VT_DTOR])
                };
                let editor = if seed % 4 == 0 {
                    0
                } else {
                    object(c, r, 1, &[VT_DTOR])
                };
                put32(c, THIS + MC_MANUAL_ALGO, manual);
                put32(c, THIS + MC_EDITOR_ALGO, editor);
                args(c, &[THIS, seed % 4]);
            },
        );
    }

    #[test]
    fn manual_cam_controller_reset_for_rider_boundary() {
        run(
            a_manual_cam_controller_reset_for_rider,
            0x0015_ce98,
            SEEDS,
            &|c, r, _| {
                let algo = object(c, r, 0, &[VT_RESET_FOR_RIDER]);
                put32(c, THIS + MC_MANUAL_ALGO, algo);
                let rider = pick(r, &[0, 2, 0xffff_ffff]);
                args(c, &[THIS, rider]);
            },
        );
    }

    #[test]
    fn manual_cam_controller_reset_boundary() {
        run(
            a_manual_cam_controller_reset,
            0x0015_cee8,
            SEEDS,
            &|c, r, _| {
                let algo = object(c, r, 0, &[VT_RESET]);
                put32(c, THIS + MC_MANUAL_ALGO, algo);
                args(c, &[THIS]);
            },
        );
    }

    /// The immediate set hands `1.0` in `f12` and its three arguments on.
    #[test]
    fn chase_cam_controller_set_algorithm_immediate_boundary() {
        run(
            a_chase_cam_controller_set_algorithm_immediate,
            0x0015_d050,
            60,
            &|c, r, _| {
                c.f[12] = r.edge_f32();
                let (kind, ctx) = (r.next_u32() % 0x70, DATA + 0x400);
                args(c, &[THIS, kind, ctx]);
            },
        );
    }
}
