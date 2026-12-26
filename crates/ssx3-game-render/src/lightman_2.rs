//! `lightman_2` (render), native (`docs/plans/single-loop.md`, cluster n25, list
//! `list-n25-render-lightman-2`): the plant sway update, screen tint render and toggles, the
//! visual-effects debug hook, the 2D point transform, the light manager's constructor and
//! empty hooks and the `LightMan_v05` light registration.
//!
//! Guest objects, tables and outputs stay in guest RAM at their original layouts and are reached
//! through the named offsets below. Calls into code that is still register-level stay `gcall` /
//! `call_full` calls by address with whole 64-bit argument lanes, so the call logs match the
//! generated twins'. The manager clock, math functions and `LightMan` hooks go through the
//! function table; the screen-tint/light-manager virtual slots are read fresh from the v-table
//! each time and their signed deltas added to the whole low pointer.
//!
//! Floats: every PS2 scalar expression runs on [`FpuF32`] in the old operation order (plant sway
//! arguments, rotation matrix, direction normalisation, screen-tint colours and 2D transform).
//! The VU0 matrix copies/products in `VfxPlants_Update` run on [`VuF32`], and publish
//! the VF1..VF15/ACC leftovers at the points the old VU0 sequence left them (`vu0_scratch`). The
//! `f12`/`f13` lanes at every call are reproduced at the old body's points, including the
//! `f13 = sin_z` scratch of the rotation matrix and the `f14..f17` argument pairs of the
//! screen-tint viewport call and the spot-light hook.
//!
//! Accepted Rule 4 bridges: `VfxPlants_Update` keeps a `0x1b0`-byte scratch frame for the
//! `Math_SinCos` output pair at `frame+0xc0/+0xc4`; `VfxScreenTint_Render` keeps a `0x110`-byte
//! frame for its four vertices at `frame+0..frame+0xbf`, lent to the single `DrawPrimitive` call;
//! `LightMan_v05` keeps a `0xe0`-byte frame for the colour (`frame+0`) and direction
//! (`frame+0x10`) blocks, filled by typed code and lent to the hook calls.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers (apart from
//! the accepted scratch frames), FPU/VU0 register and condition leftovers, the incidental `v0`
//! of void paths (apart from values the old body explicitly leaves), and stale argument lanes for
//! callees that ignore them. Event back-edge delivery timing is kept at the old loop heads; the
//! 60 Hz boundary fixtures never make an event due. Kernel services: none.

use crate::abi::{arg, arg64};
use crate::call::{JOB_RA, Unwound, VSlot, call_ptr, gcall};
use crate::events::{deliver_event_here, event_due};
use crate::ps2f::{FpuF32, Vec4, VuF32, madd4, mul4, vu0_scratch};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;

type R<T> = Result<T, Unwound>;
type V4 = [VuF32; 4];
type Mat4 = [V4; 4];

// --- Guest functions still called by address. --------------------------------------------------

/// `EA_MemAllocNamed(size, name, flags, d)` (0x0031_7d70).
const MEM_ALLOC_NAMED: u32 = 0x0031_7d70;
/// `LightMan_ctor(LightMan*)` (0x0038_ae10).
const LIGHT_MAN_CTOR: u32 = 0x0038_ae10;
/// `Math_Sin(float)` (0x0031_bf60).
const MATH_SIN: u32 = 0x0031_bf60;
/// `Math_SinCos(float, float*, float*)` (0x0031_be50).
const MATH_SIN_COS: u32 = 0x0031_be50;
/// `Math_Cos(float)` (0x0031_c040).
const MATH_COS: u32 = 0x0031_c040;
/// `Math_Asin(float)` (0x0031_c128).
const MATH_ASIN: u32 = 0x0031_c128;
/// `cWorldPainterMan_DebugDraw()` (0x002b_b6b8).
const DEBUG_DRAW: u32 = 0x002b_b6b8;

/// The four empty light hooks.
const EMPTY_HOOK_A: u32 = 0x0038_dc50;
const EMPTY_HOOK_B: u32 = 0x0038_dc58;
const EMPTY_HOOK_C: u32 = 0x0038_dc60;
const EMPTY_HOOK_D: u32 = 0x0038_dc68;

// --- Guest data, layouts and constants. --------------------------------------------------------

/// `LightMan`: v-table at `+0`, instance table at `+4`, size `0x14`.
const LIGHT_MAN_VTABLE: u32 = 0x0;
#[cfg(test)]
const LIGHT_MAN_INSTANCES: u32 = 0x4;
const LIGHT_MAN_SIZE: u32 = 0x14;
const LIGHT_MAN_ALLOC_NAME: u32 = 0x0049_2ee0;
const LIGHT_MAN_PS2_VTABLE: u32 = 0x0049_3650;

/// The `LightMan` v-table slot 2 (`GetInstance`) at `+0x10`/`+0x14`.
const LIGHT_MAN_GET_INSTANCE_SLOT: u32 = 0x10;

/// `Light` record (`0x70` bytes): type, intensity, colour, direction, position, spot cone and
/// two hook bytes.
const LIGHT_RECORD_SIZE: u32 = 0x70;
const LIGHT_TYPE: u32 = 0x10;
const LIGHT_INTENSITY: u32 = 0x14;
const LIGHT_COLOUR: u32 = 0x20;
const LIGHT_DIR: u32 = 0x2c;
const LIGHT_POS: u32 = 0x38;
const LIGHT_CONE: u32 = 0x5c;
const LIGHT_BYTE_64: u32 = 0x64;
const LIGHT_BYTE_65: u32 = 0x65;
const LIGHT_DIRECTIONAL: i64 = 0;
const LIGHT_SPOT: i64 = 1;
const LIGHT_POINT: i64 = 2;
const LIGHT_AMBIENT: i64 = 3;

/// `gp - 0x26b0`: `pi / 2`.
const GP_HALF_PI: u32 = 0x26b0;
/// `LightMan_v05` scratch frame and its colour/direction blocks.
const V05_FRAME: u32 = 0xe0;
const V05_COLOUR: u32 = 0x0;
const V05_DIR: u32 = 0x10;
const V05_LOOP_HEAD: u32 = 0x0038_dcd8;

/// Graphics manager pointer at `gp + 0x2a90`; fields: current draw state, mode, interlace, v-table.
const GP_GRAPHICS_MAN: u32 = 0x2a90;
const GFX_STATE_TOP: u32 = 0xe84;
const GFX_MODE: u32 = 0x270;
const GFX_INTERLACE: u32 = 0x274;
const GFX_VTABLE: u32 = 0x10d8;

/// Screen-tint globals (GP-relative) and default draw-state record.
const GP_TINT_ENABLED: u32 = 0x151c;
const GP_TINT_ALPHA: u32 = 0x15ac;
const GP_TINT_RED: u32 = 0x15b0;
const GP_TINT_GREEN: u32 = 0x15b4;
const GP_TINT_BLUE: u32 = 0x15b8;
const GP_TINT_STATE_BITS: u32 = 0x15bc;
const DEFAULT_DRAW_STATE: u32 = 0x0050_1420;

/// Renderer v-table slots (`{i16 delta; i16; u32 fn}`).
const SLOT_BEGIN_SCENE: u32 = 0xa8;
const SLOT_BEGIN_2D: u32 = 0xf8;
const SLOT_BEGIN_2D_128: u32 = 0x128;
const SLOT_SET_VIEWPORT: u32 = 0xd0;
const SLOT_DRAW_PRIMITIVE: u32 = 0x238;
const SLOT_END_2D: u32 = 0x100;
const SLOT_END_SCENE: u32 = 0xb0;

/// Render-toggle globals and graphics v-table slot 16.
const GP_TOGGLES_FLAGS: u32 = 0x13d0;
const GP_TOGGLES_LATCH: u32 = 0x13d8;
const SLOT_SET_TOGGLES: u32 = 0x80;

/// Plant sway globals, tables and manager clock slot.
const GP_PLANTS_MANAGER: u32 = 0x2a90;
const MANAGER_VTABLE: u32 = 0x10d8;
const SLOT_CLOCK: u32 = 0x390;
const GP_NEG_TIME_SCALE: u32 = 0x26ac;
const GP_NEG_DEG2RAD: u32 = 0x26a8;
const GP_SWAY_AMP: u32 = 0x1358;
const GP_SWAY_BASE: u32 = 0x135c;
const GP_WOBBLE_AMP: u32 = 0x1360;
const GP_TWIST_AMP: u32 = 0x1364;
const GP_SWAY_SPEED: u32 = 0x136c;
const GP_TWIST_SPEED: u32 = 0x1370;
const GP_WOBBLE_SPEED: u32 = 0x1374;
const GP_WOBBLE_PHASE: u32 = 0x1378;
const GP_SWAY_DIR: u32 = 0x137c;
const GP_WOBBLE_DIR: u32 = 0x1380;
const PLANT_AXIS: u32 = 0x004f_f160;
const PLANT_BASE: u32 = 0x004f_f1a0;
const PLANT_CELLS: u32 = 0x0050_4d80;
const PLANT_LOOP_HEAD: u32 = 0x0038_ef20;
const PLANT_FRAME: u32 = 0x1b0;
const PLANT_SIN_OUT: u32 = 0xc0;
const PLANT_COS_OUT: u32 = 0xc4;

/// Screen-tint scratch frame.
const TINT_FRAME: u32 = 0x110;
const TINT_VERTEX_SIZE: u32 = 0x30;
const TINT_VERTEX_Q: u32 = 0x8;
const TINT_VERTEX_COLOUR: u32 = 0x10;
const TINT_VERTEX_POS: u32 = 0x20;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.bus.read32(a)
}

#[inline]
fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.bus.write32(a, v);
}

#[inline]
fn rdf(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(rd32(c, a))
}

