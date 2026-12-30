//! `src/camera/trigger/cameratriggerman.cpp`, native (cluster n32, list
//! `list-n32-camera-cameratriggerman-4`): the bound object's world point, the empty hook, the
//! trigger-man reload wrappers, `CameraTriggerMan_UpdateTriggersMask2` and the trigger stack
//! clear.
//!
//! The bound object, the trigger manager and its trigger stacks stay in guest RAM where the
//! register-level code still reads them, through named offsets. Calls into code that is still
//! register-level (the trigger bounds methods, `SpatialKey_FromAABB`, `SpatialHash_*`,
//! `Math_SinCos`, the trigger-man unload/parse/reload and `UpdateTriggers`) stay `gcall`s /
//! whole-register calls by address, so the call logs match the old bodies'.
//!
//! Floats: `CameraBoundObj_GetWorldPoint` uses [`FpuF32`] in the old operation order for the
//! Rodrigues rotation matrices and [`VuF32`] lane by lane for the matrix/vector macro code, with
//! the sine / cosine outputs in lent guest memory (`scratch::lend`), read back once. `f12` is written with each angle
//! before its `Math_SinCos` call and `f12` / `f13` keep the `sin * axis.x` / `sin * axis.z`
//! products each rotation build leaves behind; the stale `f13` of one rotation reaches the next
//! call. The whole incoming `out` pointer (all 64 bits) is returned in `v0`.
//!
//! Whole 64-bit lanes: the `ReloadIf_Global`, `ReloadIf` and `UpdateTriggersMask2` wrappers
//! forward their incoming argument registers whole, and the reload's `a0` / `a1` calls keep all
//! 64 bits.
//!
//! Not reproduced on purpose: cycle charges, event delivery inside the loops, stack frames,
//! VU0 register / accumulator leftovers, FCC leftovers, the
//! return addresses of the trig calls, and the stale argument registers the old bodies leave for
//! callees that do not read them. Kernel services: none.
//!
//! `CameraTriggerMan_RemoveAllTriggers` (0x16cbe0) (n47) shares `UpdateTriggers`' owned bounds and
//! key (below): every registered trigger is taken out of the spatial hash by
//! [`remove_from_hash`] (the registered word is left set, as in the old body), then the two
//! trigger stacks, the trigger list (`CameraTriggerMan_Destroy`), both active lists and the chase
//! controller switches are reset through register-level calls by address.
//!
//! `CameraTriggerMan_UpdateTriggers` (0x16cf48): the volume's slot-6 `boundBox` virtual has two
//! possible targets, the sphere and box getters, so it dispatches to
//! `cameratriggerfactory::camera_trigger_get_bounds_value` and any other target halts with a
//! message. Not reproduced: event delivery on the loop's back edge and the stale argument
//! registers.
//!

use crate::abi::ret;
use crate::call::Unwound;
use crate::cameratriggerfactory::camera_trigger_get_bounds_value;
use crate::ps2f::{FpuF32, VuF32};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};
use ssx3_game_base::race::GameModule;
use ssx3_game_base::scratch::lend;
use ssx3_game_intersect::nash::{self, List};

type R<T> = Result<T, Unwound>;

/// Four VU lanes (x, y, z, w).
type V4 = [VuF32; 4];

// --- Guest functions still called by address. ------------------------------------------------

/// `CameraTriggerMan_Unload(man)`, `CameraTriggerMan_Parse(man, stream)`.
const CTM_UNLOAD: u32 = 0x0016_c9b0;
const CTM_PARSE: u32 = 0x0016_c228;
/// `CameraTriggerMan_Reload(man, stream)`.
const CTM_RELOAD: u32 = 0x0016_ce30;
/// `CameraTriggerMan_ReloadIf(man, file, flag)`.
const CTM_RELOAD_IF: u32 = 0x0016_cef0;
/// `CameraTriggerMan_UpdateTriggers(man, mask)`.
const CTM_UPDATE_TRIGGERS: u32 = 0x0016_cf48;
/// `CameraTriggerMan_RemoveAllTriggers(man)`.
const REMOVE_ALL_TRIGGERS: u32 = 0x0016_cbe0;
/// `CameraTriggerMan_UpdateTriggersMask2(man)`.
const CTM_UPDATE_TRIGGERS_MASK2: u32 = 0x0016_d1b8;
/// The manager's two trigger stacks and two active lists.
const CTM_STACK_A: u32 = 0x1c;
const CTM_STACK_B: u32 = 0x3c;
const CTM_ACTIVE_A: u32 = 0x14;
const CTM_ACTIVE_B: u32 = 0x18;

// --- Guest data. -------------------------------------------------------------------------------

/// The identity matrix (`t4mat_Identity`) and the three rotation axes.
const IDENTITY_MAT: u32 = 0x004f_f1a0;
const AXIS_X: u32 = 0x004f_f140;
const AXIS_Z: u32 = 0x004f_f150;
const AXIS_Y: u32 = 0x004f_f160;

/// `gCameraTriggerMan` (`D_004C5830`).
const GLOBAL_CAMERA_TRIGGER_MAN: u32 = 0x004c_5830;

// The bound object's fields (`cCTObject`: position, three angles, scale, eight local corners).
const BOUND_POS: u32 = 0x0;
const BOUND_ROT_0: u32 = 0xc;
const BOUND_ROT_1: u32 = 0x10;
const BOUND_ROT_2: u32 = 0x14;
const BOUND_SIZE: u32 = 0x18;
const BOUND_CORNERS: u32 = 0x28;
const CORNER_STRIDE: u32 = 0xc;

/// `CameraTriggerMan`: the trigger-pointer array (+0) and its count (+4).
const CTM_TRIGGERS: u32 = 0x0;
const CTM_COUNT: u32 = 0x4;
/// A trigger's spatial mask word.
const TRIGGER_MASK: u32 = 0x20;

/// `CameraTriggerStack`: the count (+0) and the last-enter-played word (+4).
const STACK_NUM_TRIGGERS: u32 = 0x0;
const STACK_LAST_ENTER_PLAYED: u32 = 0x4;

// --- CameraTriggerMan_UpdateTriggers: guest data. ---------------------------------------------

/// The two `boundBox` virtuals (slot 6) a trigger volume can have, and the value core of both.
const SPHERE_GET_BOUNDS: u32 = 0x0017_21c0;
const BOX_GET_BOUNDS: u32 = 0x0017_2840;
/// `SSXApp` is at `gp - 0x848`; `SSXApp->Game` at +0x84; the game's spatial hash (`BXNash`) at
/// +0x20.
const GP_APP: u32 = 0x848;
const APP_GAME: u32 = 0x84;
/// The trigger: game-mode mask (+4), volume (+8), space node (+0x14), registered word (+0x20).
const TRIGGER_GAME_MODE: u32 = 0x4;
const TRIGGER_VOLUME: u32 = 0x8;
const TRIGGER_SPACE_NODE: u32 = 0x14;
const TRIGGER_REGISTERED: u32 = 0x20;
/// A volume: its method table (+0x24); `boundBox` is slot 6: `this` delta (i16) at +0x30,
/// function at +0x34.
const VOLUME_VTABLE: u32 = 0x24;
const VT_BOUND_BOX: u32 = 0x30;
const VT_BOUND_BOX_FN: u32 = 0x34;

// --- Helpers. ----------------------------------------------------------------------------------

pub(crate) fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

pub(crate) fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

fn rdf(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(rd32(c, a))
}

