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
//! the sine / cosine outputs in a scratch frame below `sp`. `f12` is written with each angle
//! before its `Math_SinCos` call and `f12` / `f13` keep the `sin * axis.x` / `sin * axis.z`
//! products each rotation build leaves behind; the stale `f13` of one rotation reaches the next
//! call. The whole incoming `out` pointer (all 64 bits) is returned in `v0`.
//!
//! Whole 64-bit lanes: the `ReloadIf_Global`, `ReloadIf` and `UpdateTriggersMask2` wrappers
//! forward their incoming argument registers whole, and the reload's `a0` / `a1` calls keep all
//! 64 bits.
//!
//! Not reproduced on purpose: cycle charges, event delivery inside the loops, stack frames
//! (except the sine / cosine buffer), VU0 register / accumulator leftovers, FCC leftovers, the
//! return addresses of the trig calls, and the stale argument registers the old bodies leave for
//! callees that do not read them. Kernel services: none.
//!
//! Held (not installed; Rule 4, legacy callee-written scratch read back / passed across calls):
//! - `CameraTriggerMan_RemoveAllTriggers` (0x16cbe0): the bounds virtual method writes the
//!   0x20-byte box at frame+0x00..frame+0x1f, passed on to `SpatialKey_FromAABB`, which writes
//!   the 16-byte key at frame+0x20..frame+0x2f; the key words are read back for the node choice
//!   and the key is passed on to `SpatialHash_Remove`. Frontier: frame+0x00..frame+0x2f.
//! - `CameraTriggerMan_UpdateTriggers` (0x16cf48): the bounds virtual method writes the box at
//!   frame+0x00..frame+0x1f, passed on to `SpatialKey_FromAABB`, which writes the key at
//!   frame+0x20..frame+0x2f; the key words are read back for the node choice and the key is
//!   passed on to `SpatialHash_Insert` / `SpatialHash_Remove`. Frontier: frame+0x00..frame+0x2f.

use crate::abi::{arg, arg64, ret};
use crate::call::{call_ptr, gcall, Unwound, JOB_RA};
use crate::ps2f::{FpuF32, VuF32};
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

/// Four VU lanes (x, y, z, w).
type V4 = [VuF32; 4];

// --- Guest functions still called by address. ------------------------------------------------

/// `Math_SinCos(float* sin, float* cos, float angle)` (angle in `f12`).
const MATH_SIN_COS: u32 = 0x0031_be50;
/// `CameraTriggerMan_Unload(man)`, `CameraTriggerMan_Parse(man, stream)`.
const CTM_UNLOAD: u32 = 0x0016_c9b0;
const CTM_PARSE: u32 = 0x0016_c228;
/// `CameraTriggerMan_Reload(man, stream)`.
const CTM_RELOAD: u32 = 0x0016_ce30;
/// `CameraTriggerMan_ReloadIf(man, file, flag)`.
const CTM_RELOAD_IF: u32 = 0x0016_cef0;
/// `CameraTriggerMan_UpdateTriggers(man, mask)`.
const CTM_UPDATE_TRIGGERS: u32 = 0x0016_cf48;
/// `CameraTriggerMan_UpdateTriggersMask2(man)`.
const CTM_UPDATE_TRIGGERS_MASK2: u32 = 0x0016_d1b8;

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

// --- Helpers. ----------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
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

/// Run `f` with a scratch frame of `size` bytes below `sp`, as the old body's frame; `sp` is
/// restored.
fn framed<T>(c: &mut Cpu, size: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let old = c.g[SP][0];
    let buf = (old as u32).wrapping_sub(size);
    c.g[SP][0] = sx(buf);
    let r = f(c, buf);
    c.g[SP][0] = old;
    r
}

/// One rotation step: `Math_SinCos` of the bound angle at `bound + angle_off` into
/// `sin_at` / `cos_at`, the axis-angle matrix about `axis_addr`, and `m = m * rot`.
fn rotate_axis(
    c: &mut Cpu,
    m: &mut [V4; 4],
    bound: u32,
    angle_off: u32,
    axis_addr: u32,
    sin_at: u32,
    cos_at: u32,
) -> R<()> {
    let angle = rdf(c, bound.wrapping_add(angle_off));
    c.f[12] = angle.0;
    gcall(c, MATH_SIN_COS, [sin_at, cos_at])?;
    let sin = rdf(c, sin_at);
    let cos = rdf(c, cos_at);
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
    for i in 0..4 {
        c.g[A0 + i][0] = args.get(i).copied().unwrap_or(0);
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(())
}

// --- CameraBoundObj_GetWorldPoint (0x170d20). --------------------------------------------------

/// `void CameraBoundObj_GetWorldPoint(Vec4* out, void* src, int corner)` (0x170d20): transform
/// the bound's local corner (`src + 0x28 + corner * 12`) into world space through the matrix
/// built from the bound's translation, three axis rotations and scale, and write the 16-byte
/// result to `out`. Returns the whole incoming `out` pointer.
pub fn camera_bound_obj_get_world_point(c: &mut Cpu, out: u64, src: u32, corner: u32) -> R<u64> {
    framed(c, 0x160, |c, buf| {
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

        rotate_axis(c, &mut m, src, BOUND_ROT_1, AXIS_X, buf + 0xd0, buf + 0xd4)?;
        rotate_axis(c, &mut m, src, BOUND_ROT_2, AXIS_Z, buf + 0xd8, buf + 0xdc)?;
        rotate_axis(c, &mut m, src, BOUND_ROT_0, AXIS_Y, buf + 0xe0, buf + 0xe4)?;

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
    })
}

// --- CameraTriggerMan_RemoveAllTriggers (0x16cbe0): held. -------------------------------------
//
// Held (not installed; Rule 4). The bounds virtual method writes the 0x20-byte box at
// frame+0x00..frame+0x1f, passed on to SpatialKey_FromAABB, which writes the 16-byte key at
// frame+0x20..frame+0x2f; the key words are read back for the node choice and the key is passed
// on to SpatialHash_Remove. Frontier: frame+0x00..frame+0x2f.

// --- CameraTriggerMan_UpdateTriggers (0x16cf48): held. ----------------------------------------
//
// Held (not installed; Rule 4). The bounds virtual method writes the 0x20-byte box at
// frame+0x00..frame+0x1f, passed on to SpatialKey_FromAABB, which writes the 16-byte key at
// frame+0x20..frame+0x2f; the key words are read back for the node choice and the key is passed
// on to SpatialHash_Insert / SpatialHash_Remove. Frontier: frame+0x00..frame+0x2f.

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
    let ra = c.g[RA][0];
    let r = camera_bound_obj_get_world_point(c, arg64(c, 0), arg(c, 1), arg(c, 2));
    done_u64(c, ra, r);
}