#[inline]
fn wrf(c: &mut Cpu, a: u32, v: FpuF32) {
    wr32(c, a, v.0);
}

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return its
/// whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    for (r, v) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(regs) {
        c.g[r][0] = v;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

/// Run `f` in a scratch frame of `bytes` bytes below `sp`; restored on normal return and left
/// lowered on unwind (the old prologue/epilogue).
fn with_frame<T>(c: &mut Cpu, bytes: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let stack = c.g[SP][0];
    let base = (stack as u32).wrapping_sub(bytes);
    c.g[SP][0] = sx(base);
    let r = f(c, base);
    if r.is_ok() {
        c.g[SP][0] = stack;
    }
    r
}

fn rd64_unaligned(c: &mut Cpu, a: u32) -> u64 {
    let mut v = 0u64;
    for i in 0..8u32 {
        v |= (c.bus.read8(a.wrapping_add(i)) as u64) << (8 * i);
    }
    v
}

fn wr64_unaligned(c: &mut Cpu, a: u32, v: u64) {
    for i in 0..8u32 {
        c.bus.write8(a.wrapping_add(i), (v >> (8 * i)) as u8);
    }
}

/// Copy a 20-byte draw-state record with the old unaligned `ldl`/`ldr` + word sequence.
fn copy_state(c: &mut Cpu, src: u32, dst: u32) {
    let q0 = rd64_unaligned(c, src);
    let q1 = rd64_unaligned(c, src.wrapping_add(8));
    let w = rd32(c, src.wrapping_add(0x10));
    wr64_unaligned(c, dst, q0);
    wr64_unaligned(c, dst.wrapping_add(8), q1);
    wr32(c, dst.wrapping_add(0x10), w);
}

/// Read a v-table slot fresh from `gfx + GFX_VTABLE` and call it with `this = gfx + delta`.
fn gfx_vcall(c: &mut Cpu, gfx: u32, slot_off: u32, extra: [u64; 8]) -> R<u64> {
    let vt = rd32(c, gfx.wrapping_add(GFX_VTABLE));
    let slot = VSlot::read(c, vt as u64, slot_off);
    let mut regs = extra;
    regs[0] = slot.this(sx(gfx));
    call_full(c, slot.func as u32, regs)
}

// --- VfxPlants_Update (0x38ee78). --------------------------------------------------------------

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
    let q = (v[0].0 as u128)
        | ((v[1].0 as u128) << 32)
        | ((v[2].0 as u128) << 64)
        | ((v[3].0 as u128) << 96);
    c.bus.write128(a, q);
}

fn read_mat(c: &mut Cpu, a: u32) -> Mat4 {
    [
        rdq(c, a),
        rdq(c, a.wrapping_add(0x10)),
        rdq(c, a.wrapping_add(0x20)),
        rdq(c, a.wrapping_add(0x30)),
    ]
}

fn publish_vf(c: &mut Cpu, reg: usize, row: V4) {
    vu0_scratch::set_vf(
        c,
        reg,
        0b1111,
        Vec4 {
            x: row[0],
            y: row[1],
            z: row[2],
            w: row[3],
        },
    );
}

fn publish_mat(c: &mut Cpu, base: usize, m: &Mat4) {
    for k in 0..4 {
        publish_vf(c, base + k, m[k]);
    }
}

fn publish_acc(c: &mut Cpu, acc: V4) {
    vu0_scratch::set_acc(
        c,
        0b1111,
        Vec4 {
            x: acc[0],
            y: acc[1],
            z: acc[2],
            w: acc[3],
        },
    );
}

/// The rows of `a` weighted by the lanes of `v`: the sum of the first three, which stays in ACC,
/// and the sum of all.
fn row_combine(a: &Mat4, v: V4) -> (V4, V4) {
    let acc = mul4(a[0], [v[0]; 4]);
    let acc = madd4(acc, a[1], [v[1]; 4]);
    let acc = madd4(acc, a[2], [v[2]; 4]);
    (acc, madd4(acc, a[3], [v[3]; 4]))
}

/// `copy_mat(src, dst)` for a guest source: publish VF1..VF4 and return the rows.
fn vu_copy_mat(c: &mut Cpu, src: u32) -> Mat4 {
    let rows = read_mat(c, src);
    publish_mat(c, 1, &rows);
    rows
}

/// Final `copy_mat(rows, dst)`: write the quadword rows and publish VF1..VF4.
fn vu_write_mat(c: &mut Cpu, dst: u32, rows: &Mat4) {
    for (k, row) in rows.iter().enumerate() {
        wrq(c, dst.wrapping_add(0x10 * k as u32), *row);
    }
    publish_mat(c, 1, rows);
}

/// `mul_mat(a, b, dst)` with the old VU0 register writes and ACC remainder.
fn vu_mul_mat(c: &mut Cpu, a: &Mat4, b: &Mat4) -> Mat4 {
    publish_mat(c, 4, a);
    publish_mat(c, 8, b);
    let mut out = [[VuF32::ZERO; 4]; 4];
    let mut acc_last = [VuF32::ZERO; 4];
    for k in 0..4 {
        let (acc, row) = row_combine(a, b[k]);
        out[k] = row;
        if k == 3 {
            acc_last = acc;
        }
    }
    publish_mat(c, 12, &out);
    publish_acc(c, acc_last);
    out
}

/// `void VfxPlants_Update(void)` (0x38ee78): rebuild the eight plant sway matrices from the
/// manager clock, the GP-relative tweakables, the twist axis and the base matrix. Per phase
/// `i/8`: sway, wobble and twist angles through `Math_Sin`/`Math_SinCos`, a Rodrigues rotation
/// copied from the base, the cell row/column offsets along the sway/wobble directions, and
/// `cell = cell * m0` written to `D_00504D80[i]`.
pub fn vfx_plants_update(c: &mut Cpu) -> R<()> {
    let gp = c.g[GP][0] as u32;
    with_frame(c, PLANT_FRAME, |c, frame| -> R<()> {
        let manager = rd32(c, gp.wrapping_add(GP_PLANTS_MANAGER));
        let time_scale = rdf(c, gp.wrapping_sub(GP_NEG_TIME_SCALE));
        let deg2rad = rdf(c, gp.wrapping_sub(GP_NEG_DEG2RAD));
        let vt = rd32(c, manager.wrapping_add(MANAGER_VTABLE));
        let slot = VSlot::read(c, vt as u64, SLOT_CLOCK);
        let clock_raw = call_full(
            c,
            slot.func as u32,
            [slot.this(sx(manager)), 0, 0, 0, 0, 0, 0, 0],
        )?;
        let clock = FpuF32::from_i32(clock_raw as u32 as i32);

        let sin_at = frame.wrapping_add(PLANT_SIN_OUT);
        let cos_at = frame.wrapping_add(PLANT_COS_OUT);
        let mut i: u32 = 0;
        loop {
            // Sway argument: i/8 + ((clock * sway_speed) * time_scale).
            let sway_speed = FpuF32::from_i32(rd32(c, gp.wrapping_add(GP_SWAY_SPEED)) as i32);
            let fi = FpuF32::from_i32(i as i32);
            let mut arg = clock * sway_speed;
            let fi8 = fi * FpuF32(0x3e00_0000);
            arg = arg * time_scale;
            arg = fi8 + arg;
            c.f[12] = arg.0;
            gcall(c, MATH_SIN, [])?;
            let sin1 = FpuF32(c.f[0]);

            // Sway amplitude and the wobble-phase argument.
            let wobble_speed = rdf(c, gp.wrapping_add(GP_WOBBLE_SPEED));
            let sway_amp = rdf(c, gp.wrapping_add(GP_SWAY_AMP));
            let mut arg = clock * wobble_speed;
            let sway_base = rdf(c, gp.wrapping_add(GP_SWAY_BASE));
            let sway = (sway_amp * sin1) + sway_base;
            arg = arg * time_scale;
            arg = fi8 + arg;
            c.f[12] = arg.0;
            gcall(c, MATH_SIN, [])?;
            let sin2 = FpuF32(c.f[0]);

            // Wobble amplitude argument: i/8 * phase * scale + b.
            let wobble_phase = rdf(c, gp.wrapping_add(GP_WOBBLE_PHASE));
            let mut arg = fi8 * wobble_phase;
            arg = arg * time_scale;
            arg = arg + sin2;
            c.f[12] = arg.0;
            gcall(c, MATH_SIN, [])?;
            let sin3 = FpuF32(c.f[0]);

            // Wobble amplitude and the twist argument.
            let twist_speed = rdf(c, gp.wrapping_add(GP_TWIST_SPEED));
            let wobble_amp = rdf(c, gp.wrapping_add(GP_WOBBLE_AMP));
            let mut arg = clock * twist_speed;
            let wobble = wobble_amp * sin3;
            arg = arg * time_scale;
            arg = fi8 + arg;
            c.f[12] = arg.0;
            gcall(c, MATH_SIN, [])?;
            let sin4 = FpuF32(c.f[0]);

            // Twist angle and Math_SinCos(&sin, &cos, angle).
            let twist_amp = rdf(c, gp.wrapping_add(GP_TWIST_AMP));
            let angle = twist_amp * sin4;
            let m0 = vu_copy_mat(c, PLANT_BASE);
            c.f[12] = angle.0;
            call_full(c, MATH_SIN_COS, [sx(sin_at), sx(cos_at), 0, 0, 0, 0, 0, 0])?;

            // Rodriques rotation matrix about PLANT_AXIS.
            let cos_v = rdf(c, cos_at);
            let z = rdf(c, PLANT_AXIS.wrapping_add(8));
            let t = FpuF32::ONE - cos_v;
            let x = rdf(c, PLANT_AXIS);
            let y = rdf(c, PLANT_AXIS.wrapping_add(4));
            let sin_v = rdf(c, sin_at);
            let tz = t * z;
            let tx = t * x;
            let ty = t * y;
            let sin_z = sin_v * z;
            let sin_x = sin_v * x;
            let tzz = tz * z;
            let txz = tx * z;
            let tzx = tz * x;
            let txx = tx * x;
            let tyz = ty * z;
            let tyx = ty * x;
            let sin_y = sin_v * y;
            let tzy = tz * y;
            let txy = tx * y;
            let tyy = ty * y;
            let m02 = tzx + sin_y;
            let m01 = tyx - sin_z;
            let m12 = tzy - sin_x;
            let m22 = tzz + cos_v;
            let m00 = txx + cos_v;
            let m10 = txy + sin_z;
            let m20 = txz - sin_y;
            let m11 = tyy + cos_v;
            let m21 = tyz + sin_x;
            c.f[13] = sin_z.0;
            c.f[12] = sin_x.0;
            let rot: Mat4 = [
                [VuF32(m00.0), VuF32(m01.0), VuF32(m02.0), VuF32::ZERO],
                [VuF32(m10.0), VuF32(m11.0), VuF32(m12.0), VuF32::ZERO],
                [VuF32(m20.0), VuF32(m21.0), VuF32(m22.0), VuF32::ZERO],
                [VuF32::ZERO, VuF32::ZERO, VuF32::ZERO, VuF32::ONE],
            ];

            let mut m0 = vu_mul_mat(c, &m0, &rot);

            let cell = PLANT_CELLS.wrapping_add(i.wrapping_shl(6));
            let base_rows = vu_copy_mat(c, PLANT_BASE);
            vu_write_mat(c, cell, &base_rows);

            // Cell row offsets along the sway direction.
            let sway_dir = rdf(c, gp.wrapping_add(GP_SWAY_DIR));
            let ang = sway_dir * deg2rad;
            c.f[12] = ang.0;
            gcall(c, MATH_SIN, [])?;
            let sin_sway = FpuF32(c.f[0]);
            let add_sway = sin_sway * sway;
            let cell_x = rdf(c, cell.wrapping_add(0x20));
            let sway_dir2 = rdf(c, gp.wrapping_add(GP_SWAY_DIR));
            let cell_x_new = cell_x + add_sway;
            let ang_cos = sway_dir2 * deg2rad;
            wrf(c, cell.wrapping_add(0x20), cell_x_new);
            c.f[12] = ang_cos.0;
            gcall(c, MATH_COS, [])?;
            let cos_sway = FpuF32(c.f[0]);
            let add_cos = cos_sway * sway;
            let cell_y = rdf(c, cell.wrapping_add(0x24));
            let wobble_dir = rdf(c, gp.wrapping_add(GP_WOBBLE_DIR));
            let cell_y_new = cell_y + add_cos;
            let ang_wob = wobble_dir * deg2rad;
            wrf(c, cell.wrapping_add(0x24), cell_y_new);
            c.f[12] = ang_wob.0;
            gcall(c, MATH_SIN, [])?;
            let sin_wob = FpuF32(c.f[0]);
            let add_wob_sin = wobble * sin_wob;
            let m0_08 = FpuF32(m0[0][2].0);
            let wobble_dir2 = rdf(c, gp.wrapping_add(GP_WOBBLE_DIR));
            let m0_08_new = m0_08 + add_wob_sin;
            let ang_cos_wob = wobble_dir2 * deg2rad;
            m0[0][2] = VuF32(m0_08_new.0);
            c.f[12] = ang_cos_wob.0;
            gcall(c, MATH_COS, [])?;
            let cos_wob = FpuF32(c.f[0]);
            let add_wob_cos = wobble * cos_wob;
            let m0_18 = FpuF32(m0[1][2].0);
            let m0_18_new = m0_18 + add_wob_cos;
            m0[1][2] = VuF32(m0_18_new.0);

            let cell_rows = read_mat(c, cell);
            let result = vu_mul_mat(c, &cell_rows, &m0);
            vu_write_mat(c, cell, &result);

            i = i.wrapping_add(1);
            let more = (i as i32) < 8;
            c.g[V0][0] = more as u64;
            if !more {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, PLANT_LOOP_HEAD);
            }
        }
        Ok(())
    })
}