/// A VU result as an FPU value and back.
fn vu(f: FpuF32) -> VuF32 {
    VuF32(f.0)
}

/// A quadword (`lq` / `lqc2`: the low four address bits are ignored).
fn rdq(c: &mut Cpu, a: u32) -> V4 {
    let q = c.bus.read128(a);
    [
        VuF32(q as u32),
        VuF32((q >> 32) as u32),
        VuF32((q >> 64) as u32),
        VuF32((q >> 96) as u32),
    ]
}

fn wrq(c: &mut Cpu, a: u32, v: V4) {
    let q =
        (v[0].0 as u128) | (v[1].0 as u128) << 32 | (v[2].0 as u128) << 64 | (v[3].0 as u128) << 96;
    c.bus.write128(a, q);
}

/// `mula` / `madda` / `madd` with the broadcast lanes of `v`: `rows[0] * v.x + rows[1] * v.y +
/// rows[2] * v.z + rows[3] * v.w`, lane by lane.
fn vecmat(rows: &[V4; 4], v: V4) -> V4 {
    let mut out = [VuF32::ZERO; 4];
    for (i, o) in out.iter_mut().enumerate() {
        let acc = rows[0][i] * v[0];
        let acc = VuF32::madd(acc, rows[1][i], v[1]);
        let acc = VuF32::madd(acc, rows[2][i], v[2]);
        *o = VuF32::madd(acc, rows[3][i], v[3]);
    }
    out
}

/// `m = m * rot`, each result row `vecmat(m, rot[row])`.
fn rotate_matrix(m: &[V4; 4], rot: &[V4; 4]) -> [V4; 4] {
    [
        vecmat(m, rot[0]),
        vecmat(m, rot[1]),
        vecmat(m, rot[2]),
        vecmat(m, rot[3]),
    ]
}

/// The Rodrigues matrix of an axis and `sin` / `cos`, with the `f12` / `f13` products the old
/// rotation matrix build leaves behind (`sin * ax`, `sin * az`).
struct Rotation {
    rows: [V4; 4],
    f12: FpuF32,
    f13: FpuF32,
}

fn axis_angle_rows(axis: [FpuF32; 3], sin: FpuF32, cos: FpuF32) -> Rotation {
    let [ax, ay, az] = axis;
    let t = FpuF32::ONE - cos;
    let t_ax = t * ax;
    let t_ay = t * ay;
    let t_az = t * az;
    let s_ax = sin * ax;
    let s_ay = sin * ay;
    let s_az = sin * az;
    let r00 = t_ax * ax + cos;
    let r01 = t_ay * ax - s_az;
    let r02 = t_az * ax + s_ay;
    let r10 = t_ax * ay + s_az;
    let r11 = t_ay * ay + cos;
    let r12 = t_az * ay - s_ax;
    let r20 = t_ax * az - s_ay;
    let r21 = t_ay * az + s_ax;
    let r22 = t_az * az + cos;
    let z = VuF32::ZERO;
    Rotation {
        rows: [
            [vu(r00), vu(r01), vu(r02), z],
            [vu(r10), vu(r11), vu(r12), z],
            [vu(r20), vu(r21), vu(r22), z],
            [z, z, z, VuF32::ONE],
        ],
        f12: s_ax,
        f13: s_az,
    }
}

/// One rotation step: `Math_SinCos` of the bound angle at `bound + angle_off` (its sine and
/// cosine come back through two lent guest words, read once), the axis-angle matrix about
/// `axis_addr`, and `m = m * rot`.
fn rotate_axis(c: &mut Cpu, m: &mut [V4; 4], bound: u32, angle_off: u32, axis_addr: u32) -> R<()> {
    let angle = rdf(c, bound.wrapping_add(angle_off));
    c.f[12] = angle.0;
    let (sin, cos) = lend(c, 0x10, |c, at| -> R<(FpuF32, FpuF32)> {
        ssx3_game_util::math_sincos::call_sin_cos(c, at, at.wrapping_add(4), c.f[12])?;
        Ok((rdf(c, at), rdf(c, at.wrapping_add(4))))
    })?;
    let axis = [
        rdf(c, axis_addr),
        rdf(c, axis_addr.wrapping_add(4)),
        rdf(c, axis_addr.wrapping_add(8)),
    ];
    let rot = axis_angle_rows(axis, sin, cos);
    c.f[12] = rot.f12.0;
    c.f[13] = rot.f13.0;
    *m = rotate_matrix(m, &rot.rows);
    Ok(())
}

/// Call `target` with whole 64-bit argument lanes; unspecified lanes are zeroed.
fn call_wide(c: &mut Cpu, target: u32, args: &[u64]) -> R<()> {
    icall(
        c,
        target,
        &Args::whole_zeroed(&args[..args.len().min(4)], 4),
    )?;
    Ok(())
}

// --- CameraBoundObj_GetWorldPoint (0x170d20). --------------------------------------------------

/// `void CameraBoundObj_GetWorldPoint(Vec4* out, void* src, int corner)` (0x170d20): transform
/// the bound's local corner (`src + 0x28 + corner * 12`) into world space through the matrix
/// built from the bound's translation, three axis rotations and scale, and write the 16-byte
/// result to `out`. Returns the whole incoming `out` pointer.
pub fn camera_bound_obj_get_world_point(c: &mut Cpu, out: u64, src: u32, corner: u32) -> R<u64> {
    let mut m = [
        rdq(c, IDENTITY_MAT),
        rdq(c, IDENTITY_MAT + 0x10),
        rdq(c, IDENTITY_MAT + 0x20),
        rdq(c, IDENTITY_MAT + 0x30),
    ];

    // Translation: (x, y, z, 1) from the bound's first three words.
    let translation = [
        VuF32(rd32(c, src.wrapping_add(BOUND_POS))),
        VuF32(rd32(c, src.wrapping_add(BOUND_POS + 4))),
        VuF32(rd32(c, src.wrapping_add(BOUND_POS + 8))),
        VuF32::ONE,
    ];
    m[3] = vecmat(&m, translation);

    rotate_axis(c, &mut m, src, BOUND_ROT_1, AXIS_X)?;
    rotate_axis(c, &mut m, src, BOUND_ROT_2, AXIS_Z)?;
    rotate_axis(c, &mut m, src, BOUND_ROT_0, AXIS_Y)?;

    // Scale: (sx, sy, sz, 1) multiplies the matrix columns.
    let scale = [
        VuF32(rd32(c, src.wrapping_add(BOUND_SIZE))),
        VuF32(rd32(c, src.wrapping_add(BOUND_SIZE + 4))),
        VuF32(rd32(c, src.wrapping_add(BOUND_SIZE + 8))),
        VuF32::ONE,
    ];
    for (i, row) in m.iter_mut().enumerate() {
        let s = scale[i];
        for lane in row.iter_mut() {
            *lane = *lane * s;
        }
    }

    // Transform the selected local corner (x, y, z, 1) and write the result to `out`.
    let corner_addr = src
        .wrapping_add(BOUND_CORNERS)
        .wrapping_add(corner.wrapping_mul(CORNER_STRIDE));
    let local = [
        VuF32(rd32(c, corner_addr)),
        VuF32(rd32(c, corner_addr.wrapping_add(4))),
        VuF32(rd32(c, corner_addr.wrapping_add(8))),
        VuF32::ONE,
    ];
    let world = vecmat(&m, local);
    wrq(c, out as u32, world);
    Ok(out)
}