fn a_camera_trigger_man_empty_hook(c: &mut Cpu) {
    camera_trigger_man_empty_hook();
    ret(c);
}

fn a_camera_trigger_man_reload(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = camera_trigger_man_reload(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_camera_trigger_man_reload_if_global(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = camera_trigger_man_reload_if_global(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_camera_trigger_man_reload_if(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = camera_trigger_man_reload_if(c, arg64(c, 0), arg64(c, 2));
    done_void(c, ra, r);
}

fn a_camera_trigger_man_update_triggers_mask2(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = camera_trigger_man_update_triggers_mask2(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_camera_trigger_stack_clear(c: &mut Cpu) {
    camera_trigger_stack_clear(c, arg(c, 0));
    ret(c);
}

/// The replacements of this unit: (address, adapter, name). `CameraTriggerMan_RemoveAllTriggers`
/// (0x0016_cbe0) and `CameraTriggerMan_UpdateTriggers` (0x0016_cf48) are held (not installed; see
/// the header).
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
];

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{put_vec, Rng, DATA};
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, RA, V0};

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
                        return fall_back($c, prev_cell($name), ssx3_ee::$shard::$gen);
                    }
                    $body
                }
            )*

            /// Hook the fakes into the override slots (once per process) and open the gate.
            fn arm(c: &mut Cpu) {
                $(hook(std::ptr::addr_of_mut!(ssx3_ee::$shard::$slot), $name, prev_cell($name));)*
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
    }

    fn run(
        old: fn(&mut Cpu),
        typed: fn(&mut Cpu),
        entry: u32,
        fix: &dyn Fn(&mut Cpu, &mut Rng, u32),
    ) {
        fakes::boundary_mapped(
            old,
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

    fn old_world_point(c: &mut Cpu) {
        ssx3_ee::s02::f_00170d20__generated(c);
        store_v0(c);
    }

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
        run(
            old_world_point,
            typed_world_point,
            ENTRY_WORLD_POINT,
            &|c, r, seed| world_point_fixture(c, r, seed),
        );
    }

    // --- CameraTriggerMan_EmptyHook ------------------------------------------------------------

    fn old_empty_hook(c: &mut Cpu) {
        ssx3_ee::s02::f_0016ca10__generated(c);
        store_v0(c);
    }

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
        run(
            old_empty_hook,
            typed_empty_hook,
            ENTRY_EMPTY_HOOK,
            &|c, r, seed| empty_hook_fixture(c, r, seed),
        );
    }

    // --- CameraTriggerMan_Reload ---------------------------------------------------------------

    fn old_reload(c: &mut Cpu) {
        ssx3_ee::s02::f_0016ce30__generated(c);
        store_v0(c);
    }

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
        run(old_reload, typed_reload, ENTRY_RELOAD, &|c, r, seed| {
            reload_fixture(c, r, seed)
        });
    }

    // --- CameraTriggerMan_ReloadIf_Global ------------------------------------------------------

    fn old_reload_if_global(c: &mut Cpu) {
        ssx3_ee::s02::f_0016cec8__generated(c);
        store_v0(c);
    }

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
            old_reload_if_global,
            typed_reload_if_global,
            ENTRY_RELOAD_IF_GLOBAL,
            &|c, r, seed| reload_if_global_fixture(c, r, seed),
        );
    }

    // --- CameraTriggerMan_ReloadIf -------------------------------------------------------------

    fn old_reload_if(c: &mut Cpu) {
        ssx3_ee::s02::f_0016cef0__generated(c);
        store_v0(c);
    }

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
        run(
            old_reload_if,
            typed_reload_if,
            ENTRY_RELOAD_IF,
            &|c, r, seed| reload_if_fixture(c, r, seed),
        );
    }

    // --- CameraTriggerMan_UpdateTriggersMask2 --------------------------------------------------

    fn old_mask2(c: &mut Cpu) {
        ssx3_ee::s02::f_0016d1b8__generated(c);
        store_v0(c);
    }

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
        run(old_mask2, typed_mask2, ENTRY_MASK2, &|c, r, seed| {
            mask2_fixture(c, r, seed)
        });
    }

    // --- CameraTriggerStack_Clear --------------------------------------------------------------

    fn old_stack_clear(c: &mut Cpu) {
        ssx3_ee::s02::f_0016d200__generated(c);
        store_v0(c);
    }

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
        run(
            old_stack_clear,
            typed_stack_clear,
            ENTRY_STACK_CLEAR,
            &|c, r, seed| stack_clear_fixture(c, r, seed),
        );
    }
}