// --- VfxScreenTint_Render (0x390f20). ----------------------------------------------------------

/// `void VfxScreenTint_Render(void)` (0x390f20): when the screen tint is enabled and its alpha
/// is not zero, push the renderer draw state, begin the scene, set the full-screen viewport
/// (640x480, or 320x480 offset by 320 when interlaced), reset the top state to the default
/// record with alpha blending, draw a screen-sized quad, end the scene and pop the state.
pub fn vfx_screen_tint_render(c: &mut Cpu) -> R<()> {
    let gp = c.g[GP][0] as u32;
    let enabled = c.lw(gp.wrapping_add(GP_TINT_ENABLED));
    c.g[V0][0] = enabled;
    let visible = if enabled != 0 {
        let alpha = rdf(c, gp.wrapping_add(GP_TINT_ALPHA));
        !alpha.eq_s(FpuF32::ZERO)
    } else {
        false
    };
    if !visible {
        return Ok(());
    }
    let gfx = rd32(c, gp.wrapping_add(GP_GRAPHICS_MAN));
    with_frame(c, TINT_FRAME, |c, frame| -> R<()> {
        // Push the draw state: copy the top 20-byte record one slot up.
        let top = rd32(c, gfx.wrapping_add(GFX_STATE_TOP));
        copy_state(c, top, top.wrapping_add(0x14));
        let new_top = rd32(c, gfx.wrapping_add(GFX_STATE_TOP)).wrapping_add(0x14);
        let vt = rd32(c, gfx.wrapping_add(GFX_VTABLE));
        wr32(c, gfx.wrapping_add(GFX_STATE_TOP), new_top);

        // BeginScene, Begin2D and slot 0x128.
        let slot = VSlot::read(c, vt as u64, SLOT_BEGIN_SCENE);
        call_full(
            c,
            slot.func as u32,
            [slot.this(sx(gfx)), 0, 0, 0, 0, 0, 0, 0],
        )?;
        gfx_vcall(c, gfx, SLOT_BEGIN_2D, [0; 8])?;
        gfx_vcall(c, gfx, SLOT_BEGIN_2D_128, [0; 8])?;

        // Viewport size/offset (f20 width, f21 x offset).
        let mode = c.lw(gfx.wrapping_add(GFX_MODE));
        let (width, xoff) = if mode != 1 {
            let interlace = c.lw(gfx.wrapping_add(GFX_INTERLACE));
            let width = FpuF32(0x43a0_0000); // 320
            let xoff = if interlace != 0 { width } else { FpuF32::ZERO };
            (width, xoff)
        } else {
            (FpuF32(0x4420_0000), FpuF32::ZERO) // 640
        };
        let vt2 = rd32(c, gfx.wrapping_add(GFX_VTABLE));
        let slot = VSlot::read(c, vt2 as u64, SLOT_SET_VIEWPORT);
        c.f[12] = xoff.0;
        c.f[13] = FpuF32::ZERO.0;
        c.f[14] = width.0;
        c.f[15] = FpuF32(0x43f0_0000).0; // 480
        c.f[16] = FpuF32::ZERO.0;
        c.f[17] = FpuF32::ONE.0;
        call_full(
            c,
            slot.func as u32,
            [slot.this(sx(gfx)), 0, 0, 0, 0, 0, 0, 0],
        )?;

        // Reset the top state to the default record, then its bits.
        let top = rd32(c, gfx.wrapping_add(GFX_STATE_TOP));
        copy_state(c, DEFAULT_DRAW_STATE, top);
        let top = rd32(c, gfx.wrapping_add(GFX_STATE_TOP));
        let w8 = (rd32(c, top.wrapping_add(8)) & !0x3e0) | 0xa0;
        let state_bits = rd32(c, gp.wrapping_add(GP_TINT_STATE_BITS));
        wr32(c, top.wrapping_add(8), w8);
        let bits_a2 = state_bits.wrapping_shl(2) & 0x7c;
        // Word +4: five successive masked updates, each reloading the state pointer.
        let word4_updates: [(u32, Option<u32>); 5] = [
            (0xffbf_ffff, Some(0x0040_0000)),
            (0xfe7f_ffff, Some(0x0100_0000)),
            (0xffcf_ffff, None),
            (0xfff0_0fff, Some(0x0001_4000)),
            (0xffff_ff83, Some(bits_a2)),
        ];
        for (mask, bits) in word4_updates {
            let top = rd32(c, gfx.wrapping_add(GFX_STATE_TOP));
            let mut w = rd32(c, top.wrapping_add(4)) & mask;
            if let Some(b) = bits {
                w |= b;
            }
            wr32(c, top.wrapping_add(4), w);
        }
        let top = rd32(c, gfx.wrapping_add(GFX_STATE_TOP));
        c.bus.write16(top.wrapping_add(0x10), 0xffff);

        // Quad positions (z = 0, w = 1).
        let right = xoff + width;
        let y480 = FpuF32(0x43f0_0000);
        for (vertex, (px, py)) in [
            (xoff, FpuF32::ZERO),
            (right, FpuF32::ZERO),
            (xoff, y480),
            (right, y480),
        ]
        .into_iter()
        .enumerate()
        {
            let base = frame.wrapping_add(TINT_VERTEX_SIZE * vertex as u32);
            let pos = base.wrapping_add(TINT_VERTEX_POS);
            wr32(c, pos, px.0);
            wr32(c, pos.wrapping_add(4), py.0);
            wr32(c, pos.wrapping_add(8), 0);
            wr32(c, pos.wrapping_add(0xc), FpuF32::ONE.0);
        }

        // Colour: alpha * rgb * 255, alpha * 255, truncated to ints.
        let alpha = FpuF32(rd32(c, gp.wrapping_add(GP_TINT_ALPHA)));
        let red = alpha * rdf(c, gp.wrapping_add(GP_TINT_RED));
        let green = alpha * rdf(c, gp.wrapping_add(GP_TINT_GREEN));
        let blue = alpha * rdf(c, gp.wrapping_add(GP_TINT_BLUE));
        let c255 = FpuF32(0x437f_0000);
        let red = red * c255;
        let alpha255 = alpha * c255;
        let green = green * c255;
        let blue = blue * c255;
        let r = red.to_i32() as u32;
        let g = green.to_i32() as u32;
        let b = blue.to_i32() as u32;
        let a = alpha255.to_i32() as u32;
        for vertex in 0..4u32 {
            let base = frame.wrapping_add(TINT_VERTEX_SIZE * vertex);
            wr32(c, base.wrapping_add(TINT_VERTEX_Q), FpuF32::ONE.0);
            wr32(c, base.wrapping_add(TINT_VERTEX_COLOUR), r);
            wr32(c, base.wrapping_add(TINT_VERTEX_COLOUR + 4), g);
            wr32(c, base.wrapping_add(TINT_VERTEX_COLOUR + 8), b);
            wr32(c, base.wrapping_add(TINT_VERTEX_COLOUR + 0xc), a);
        }

        // DrawPrimitive(this, 4, vertices, 0).
        gfx_vcall(
            c,
            gfx,
            SLOT_DRAW_PRIMITIVE,
            [0, 4, sx(frame), 0, 0, 0, 0, 0],
        )?;

        // End2D, EndScene, pop the draw state.
        gfx_vcall(c, gfx, SLOT_END_2D, [0; 8])?;
        gfx_vcall(c, gfx, SLOT_END_SCENE, [0; 8])?;
        let top = rd32(c, gfx.wrapping_add(GFX_STATE_TOP));
        let popped = top.wrapping_sub(0x14);
        c.sw(gfx.wrapping_add(GFX_STATE_TOP), sx(popped) as u64);
        c.g[V0][0] = sx(popped);
        Ok(())
    })
}