// --- CameraTriggerMan_EmptyHook (0x16ca10). ---------------------------------------------------

/// `void CameraTriggerMan_EmptyHook()` (0x16ca10): does nothing.
pub fn camera_trigger_man_empty_hook() {}

// --- CameraTriggerMan_Reload (0x16ce30). ------------------------------------------------------

/// `void CameraTriggerMan_Reload(CameraTriggerMan* man, void* stream)` (0x16ce30): unload the
/// manager, parse the stream, clear the spatial mask (`+0x20`) of every trigger in the new
/// array, then `UpdateTriggersMask2(man)`. The trigger array pointer and count are re-read on
/// every loop iteration as in the old body.
pub fn camera_trigger_man_reload(c: &mut Cpu, man: u64, stream: u64) -> R<()> {
    call_wide(c, CTM_UNLOAD, &[man, stream])?;
    call_wide(c, CTM_PARSE, &[man, stream])?;
    let man32 = man as u32;
    let count = c.lw(man32.wrapping_add(CTM_COUNT)) as i64;
    if count > 0 {
        let mut i: u64 = 0;
        let mut array = rd32(c, man32.wrapping_add(CTM_TRIGGERS));
        loop {
            let offset = (i as u32) << 2;
            i = sx((i as u32).wrapping_add(1));
            let at = offset.wrapping_add(array);
            let trigger = rd32(c, at);
            wr32(c, trigger.wrapping_add(TRIGGER_MASK), 0);
            let count = c.lw(man32.wrapping_add(CTM_COUNT)) as i64;
            if !((i as i64) < count) {
                break;
            }
            array = rd32(c, man32.wrapping_add(CTM_TRIGGERS));
        }
    }
    call_wide(c, CTM_UPDATE_TRIGGERS_MASK2, &[man, 0])?;
    Ok(())
}

// --- CameraTriggerMan_ReloadIf_Global (0x16cec8). ---------------------------------------------

/// `void CameraTriggerMan_ReloadIf_Global(void* file, int flag)` (0x16cec8):
/// `CameraTriggerMan_ReloadIf(&gCameraTriggerMan, file, flag)`, forwarding both arguments
/// whole.
pub fn camera_trigger_man_reload_if_global(c: &mut Cpu, file: u64, flag: u64) -> R<()> {
    call_wide(
        c,
        CTM_RELOAD_IF,
        &[GLOBAL_CAMERA_TRIGGER_MAN as u64, file, flag],
    )?;
    Ok(())
}

// --- CameraTriggerMan_ReloadIf (0x16cef0). ----------------------------------------------------

/// `void CameraTriggerMan_ReloadIf(CameraTriggerMan* man, void* file, int flag)` (0x16cef0):
/// `CameraTriggerMan_Reload(man, flag)` when the whole 64-bit `flag` (`a2`) is non-zero.
pub fn camera_trigger_man_reload_if(c: &mut Cpu, man: u64, flag: u64) -> R<()> {
    if flag == 0 {
        return Ok(());
    }
    call_wide(c, CTM_RELOAD, &[man, flag, flag])?;
    Ok(())
}

// --- CameraTriggerMan_UpdateTriggersMask2 (0x16d1b8). -----------------------------------------

/// `void CameraTriggerMan_UpdateTriggersMask2(CameraTriggerMan* man)` (0x16d1b8):
/// `CameraTriggerMan_UpdateTriggers(man, 2)`, forwarding `man` whole.
pub fn camera_trigger_man_update_triggers_mask2(c: &mut Cpu, man: u64) -> R<()> {
    call_wide(c, CTM_UPDATE_TRIGGERS, &[man, 2])?;
    Ok(())
}

// --- CameraTriggerMan_UpdateTriggers (0x16cf48). ----------------------------------------------

/// The trigger's volume bounds as eight words `(min xyz, 1.0, max xyz, 1.0)`, and the game's
/// spatial hash. The volume's `boundBox` virtual (slot 6) has exactly two targets: the vtables
/// in `orig/SLUS_207.72` are `cCTVolumeEllipse_vtbl` (0x45c350, slot 6 =
/// `CameraSphereTrigger_GetBounds` 0x1721c0), `cCTVolumeBox_vtbl` (0x45c300, slot 6 =
/// `CameraBoxTrigger_GetBounds` 0x172840) and the abstract `cCTVolume_vtbl` (0x45c3a0, an empty
/// stub at 0x411530; nothing constructs it), and the trigger factory builds only the first two.
/// Both known targets are the same body, [`camera_trigger_get_bounds_value`], so the virtual call
/// is a direct call of the core; any other target is not data this port knows and halts.
pub(crate) fn trigger_bounds(c: &mut Cpu, trigger: u32, owner: (u32, &str)) -> R<(u32, [u32; 8])> {
    let volume = rd32(c, trigger.wrapping_add(TRIGGER_VOLUME));
    let gp = c.g[GP][0] as u32;
    let app = rd32(c, gp.wrapping_sub(GP_APP));
    let vt = rd32(c, volume.wrapping_add(VOLUME_VTABLE));
    let game = rd32(c, app.wrapping_add(APP_GAME));
    let delta = c.lh(vt.wrapping_add(VT_BOUND_BOX)) as u32;
    let target = rd32(c, vt.wrapping_add(VT_BOUND_BOX_FN));
    let hash = c.read_object::<GameModule, _>(game, |g| g.nash);
    if target != SPHERE_GET_BOUNDS && target != BOX_GET_BOUNDS {
        (c.hooks.fatal)(
            c,
            owner.0,
            &format!(
                "{}: trigger {trigger:#x} has a volume whose boundBox is {target:#x}, not a sphere or box getter",
                owner.1
            ),
        );
        return Err(Unwound);
    }
    let bounds = camera_trigger_get_bounds_value(c, volume.wrapping_add(delta))?;
    Ok((hash, bounds))
}

/// Register a trigger: mark it, key its volume's bounds and `SpatialHash_Insert` its space node.
fn register_trigger(c: &mut Cpu, trigger: u32) -> R<()> {
    wr32(c, trigger.wrapping_add(TRIGGER_REGISTERED), trigger);
    let item = trigger.wrapping_add(TRIGGER_SPACE_NODE);
    let (hash, bounds) = trigger_bounds(c, trigger, OWNER_UPDATE_TRIGGERS)?;
    let [x0, y0, z0, _, x1, y1, z1, _] = bounds;
    nash::insert(c, hash, List::Others, sx(item), [x0, y0, z0], [x1, y1, z1])
}

/// The owner a bounds halt names: `UpdateTriggers`.
const OWNER_UPDATE_TRIGGERS: (u32, &str) = (CTM_UPDATE_TRIGGERS, "CameraTriggerMan_UpdateTriggers");
/// The owner a bounds halt names: `RemoveAllTriggers`.
const OWNER_REMOVE_ALL: (u32, &str) = (REMOVE_ALL_TRIGGERS, "CameraTriggerMan_RemoveAllTriggers");

/// Take a trigger's space node out of the game's spatial hash. The trigger's own registered word is
/// not touched.
pub(crate) fn remove_from_hash(c: &mut Cpu, trigger: u32, owner: (u32, &str)) -> R<()> {
    let item = trigger.wrapping_add(TRIGGER_SPACE_NODE);
    let (hash, bounds) = trigger_bounds(c, trigger, owner)?;
    let [x0, y0, z0, _, x1, y1, z1, _] = bounds;
    nash::remove(c, hash, List::Others, sx(item), [x0, y0, z0], [x1, y1, z1])
}

/// Unregister a trigger: [`remove_from_hash`], then clear the registered word.
fn unregister_trigger(c: &mut Cpu, trigger: u32) -> R<()> {
    remove_from_hash(c, trigger, OWNER_UPDATE_TRIGGERS)?;
    wr32(c, trigger.wrapping_add(TRIGGER_REGISTERED), 0);
    Ok(())
}

/// `void CameraTriggerMan_RemoveAllTriggers(CameraTriggerMan* man)` (0x16cbe0): walk the trigger
/// list (array at +0, count at +4, both re-read every round) and take every registered trigger
/// (word `+0x20` set) out of the spatial hash ([`remove_from_hash`]; the registered word stays
/// set). Then clear both trigger stacks (`man + 0x1c`, `man + 0x3c`), destroy the list
/// (`CameraTriggerMan_Destroy`), clear both active lists (`man + 0x14`, `man + 0x18`) and reset
/// the chase controller switches, all register-level calls by address. Not reproduced: event
/// delivery on the loop's back edge.
pub fn camera_trigger_man_remove_all_triggers(c: &mut Cpu, man: u32) -> R<()> {
    let mut i: i32 = 0;
    while (i as i64) < (c.lw(man.wrapping_add(CTM_COUNT)) as i64) {
        let array = rd32(c, man.wrapping_add(CTM_TRIGGERS));
        let trigger = rd32(c, array.wrapping_add((i as u32) << 2));
        if rd32(c, trigger.wrapping_add(TRIGGER_REGISTERED)) != 0 {
            remove_from_hash(c, trigger, OWNER_REMOVE_ALL)?;
        }
        i = i.wrapping_add(1);
    }
    call_camera_trigger_stack_clear(c, man.wrapping_add(CTM_STACK_A))?;
    call_camera_trigger_stack_clear(c, man.wrapping_add(CTM_STACK_B))?;
    crate::cameratriggerlist::call_camera_trigger_man_destroy(c, man)?;
    crate::triggeralgorithms::call_active_camera_trigger_list_clear(
        c,
        man.wrapping_add(CTM_ACTIVE_A),
    )?;
    crate::triggeralgorithms::call_active_camera_trigger_list_clear(
        c,
        man.wrapping_add(CTM_ACTIVE_B),
    )?;
    // The old body leaves the second list's address in `a0` for this argument-less callee.
    crate::camera::call_game_camera_reset_all_chase_controllers(c)?;
    Ok(())
}

/// `void CameraTriggerMan_UpdateTriggers(CameraTriggerMan* man, uint mask)` (0x16cf48): walk the
/// trigger list (array at +0, count at +4, both re-read every round). A trigger whose game-mode
/// word, sign-extended, shares a bit with the whole 64-bit `mask` is registered in the game's
/// spatial hash if it is not yet ([`register_trigger`]); one that does not share a bit is
/// removed if it is registered ([`unregister_trigger`]).
///
/// The volume's bounds come from [`camera_trigger_get_bounds_value`] as a Rust value, the key
/// from `spatial_key_from_aabb_value`; the key is lent to `SpatialHash_Insert` / `Remove` in a
/// scratch buffer. Not reproduced: event delivery on the loop's back edge.
pub fn camera_trigger_man_update_triggers(c: &mut Cpu, man: u32, mask: u64) -> R<()> {
    let mut i: i32 = 0;
    while (i as i64) < (c.lw(man.wrapping_add(CTM_COUNT)) as i64) {
        let array = rd32(c, man.wrapping_add(CTM_TRIGGERS));
        let trigger = rd32(c, array.wrapping_add((i as u32) << 2));
        let game_mode = sx(rd32(c, trigger.wrapping_add(TRIGGER_GAME_MODE)));
        let registered = rd32(c, trigger.wrapping_add(TRIGGER_REGISTERED)) != 0;
        if game_mode & mask != 0 {
            if !registered {
                register_trigger(c, trigger)?;
            }
        } else if registered {
            unregister_trigger(c, trigger)?;
        }
        i = i.wrapping_add(1);
    }
    Ok(())
}

// --- CameraTriggerStack_Clear (0x16d200). -----------------------------------------------------

/// `void CameraTriggerStack_Clear(CameraTriggerStack* stack)` (0x16d200): zero the count (+0)
/// and last-enter-played (+4) words.
pub fn camera_trigger_stack_clear(c: &mut Cpu, stack: u32) {
    wr32(c, stack.wrapping_add(STACK_LAST_ENTER_PLAYED), 0);
    wr32(c, stack.wrapping_add(STACK_NUM_TRIGGERS), 0);
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_camera_bound_obj_get_world_point(c: &mut Cpu) {
    adapt(c, e_camera_bound_obj_get_world_point)
}

fn e_camera_bound_obj_get_world_point(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(camera_bound_obj_get_world_point(
        c,
        a.d(0),
        a.w(1),
        a.w(2),
    )?))
}

fn a_camera_trigger_man_empty_hook(c: &mut Cpu) {
    camera_trigger_man_empty_hook();
    ret(c);
}

fn a_camera_trigger_man_reload(c: &mut Cpu) {
    adapt(c, e_camera_trigger_man_reload)
}