// --- VfxRenderToggles_Update (0x390c20). ------------------------------------------------------

/// `void VfxRenderToggles_Update(void)` (0x390c20): pass the render toggle flags to the
/// graphics manager's v-table slot 16, then clear the one-shot latch if it is set.
pub fn vfx_render_toggles_update(c: &mut Cpu) -> R<()> {
    let gp = c.g[GP][0] as u32;
    let gfx = rd32(c, gp.wrapping_add(GP_GRAPHICS_MAN));
    let flags = c.lw(gp.wrapping_add(GP_TOGGLES_FLAGS));
    let vt = rd32(c, gfx.wrapping_add(GFX_VTABLE));
    let slot = VSlot::read(c, vt as u64, SLOT_SET_TOGGLES);
    call_full(
        c,
        slot.func as u32,
        [slot.this(sx(gfx)), flags, 0, 0, 0, 0, 0, 0],
    )?;
    let gp = c.g[GP][0] as u32;
    let latch = c.lw(gp.wrapping_add(GP_TOGGLES_LATCH));
    c.g[V0][0] = latch;
    if latch != 0 {
        c.sw(gp.wrapping_add(GP_TOGGLES_LATCH), 0);
    }
    Ok(())
}

// --- VfxVisualEffectsTest_Render (0x38f800). ---------------------------------------------------

/// `void VfxVisualEffectsTest_Render(void)` (0x38f800): the visual-effects test's render hook;
/// draws the world painter's debug view and passes the callee's whole `v0` through.
pub fn vfx_visual_effects_test_render(c: &mut Cpu) -> R<()> {
    let _ = call_full(c, DEBUG_DRAW, [0; 8])?;
    Ok(())
}

// --- Render2D_TransformPoint (0x38e0a8). -------------------------------------------------------

/// `void Render2D_TransformPoint(Vec4* out, const Vec2* p, const Mat4* m)` (0x38e0a8):
/// `out = (m[0]*x + m[3]*y + m[6], m[1]*x + m[4]*y + m[7], 0, 1)`, returning the whole incoming
/// `out` pointer in `v0`.
pub fn render2d_transform_point(c: &mut Cpu, out_full: u64, point: u32, mat: u32) -> u64 {
    let out = out_full as u32;
    let (ox, oy) = render2d_transform_point_value(c, point, mat);
    let q = ((ox.0 as u128) | ((oy.0 as u128) << 32)) | ((FpuF32::ONE.0 as u128) << 96);
    c.bus.write128(out, q);
    out_full
}

/// The transformed `(x, y)` of `Render2D_TransformPoint`, in the old load and operation order:
/// `(m0*x + m3*y + m6, m1*x + m4*y + m7)` (the result's `z` is 0 and `w` is 1).
pub fn render2d_transform_point_value(c: &mut Cpu, point: u32, mat: u32) -> (FpuF32, FpuF32) {
    let y = rdf(c, point.wrapping_add(4));
    let mat3 = rdf(c, mat.wrapping_add(0xc));
    let mat1 = rdf(c, mat.wrapping_add(4));
    let mat4 = rdf(c, mat.wrapping_add(0x10));
    let mat3_y = mat3 * y;
    let x = rdf(c, point);
    let mat0 = rdf(c, mat);
    let mat4_y = mat4 * y;
    let mat1_x = mat1 * x;
    let mat7 = rdf(c, mat.wrapping_add(0x1c));
    let mat0_x = mat0 * x;
    let mat6 = rdf(c, mat.wrapping_add(0x18));
    let y_part = mat1_x + mat4_y;
    let x_part = mat0_x + mat3_y;
    (x_part + mat6, y_part + mat7)
}

// --- LightMan_Create (0x38dbd0). --------------------------------------------------------------

/// `LightMan* LightMan_Create(void)` (0x38dbd0): allocate the `0x14`-byte "LightMan" object,
/// construct it, install the PS2 v-table at `+0` and return the whole allocated pointer.
pub fn light_man_create(c: &mut Cpu) -> R<u64> {
    let alloc_name = sx(LIGHT_MAN_ALLOC_NAME) as u64;
    let ptr_full = call_full(
        c,
        MEM_ALLOC_NAMED,
        [LIGHT_MAN_SIZE as u64, alloc_name, 0, 0, 0, 0, 0, 0],
    )?;
    call_full(c, LIGHT_MAN_CTOR, [ptr_full, 0, 0, 0, 0, 0, 0, 0])?;
    c.sw(ptr_full as u32, LIGHT_MAN_PS2_VTABLE as u64);
    Ok(ptr_full)
}

// --- LightMan empty hooks (0x38dc50..0x38dc68). ------------------------------------------------

/// `void LightMan_EmptyHookA(void* light, float* colour, float intensity)` (0x38dc50).
pub fn light_man_empty_hook_a() {}

/// `void LightMan_EmptyHookB(void* light, float* colour, float* dir, float intensity)`
/// (0x38dc58).
pub fn light_man_empty_hook_b() {}

/// `void LightMan_EmptyHookC(void* light, float* colour, float* pos, int unknown, float
/// intensity)` (0x38dc60).
pub fn light_man_empty_hook_c() {}

/// `void LightMan_EmptyHookD(void* light, float* colour, float* pos, float* dir, float angle,
/// float intensity, float unknown, int unknown)` (0x38dc68).
pub fn light_man_empty_hook_d() {}

// --- LightMan_v05 (0x38dc70). -----------------------------------------------------------------

/// Store the normalised direction of `light` at `frame + V05_DIR`; a zero-length direction is
/// copied unchanged.
fn v05_direction(c: &mut Cpu, light: u32, frame: u32) {
    let dir = frame.wrapping_add(V05_DIR);
    let x = rdf(c, light.wrapping_add(LIGHT_DIR));
    let y = rdf(c, light.wrapping_add(LIGHT_DIR + 4));
    let xx = x * x;
    let z = rdf(c, light.wrapping_add(LIGHT_DIR + 8));
    let yy = y * y;
    let zz = z * z;
    let len2 = (xx + yy) + zz;
    let len = len2.sqrt();
    if len.eq_s(FpuF32::ZERO) {
        wrf(c, dir, x);
        wrf(c, dir.wrapping_add(4), y);
        wrf(c, dir.wrapping_add(8), z);
    } else {
        let inv = FpuF32::ONE.div(len);
        let nz = z * inv;
        let nx = x * inv;
        let ny = y * inv;
        wrf(c, dir.wrapping_add(8), nz);
        wrf(c, dir, nx);
        wrf(c, dir.wrapping_add(4), ny);
    }
}