fn e_camera_trigger_man_reload(c: &mut Cpu, a: &Args) -> Done {
    camera_trigger_man_reload(c, a.d(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_camera_trigger_man_reload_if_global(c: &mut Cpu) {
    adapt(c, e_camera_trigger_man_reload_if_global)
}

fn e_camera_trigger_man_reload_if_global(c: &mut Cpu, a: &Args) -> Done {
    camera_trigger_man_reload_if_global(c, a.d(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_camera_trigger_man_reload_if(c: &mut Cpu) {
    adapt(c, e_camera_trigger_man_reload_if)
}

fn e_camera_trigger_man_reload_if(c: &mut Cpu, a: &Args) -> Done {
    camera_trigger_man_reload_if(c, a.d(0), a.d(2))?;
    Ok(Out::VOID)
}

fn a_camera_trigger_man_update_triggers_mask2(c: &mut Cpu) {
    adapt(c, e_camera_trigger_man_update_triggers_mask2)
}

fn e_camera_trigger_man_update_triggers_mask2(c: &mut Cpu, a: &Args) -> Done {
    camera_trigger_man_update_triggers_mask2(c, a.d(0))?;
    Ok(Out::VOID)
}

fn a_camera_trigger_man_update_triggers(c: &mut Cpu) {
    adapt(c, e_camera_trigger_man_update_triggers)
}

fn e_camera_trigger_man_update_triggers(c: &mut Cpu, a: &Args) -> Done {
    camera_trigger_man_update_triggers(c, a.w(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_camera_trigger_man_remove_all_triggers(c: &mut Cpu) {
    adapt(c, e_camera_trigger_man_remove_all_triggers)
}

fn e_camera_trigger_man_remove_all_triggers(c: &mut Cpu, a: &Args) -> Done {
    camera_trigger_man_remove_all_triggers(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_camera_trigger_stack_clear(c: &mut Cpu) {
    adapt(c, e_camera_trigger_stack_clear)
}

fn e_camera_trigger_stack_clear(c: &mut Cpu, a: &Args) -> Done {
    camera_trigger_stack_clear(c, a.w(0));
    Ok(Out::VOID)
}

/// The replacements of this unit: (address, adapter, name).
/// CameraTriggerMan_UpdateTriggers called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_camera_trigger_man_update_triggers(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0016cf48;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_camera_trigger_man_update_triggers)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [x0 as u64, ssx3_ee_rt::cpu::sx(x1), 0, 0, 0, 0, 0, 0],
    );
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
        let r = camera_trigger_man_update_triggers(c, x0, ssx3_ee_rt::cpu::sx(x1));
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// CameraTriggerStack_Clear called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_camera_trigger_stack_clear(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0016d200;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_camera_trigger_stack_clear)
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
        camera_trigger_stack_clear(c, x0);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// CameraTriggerMan_RemoveAllTriggers called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_camera_trigger_man_remove_all_triggers(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0016cbe0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_camera_trigger_man_remove_all_triggers)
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
        let r = camera_trigger_man_remove_all_triggers(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// CameraTriggerMan_UpdateTriggersMask2 called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_camera_trigger_man_update_triggers_mask2(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0016d1b8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_camera_trigger_man_update_triggers_mask2)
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
        let r = camera_trigger_man_update_triggers_mask2(c, ssx3_ee_rt::cpu::sx(x0));
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// CameraBoundObj_GetWorldPoint called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_camera_bound_obj_get_world_point(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00170d20;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_camera_bound_obj_get_world_point)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [ssx3_ee_rt::cpu::sx(x0), x1 as u64, x2 as u64, 0, 0, 0, 0, 0],
    );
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
        let r = camera_bound_obj_get_world_point(c, ssx3_ee_rt::cpu::sx(x0), x1, x2);
        done_u64(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// CameraTriggerMan_EmptyHook called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_camera_trigger_man_empty_hook(
    c: &mut Cpu,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0016ca10;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_camera_trigger_man_empty_hook)
    {
        return ssx3_game_base::call::gcall(c, AT, []);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [0, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        camera_trigger_man_empty_hook();
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0017_0d20,
        a_camera_bound_obj_get_world_point,
        "CameraBoundObj_GetWorldPoint",
    ),
    (
        0x0016_ca10,
        a_camera_trigger_man_empty_hook,
        "CameraTriggerMan_EmptyHook",
    ),
    (
        0x0016_ce30,
        a_camera_trigger_man_reload,
        "CameraTriggerMan_Reload",
    ),
    (
        0x0016_cec8,
        a_camera_trigger_man_reload_if_global,
        "CameraTriggerMan_ReloadIf_Global",
    ),
    (
        0x0016_cef0,
        a_camera_trigger_man_reload_if,
        "CameraTriggerMan_ReloadIf",
    ),
    (
        0x0016_d1b8,
        a_camera_trigger_man_update_triggers_mask2,
        "CameraTriggerMan_UpdateTriggersMask2",
    ),
    (
        0x0016_d200,
        a_camera_trigger_stack_clear,
        "CameraTriggerStack_Clear",
    ),
    (
        0x0016_cf48,
        a_camera_trigger_man_update_triggers,
        "CameraTriggerMan_UpdateTriggers",
    ),
    (
        0x0016_cbe0,
        a_camera_trigger_man_remove_all_triggers,
        "CameraTriggerMan_RemoveAllTriggers",
    ),
];

/// The typed functions written but not installed yet (the boundary tests run them; the
/// orchestrator moves a row to [`TYPED`] once the gate passes).
#[cfg(test)]
pub const CANDIDATES: &[(u32, GuestFn, &str)] = &[];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, Rng, put_vec};
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, V0};

    const SEEDS: u32 = 96;
    /// This module's gate word and magic (`target/gate/native/n32/gates.tsv` row
    /// `cameratriggerman_4`).
    const GATE: u32 = DATA + 0x48a0;
    const MAGIC: u32 = 0x5e32_001b;
    /// Private fixture range: `DATA + 0x174_0000 .. DATA + 0x178_0000`.
    const FIX: u32 = DATA + 0x174_0000;
    /// Both sides store their `v0` here after the call.
    const RESULT: u32 = FIX;

    const WORLD_SRC: u32 = FIX + 0x100;
    const WORLD_OUT: u32 = FIX + 0x300;

    const RELOAD_MAN: u32 = FIX + 0x1000;
    const RELOAD_ARRAY: u32 = FIX + 0x1100;
    const RELOAD_TRIGGERS: u32 = FIX + 0x1400;
    const RELOAD_STREAM: u32 = FIX + 0x2000;

    const ENTRY_WORLD_POINT: u32 = 0x0017_0d20;
    const ENTRY_EMPTY_HOOK: u32 = 0x0016_ca10;
    const ENTRY_RELOAD: u32 = 0x0016_ce30;
    const ENTRY_RELOAD_IF_GLOBAL: u32 = 0x0016_cec8;
    const ENTRY_RELOAD_IF: u32 = 0x0016_cef0;
    const ENTRY_MASK2: u32 = 0x0016_d1b8;
    const ENTRY_STACK_CLEAR: u32 = 0x0016_d200;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn answer(c: &mut Cpu, v: u32) {
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    fn rf(r: &mut Rng) -> u32 {
        const V: [f32; 12] = [
            0.0, 0.5, 1.0, -1.0, 2.0, 100.0, -50.0, 0.25, 3.5, 300.0, 0.0078125, 127.0,
        ];
        V[(r.next_u32() as usize) % V.len()].to_bits()
    }

    fn store_v0(c: &mut Cpu) {
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    /// Gated fakes: with the gate off the real generated bodies run.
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

            /// Hook the fakes into the override slots (once per process) and open the gate.
            fn arm(c: &mut Cpu) {
                $(hook(ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)), $name);)*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_math_sin_cos s10 OVERRIDE_0031BE50 f_0031be50__generated |c| {
            let x = FpuF32(c.f[12]);
            let sin = x * FpuF32(0x3f00_0000);
            let cos = x * FpuF32(0x3f00_0000) + FpuF32(0x3e80_0000);
            let s = c.g[A0][0] as u32;
            let co = c.g[A1][0] as u32;
            c.bus.write32(s, sin.0);
            c.bus.write32(co, cos.0);
            answer(c, 0)
        };
        fake_ctm_unload s02 OVERRIDE_0016C9B0 f_0016c9b0__generated |c| answer(c, 0);
        fake_ctm_parse s02 OVERRIDE_0016C228 f_0016c228__generated |c| answer(c, 0);
        fake_ctm_reload s02 OVERRIDE_0016CE30 f_0016ce30__generated |c| answer(c, 0);
        fake_ctm_reload_if s02 OVERRIDE_0016CEF0 f_0016cef0__generated |c| answer(c, 0);
        fake_ctm_update_triggers s02 OVERRIDE_0016CF48 f_0016cf48__generated |c| answer(c, 0);
        fake_ctm_update_mask2 s02 OVERRIDE_0016D1B8 f_0016d1b8__generated |c| answer(c, 0);
        // UpdateTriggers: the bounds getters run real code, but their own entry is not compared
        // (the typed side calls the value core in Rust; the `Vec3_MaxComponent` call inside is).
        fake_sphere_bounds s02 OVERRIDE_001721C0 f_001721c0__generated |c| {
            let _ = ssx3_ee_rt::prof::trace::pop_last();
            ssx3_game_base::difftest::fakes::deleted_body(c)
        };
        fake_box_bounds s02 OVERRIDE_00172840 f_00172840__generated |c| {
            let _ = ssx3_ee_rt::prof::trace::pop_last();
            ssx3_game_base::difftest::fakes::deleted_body(c)
        };
        fake_key s10 OVERRIDE_00328F28 f_00328f28__generated |c| {
            fakes::fold(c, ssx3_game_base::difftest::fakes::deleted_body)
        };
        fake_hash_insert s10 OVERRIDE_00328C20 f_00328c20__generated |c| {
            log_hash_call(c, false);
            answer(c, 0)
        };
        fake_hash_remove s10 OVERRIDE_003284B8 f_003284b8__generated |c| {
            log_hash_call(c, true);
            answer(c, 0)
        };
        fake_delete s10 OVERRIDE_00317E50 f_00317e50__generated |c| answer(c, 0);
        // RemoveAllTriggers' tail: stack clears, the list destroy, the active lists and the chase
        // switches answer 0 (the stack clear writes its two words, as the body does).
        fake_stack_clear s02 OVERRIDE_0016D200 f_0016d200__generated |c| {
            let p = c.g[A0][0] as u32;
            c.bus.write32(p, 0);
            c.bus.write32(p.wrapping_add(4), 0);
            answer(c, 0)
        };
        fake_ctm_destroy s02 OVERRIDE_0016C098 f_0016c098__generated |c| answer(c, 0);
        fake_active_clear s02 OVERRIDE_0016C628 f_0016c628__generated |c| answer(c, 0);
        fake_reset_switches s01 OVERRIDE_0015DC18 f_0015dc18__generated |c| answer(c, 0);
    }

    fn run(typed: fn(&mut Cpu), entry: u32, fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        fakes::boundary_mapped(
            typed,
            SEEDS,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
                c.pc = entry;
                fix(c, &mut r, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- CameraBoundObj_GetWorldPoint ----------------------------------------------------------

    fn typed_world_point(c: &mut Cpu) {
        a_camera_bound_obj_get_world_point(c);
        store_v0(c);
    }

    /// Random identity rows, random axes (so every `f13` carry is nonzero), random bound fields
    /// (position, angles, scale, eight corners), a random output quad, random incoming `f12` /
    /// `f13`, and a corner index cycling through 0..7. `a0` carries a noncanonical high word to
    /// check the whole 64-bit return; `a1` is the bound.
    fn world_point_fixture(c: &mut Cpu, r: &mut Rng, seed: u32) {
        arm(c);
        for i in 0..4u32 {
            put_vec(c, IDENTITY_MAT + 0x10 * i, [rf(r), rf(r), rf(r), rf(r)]);
        }
        for base in [AXIS_X, AXIS_Z, AXIS_Y] {
            for i in 0..4u32 {
                put32(c, base + 4 * i, rf(r));
            }
        }
        for i in 0..(0x88 / 4u32) {
            put32(c, WORLD_SRC + 4 * i, rf(r));
        }
        for i in 0..4u32 {
            put32(c, WORLD_OUT + 4 * i, rf(r));
        }
        c.f[12] = rf(r);
        c.f[13] = rf(r);
        c.g[A0][0] = ((seed as u64 + 1) << 32) | WORLD_OUT as u64;
        c.g[A1][0] = sx(WORLD_SRC);
        c.g[A2][0] = sx(seed % 8);
    }

    /// `CameraBoundObj_GetWorldPoint` against the generated body.
    ///
    /// Straight-line: translation, the three `Math_SinCos` rotations about `0x4ff140`,
    /// `0x4ff150` and `0x4ff160` (each rotation leaves `f12` / `f13` for the next call), the
    /// non-uniform scale, and the corner transform for all eight corner indices. Branches
    /// reached: none. Unreached: the unwind checks after the three trig calls (the fake always
    /// returns).
    #[test]
    fn camera_bound_obj_get_world_point_boundary() {
        run(typed_world_point, ENTRY_WORLD_POINT, &|c, r, seed| {
            world_point_fixture(c, r, seed)
        });
    }

    // --- CameraTriggerMan_EmptyHook ------------------------------------------------------------

    fn typed_empty_hook(c: &mut Cpu) {
        a_camera_trigger_man_empty_hook(c);
        store_v0(c);
    }

    fn empty_hook_fixture(c: &mut Cpu, _r: &mut Rng, _seed: u32) {
        arm(c);
    }

    /// `CameraTriggerMan_EmptyHook` against the generated body.
    ///
    /// Leaf: only returns to the caller's `ra`; `v0` and RAM are unchanged. Branches reached:
    /// none. Unreached: none.
    #[test]
    fn camera_trigger_man_empty_hook_boundary() {
        run(typed_empty_hook, ENTRY_EMPTY_HOOK, &|c, r, seed| {
            empty_hook_fixture(c, r, seed)
        });
    }

    // --- CameraTriggerMan_Reload ---------------------------------------------------------------

    fn typed_reload(c: &mut Cpu) {
        a_camera_trigger_man_reload(c);
        store_v0(c);
    }

    /// Manager count zero, negative or 1..4; the array pointer and trigger masks are seeded.
    fn reload_fixture(c: &mut Cpu, r: &mut Rng, seed: u32) {
        arm(c);
        let count = match seed % 6 {
            0 => 0u32,
            1 => 0xffff_fffeu32,
            k => k - 1,
        };
        put32(c, RELOAD_MAN, RELOAD_ARRAY);
        put32(c, RELOAD_MAN + CTM_COUNT, count);
        for i in 0..4u32 {
            let trigger = RELOAD_TRIGGERS + 0x40 * i;
            put32(c, RELOAD_ARRAY + 4 * i, trigger);
            put32(c, trigger + TRIGGER_MASK, r.next_u32() | 1);
        }
        c.g[A0][0] = ((seed as u64 + 1) << 32) | RELOAD_MAN as u64;
        c.g[A1][0] = ((seed as u64 + 2) << 32) | RELOAD_STREAM as u64;
    }

    /// `CameraTriggerMan_Reload` against the generated body.
    ///
    /// Branches reached: count zero and negative (no mask loop, straight to
    /// `UpdateTriggersMask2`) and counts 1..4 (one mask store per trigger, re-reading the count
    /// and array pointer each iteration); `Unload`, `Parse` and `UpdateTriggersMask2` are gated
    /// fakes. Unreached: unwinds out of the three calls (the fakes always return).
    #[test]
    fn camera_trigger_man_reload_boundary() {
        run(typed_reload, ENTRY_RELOAD, &|c, r, seed| {
            reload_fixture(c, r, seed)
        });
    }

    // --- CameraTriggerMan_ReloadIf_Global ------------------------------------------------------

    fn typed_reload_if_global(c: &mut Cpu) {
        a_camera_trigger_man_reload_if_global(c);
        store_v0(c);
    }

    /// Noncanonical full-width `file` and `flag`, including flag zero, low-only, high-only and
    /// all-ones values.
    fn reload_if_global_fixture(c: &mut Cpu, r: &mut Rng, seed: u32) {
        arm(c);
        let file = match seed % 4 {
            0 => (seed as u64 + 1) << 32,
            1 => 1 + seed as u64,
            _ => ((seed as u64 + 1) << 32) | (0x1234_0000 + seed as u64),
        };
        let flag = match seed % 6 {
            0 => 0u64,
            1 => 1u64,
            2 => 1u64 << 32,
            3 => 0xffff_ffff_ffff_ffffu64,
            4 => 0x8000_0000u64,
            _ => r.next_u32() as u64,
        };
        c.g[A0][0] = file;
        c.g[A1][0] = flag;
    }

    /// `CameraTriggerMan_ReloadIf_Global` against the generated body.
    ///
    /// Branches reached: none (straight-line wrapper); the gated `ReloadIf` fake records the
    /// forwarded whole-width manager, file and flag arguments. Unreached: an unwind out of the
    /// call (the fake always returns).
    #[test]
    fn camera_trigger_man_reload_if_global_boundary() {
        run(
            typed_reload_if_global,
            ENTRY_RELOAD_IF_GLOBAL,
            &|c, r, seed| reload_if_global_fixture(c, r, seed),
        );
    }

    // --- CameraTriggerMan_ReloadIf -------------------------------------------------------------

    fn typed_reload_if(c: &mut Cpu) {
        a_camera_trigger_man_reload_if(c);
        store_v0(c);
    }

    /// Whole 64-bit `flag` in `a2`: zero (no call), low-only, high-only, all-ones, sign bit and
    /// random; noncanonical `man`; ignored `file`.
    fn reload_if_fixture(c: &mut Cpu, r: &mut Rng, seed: u32) {
        arm(c);
        let man = ((seed as u64 + 1) << 32) | (FIX + 0x300) as u64;
        let flag = match seed % 6 {
            0 => 0u64,
            1 => 1u64,
            2 => 1u64 << 32,
            3 => 0xffff_ffff_ffff_ffffu64,
            4 => 0x8000_0000u64,
            _ => r.next_u32() as u64,
        };
        c.g[A0][0] = man;
        c.g[A1][0] = r.next_u32() as u64;
        c.g[A2][0] = flag;
    }

    /// `CameraTriggerMan_ReloadIf` against the generated body.
    ///
    /// Branches reached: both arms of the whole 64-bit `flag == 0` test (no call when zero,
    /// gated `Reload` fake when non-zero, including high-word-only non-zero). Unreached: an
    /// unwind out of `Reload` (the fake always returns).
    #[test]
    fn camera_trigger_man_reload_if_boundary() {
        run(typed_reload_if, ENTRY_RELOAD_IF, &|c, r, seed| {
            reload_if_fixture(c, r, seed)
        });
    }

    // --- CameraTriggerMan_UpdateTriggersMask2 --------------------------------------------------

    fn typed_mask2(c: &mut Cpu) {
        a_camera_trigger_man_update_triggers_mask2(c);
        store_v0(c);
    }

    /// Noncanonical whole-width `man`.
    fn mask2_fixture(c: &mut Cpu, _r: &mut Rng, seed: u32) {
        arm(c);
        c.g[A0][0] = ((seed as u64 + 1) << 32) | (FIX + 0x400) as u64;
    }

    /// `CameraTriggerMan_UpdateTriggersMask2` against the generated body.
    ///
    /// Branches reached: none (straight-line wrapper); the gated `UpdateTriggers` fake records
    /// the whole-width manager and mask 2. Unreached: an unwind out of the call (the fake always
    /// returns).
    #[test]
    fn camera_trigger_man_update_triggers_mask2_boundary() {
        run(typed_mask2, ENTRY_MASK2, &|c, r, seed| {
            mask2_fixture(c, r, seed)
        });
    }

    // --- CameraTriggerStack_Clear --------------------------------------------------------------

    fn typed_stack_clear(c: &mut Cpu) {
        a_camera_trigger_stack_clear(c);
        store_v0(c);
    }

    /// Noncanonical `a0` (the old body uses its low word as the stack address) and random words
    /// in both cleared fields.
    fn stack_clear_fixture(c: &mut Cpu, r: &mut Rng, seed: u32) {
        arm(c);
        let stack = FIX + 0x500;
        c.g[A0][0] = ((seed as u64 + 1) << 32) | (stack as u64);
        put32(c, stack + STACK_NUM_TRIGGERS, r.next_u32());
        put32(c, stack + STACK_LAST_ENTER_PLAYED, r.next_u32());
    }

    /// `CameraTriggerStack_Clear` against the generated body.
    ///
    /// Leaf: both words at stack+0 and stack+4 are cleared whatever they held. Branches reached:
    /// none. Unreached: none.
    #[test]
    fn camera_trigger_stack_clear_boundary() {
        run(typed_stack_clear, ENTRY_STACK_CLEAR, &|c, r, seed| {
            stack_clear_fixture(c, r, seed)
        });
    }
    // --- CameraTriggerMan_UpdateTriggers -------------------------------------------------------

    const UT_MAN: u32 = FIX + 0x4000;
    const UT_ARRAY: u32 = FIX + 0x4100;
    const UT_TRIGGERS: u32 = FIX + 0x4200;
    const UT_VOLUMES: u32 = FIX + 0x4600;
    const UT_VTABLES: u32 = FIX + 0x5800;
    const UT_APP: u32 = FIX + 0x5a00;
    const UT_GAME: u32 = FIX + 0x5b00;
    const UT_HASH: u32 = FIX + 0x5c00;
    const UT_LOG: u32 = FIX + 0x5e00;
    const UT_NODES: u32 = FIX + 0x6000;

    /// The register-level hash calls, logged with the key words the lent buffer holds and `t0`.
    fn log_hash_call(c: &mut Cpu, remove: bool) {
        let n = c.bus.read32(UT_LOG);
        c.bus.write32(UT_LOG, n + 1);
        let at = UT_LOG + 0x10 + 0x30 * n;
        let key = c.g[A3][0] as u32;
        c.bus.write32(at, remove as u32);
        for i in 0..4 {
            let v = c.bus.read32(key.wrapping_add(4 * i));
            c.bus.write32(at + 4 + 4 * i, v);
        }
        // `SpatialHash_Remove` takes the root in t0; the old insert leaves a stale t0.
        if remove {
            c.bus.write64(at + 0x18, c.g[T0][0]);
        }
    }

    fn typed_update_triggers(c: &mut Cpu) {
        a_camera_trigger_man_update_triggers(c);
    }

    /// The trigger man, `n` triggers, their volumes (sphere or box vtable, a `this` delta each,
    /// centre and scale words at `volume + delta`), the game, its eight roots and their nodes.
    /// `target` replaces the second slot-6 target when given.
    fn update_triggers_world(c: &mut Cpu, r: &mut Rng, seed: u32, count: u32, target: Option<u32>) {
        arm(c);
        let gp = crate::difftest::GAME_GP;
        let factor = [0.714_285_7f32, 1.0, 0.5, 2.0][(seed % 4) as usize];
        let margin = [0.2f32, 0.05, 0.5][((seed / 4) % 3) as usize];
        put32(c, gp.wrapping_sub(0x2df8), factor.to_bits());
        put32(c, gp.wrapping_sub(0x2df4), margin.to_bits());
        put32(c, gp.wrapping_sub(GP_APP), UT_APP);
        put32(c, UT_APP + APP_GAME, UT_GAME);
        put32(c, UT_GAME + 0x20, UT_HASH);
        put32(c, UT_HASH + 0xa0, r.next_u32());
        for k in 0..8u32 {
            // Root k: bit 2 = x negative (0x50), bit 1 = y (0x28), bit 0 = z (0x14).
            let root = UT_HASH + (k >> 2) * 0x50 + ((k >> 1) & 1) * 0x28 + (k & 1) * 0x14;
            let node = UT_NODES + 0x100 * k;
            put32(c, root + 0x10, node);
            for w in 0..11u32 {
                put32(c, node + 4 * w, 0);
            }
            // Empty, or one nonzero word: a child, the last child, or one of the list words.
            let at = match (seed + k) % 6 {
                0 => None,
                1 => Some(0),
                2 => Some(7),
                3 => Some(8),
                4 => Some(10),
                _ => Some(9),
            };
            if let Some(w) = at {
                put32(c, node + 4 * w, 0x1000 + w);
            }
        }
        put32(c, UT_MAN, UT_ARRAY);
        put32(c, UT_MAN + CTM_COUNT, count);
        const MODES: [u32; 7] = [1, 2, 3, 4, 0x8000_0000, 0x8000_0001, 0];
        for i in 0..4u32 {
            let trigger = UT_TRIGGERS + 0x40 * i;
            let volume = UT_VOLUMES + 0x400 * i + 0x200;
            let vt = UT_VTABLES + 0x80 * i;
            let delta: i16 = [0x80, -0x100, 0x100, 0x40][((seed / 3 + i) % 4) as usize];
            let sphere = (seed + i) % 2 == 0;
            let mut fun = if sphere { 0x0017_21c0 } else { 0x0017_2840 };
            if i == 1 {
                if let Some(t) = target {
                    fun = t;
                }
            }
            put32(c, UT_ARRAY + 4 * i, trigger);
            put32(c, trigger + 4, MODES[(r.next_u32() % 7) as usize]);
            put32(c, trigger + 8, volume);
            put32(
                c,
                trigger + TRIGGER_REGISTERED,
                [0, 0x1234_5678][(r.next_u32() % 2) as usize],
            );
            put32(c, volume + 0x24, vt);
            c.bus.write16(vt + 0x30, delta as u16);
            put32(c, vt + 0x34, fun);
            // The box: a centre with the signs of this trigger, a scale (the radius is its
            // largest component).
            let src = volume.wrapping_add(delta as i32 as u32);
            let signs = (seed + 5 * i) % 8;
            for a in 0..3u32 {
                let mag = 50.0 + (r.next_u32() % 3000) as f32;
                let centre = if signs >> a & 1 != 0 { -mag } else { mag };
                put32(c, src + 4 * a, centre.to_bits());
                put32(
                    c,
                    src + 0x18 + 4 * a,
                    (1.0 + (r.next_u32() % 300) as f32).to_bits(),
                );
            }
        }
    }

    fn update_triggers_fixture(c: &mut Cpu, r: &mut Rng, seed: u32) {
        let count = [0u32, 0xffff_ffff, 1, 2, 3, 4, 4, 4][(seed % 8) as usize];
        update_triggers_world(c, r, seed, count, None);
        // The whole 64-bit mask: low bits, a high word that only a negative mode word reaches,
        // and noncanonical man.
        let mask: u64 = [1, 2, (1 << 32) | 2, 0xffff_ffff_0000_0001][((seed / 8) % 4) as usize];
        c.g[A0][0] = ((seed as u64 + 1) << 32) | UT_MAN as u64;
        c.g[A1][0] = mask;
    }

    /// `CameraTriggerMan_UpdateTriggers` against the generated body, with the real bounds
    /// getters, the real `SpatialKey_FromAABB` (folded on the old side) and gated hash fakes
    /// that log the key words they are lent.
    ///
    /// Branches reached: count zero / negative / 1..4 (the count and array are re-read each
    /// round), all four (matched, registered) states, sphere and box getters with every `this`
    /// delta sign, all eight hash roots, every empty-node position (a child, the last child, the
    /// three list words, none: free and clear the root's node), the sign-extended game-mode word
    /// against the whole mask. Unreached: the back-edge event unwind (the fakes always return).
    #[test]
    fn camera_trigger_man_update_triggers_boundary() {
        fakes::boundary_mapped(
            typed_update_triggers,
            192,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x16cf48, 0);
                c.pc = 0x0016_cf48;
                update_triggers_fixture(c, &mut r, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    fn typed_remove_all(c: &mut Cpu) {
        a_camera_trigger_man_remove_all_triggers(c);
    }

    /// `CameraTriggerMan_RemoveAllTriggers` against the generated body, on the `UpdateTriggers`
    /// world (real bounds getters, `SpatialKey_FromAABB` folded on the old side, logging hash
    /// fakes).
    ///
    /// Branches reached: count zero / negative / 1..4 (count and array re-read each round),
    /// registered and unregistered triggers (the `+0x20` word), sphere and box getters with every
    /// `this` delta sign, all eight hash roots, every empty-node position (free and clear the
    /// root's node, or keep it), then the two stack clears, the destroy, the two active-list
    /// clears and the switch reset with their arguments. Unreached: the back-edge event unwind.
    #[test]
    fn camera_trigger_man_remove_all_triggers_boundary() {
        fakes::boundary_mapped(
            typed_remove_all,
            192,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x16cbe0, 0);
                c.pc = 0x0016_cbe0;
                let count = [0u32, 0xffff_ffff, 1, 2, 3, 4, 4, 4][(seed % 8) as usize];
                update_triggers_world(c, &mut r, seed, count, None);
                c.g[A0][0] = ((seed as u64 + 1) << 32) | UT_MAN as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    /// A volume whose `boundBox` is neither getter halts, naming `RemoveAllTriggers`.
    #[test]
    fn camera_trigger_man_remove_all_triggers_halts_on_an_unknown_bounds_target() {
        let mut c = crate::difftest::fresh();
        let mut r = fakes::machine(&mut c, 0, 0x16cbe0, 0);
        update_triggers_world(&mut c, &mut r, 0, 2, Some(0x0041_1530));
        put32(&mut c, UT_TRIGGERS + 0x40 + TRIGGER_REGISTERED, 1);
        put32(&mut c, UT_TRIGGERS + TRIGGER_REGISTERED, 0);
        c.hooks.fatal = halting;
        FATAL_PC.with(|p| p.set(0));
        let r = camera_trigger_man_remove_all_triggers(&mut c, UT_MAN);
        assert!(r.is_err());
        assert_eq!(FATAL_PC.with(|p| p.get()), 0x0016_cbe0);
    }

    fn halting(_: &mut Cpu, pc: u32, _: &str) {
        FATAL_PC.with(|p| p.set(pc));
    }

    thread_local! {
        static FATAL_PC: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    }

    /// A volume whose `boundBox` is neither getter (the abstract volume's empty stub) halts.
    #[test]
    fn camera_trigger_man_update_triggers_halts_on_an_unknown_bounds_target() {
        let mut c = crate::difftest::fresh();
        let mut r = fakes::machine(&mut c, 0, 0x16cf48, 0);
        update_triggers_world(&mut c, &mut r, 0, 2, Some(0x0041_1530));
        // Trigger 1 must be one that registers: unregistered and matching.
        put32(&mut c, UT_TRIGGERS + 0x40 + 4, 1);
        put32(&mut c, UT_TRIGGERS + 0x40 + TRIGGER_REGISTERED, 0);
        put32(&mut c, UT_TRIGGERS + 4, 0);
        put32(&mut c, UT_TRIGGERS + TRIGGER_REGISTERED, 0);
        c.hooks.fatal = halting;
        FATAL_PC.with(|p| p.set(0));
        let r = camera_trigger_man_update_triggers(&mut c, UT_MAN, 1);
        assert!(r.is_err());
        assert_eq!(FATAL_PC.with(|p| p.get()), 0x0016_cf48);
    }
}