/// `void LightMan::v05(LightMan* self, Light* lights, int count, int firstId)` (0x38dc70):
/// register `count` light records into instance slots `firstId + i` (virtual `GetInstance`),
/// then call the type's hook with the colour, normalised direction, position and intensity.
pub fn light_man_v05(
    c: &mut Cpu,
    this_full: u64,
    lights: u32,
    count_full: u64,
    first_id: u32,
) -> R<()> {
    let this = this_full as u32;
    let count = count_full as i64;
    with_frame(c, V05_FRAME, |c, frame| -> R<()> {
        if count > 0 {
            let mut light = lights;
            let mut i: u32 = 0;
            loop {
                // Virtual GetInstance(firstId + i): slot 2 of the self v-table at +0.
                let vt = rd32(c, this.wrapping_add(LIGHT_MAN_VTABLE));
                let slot = VSlot::read(c, vt as u64, LIGHT_MAN_GET_INSTANCE_SLOT);
                let id = first_id.wrapping_add(i);
                let slot_full = call_full(
                    c,
                    slot.func as u32,
                    [slot.this(sx(this)), sx(id), 0, 0, 0, 0, 0, 0],
                )?;
                wr32(c, slot_full as u32, light);
                c.g[V0][0] = 1;

                // Colour block {1, r, g, b} and the light kind.
                let colour = frame.wrapping_add(V05_COLOUR);
                let dir = frame.wrapping_add(V05_DIR);
                wr32(c, colour, FpuF32::ONE.0);
                let red = rdf(c, light.wrapping_add(LIGHT_COLOUR));
                let green = rdf(c, light.wrapping_add(LIGHT_COLOUR + 4));
                let blue = rdf(c, light.wrapping_add(LIGHT_COLOUR + 8));
                let kind = c.lw(light.wrapping_add(LIGHT_TYPE)) as i64;
                wr32(c, colour.wrapping_add(4), red.0);
                wr32(c, colour.wrapping_add(8), green.0);
                wr32(c, colour.wrapping_add(0xc), blue.0);

                if kind == LIGHT_SPOT {
                    v05_direction(c, light, frame);
                    let cone = rdf(c, light.wrapping_add(LIGHT_CONE));
                    c.f[12] = cone.0;
                    call_full(c, MATH_ASIN, [0; 8])?;
                    let asin = FpuF32(c.f[0]);
                    let gp = c.g[GP][0] as u32;
                    let half_pi = rdf(c, gp.wrapping_sub(GP_HALF_PI));
                    let angle = half_pi - asin;
                    let byte65 = c.lb(light.wrapping_add(LIGHT_BYTE_65));
                    let byte64 = c.lb(light.wrapping_add(LIGHT_BYTE_64));
                    c.g[V0][0] = byte65;
                    c.f[12] = angle.0;
                    let intensity = rdf(c, light.wrapping_add(LIGHT_INTENSITY));
                    c.f[13] = intensity.0;
                    c.f[14] = FpuF32::from_i32(byte65 as u32 as i32).0;
                    call_full(
                        c,
                        EMPTY_HOOK_D,
                        [
                            slot_full,
                            sx(frame.wrapping_add(V05_COLOUR)),
                            sx(light.wrapping_add(LIGHT_POS)),
                            sx(dir),
                            byte64,
                            0,
                            0,
                            0,
                        ],
                    )?;
                } else {
                    c.g[V0][0] = 2;
                    if kind < LIGHT_POINT {
                        if kind == LIGHT_DIRECTIONAL {
                            v05_direction(c, light, frame);
                            c.f[12] = rdf(c, light.wrapping_add(LIGHT_INTENSITY)).0;
                            call_full(
                                c,
                                EMPTY_HOOK_B,
                                [
                                    slot_full,
                                    sx(frame.wrapping_add(V05_COLOUR)),
                                    sx(dir),
                                    0,
                                    0,
                                    0,
                                    0,
                                    0,
                                ],
                            )?;
                        }
                    } else {
                        c.g[V0][0] = 3;
                        if kind == LIGHT_POINT {
                            c.f[12] = rdf(c, light.wrapping_add(LIGHT_INTENSITY)).0;
                            let byte64 = c.lb(light.wrapping_add(LIGHT_BYTE_64));
                            call_full(
                                c,
                                EMPTY_HOOK_C,
                                [
                                    slot_full,
                                    sx(frame.wrapping_add(V05_COLOUR)),
                                    sx(light.wrapping_add(LIGHT_POS)),
                                    byte64,
                                    0,
                                    0,
                                    0,
                                    0,
                                ],
                            )?;
                        } else if kind == LIGHT_AMBIENT {
                            c.f[12] = rdf(c, light.wrapping_add(LIGHT_INTENSITY)).0;
                            call_full(
                                c,
                                EMPTY_HOOK_A,
                                [
                                    slot_full,
                                    sx(frame.wrapping_add(V05_COLOUR)),
                                    0,
                                    0,
                                    0,
                                    0,
                                    0,
                                    0,
                                ],
                            )?;
                        }
                    }
                }

                i = i.wrapping_add(1);
                light = light.wrapping_add(LIGHT_RECORD_SIZE);
                let more = (sx(i) as i64) < count;
                c.g[V0][0] = more as u64;
                if !more {
                    break;
                }
                if event_due(c) {
                    deliver_event_here(c, V05_LOOP_HEAD);
                }
            }
        }
        Ok(())
    })
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_vfx_plants_update(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = vfx_plants_update(c);
    done_void(c, ra, r);
}

fn a_vfx_screen_tint_render(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = vfx_screen_tint_render(c);
    done_void(c, ra, r);
}

fn a_vfx_render_toggles_update(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = vfx_render_toggles_update(c);
    done_void(c, ra, r);
}

fn a_vfx_visual_effects_test_render(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = vfx_visual_effects_test_render(c);
    done_void(c, ra, r);
}

fn a_render2d_transform_point(c: &mut Cpu) {
    let v = render2d_transform_point(c, arg64(c, 0), arg(c, 1), arg(c, 2));
    c.g[V0][0] = v;
    crate::abi::ret(c);
}

fn a_light_man_create(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = light_man_create(c);
    done_u64(c, ra, r);
}

fn a_light_man_empty_hook_a(c: &mut Cpu) {
    light_man_empty_hook_a();
    crate::abi::ret(c);
}

fn a_light_man_empty_hook_b(c: &mut Cpu) {
    light_man_empty_hook_b();
    crate::abi::ret(c);
}

fn a_light_man_empty_hook_c(c: &mut Cpu) {
    light_man_empty_hook_c();
    crate::abi::ret(c);
}

fn a_light_man_empty_hook_d(c: &mut Cpu) {
    light_man_empty_hook_d();
    crate::abi::ret(c);
}

fn a_light_man_v05(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = light_man_v05(c, arg64(c, 0), arg(c, 1), arg64(c, 2), arg(c, 3));
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0038_ee78, a_vfx_plants_update, "VfxPlants_Update"),
    (
        0x0039_0f20,
        a_vfx_screen_tint_render,
        "VfxScreenTint_Render",
    ),
    (
        0x0039_0c20,
        a_vfx_render_toggles_update,
        "VfxRenderToggles_Update",
    ),
    (
        0x0038_f800,
        a_vfx_visual_effects_test_render,
        "VfxVisualEffectsTest_Render",
    ),
    (
        0x0038_e0a8,
        a_render2d_transform_point,
        "Render2D_TransformPoint",
    ),
    (0x0038_dbd0, a_light_man_create, "LightMan_Create"),
    (0x0038_dc50, a_light_man_empty_hook_a, "LightMan_EmptyHookA"),
    (0x0038_dc58, a_light_man_empty_hook_b, "LightMan_EmptyHookB"),
    (0x0038_dc60, a_light_man_empty_hook_c, "LightMan_EmptyHookC"),
    (0x0038_dc68, a_light_man_empty_hook_d, "LightMan_EmptyHookD"),
    (0x0038_dc70, a_light_man_v05, "LightMan_v05"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, FAKE, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, elf_image, fill};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n25/gates.tsv`, row `lightman_2`).
    const GATE: u32 = DATA + 0x3850;
    const MAGIC: u32 = 0x5e25_0016;

    /// Private fixture range: `DATA + 0xc4_0000 .. DATA + 0xc8_0000`.
    const F: u32 = DATA + 0xc4_0000;
    const RESULT: u32 = F;
    const CFG: u32 = F + 0x40;
    const CFG_CALLS: u32 = CFG;
    const CFG_UNWIND: u32 = CFG + 4;
    const CFG_HIGH: u32 = CFG + 0x10;
    const CFG_ALLOC_RET: u32 = CFG + 0x10;
    const JOURNAL: u32 = F + 0x1000;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put64(c: &mut Cpu, a: u32, v: u64) {
        c.bus.write64(a, v);
    }

    fn full64(r: &mut Rng) -> u64 {
        ((r.next_u32() as u64) << 32) | r.next_u32() as u64
    }

    fn high_bits(r: &mut Rng, seed: u32) -> u64 {
        match seed % 4 {
            0 => 0,
            1 => 0xdead_beef_0000_0000,
            2 => 0xffff_ffff_0000_0000,
            _ => full64(r) & 0xffff_ffff_0000_0000,
        }
    }

    fn clear(c: &mut Cpu, at: u32, words: u32) {
        for i in 0..words {
            c.bus.write32(at.wrapping_add(4 * i), 0);
        }
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        clear(c, CFG, 0x100 / 4);
        clear(c, JOURNAL, 0x1000 / 4);
        r
    }

    // --- VfxPlants_Update. --------------------------------------------------------------------
    // Branches: the 8-phase loop, all four math calls and the sincos per phase, VU0 product and
    // both cell/m0 offsets; edge floats in tweakables/axis/base and mixed raw/float speed words.
    // The event back edge is not reached at 60 Hz.

    const PLANT_MANAGER: u32 = F + 0x10000;
    const PLANT_VT: u32 = F + 0x12000;
    const PLANT_ACC: u32 = F + 0x13000;

    /// ACC into RAM, where the boundary compares it.
    fn capture_acc(c: &mut Cpu) {
        for (k, v) in (0..).zip(c.bus.plat.acc()) {
            put32(c, PLANT_ACC + 4 * k, v);
        }
    }

    fn old_vfx_plants_update(c: &mut Cpu) {
        ssx3_ee::s12::f_0038ee78__generated(c);
        capture_acc(c);
    }

    fn new_vfx_plants_update(c: &mut Cpu) {
        a_vfx_plants_update(c);
        capture_acc(c);
    }

    #[test]
    fn vfx_plants_update_boundary() {
        fakes::boundary(
            old_vfx_plants_update,
            new_vfx_plants_update,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0038_ee78);
                publish_acc(c, [1.0, 2.0, 3.0, 4.0].map(|x: f32| VuF32(x.to_bits())));
                elf_image(c);
                c.bus.write32(GAME_GP + GP_PLANTS_MANAGER, PLANT_MANAGER);
                fill(c, &mut r, PLANT_MANAGER, 0x20 / 4);
                clear(c, PLANT_VT, 0x400 / 4);
                let delta = match seed % 4 {
                    0 => 0u16,
                    1 => 4,
                    2 => (-4i16) as u16,
                    _ => (r.next_u32() as i16 & !3) as u16,
                };
                c.bus.write16(PLANT_VT + SLOT_CLOCK, delta);
                put32(c, PLANT_VT + SLOT_CLOCK + 4, FAKE);
                put32(c, PLANT_MANAGER + MANAGER_VTABLE, PLANT_VT);
                for off in [
                    GP_SWAY_AMP,
                    GP_SWAY_BASE,
                    GP_WOBBLE_AMP,
                    GP_TWIST_AMP,
                    GP_SWAY_DIR,
                    GP_WOBBLE_DIR,
                ] {
                    let v = if seed % 3 == 0 {
                        r.edge_f32()
                    } else {
                        r.f32(90.0)
                    };
                    put32(c, GAME_GP + off, v);
                }
                for (k, off) in [
                    GP_SWAY_SPEED,
                    GP_TWIST_SPEED,
                    GP_WOBBLE_SPEED,
                    GP_WOBBLE_PHASE,
                ]
                .into_iter()
                .enumerate()
                {
                    let v = if (seed / 3 + k as u32) % 2 == 0 {
                        r.next_u32() % 2000
                    } else {
                        r.f32(100.0)
                    };
                    put32(c, GAME_GP + off, v);
                }
                for k in 0..3u32 {
                    let v = if seed % 5 == 0 {
                        r.edge_f32()
                    } else {
                        r.f32(1.0)
                    };
                    put32(c, PLANT_AXIS + 4 * k, v);
                }
                for k in 0..16u32 {
                    let v = if seed % 5 == 0 {
                        r.edge_f32()
                    } else {
                        r.f32(10.0)
                    };
                    put32(c, PLANT_BASE + 4 * k, v);
                }
                for k in 0..128u32 {
                    put32(c, PLANT_CELLS + 4 * k, r.next_u32());
                }
            },
        );
    }

    // --- VfxScreenTint_Render. ----------------------------------------------------------------
    // Branches: tint disabled, alpha zero/-0/denormal, visible 640 mode, 320 with or without the
    // interlace offset, every virtual call's normal return and unwind (unwind indices 0..6),
    // state word masks with random default state/tint bits, and all colour arithmetic. The
    // journal captures the four vertices the DrawPrimitive slot receives. Event back edge not
    // reached at 60 Hz.

    const TINT_GFX: u32 = F + 0x4000;
    const TINT_TOP: u32 = F + 0x6000;
    const TINT_VT: u32 = F + 0x7000;

    fn fake_tint_virtual(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_tint_virtual),
                ssx3_ee::s12::f_0038e0a8__generated,
            );
        }
        let n = c.bus.read32(CFG_CALLS);
        c.bus.write32(CFG_CALLS, n.wrapping_add(1));
        if n == 4 {
            let verts = c.g[A2][0] as u32;
            for i in 0..0xc0 / 4 {
                let v = c.bus.read32(verts.wrapping_add(4 * i));
                c.bus.write32(JOURNAL.wrapping_add(4 * i), v);
            }
        }
        if c.bus.read32(CFG_UNWIND) == n {
            c.pc = 0xdead_0000 | ((n & 0xf) << 4);
            return;
        }
        c.pc = c.g[RA][0] as u32;
    }

    fn old_vfx_screen_tint_render(c: &mut Cpu) {
        ssx3_ee::s12::f_00390f20__generated(c);
    }

    fn new_vfx_screen_tint_render(c: &mut Cpu) {
        a_vfx_screen_tint_render(c);
    }

    #[test]
    fn vfx_screen_tint_render_boundary() {
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s12::OVERRIDE_0038E0A8),
            fake_tint_virtual,
            prev_cell(fake_tint_virtual),
        );
        fakes::boundary(
            old_vfx_screen_tint_render,
            new_vfx_screen_tint_render,
            240,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0039_0f20);
                c.bus.write32(GATE, MAGIC);
                let class = seed % 12;
                let phase = seed / 12;
                let unwind = match class {
                    10 | 11 => (phase % 7) as u32,
                    _ => u32::MAX,
                };
                put32(c, CFG_UNWIND, unwind);

                let enabled = class != 0;
                put32(c, GAME_GP + GP_TINT_ENABLED, enabled as u32);
                let alpha: u32 = match class {
                    1 => 0,
                    2 => 0x8000_0000,
                    3 => 0x0000_0001,
                    0 => 0,
                    _ => {
                        let v = r.f32(2.0);
                        if v == 0 { 0x3f80_0000 } else { v }
                    }
                };
                put32(c, GAME_GP + GP_TINT_ALPHA, alpha);
                for off in [GP_TINT_RED, GP_TINT_GREEN, GP_TINT_BLUE] {
                    let v = if seed % 7 == 0 {
                        r.edge_f32()
                    } else {
                        r.f32(1.0)
                    };
                    put32(c, GAME_GP + off, v);
                }
                put32(c, GAME_GP + GP_TINT_STATE_BITS, r.next_u32());
                put32(c, GAME_GP + GP_GRAPHICS_MAN, TINT_GFX);

                fill(c, &mut r, TINT_GFX, 0x10e0 / 4);
                fill(c, &mut r, TINT_TOP, 0x80 / 4);
                fill(c, &mut r, TINT_VT, 0x300 / 4);
                fill(c, &mut r, DEFAULT_DRAW_STATE, 5);
                let top = TINT_TOP + (seed % 16) * 4;
                put32(c, TINT_GFX + GFX_STATE_TOP, top);
                let mode = match class {
                    4 => 1,
                    5 | 6 | 8 => 0,
                    7 => 2,
                    _ => r.next_u32() % 3,
                };
                put32(c, TINT_GFX + GFX_MODE, mode);
                let interlace = match class {
                    4 | 5 => 0,
                    6 => 1,
                    _ => r.next_u32() & 1,
                };
                put32(c, TINT_GFX + GFX_INTERLACE, interlace);
                put32(c, TINT_GFX + GFX_VTABLE, TINT_VT);
                for slot in [
                    SLOT_BEGIN_SCENE,
                    SLOT_BEGIN_2D,
                    SLOT_BEGIN_2D_128,
                    SLOT_SET_VIEWPORT,
                    SLOT_DRAW_PRIMITIVE,
                    SLOT_END_2D,
                    SLOT_END_SCENE,
                ] {
                    let delta = (r.next_u32() as i16 & !3) as u16;
                    c.bus.write16(TINT_VT + slot, delta);
                    put32(c, TINT_VT + slot + 4, 0x0038_e0a8);
                }
            },
        );
    }

    // --- VfxRenderToggles_Update. -------------------------------------------------------------
    // Branches: latch zero and nonzero; random flags; signed slot delta; target fake logs a0/a1
    // (whole flags lane) and f12/f13. Event back edge not reached.

    const TOGGLES_GFX: u32 = F + 0x4000;
    const TOGGLES_VT: u32 = F + 0x7000;

    fn old_vfx_render_toggles_update(c: &mut Cpu) {
        ssx3_ee::s12::f_00390c20__generated(c);
    }

    fn new_vfx_render_toggles_update(c: &mut Cpu) {
        a_vfx_render_toggles_update(c);
    }

    #[test]
    fn vfx_render_toggles_update_boundary() {
        fakes::boundary(
            old_vfx_render_toggles_update,
            new_vfx_render_toggles_update,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0039_0c20);
                fill(c, &mut r, TOGGLES_GFX, 0x10e0 / 4);
                clear(c, TOGGLES_VT, 0x100 / 4);
                let delta = match seed % 4 {
                    0 => 0u16,
                    1 => 4,
                    2 => (-4i16) as u16,
                    _ => (r.next_u32() as i16 & !3) as u16,
                };
                c.bus.write16(TOGGLES_VT + SLOT_SET_TOGGLES, delta);
                put32(c, TOGGLES_VT + SLOT_SET_TOGGLES + 4, FAKE);
                put32(c, TOGGLES_GFX + GFX_VTABLE, TOGGLES_VT);
                put32(c, GAME_GP + GP_GRAPHICS_MAN, TOGGLES_GFX);
                put32(c, GAME_GP + GP_TOGGLES_FLAGS, r.next_u32());
                let latch = if seed % 2 == 0 { 0 } else { r.next_u32() | 1 };
                put32(c, GAME_GP + GP_TOGGLES_LATCH, latch);
            },
        );
    }

    // --- VfxVisualEffectsTest_Render. ---------------------------------------------------------
    // Branches: the debug-draw flag off (short path) and on with no painter entry; the wrapper
    // returns the real callee's whole v0 and forwards no meaningful argument lanes. Event back
    // edge not reached.

    const VFX_WORLD: u32 = F + 0x100;
    const VFX_MAN: u32 = F + 0x200;
    const VFX_PAINTER: u32 = F + 0x300;
    const VFX_CURRENT: u32 = F + 0x400;

    fn old_vfx_visual_effects_test_render(c: &mut Cpu) {
        ssx3_ee::s12::f_0038f800__generated(c);
    }

    fn new_vfx_visual_effects_test_render(c: &mut Cpu) {
        a_vfx_visual_effects_test_render(c);
    }

    #[test]
    fn vfx_visual_effects_test_render_boundary() {
        fakes::boundary(
            old_vfx_visual_effects_test_render,
            new_vfx_visual_effects_test_render,
            48,
            &|c, seed| {
                let _ = prepare(c, seed, 0x0038_f800);
                put32(c, GAME_GP.wrapping_sub(0x848), VFX_WORLD);
                put32(c, VFX_WORLD + 0x84, VFX_MAN);
                put32(c, VFX_MAN + 0x10, VFX_PAINTER);
                put32(c, VFX_PAINTER + 0x8, VFX_CURRENT);
                put32(c, GAME_GP + 0x13c4, seed % 2);
                put32(c, GAME_GP + 0x770, 0);
                put32(c, VFX_CURRENT + 0x4, 0);
            },
        );
    }

    // --- Render2D_TransformPoint. -------------------------------------------------------------
    // Leaf (no guest calls; boundary_mapped with the kernel map). All six matrix lanes and both
    // point lanes are edge/random floats; the out pointer aliases point or matrix on some seeds
    // and all three pointers carry high bits; the whole incoming out pointer is returned.

    const XFORM_POINT: u32 = F + 0x10000;
    const XFORM_MAT: u32 = F + 0x11000;
    const XFORM_OUT: u32 = F + 0x12000;

    fn old_render2d_transform_point(c: &mut Cpu) {
        ssx3_ee::s12::f_0038e0a8__generated(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn new_render2d_transform_point(c: &mut Cpu) {
        a_render2d_transform_point(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    #[test]
    fn render2d_transform_point_boundary() {
        fakes::boundary_mapped(
            old_render2d_transform_point,
            new_render2d_transform_point,
            120,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0038_e0a8);
                clear(c, RESULT, 4);
                for k in 0..0x40 / 4 {
                    put32(c, XFORM_POINT + 4 * k, r.next_u32());
                    put32(c, XFORM_MAT + 4 * k, r.next_u32());
                    put32(c, XFORM_OUT + 4 * k, r.next_u32());
                }
                for k in 0..2u32 {
                    let v = if seed % 4 == 0 {
                        r.edge_f32()
                    } else {
                        r.f32(100.0)
                    };
                    put32(c, XFORM_POINT + 4 * k, v);
                }
                for off in [0u32, 4, 0xc, 0x10, 0x18, 0x1c] {
                    let v = if seed % 4 == 0 {
                        r.edge_f32()
                    } else {
                        r.f32(100.0)
                    };
                    put32(c, XFORM_MAT + off, v);
                }
                let out = match seed % 4 {
                    0 => XFORM_OUT,
                    1 => XFORM_POINT,
                    2 => XFORM_MAT,
                    _ => XFORM_MAT + 0x10,
                };
                c.g[A0][0] = high_bits(&mut r, seed) | out as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | XFORM_POINT as u64;
                c.g[A2][0] = high_bits(&mut r, seed / 3) | XFORM_MAT as u64;
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- LightMan_Create. --------------------------------------------------------------------
    // Gated fakes: the allocator returns a configured whole pointer (high bits exercised), the
    // constructor is faked (odd seeds) or real (others), and unwind at call 0 (allocator) or 1
    // (faked constructor) reaches both call-return guards. The vtable store after the constructor
    // is compared in RAM.

    const CREATE_PTR: u32 = F + 0x30000;

    fn fake_create_alloc(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_create_alloc),
                ssx3_ee::s10::f_00317d70__generated,
            );
        }
        let n = c.bus.read32(CFG_CALLS);
        c.bus.write32(CFG_CALLS, n.wrapping_add(1));
        if c.bus.read32(CFG_UNWIND) == n {
            c.pc = 0xdead_0000 | ((n & 0xf) << 4);
            return;
        }
        c.g[V0][0] = c.bus.read64(CFG_ALLOC_RET);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_create_ctor(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC || c.bus.read32(GATE + 4) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_create_ctor),
                ssx3_ee::s12::f_0038ae10__generated,
            );
        }
        let n = c.bus.read32(CFG_CALLS);
        c.bus.write32(CFG_CALLS, n.wrapping_add(1));
        if c.bus.read32(CFG_UNWIND) == n {
            c.pc = 0xdead_0000 | ((n & 0xf) << 4);
            return;
        }
        c.pc = c.g[RA][0] as u32;
    }

    fn old_light_man_create(c: &mut Cpu) {
        ssx3_ee::s12::f_0038dbd0__generated(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn new_light_man_create(c: &mut Cpu) {
        a_light_man_create(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    #[test]
    fn light_man_create_boundary() {
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317D70),
            fake_create_alloc,
            prev_cell(fake_create_alloc),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s12::OVERRIDE_0038AE10),
            fake_create_ctor,
            prev_cell(fake_create_ctor),
        );
        fakes::boundary(
            old_light_man_create,
            new_light_man_create,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0038_dbd0);
                c.bus.write32(GATE, MAGIC);
                let class = seed % 4;
                let fake_ctor = matches!(class, 1 | 2);
                if fake_ctor {
                    c.bus.write32(GATE + 4, MAGIC);
                }
                let unwind = match class {
                    0 => 0u32,
                    1 => 1,
                    _ => u32::MAX,
                };
                put32(c, CFG_UNWIND, unwind);
                let ptr_full = high_bits(&mut r, seed / 4) | CREATE_PTR as u64;
                put64(c, CFG_ALLOC_RET, ptr_full);
                fill(c, &mut r, CREATE_PTR, 0x40 / 4);
                put32(c, GAME_GP + 0x2a9c, r.next_u32());
                put64(c, RESULT, 0);
            },
        );
    }

    // --- LightMan empty hooks. ---------------------------------------------------------------
    // Leaves (no calls; boundary_mapped with the kernel map): random registers/object bytes,
    // v0 and all RAM unchanged.

    fn empty_hook_boundary(entry: u32, old: fn(&mut Cpu), new: fn(&mut Cpu)) {
        fakes::boundary_mapped(
            old,
            new,
            24,
            &|c, seed| {
                let mut r = prepare(c, seed, entry);
                fill(c, &mut r, F + 0x10000, 0x100 / 4);
                c.g[A0][0] = high_bits(&mut r, seed) | (F + 0x10000 + (seed % 4) * 4) as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    fn old_empty_hook_a(c: &mut Cpu) {
        ssx3_ee::s12::f_0038dc50__generated(c);
    }
    fn new_empty_hook_a(c: &mut Cpu) {
        a_light_man_empty_hook_a(c);
    }
    fn old_empty_hook_b(c: &mut Cpu) {
        ssx3_ee::s12::f_0038dc58__generated(c);
    }
    fn new_empty_hook_b(c: &mut Cpu) {
        a_light_man_empty_hook_b(c);
    }
    fn old_empty_hook_c(c: &mut Cpu) {
        ssx3_ee::s12::f_0038dc60__generated(c);
    }
    fn new_empty_hook_c(c: &mut Cpu) {
        a_light_man_empty_hook_c(c);
    }
    fn old_empty_hook_d(c: &mut Cpu) {
        ssx3_ee::s12::f_0038dc68__generated(c);
    }
    fn new_empty_hook_d(c: &mut Cpu) {
        a_light_man_empty_hook_d(c);
    }

    #[test]
    fn light_man_empty_hook_a_boundary() {
        empty_hook_boundary(0x0038_dc50, old_empty_hook_a, new_empty_hook_a);
    }

    #[test]
    fn light_man_empty_hook_b_boundary() {
        empty_hook_boundary(0x0038_dc58, old_empty_hook_b, new_empty_hook_b);
    }

    #[test]
    fn light_man_empty_hook_c_boundary() {
        empty_hook_boundary(0x0038_dc60, old_empty_hook_c, new_empty_hook_c);
    }

    #[test]
    fn light_man_empty_hook_d_boundary() {
        empty_hook_boundary(0x0038_dc68, old_empty_hook_d, new_empty_hook_d);
    }

    // --- LightMan_v05. ------------------------------------------------------------------------
    // Gated fakes for GetInstance, Math_Asin and the four hooks: the instance table and slot
    // pointer live in the fixture, GetInstance returns a whole pointer with selected high bits
    // (forwarded as whole a0 to the hooks), a journal records every hook's colour/direction
    // blocks and f12..f14 lanes, and unwind indices 0..11 across phases 0..11 cover every reached
    // GetInstance, Math_Asin and hook call-return guard (phase 12 is the normal-return path).
    // Light classes cover zero/negative counts, directional (random and zero-length), point,
    // ambient, spot and invalid types, and 1..3-light loops. The event back edge is not reached
    // at 60 Hz.

    const V05_SELF: u32 = F + 0x20000;
    const V05_LIGHTS: u32 = F + 0x21000;
    const V05_SLOTS: u32 = F + 0x22000;

    fn v05_fake_begin(c: &mut Cpu) -> Option<u32> {
        let n = c.bus.read32(CFG_CALLS);
        c.bus.write32(CFG_CALLS, n.wrapping_add(1));
        if c.bus.read32(CFG_UNWIND) == n {
            c.pc = 0xdead_0000 | ((n & 0xf) << 4);
            return None;
        }
        Some(n)
    }

    fn v05_record(c: &mut Cpu, n: u32, hook_kind: u32) {
        let rec = JOURNAL.wrapping_add((n % 32) * 0x40);
        let (f12, f13, f14) = (c.f[12], c.f[13], c.f[14]);
        put32(c, rec, hook_kind);
        put32(c, rec + 4, f12);
        put32(c, rec + 8, f13);
        put32(c, rec + 0xc, f14);
        let colour = c.g[A1][0] as u32;
        for k in 0..4u32 {
            let v = c.bus.read32(colour.wrapping_add(4 * k));
            put32(c, rec + 0x10 + 4 * k, v);
        }
        match hook_kind {
            1 => {
                let dir = c.g[A2][0] as u32;
                for k in 0..3u32 {
                    let v = c.bus.read32(dir.wrapping_add(4 * k));
                    put32(c, rec + 0x20 + 4 * k, v);
                }
            }
            2 => {
                let pos = c.g[A2][0] as u32;
                for k in 0..3u32 {
                    let v = c.bus.read32(pos.wrapping_add(4 * k));
                    put32(c, rec + 0x20 + 4 * k, v);
                }
            }
            3 => {
                let pos = c.g[A2][0] as u32;
                let dir = c.g[A3][0] as u32;
                for k in 0..3u32 {
                    let pv = c.bus.read32(pos.wrapping_add(4 * k));
                    let dv = c.bus.read32(dir.wrapping_add(4 * k));
                    put32(c, rec + 0x20 + 4 * k, pv);
                    put32(c, rec + 0x2c + 4 * k, dv);
                }
            }
            _ => {}
        }
    }

    fn fake_v05_get_instance(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_v05_get_instance),
                ssx3_ee::s13::f_00394c88__generated,
            );
        }
        if let Some(_n) = v05_fake_begin(c) {
            let self_lo = c.g[A0][0] as u32;
            let id = c.g[A1][0] as u32;
            let table = c.bus.read32(self_lo.wrapping_add(LIGHT_MAN_INSTANCES));
            let slot = table.wrapping_add(id.wrapping_shl(2));
            let high = c.bus.read32(CFG_HIGH) as u64;
            c.g[V0][0] = (high << 32) | slot as u64;
            c.pc = c.g[RA][0] as u32;
        }
    }

    fn fake_v05_asin(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_v05_asin),
                ssx3_ee::s10::f_0031c128__generated,
            );
        }
        if v05_fake_begin(c).is_some() {
            fall_back(
                c,
                prev_cell(fake_v05_asin),
                ssx3_ee::s10::f_0031c128__generated,
            );
        }
    }

    fn fake_v05_hook_a(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_v05_hook_a),
                ssx3_ee::s12::f_0038dc50__generated,
            );
        }
        if let Some(n) = v05_fake_begin(c) {
            v05_record(c, n, 0);
            c.pc = c.g[RA][0] as u32;
        }
    }

    fn fake_v05_hook_b(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_v05_hook_b),
                ssx3_ee::s12::f_0038dc58__generated,
            );
        }
        if let Some(n) = v05_fake_begin(c) {
            v05_record(c, n, 1);
            c.pc = c.g[RA][0] as u32;
        }
    }

    fn fake_v05_hook_c(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_v05_hook_c),
                ssx3_ee::s12::f_0038dc60__generated,
            );
        }
        if let Some(n) = v05_fake_begin(c) {
            v05_record(c, n, 2);
            c.pc = c.g[RA][0] as u32;
        }
    }

    fn fake_v05_hook_d(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_v05_hook_d),
                ssx3_ee::s12::f_0038dc68__generated,
            );
        }
        if let Some(n) = v05_fake_begin(c) {
            v05_record(c, n, 3);
            c.pc = c.g[RA][0] as u32;
        }
    }

    fn v05_set_dir(c: &mut Cpu, r: &mut Rng, light: u32, mode: u32) {
        let dir = match mode % 3 {
            0 => [r.f32(1000.0), r.f32(1000.0), r.f32(1000.0)],
            1 => [0, 0, 0],
            _ => [0x8000_0000, 0x0000_0123, 0x8000_0001],
        };
        for k in 0..3u32 {
            put32(c, light + LIGHT_DIR + 4 * k, dir[k as usize]);
        }
    }

    fn v05_set_light(c: &mut Cpu, mut r: &mut Rng, light: u32, kind: i32, dir_mode: u32) {
        fill(c, &mut r, light, LIGHT_RECORD_SIZE / 4);
        put32(c, light + LIGHT_TYPE, kind as u32);
        put32(c, light + LIGHT_INTENSITY, r.f32(10.0));
        for k in 0..3u32 {
            put32(c, light + LIGHT_COLOUR + 4 * k, r.f32(2.0));
        }
        v05_set_dir(c, r, light, dir_mode);
        put32(c, light + LIGHT_CONE, r.f32(1.0));
        let b64 = match r.next_u32() % 3 {
            0 => 0u8,
            1 => 0xff,
            _ => r.next_u32() as u8,
        };
        let b65 = match r.next_u32() % 3 {
            0 => 0u8,
            1 => 0xfe,
            _ => r.next_u32() as u8,
        };
        c.bus.write8(light + LIGHT_BYTE_64, b64);
        c.bus.write8(light + LIGHT_BYTE_65, b65);
    }

    fn old_light_man_v05(c: &mut Cpu) {
        ssx3_ee::s12::f_0038dc70__generated(c);
    }

    fn new_light_man_v05(c: &mut Cpu) {
        a_light_man_v05(c);
    }

    #[test]
    fn light_man_v05_boundary() {
        use std::ptr::addr_of_mut;
        hook(
            addr_of_mut!(ssx3_ee::s13::OVERRIDE_00394C88),
            fake_v05_get_instance,
            prev_cell(fake_v05_get_instance),
        );
        hook(
            addr_of_mut!(ssx3_ee::s10::OVERRIDE_0031C128),
            fake_v05_asin,
            prev_cell(fake_v05_asin),
        );
        hook(
            addr_of_mut!(ssx3_ee::s12::OVERRIDE_0038DC50),
            fake_v05_hook_a,
            prev_cell(fake_v05_hook_a),
        );
        hook(
            addr_of_mut!(ssx3_ee::s12::OVERRIDE_0038DC58),
            fake_v05_hook_b,
            prev_cell(fake_v05_hook_b),
        );
        hook(
            addr_of_mut!(ssx3_ee::s12::OVERRIDE_0038DC60),
            fake_v05_hook_c,
            prev_cell(fake_v05_hook_c),
        );
        hook(
            addr_of_mut!(ssx3_ee::s12::OVERRIDE_0038DC68),
            fake_v05_hook_d,
            prev_cell(fake_v05_hook_d),
        );
        fakes::boundary(old_light_man_v05, new_light_man_v05, 130, &|c, seed| {
            let mut r = prepare(c, seed, 0x0038_dc70);
            elf_image(c);
            c.bus.write32(GATE, MAGIC);
            let class = seed % 10;
            let phase = (seed / 10) % 20;
            let unwind = if phase < 12 { phase } else { u32::MAX };
            put32(c, CFG_UNWIND, unwind);
            let high = match phase % 4 {
                0 => 0u32,
                1 => 0xdead_beef,
                2 => 0xffff_ffff,
                _ => r.next_u32(),
            };
            put32(c, CFG_HIGH, high);

            fill(c, &mut r, V05_SELF, 0x40 / 4);
            put32(c, V05_SELF, LIGHT_MAN_PS2_VTABLE);
            // Its `GetInstance` slot: what is added to the manager, and the function.
            let slot = LIGHT_MAN_PS2_VTABLE + LIGHT_MAN_GET_INSTANCE_SLOT;
            let added = seed % 3 * 0x10;
            put32(c, slot, added);
            put32(c, slot + 4, 0x0039_4c88);
            put32(c, V05_SELF + LIGHT_MAN_INSTANCES, V05_SLOTS + 0x200);
            put32(c, V05_SELF + added + LIGHT_MAN_INSTANCES, V05_SLOTS);
            fill(c, &mut r, V05_SLOTS, 0x400 / 4);
            fill(c, &mut r, V05_LIGHTS, 4 * LIGHT_RECORD_SIZE / 4);

            let count_full: u64;
            let first_id: u32 = [0u32, 1, 7, 40][(phase % 4) as usize];
            let mut kind_list: [i32; 4] = [LIGHT_DIRECTIONAL as i32; 4];
            let mut n = 0u32;
            match class {
                0 => count_full = 0,
                1 => {
                    count_full = if phase % 2 == 0 {
                        0xffff_ffff_ffff_fffe
                    } else {
                        0xdead_beef_0000_0000
                    };
                }
                2 => {
                    count_full = 1;
                    kind_list[0] = LIGHT_DIRECTIONAL as i32;
                    n = 1;
                }
                3 => {
                    count_full = 1;
                    kind_list[0] = LIGHT_DIRECTIONAL as i32;
                    n = 1;
                }
                4 => {
                    count_full = 1;
                    kind_list[0] = LIGHT_POINT as i32;
                    n = 1;
                }
                5 => {
                    count_full = 1;
                    kind_list[0] = LIGHT_AMBIENT as i32;
                    n = 1;
                }
                6 => {
                    count_full = 1;
                    kind_list[0] = LIGHT_SPOT as i32;
                    n = 1;
                }
                7 => {
                    count_full = 2;
                    kind_list[0] = LIGHT_DIRECTIONAL as i32;
                    kind_list[1] = LIGHT_POINT as i32;
                    n = 2;
                }
                8 => {
                    count_full = 1;
                    kind_list[0] = if phase % 2 == 0 { 4 } else { -1 };
                    n = 1;
                }
                _ => {
                    count_full = 3;
                    kind_list[0] = LIGHT_POINT as i32;
                    kind_list[1] = LIGHT_SPOT as i32;
                    kind_list[2] = LIGHT_AMBIENT as i32;
                    n = 3;
                }
            }
            for i in 0..n {
                let light = V05_LIGHTS + i * LIGHT_RECORD_SIZE;
                let dir_mode = match class {
                    3 => 1 + (phase % 2),
                    6 => (phase + i) % 3,
                    _ => (phase + i) % 3,
                };
                v05_set_light(c, &mut r, light, kind_list[i as usize], dir_mode);
            }
            c.g[A0][0] = high_bits(&mut r, seed) | V05_SELF as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 2) | V05_LIGHTS as u64;
            c.g[A2][0] = count_full;
            c.g[A3][0] = high_bits(&mut r, seed / 3) | first_id as u64;
        });
    }
}
