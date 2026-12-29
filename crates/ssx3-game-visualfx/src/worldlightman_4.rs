//! `worldlightman_4` (visualfx), native (`docs/plans/single-loop.md`, cluster n27, list
//! `list-n27-visualfx-worldlightman-4`): the fog-particle batcher, the rider attack/power-up
//! reset thunks and the rider cheat-code constructor/reset/clear helpers from
//! `src/visualfx/worldlightman.cpp`.
//!
//! The fog output list is the typed `FogParticleMan` (`ssx3_game_base::fog`: count and sprites).
//! The sort keys are the typed `FogSortKeys` (`with_fog_keys`). Guest objects, meshes, parts,
//! vertices and the graphics manager stay in guest RAM at their real layouts and addresses,
//! reached through the named offsets below. Calls into code that is still register-level
//! (`UpdateViewMatrices`, `cRider_cRider`, `memset`, `RiderBase_ClearCheatCode`,
//! `RiderBase_ResetAttackFX`, `RiderBase_ResetPowerUpTrail`) stay whole 64-bit `call_full` calls by address, so the call
//! logs match the generated bodies' (same-unit calls included).
//!
//! `WorldLightMan_AddPointLights` (0x002f5af0) keeps its strongest-light list in Rust: the
//! owned core [`find_strongest_lights_at`] (in `worldlightman`) replaces the old body's
//! `0xd0`-byte frame buffer that legacy `WorldLightMan_FindStrongestLights` filled through `a3`.
//! The point is read once and goes by value through the cores (`light_contribution_at`,
//! `irradiance_add_dynamic_light_at`): no guest call remains.
//!
//! Floats: the fog batcher's FPU work (box-centre sums/halves, fade, depth conversion, near
//! ramp, projection divide and colour scaling) runs on [`FpuF32`] in the old operation order;
//! its VU0 matrix-vector products and corner add/subtract run lane by lane on [`VuF32`] through
//! [`row_combine`] in the old `mula`/`madda`/`madda`/`madd` order. No plain `f32` arithmetic
//! reaches guest memory or a comparison.
//!
//! `RiderBase_CtorCheatCode`, when run as a base constructor (`in_chrg == 0`), copies two vtable
//! templates (`0x48` and `0xb0` bytes) to its own stack frame (`0x130` bytes), patches the
//! halfword deltas at `frame+8` and `frame+0x58`, and stores the frame addresses in the rider's
//! `+0x6e8`/`+0x6c0` hook fields (the compiler's virtual-base fix-up; the pointers dangle after
//! return). The copies are lent guest memory (`scratch::lend`) of the old frame's size, at the
//! old offsets, so the stored addresses are the same.
//!
//! Not reproduced on purpose: cycle charges; guest stack frames and saved registers (apart from
//! the vtable copies above); event back-edge delivery timing (native code charges no cycles, so
//! the 60 Hz boundary fixtures never make an event due); FPU/GPR/VU0 scratch leftovers; stale
//! argument lanes for callees that ignore them (the thunks and `RiderBase_ClearCheatCode` only
//! forward the lanes their callees read). Kernel services: none.

use crate::abi::{arg, arg64, ret};
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::ps2f::{FpuF32, VuF32};
use crate::worldlightman::find_strongest_lights_at;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::fog::{MAX_SPRITES, read_fog_man, with_fog_keys, with_fog_man};
use ssx3_game_base::scratch::lend;
use ssx3_game_base::vbase::{set_vbase, vbase};
use ssx3_game_render::particle_7::irradiance_add_dynamic_light_at;

type R<T> = Result<T, Unwound>;
type V4 = [VuF32; 4];
type Mat4 = [V4; 4];

// --- Guest functions still called by address. --------------------------------------------------

/// `void PS2GraphicsMan_UpdateViewMatrices(PS2GraphicsMan* gfx)`.
const UPDATE_VIEW_MATRICES: u32 = 0x0037_d968;
/// `void cRider_cRider(Rider* rider)`.
const RIDER_CTOR: u32 = 0x0011_b698;
/// `void RiderBase_ClearCheatCode(RiderBase* self)`.
const CLEAR_CHEAT_CODE: u32 = 0x002f_64f0;
/// `void memset(void* dst, int value, int size)`.
const MEMSET: u32 = 0x0041_6210;
/// `void RiderBase_ResetAttackFX(Rider* rider)`.
const RESET_ATTACK_FX: u32 = 0x002f_1148;
/// `void RiderBase_ResetPowerUpTrail(Rider* rider)`.
const RESET_POWER_UP_TRAIL: u32 = 0x002e_adc0;

// --- Guest data, layouts and constants. --------------------------------------------------------

/// `gp + 0x2a90`: the graphics manager pointer.
const FOG_V02_GP_GFX: u32 = 0x2a90;
/// Graphics manager fields: sprite scale x/y, the view matrix, the clip box and the
/// "matrices current" flag.
const FOG_V02_GFX_SCALE_X: u32 = 0x6af0;
const FOG_V02_GFX_SCALE_Y: u32 = 0x6b04;
const FOG_V02_GFX_VIEW: u32 = 0x6b30;
const FOG_V02_GFX_MIN_X: u32 = 0x6b70;
const FOG_V02_GFX_MIN_Y: u32 = 0x6b74;
const FOG_V02_GFX_MAX_Z: u32 = 0x6b78;
const FOG_V02_GFX_MAX_X: u32 = 0x6b80;
const FOG_V02_GFX_MAX_Y: u32 = 0x6b84;
const FOG_V02_GFX_MIN_Z: u32 = 0x6b88;
const FOG_V02_GFX_VIEW_VALID: u32 = 0x6b90;

/// `gp - off` `.lit4` constants (subtracted from `gp`): far cut-off, fade start, fade scale,
/// near ramp end and near ramp scale.
const FOG_V02_LIT_FAR: u32 = 0x3c58;
const FOG_V02_LIT_FADE_START: u32 = 0x3c54;
const FOG_V02_LIT_FADE_SCALE: u32 = 0x3c50;
const FOG_V02_LIT_NEAR_END: u32 = 0x3c4c;
const FOG_V02_LIT_NEAR_SCALE: u32 = 0x3c48;

/// Fog object fields: world matrix (`+0x10`), mesh (`+0x64`), bounding box min (`+0x68`) and max
/// (`+0x74`).
const FOG_V02_OBJ_MAT: u32 = 0x10;
const FOG_V02_OBJ_MESH: u32 = 0x64;
const FOG_V02_OBJ_MIN: u32 = 0x68;
const FOG_V02_OBJ_MAX: u32 = 0x74;

/// Mesh fields: part count (`+4`), list (`+8`); the list's part pointer is at `+4`.
const FOG_V02_MESH_COUNT: u32 = 0x4;
const FOG_V02_MESH_LIST: u32 = 0x8;
const FOG_V02_LIST_PART: u32 = 0x4;

/// Part fields: vertex count (`+0x1c`) and vertices (`+0x20`), 0x1c bytes each (position at
/// `+0`, colour rgb at `+0xc`, size at `+0x18`).
const FOG_V02_PART_COUNT: u32 = 0x1c;
const FOG_V02_PART_VERTS: u32 = 0x20;
const FOG_V02_VERT_SIZE: u32 = 0x1c;
const FOG_V02_VERT_SIZE_OFF: u32 = 0x18;
const FOG_V02_VERT_COLOUR: u32 = 0xc;

/// Vtable templates and this-adjustment constants of `RiderBase_CtorCheatCode`.
const CHEAT_OWNER_6E8: u32 = 0x6e8;
const CHEAT_OWNER_6D0: u32 = 0x6d0;
const CHEAT_OWNER_6C0: u32 = 0x6c0;
const CHEAT_RIDER_OFFSET: u32 = 0x10;
const CHEAT_TABLE_A: u32 = 0x0048_86e0;
const CHEAT_TABLE_B: u32 = 0x0048_8728;
const CHEAT_TABLE_MID: u32 = 0x0045_9b90;
const CHEAT_COPY_A: u32 = 0x48;
const CHEAT_COPY_B: u32 = 0xb0;
const CHEAT_COPY_B_AT: u32 = 0x50;
const CHEAT_FRAME: u32 = 0x130;

/// `RiderBase_ClearCheatCode`: the cleared word at `self + 4`.
const CHEAT_CODE_OFFSET: u32 = 0x4;
const CHEAT_CODE_BYTES: u32 = 4;

// --- Helpers. ----------------------------------------------------------------------------------

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return its
/// whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    for (r, v) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(regs) {
        c.g[r][0] = v;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

fn copy_dwords(c: &mut Cpu, from: u32, to: u32, bytes: u32) {
    for k in (0..bytes).step_by(8) {
        let v = c.bus.read64(from.wrapping_add(k));
        c.bus.write64(to.wrapping_add(k), v);
    }
}

#[inline]
fn rdf(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(c.bus.read32(a))
}

#[inline]
fn rdq(c: &mut Cpu, a: u32) -> V4 {
    let q = c.bus.read128(a);
    [
        VuF32(q as u32),
        VuF32((q >> 32) as u32),
        VuF32((q >> 64) as u32),
        VuF32((q >> 96) as u32),
    ]
}

fn rows_at(c: &mut Cpu, a: u32) -> Mat4 {
    [
        rdq(c, a),
        rdq(c, a.wrapping_add(0x10)),
        rdq(c, a.wrapping_add(0x20)),
        rdq(c, a.wrapping_add(0x30)),
    ]
}

/// The old VU0 `mula`/`madda`/`madda`/`madd` row combination, lane by lane.
fn row_combine(rows: &Mat4, v: V4) -> V4 {
    let mut out = [VuF32::ZERO; 4];
    for l in 0..4 {
        let acc = rows[0][l] * v[0];
        let acc = VuF32::madd(acc, rows[1][l], v[1]);
        let acc = VuF32::madd(acc, rows[2][l], v[2]);
        out[l] = VuF32::madd(acc, rows[3][l], v[3]);
    }
    out
}

fn add4(a: V4, b: V4) -> V4 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2], a[3] + b[3]]
}

fn sub4(a: V4, b: V4) -> V4 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2], a[3] - b[3]]
}

// --- cPS2FogParticleMan_v02 (0x2dc190). --------------------------------------------------------

/// One corner's clipping outcode: bit 2 x < min, 1 x > max, 8 y < min, 4 y > max, 0x20 z > max,
/// 0x10 z < min; all but 0x10 flipped when w < 0. The x/y bounds are the saved ones from the
/// first corner (`f5`/`f4`/`f3`/`f2` of the old body); `z_range` is `[min, max]`.
fn corner_outcode(corner: [f32; 4], bounds: [FpuF32; 4], z_range: [FpuF32; 2]) -> u32 {
    let fx = |v: f32| FpuF32(v.to_bits());
    let mut code = 0u32;
    let x = fx(corner[0]);
    if x.lt(bounds[0]) {
        code |= 2;
    }
    if bounds[1].lt(x) {
        code |= 1;
    }
    let y = fx(corner[1]);
    if y.lt(bounds[2]) {
        code |= 8;
    }
    if bounds[3].lt(y) {
        code |= 4;
    }
    if fx(corner[3]).lt(FpuF32::ZERO) {
        code ^= 0x2f;
    } else {
        let z = fx(corner[2]);
        if z_range[1].lt(z) {
            code |= 0x20;
        }
        if z.lt(z_range[0]) {
            code |= 0x10;
        }
    }
    code
}

/// The four lanes of a projected corner as the typed sprite stores them.
fn lanes(v: V4) -> [f32; 4] {
    [
        f32::from_bits(v[0].0),
        f32::from_bits(v[1].0),
        f32::from_bits(v[2].0),
        f32::from_bits(v[3].0),
    ]
}

/// Append one fog quad for the transformed vertex `p` (original `w` in lane 3) with `depth` and
/// non-zero `alpha`: sort entry, projected corners, clip test, then `(alpha, r, g, b) * 128`.
/// The corners stay in the sprite when the clip rejects (the count is not incremented). A count
/// outside the 256 sprites halts (the old body would write past the block).
fn fog_emit(
    c: &mut Cpu,
    out: u32,
    gfx: u32,
    clip: u64,
    v_ptr: u32,
    p: V4,
    depth: i32,
    alpha: FpuF32,
) {
    let count = read_fog_man(c, out, |m| m.num_sphere);
    if !(0..MAX_SPRITES as i32).contains(&count) {
        (c.hooks.fatal)(
            c,
            0x002d_c190,
            &format!("cPS2FogParticleMan_v02: {count} of {MAX_SPRITES} fog sprites"),
        );
        return;
    }
    let id = count as u32;
    let w = FpuF32(p[3].0);
    let inv_w = FpuF32::ONE.div(w);
    with_fog_keys(c, |k| {
        k.keys[id as usize].idx = id as i32;
        k.keys[id as usize].z = depth;
    });
    let px = FpuF32(p[0].0) * inv_w;
    let py = FpuF32(p[1].0) * inv_w;
    let size = rdf(c, v_ptr.wrapping_add(FOG_V02_VERT_SIZE_OFF));
    let scale_x = rdf(c, gfx.wrapping_add(FOG_V02_GFX_SCALE_X));
    let s = size * inv_w;
    let scale_y = rdf(c, gfx.wrapping_add(FOG_V02_GFX_SCALE_Y));
    let off_y = scale_y * s;
    let off_x = scale_x * s;
    let q = [VuF32(px.0), VuF32(py.0), p[2], VuF32(inv_w.0)];
    let off = [VuF32(off_x.0), VuF32(off_y.0), VuF32::ZERO, VuF32::ZERO];
    let corner_a = lanes(sub4(q, off));
    let corner_b = lanes(add4(q, off));
    let clip_bounds = if clip != 0 {
        let min_x = rdf(c, gfx.wrapping_add(FOG_V02_GFX_MIN_X));
        let max_x = rdf(c, gfx.wrapping_add(FOG_V02_GFX_MAX_X));
        let min_y = rdf(c, gfx.wrapping_add(FOG_V02_GFX_MIN_Y));
        let max_y = rdf(c, gfx.wrapping_add(FOG_V02_GFX_MAX_Y));
        let min_z = rdf(c, gfx.wrapping_add(FOG_V02_GFX_MIN_Z));
        let max_z = rdf(c, gfx.wrapping_add(FOG_V02_GFX_MAX_Z));
        Some(([min_x, max_x, min_y, max_y], [min_z, max_z]))
    } else {
        None
    };
    let f128 = FpuF32(0x4300_0000);
    let colour = [
        (alpha * f128).0,
        (rdf(c, v_ptr.wrapping_add(FOG_V02_VERT_COLOUR)) * f128).0,
        (rdf(c, v_ptr.wrapping_add(FOG_V02_VERT_COLOUR + 4)) * f128).0,
        (rdf(c, v_ptr.wrapping_add(FOG_V02_VERT_COLOUR + 8)) * f128).0,
    ];
    with_fog_man(c, out, |m| {
        let sprite = &mut m.sprites[id as usize];
        sprite.top_left = corner_a;
        sprite.bottom_right = corner_b;
        if let Some((bounds, z_range)) = clip_bounds {
            let code_a = corner_outcode(sprite.top_left, bounds, z_range);
            let code_b = corner_outcode(sprite.bottom_right, bounds, z_range);
            if code_a & code_b != 0 {
                return;
            }
        }
        sprite.colour = colour.map(f32::from_bits);
        m.num_sphere = count + 1;
    });
}

/// `void cPS2FogParticleMan_v02(FogList* out, FogObj** objs, int n, int clip)` (0x2dc190): queue
/// the fog particles of `n` objects. Each object whose bounding-box centre is nearer than 25000
/// gets a distance fade; each vertex of its mesh parts is transformed, faded, projected and
/// appended to `out` as a screen quad unless both corners are outside one clip plane. The whole
/// 64-bit `n` and `clip` lanes are compared as the old body does.
pub fn ps2_fog_particle_man_v02(c: &mut Cpu, out: u32, objs: u32, n: u64, clip: u64) -> R<()> {
    let gp = c.g[GP][0] as u32;
    let gfx_full = c.lw(gp.wrapping_add(FOG_V02_GP_GFX));
    let gfx = gfx_full as u32;
    if c.lw(gfx.wrapping_add(FOG_V02_GFX_VIEW_VALID)) == 0 {
        call_full(c, UPDATE_VIEW_MATRICES, [gfx_full, 0, 0, 0, 0, 0, 0, 0])?;
    }

    if (n as i64) > 0 {
        let view_addr = gfx.wrapping_add(FOG_V02_GFX_VIEW);
        let half = FpuF32(0x3f00_0000);
        let one = FpuF32::ONE;
        let gp = c.g[GP][0] as u32;
        let far = rdf(c, gp.wrapping_sub(FOG_V02_LIT_FAR));
        let mut index: i32 = 0;
        while (index as i64) < (n as i64) {
            let next = index.wrapping_add(1);
            let obj_ptr = objs.wrapping_add((index as u32) << 2);
            let obj = c.lw(obj_ptr) as u32;
            let max_x = rdf(c, obj.wrapping_add(FOG_V02_OBJ_MAX));
            let min_x = rdf(c, obj.wrapping_add(FOG_V02_OBJ_MIN));
            let min_y = rdf(c, obj.wrapping_add(FOG_V02_OBJ_MIN + 4));
            let sum_x = min_x + max_x;
            let max_y = rdf(c, obj.wrapping_add(FOG_V02_OBJ_MAX + 4));
            let max_z = rdf(c, obj.wrapping_add(FOG_V02_OBJ_MAX + 8));
            let min_z = rdf(c, obj.wrapping_add(FOG_V02_OBJ_MIN + 8));
            let sum_y = min_y + max_y;
            let cx = sum_x * half;
            let sum_z = min_z + max_z;
            let cy = sum_y * half;
            let cz = sum_z * half;
            let center = [VuF32(cx.0), VuF32(cy.0), VuF32(cz.0), VuF32::ONE];
            let view_rows = rows_at(c, view_addr);
            let center_out = row_combine(&view_rows, center);
            let d = FpuF32::from_i32(FpuF32(center_out[3].0).to_i32());
            if far.le(d) {
                index = next;
                continue;
            }
            let gp = c.g[GP][0] as u32;
            let fade_start = rdf(c, gp.wrapping_sub(FOG_V02_LIT_FADE_START));
            let fade = if d.lt(fade_start) {
                one
            } else {
                let diff = far - d;
                let fade_scale = rdf(c, gp.wrapping_sub(FOG_V02_LIT_FADE_SCALE));
                diff * fade_scale
            };
            let view_rows = rows_at(c, view_addr);
            let obj_rows = rows_at(c, obj.wrapping_add(FOG_V02_OBJ_MAT));
            let mut m: Mat4 = [[VuF32::ZERO; 4]; 4];
            for r in 0..4 {
                m[r] = row_combine(&view_rows, obj_rows[r]);
            }
            let mesh = c.lw(obj.wrapping_add(FOG_V02_OBJ_MESH)) as u32;
            let mesh_count = c.lw(mesh.wrapping_add(FOG_V02_MESH_COUNT));
            let list = c.lw(mesh.wrapping_add(FOG_V02_MESH_LIST)) as u32;
            if (mesh_count as i64) > 0 {
                let mut j: i32 = 0;
                loop {
                    let part = c.lw(list.wrapping_add(FOG_V02_LIST_PART)) as u32;
                    if part != 0 {
                        let pc = c.lw(part.wrapping_add(FOG_V02_PART_COUNT));
                        if pc != 0 {
                            let verts = c.lw(part.wrapping_add(FOG_V02_PART_VERTS)) as u32;
                            if (pc as i64) > 0 {
                                let mut k: i32 = 0;
                                let mut v_ptr = verts;
                                loop {
                                    let vx = rdf(c, v_ptr);
                                    let vy = rdf(c, v_ptr.wrapping_add(4));
                                    let vz = rdf(c, v_ptr.wrapping_add(8));
                                    let v = [VuF32(vx.0), VuF32(vy.0), VuF32(vz.0), VuF32::ONE];
                                    let p = row_combine(&m, v);
                                    let depth = FpuF32(p[3].0).to_i32();
                                    if depth > 0 {
                                        let depth_f = FpuF32::from_i32(depth);
                                        let half_depth = FpuF32(0x43fa_0000);
                                        let alpha;
                                        if depth_f.le(half_depth) {
                                            alpha = fade * FpuF32::ZERO;
                                        } else {
                                            let gp = c.g[GP][0] as u32;
                                            let near_end =
                                                rdf(c, gp.wrapping_sub(FOG_V02_LIT_NEAR_END));
                                            if depth_f.lt(near_end) {
                                                let over = depth_f - half_depth;
                                                let near_scale =
                                                    rdf(c, gp.wrapping_sub(FOG_V02_LIT_NEAR_SCALE));
                                                let t = over * near_scale;
                                                alpha = fade * t;
                                            } else {
                                                alpha = fade * one;
                                            }
                                        }
                                        if !alpha.eq_s(FpuF32::ZERO) {
                                            fog_emit(c, out, gfx, clip, v_ptr, p, depth, alpha);
                                        }
                                    }
                                    let vcount = c.lw(part.wrapping_add(FOG_V02_PART_COUNT));
                                    k = k.wrapping_add(1);
                                    v_ptr = v_ptr.wrapping_add(FOG_V02_VERT_SIZE);
                                    if !((k as i64) < (vcount as i64)) {
                                        break;
                                    }
                                }
                            }
                        }
                    }
                    let next_j = j.wrapping_add(1);
                    let count = c.lw(mesh.wrapping_add(FOG_V02_MESH_COUNT));
                    if (next_j as i64) < (count as i64) {
                        j = next_j;
                    } else {
                        break;
                    }
                }
            }
            index = next;
        }
    }
    Ok(())
}

// --- RiderBase_ResetAttackFXThunk / RiderBase_ResetPowerUpTrailThunk (0x2f7ba8 / 0x2f7ed0). ----

fn reset_thunk(c: &mut Cpu, target: u32, this: u64) -> R<()> {
    call_full(c, target, [this, 0, 0, 0, 0, 0, 0, 0])?;
    Ok(())
}

/// `void RiderBase_ResetAttackFXThunk(void* this)` (0x2f7ba8): forwards the whole 64-bit `this`
/// lane to `RiderBase_ResetAttackFX` (0x2f1148).
pub fn rider_base_reset_attack_fx_thunk(c: &mut Cpu, this: u64) -> R<()> {
    reset_thunk(c, RESET_ATTACK_FX, this)
}

/// `void RiderBase_ResetPowerUpTrailThunk(void* this)` (0x2f7ed0): forwards the whole 64-bit
/// `this` lane to `RiderBase_ResetPowerUpTrail` (0x2eadc0).
pub fn rider_base_reset_power_up_trail_thunk(c: &mut Cpu, this: u64) -> R<()> {
    reset_thunk(c, RESET_POWER_UP_TRAIL, this)
}

// --- RiderBase_CtorCheatCode (0x2f6238). -------------------------------------------------------

/// `RiderBase* RiderBase_CtorCheatCode(RiderBase* self, int inChrg)` (0x2f6238): with `inChrg`
/// construct the rider at `self + 0x10` and store the pointer at `self`; point the rider's three
/// vtable fields at the templates; without `inChrg` copy both templates to the stack frame
/// (rebasing their `+8` deltas) and point `+0x6e8`/`+0x6c0` at the copies; then clear the cheat
/// code. Returns the whole incoming `self`.
pub fn rider_base_ctor_cheat_code(c: &mut Cpu, this_full: u64, in_charge: u64) -> R<u64> {
    let this = this_full as u32;
    // The rider keeps the copies' address for the whole body: lent memory of the old frame
    // size, at the old offsets.
    lend(c, CHEAT_FRAME, |c, frame| -> R<u64> {
        if in_charge != 0 {
            let rider = this.wrapping_add(CHEAT_RIDER_OFFSET);
            let rider_full = sx(rider) as u64;
            set_vbase(c, this, rider);
            call_full(c, RIDER_CTOR, [rider_full, in_charge, 0, 0, 0, 0, 0, 0])?;
        }
        let rider = vbase(c, this);
        c.sw(rider.wrapping_add(CHEAT_OWNER_6E8), CHEAT_TABLE_A as u64);
        let rider = vbase(c, this);
        c.sw(rider.wrapping_add(CHEAT_OWNER_6D0), CHEAT_TABLE_MID as u64);
        let rider = vbase(c, this);
        c.sw(rider.wrapping_add(CHEAT_OWNER_6C0), CHEAT_TABLE_B as u64);
        if in_charge == 0 {
            copy_dwords(c, CHEAT_TABLE_A, frame, CHEAT_COPY_A);
            let rider = vbase(c, this);
            c.sw(rider.wrapping_add(CHEAT_OWNER_6E8), frame as u64);
            let delta_src_a = c.lhu(CHEAT_TABLE_A.wrapping_add(8)) as u32;
            let self_ptr = vbase(c, this);
            let vc = this.wrapping_sub(self_ptr.wrapping_sub(CHEAT_RIDER_OFFSET));
            let delta_a = delta_src_a.wrapping_add(vc) as u16;
            c.sh(frame.wrapping_add(8), delta_a as u64);
            let second = frame.wrapping_add(CHEAT_COPY_B_AT);
            copy_dwords(c, CHEAT_TABLE_B, second, CHEAT_COPY_B);
            let rider = vbase(c, this);
            let delta_src_b = c.lhu(CHEAT_TABLE_B.wrapping_add(8)) as u32;
            let delta_b = delta_src_b.wrapping_add(vc) as u16;
            c.sw(rider.wrapping_add(CHEAT_OWNER_6C0), second as u64);
            c.sh(frame.wrapping_add(CHEAT_COPY_B_AT + 8), delta_b as u64);
        }
        call_full(c, CLEAR_CHEAT_CODE, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
        Ok(this_full)
    })
}

// --- RiderBase_ResetCheatCode (0x2f64e8). ------------------------------------------------------

/// `void RiderBase_ResetCheatCode(RiderBase* self)` (0x2f64e8): empty function.
pub fn rider_base_reset_cheat_code() {}

// --- RiderBase_ClearCheatCode (0x2f64f0). ------------------------------------------------------

/// `void RiderBase_ClearCheatCode(RiderBase* self)` (0x2f64f0): `memset(self + 4, 0, 4)`.
pub fn rider_base_clear_cheat_code(c: &mut Cpu, this: u32) -> R<()> {
    let dst = sx(this.wrapping_add(CHEAT_CODE_OFFSET)) as u64;
    c.lend_at(&[this], |c| {
        call_full(c, MEMSET, [dst, 0, CHEAT_CODE_BYTES as u64, 0, 0, 0, 0, 0])
    })?;
    Ok(())
}

// --- WorldLightMan_AddPointLights (0x2f5af0). ----------------------------------------------------

/// `void WorldLightMan_AddPointLights(self, pos, cell, lighting, count)` (0x2f5af0): the pointer
/// adapter. `self` is unused by the old body's callees; `pos` is read once and the work is the
/// value core [`add_point_lights_at`].
pub fn world_light_man_add_point_lights(
    c: &mut Cpu,
    _this: u64,
    pos: u64,
    cell: u64,
    lighting: u64,
    count: i64,
) -> R<()> {
    let pos = pos as u32;
    let point = c.peek_span(pos, 12, |c| {
        [
            FpuF32(c.bus.read32(pos)),
            FpuF32(c.bus.read32(pos.wrapping_add(4))),
            FpuF32(c.bus.read32(pos.wrapping_add(8))),
        ]
    });
    add_point_lights_at(c, point, cell as u32, lighting as u32, count)
}

/// The value core of [`world_light_man_add_point_lights`]: collect the `count` strongest point
/// lights of `mgr` (the overlap cell) for `pos` ([`find_strongest_lights_at`]: the list stays a
/// Rust value), then add each non-null one to the set `lighting` through
/// [`irradiance_add_dynamic_light_at`]. A count of zero or less does nothing. (The old body's
/// buffer held 32 lights; a larger count read past it, which this does not reproduce.)
pub fn add_point_lights_at(
    c: &mut Cpu,
    pos: [FpuF32; 3],
    mgr: u32,
    lighting: u32,
    count: i64,
) -> R<()> {
    let lights = find_strongest_lights_at(c, pos, mgr, count)?;
    for light in lights {
        if light != 0 {
            irradiance_add_dynamic_light_at(c, lighting as u64, pos, light)?;
        }
    }
    Ok(())
}

// --- Adapters (thin register layer). -----------------------------------------------------------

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

fn a_ps2_fog_particle_man_v02(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ps2_fog_particle_man_v02(c, arg(c, 0), arg(c, 1), arg64(c, 2), arg64(c, 3));
    done_void(c, ra, r);
}

fn a_world_light_man_add_point_lights(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = world_light_man_add_point_lights(
        c,
        arg64(c, 0),
        arg64(c, 1),
        arg64(c, 2),
        arg64(c, 3),
        arg64(c, 4) as i64,
    );
    done_void(c, ra, r);
}

fn a_rider_base_reset_attack_fx_thunk(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = rider_base_reset_attack_fx_thunk(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_rider_base_reset_power_up_trail_thunk(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = rider_base_reset_power_up_trail_thunk(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_rider_base_ctor_cheat_code(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = rider_base_ctor_cheat_code(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_rider_base_reset_cheat_code(c: &mut Cpu) {
    rider_base_reset_cheat_code();
    ret(c);
}

fn a_rider_base_clear_cheat_code(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = rider_base_clear_cheat_code(c, arg(c, 0));
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
/// RiderBase_ClearCheatCode called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_base_clear_cheat_code(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002f64f0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_base_clear_cheat_code)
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
        let r = rider_base_clear_cheat_code(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x002f_5af0,
        a_world_light_man_add_point_lights,
        "WorldLightMan_AddPointLights",
    ),
    (
        0x002d_c190,
        a_ps2_fog_particle_man_v02,
        "cPS2FogParticleMan_v02",
    ),
    (
        0x002f_7ba8,
        a_rider_base_reset_attack_fx_thunk,
        "RiderBase_ResetAttackFXThunk",
    ),
    (
        0x002f_7ed0,
        a_rider_base_reset_power_up_trail_thunk,
        "RiderBase_ResetPowerUpTrailThunk",
    ),
    (
        0x002f_6238,
        a_rider_base_ctor_cheat_code,
        "RiderBase_CtorCheatCode",
    ),
    (
        0x002f_64e8,
        a_rider_base_reset_cheat_code,
        "RiderBase_ResetCheatCode",
    ),
    (
        0x002f_64f0,
        a_rider_base_clear_cheat_code,
        "RiderBase_ClearCheatCode",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, fill, maybe_stale};
    use ssx3_ee_rt::Cpu;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n27/gates.tsv` row
    /// `worldlightman_4`).
    const GATE: u32 = DATA + 0x3f60;
    const MAGIC: u32 = 0x5e27_002e;

    /// Private fixture range: `DATA + 0x174_0000 .. DATA + 0x178_0000`.
    const F: u32 = DATA + 0x174_0000;
    const RESULT: u32 = F + 0x3_ff00;

    // Fog fixture layout inside the private range.
    const FOG_CFG_VIEW: u32 = F + 0x200;
    const FOG_GFX: u32 = F + 0x1000;
    const FOG_OBJS: u32 = F + 0x9000;
    const FOG_OUT: u32 = F + 0xa000;
    const FOG_OBJECTS: u32 = F + 0x10000;
    const FOG_MESHES: u32 = F + 0x11000;
    const FOG_PARTS: u32 = F + 0x12000;
    const FOG_VERTS: u32 = F + 0x13000;

    // Cheat-code ctor fixture.
    const CTOR_THIS: u32 = F + 0x20000;
    const CTOR_RIDER: u32 = F + 0x22000;

    // Thunk fixture.
    const THUNK_AREA: u32 = F + 0x30000;

    // Clear-cheat fixture.
    const CLEAR_AREA: u32 = F + 0x32000;

    const ENTRY_FOG: u32 = 0x002d_c190;
    const ENTRY_RESET_ATTACK: u32 = 0x002f_7ba8;
    const ENTRY_RESET_TRAIL: u32 = 0x002f_7ed0;
    const ENTRY_CTOR: u32 = 0x002f_6238;
    const ENTRY_RESET_CHEAT: u32 = 0x002f_64e8;
    const ENTRY_CLEAR_CHEAT: u32 = 0x002f_64f0;
    const ENTRY_ADD_LIGHTS: u32 = 0x002f_5af0;

    // Add-point-lights fixture layout inside the private range.
    const AP_SELF: u32 = F + 0x38000;
    const AP_POS: u32 = F + 0x38100;
    const AP_LIGHTING: u32 = F + 0x38200;
    const AP_MGR: u32 = F + 0x38800;
    const AP_OBJS: u32 = F + 0x39000;
    /// One light record: `sLight` through +0x66.
    const AP_LIGHT_SIZE: u32 = 0x80;

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write64(RESULT, 0);
        c.bus.write32(GATE, MAGIC);
        r
    }

    fn ptr_hi(ptr: u32, high: u64) -> u64 {
        (high & 0xffff_ffff_0000_0000) | ptr as u64
    }

    fn high_bits(r: &mut Rng, seed: u32) -> u64 {
        match seed % 4 {
            0 => 0,
            1 => 0xdead_beef_0000_0000,
            2 => 0xffff_ffff_0000_0000,
            _ => (r.next_u32() as u64) << 32,
        }
    }

    // --- Gated fake callees. -------------------------------------------------------------------

    fn fake_update_view_matrices(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(fake_update_view_matrices));
        }
        let gfx = c.g[A0][0] as u32;
        for i in 0..16u32 {
            let v = c.bus.read32(FOG_CFG_VIEW.wrapping_add(4 * i));
            c.bus
                .write32(gfx.wrapping_add(FOG_V02_GFX_VIEW).wrapping_add(4 * i), v);
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_rider_ctor(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(fake_rider_ctor));
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_clear_cheat_code(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(fake_clear_cheat_code));
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn install_fakes() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(
                0x0037_d968,
                fake_update_view_matrices,
                prev_cell(fake_update_view_matrices),
            );
            hook(0x0011_b698, fake_rider_ctor, prev_cell(fake_rider_ctor));
            hook(
                0x002f_64f0,
                fake_clear_cheat_code,
                prev_cell(fake_clear_cheat_code),
            );
        });
    }

    // --- cPS2FogParticleMan_v02 (0x2dc190). ----------------------------------------------------
    // Branches reached over the 256 seeds:
    // - view_valid == 0 (fake UpdateViewMatrices rewrites the view matrix) and nonzero (no call);
    // - n == 0, n == -1 and n in 1..3;
    // - box-centre depths before/at/inside/after the fade range and negative centres
    //   (18000, 25000, 30000, 18000..24999, 0..17999, negative);
    // - mesh count 0..3, null part pointer, part count 0 and -1, vertex counts 1..6;
    // - vertex depths <= 0, 0.5, 500, 501, 2000, 2499, 2500 and 0..3200;
    // - clip off, clip on with both corners in/out of the same plane and different planes,
    //   low-word-zero/high-word-nonzero clip lane;
    // - out count 0..3; out/objs pointer upper words varied.
    // Not reached: an alpha underflow to zero from a nonzero fade and positive ramp (the
    // boundary fixtures' finite values keep it nonzero); callee unwind (the fake does not unwind).

    fn fog_fixture(c: &mut Cpu, seed: u32) {
        install_fakes();
        let mut r = prepare(c, seed, ENTRY_FOG);
        let gp = GAME_GP;
        for (off, v) in [
            (FOG_V02_LIT_FAR, 0x46c3_5000u32),
            (FOG_V02_LIT_FADE_START, 0x468c_a000),
            (FOG_V02_LIT_FADE_SCALE, 0x3915_cbec),
            (FOG_V02_LIT_NEAR_END, 0x451c_3aae),
            (FOG_V02_LIT_NEAR_SCALE, 0x3a03_1803),
        ] {
            c.bus.write32(gp.wrapping_sub(off), v);
        }

        let gfx = FOG_GFX;
        c.bus.write32(gp.wrapping_add(FOG_V02_GP_GFX), gfx);
        let sx_ = 0.5 + (r.next_u32() % 16) as f32;
        let sy_ = 0.5 + (r.next_u32() % 16) as f32;
        c.bus
            .write32(gfx.wrapping_add(FOG_V02_GFX_SCALE_X), sx_.to_bits());
        c.bus
            .write32(gfx.wrapping_add(FOG_V02_GFX_SCALE_Y), sy_.to_bits());
        let mut intended = [0u32; 16];
        intended[0] = sx_.to_bits();
        intended[5] = sy_.to_bits();
        intended[10] = 1.0f32.to_bits();
        intended[11] = 1.0f32.to_bits();
        for i in 0..16usize {
            c.bus.write32(FOG_CFG_VIEW + 4 * i as u32, intended[i]);
        }
        let view_valid = if seed % 8 == 0 {
            0
        } else {
            1 + (r.next_u32() % 5)
        };
        c.bus
            .write32(gfx.wrapping_add(FOG_V02_GFX_VIEW_VALID), view_valid);
        for i in 0..16usize {
            let v = if view_valid == 0 { 0 } else { intended[i] };
            c.bus
                .write32(gfx.wrapping_add(FOG_V02_GFX_VIEW) + 4 * i as u32, v);
        }
        c.bus
            .write32(gfx.wrapping_add(FOG_V02_GFX_MIN_X), (-0.6f32).to_bits());
        c.bus
            .write32(gfx.wrapping_add(FOG_V02_GFX_MAX_X), (0.6f32).to_bits());
        c.bus
            .write32(gfx.wrapping_add(FOG_V02_GFX_MIN_Y), (-0.6f32).to_bits());
        c.bus
            .write32(gfx.wrapping_add(FOG_V02_GFX_MAX_Y), (0.6f32).to_bits());
        let min_z = (r.next_u32() % 1500) as f32;
        let max_z = 1000.0 + (r.next_u32() % 2000) as f32;
        c.bus
            .write32(gfx.wrapping_add(FOG_V02_GFX_MIN_Z), min_z.to_bits());
        c.bus
            .write32(gfx.wrapping_add(FOG_V02_GFX_MAX_Z), max_z.to_bits());

        let objs = FOG_OBJS;
        let out = FOG_OUT;
        let n: i32 = match seed % 12 {
            0 => 0,
            1 => -1,
            _ => 1 + (r.next_u32() % 3) as i32,
        };
        for i in 0..3u32 {
            let obj = FOG_OBJECTS + i * 0x100;
            let mesh = FOG_MESHES + i * 0x40;
            let list = mesh + 0x20;
            let part = FOG_PARTS + i * 0x40;
            let verts = FOG_VERTS + i * 0x200;
            c.bus.write32(objs + 4 * i, obj);
            let cz = match r.next_u32() % 7 {
                0 => 30000.0,
                1 => 25000.0,
                2 => 18000.0,
                3 => -((r.next_u32() % 500) as f32),
                4 => (r.next_u32() % 18000) as f32,
                5 => 18000.0 + (r.next_u32() % 7000) as f32,
                _ => (r.next_u32() % 18000) as f32,
            };
            let hz = (r.next_u32() % 100) as f32;
            for (k, (lo, hi)) in [(-3.0f32, 5.0f32), (-2.0f32, 1.0f32), (cz - hz, cz + hz)]
                .into_iter()
                .enumerate()
            {
                c.bus
                    .write32(obj + FOG_V02_OBJ_MIN + 4 * k as u32, lo.to_bits());
                c.bus
                    .write32(obj + FOG_V02_OBJ_MAX + 4 * k as u32, hi.to_bits());
            }
            let tz = (r.next_u32() % 1500) as f32 - 200.0;
            for row in 0..4u32 {
                for k in 0..4u32 {
                    let v = if row == k { 1.0f32 } else { 0.0f32 };
                    c.bus
                        .write32(obj + FOG_V02_OBJ_MAT + 0x10 * row + 4 * k, v.to_bits());
                }
            }
            c.bus.write32(obj + FOG_V02_OBJ_MAT + 0x38, tz.to_bits());
            c.bus.write32(obj + FOG_V02_OBJ_MESH, mesh);
            let mesh_count = r.next_u32() % 4;
            c.bus.write32(mesh + FOG_V02_MESH_COUNT, mesh_count);
            c.bus.write32(mesh + FOG_V02_MESH_LIST, list);
            let part_ptr = if r.next_u32() % 6 == 0 { 0 } else { part };
            c.bus.write32(list + FOG_V02_LIST_PART, part_ptr);
            let nv: i32 = match r.next_u32() % 7 {
                0 => 0,
                1 => -1,
                _ => 1 + (r.next_u32() % 6) as i32,
            };
            c.bus.write32(part + FOG_V02_PART_COUNT, nv as u32);
            c.bus.write32(part + FOG_V02_PART_VERTS, verts);
            for k in 0..nv.max(0) as u32 {
                let v = verts + k * FOG_V02_VERT_SIZE;
                let z = match r.next_u32() % 8 {
                    0 => -300.0,
                    1 => 0.5,
                    2 => 500.0,
                    3 => 501.0,
                    4 => 2000.0,
                    5 => 2500.0,
                    6 => 2499.0,
                    _ => (r.next_u32() % 3200) as f32,
                };
                let w = z.abs().max(1.0);
                let x = ((r.next_u32() % 2000) as f32 / 1000.0 - 1.0) * w;
                let y = ((r.next_u32() % 2000) as f32 / 1000.0 - 1.0) * w;
                c.bus.write32(v, x.to_bits());
                c.bus.write32(v + 4, y.to_bits());
                c.bus.write32(v + 8, (z - tz).to_bits());
                for ch in 0..3u32 {
                    c.bus.write32(v + 0xc + 4 * ch, r.f32(1.0));
                }
                let size = if r.next_u32() % 4 == 0 {
                    0.0
                } else {
                    (r.next_u32() % 400) as f32
                };
                c.bus.write32(v + 0x18, size.to_bits());
            }
        }
        c.bus.write32(out, r.next_u32() % 4);
        let clip = if seed % 3 == 0 {
            0u64
        } else if seed % 11 == 5 {
            1u64 << 32
        } else {
            1 + (r.next_u32() % 9) as u64
        };
        c.g[A0][0] = ptr_hi(out, high_bits(&mut r, seed));
        c.g[A1][0] = ptr_hi(objs, high_bits(&mut r, seed / 3));
        c.g[A2][0] = n as i64 as u64;
        c.g[A3][0] = clip;
        // About half the seeds run the typed path (adopted after every raw write, the guest
        // bytes made stale so a raw access is caught): the sort keys and the manager.
        maybe_stale::<ssx3_game_base::fog::FogSortKeys>(c, &mut r, ssx3_game_base::fog::SORT_KEYS);
        maybe_stale::<ssx3_game_base::fog::FogParticleMan>(c, &mut r, FOG_OUT);
    }

    #[test]
    fn ps2_fog_particle_man_v02_boundary() {
        fakes::boundary_mapped(
            a_ps2_fog_particle_man_v02,
            256,
            &|c, seed| fog_fixture(c, seed),
            fakes::kernel_map,
            &[],
        );
    }

    // --- Reset thunks (0x2f7ba8 / 0x2f7ed0). ---------------------------------------------------
    // Straight line: the whole 64-bit `this` is forwarded to the reset leaf (which writes its
    // zero word at `this + 0xa0` or `this + 0xc/+0x10`). Callee unwind is not reached.

    fn thunk_fixture(c: &mut Cpu, seed: u32, entry: u32) {
        let mut r = prepare(c, seed, entry);
        fill(c, &mut r, THUNK_AREA, 0x400 / 4);
        let this = THUNK_AREA + 0x10 * (seed % 8);
        let high = high_bits(&mut r, seed);
        c.g[A0][0] = ptr_hi(this, high);
    }

    #[test]
    fn rider_base_reset_attack_fx_thunk_boundary() {
        fakes::boundary_mapped(
            a_rider_base_reset_attack_fx_thunk,
            32,
            &|c, seed| thunk_fixture(c, seed, ENTRY_RESET_ATTACK),
            fakes::kernel_map,
            &[],
        );
    }

    #[test]
    fn rider_base_reset_power_up_trail_thunk_boundary() {
        fakes::boundary_mapped(
            a_rider_base_reset_power_up_trail_thunk,
            32,
            &|c, seed| thunk_fixture(c, seed, ENTRY_RESET_TRAIL),
            fakes::kernel_map,
            &[],
        );
    }

    // --- RiderBase_CtorCheatCode (0x2f6238). ---------------------------------------------------
    // Branches reached over the 64 seeds:
    // - inChrg zero (stack copies of both vtables, delta patches, frame pointers stored in the
    //   rider's +0x6e8/+0x6c0) and nonzero (cRider_cRider call, rider at self+0x10, static
    //   templates);
    // - noncanonical whole 64-bit `inChrg` (low word zero with high bits set, all ones, random)
    //   and whole 64-bit `self` upper words (forwarded to ClearCheatCode and returned as RESULT);
    // - seeded template tables at the real `0x4886e0`/`0x488728` addresses.
    // Callee unwind is not reached (the fakes do not unwind).

    fn new_ctor_cheat(c: &mut Cpu) {
        a_rider_base_ctor_cheat_code(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    #[test]
    fn rider_base_ctor_cheat_code_boundary() {
        install_fakes();
        fakes::boundary_mapped(
            new_ctor_cheat,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_CTOR);
                fill(c, &mut r, CTOR_THIS, 0x1000 / 4);
                fill(c, &mut r, CTOR_RIDER, 0x800 / 4);
                fill(c, &mut r, CHEAT_TABLE_A, CHEAT_COPY_A / 4);
                fill(c, &mut r, CHEAT_TABLE_B, CHEAT_COPY_B / 4);
                c.bus.write32(CTOR_THIS, CTOR_RIDER);
                let in_charge = match seed % 8 {
                    0 => 0u64,
                    1 => 1,
                    2 => 1u64 << 32,
                    3 => 0xffff_ffff_ffff_ffff,
                    _ => ((r.next_u32() as u64) << 32) | (r.next_u32() as u64) | 1,
                };
                let high = high_bits(&mut r, seed / 3);
                c.g[A0][0] = ptr_hi(CTOR_THIS, high);
                c.g[A1][0] = in_charge;
                // About half the seeds run the typed path: the vbase word adopted (stale) after
                // the raw writes.
                maybe_stale::<ssx3_game_base::vbase::VbPtr>(c, &mut r, CTOR_THIS);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- RiderBase_ResetCheatCode (0x2f64e8). --------------------------------------------------
    // Empty body: no branches, no calls, no memory writes; v0/RA unchanged.

    #[test]
    fn rider_base_reset_cheat_code_boundary() {
        fakes::boundary_mapped(
            a_rider_base_reset_cheat_code,
            16,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_RESET_CHEAT);
                let _ = r.next_u32();
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- RiderBase_ClearCheatCode (0x2f64f0). --------------------------------------------------
    // One memset(self+4, 0, 4) call (the real memset leaf zeroes four bytes) over aligned
    // `self` offsets and noncanonical upper words in `a0`. The old body's unwind check after the
    // call is not reached by the deterministic boundary oracle.

    #[test]
    fn rider_base_clear_cheat_code_boundary() {
        fakes::boundary_mapped(
            a_rider_base_clear_cheat_code,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_CLEAR_CHEAT);
                fill(c, &mut r, CLEAR_AREA, 0x400 / 4);
                let this = CLEAR_AREA + 4 * (seed % 0x20);
                let high = high_bits(&mut r, seed);
                c.g[A0][0] = ptr_hi(this, high);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- WorldLightMan_AddPointLights (0x2f5af0). ----------------------------------------------
    // Branches reached: count 0 and -1 (no calls), 1..5 lights wanted; a manager with no lights
    // (the list stays empty: no apply), non-type-6 lights skipped, fewer lights than slots (null
    // slots: no apply), lights of type 0 (ambient), 1 (cone), 2 (plain) and other (zero score)
    // with real fields, so the real `LightContribution` scores order the selection (insertion at
    // the front, middle and end, full-list eviction) and the real `AddDynamicLight` adds spot and
    // point lights into the set (finite words); whole-64-bit `self`, `pos` and `lighting`. The
    // typed side calls the cores directly: the old side runs the real ports and the calls that
    // reach them (the selector, `LightContribution`, `AddDynamicLight` and the callees of the
    // ports) are dropped from the log. The old body's 32-light buffer limit is not reproduced
    // (counts stay below it).

    fn add_point_lights_map(_c: &mut Cpu, r: &[u64; 7]) -> fakes::Map {
        match r[0] as u32 {
            0x002f_5b68 | 0x002f_5d30 | 0x002f_6168 | 0x0038_a6a8 | 0x0038_a530 | 0x0038_a618
            | 0x0038_9520 | 0x0038_9308 => fakes::Map::Drop(0),
            _ => fakes::Map::Keep,
        }
    }

    #[test]
    fn world_light_man_add_point_lights_boundary() {
        install_fakes();
        fakes::boundary_mapped(
            a_world_light_man_add_point_lights,
            128,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_ADD_LIGHTS);
                crate::difftest::elf_image(c);
                let f = |v: f32| v.to_bits();
                // The attenuation thresholds of the contribution (`gp - 0x389c..0x38b0`) and of
                // the dynamic light (`gp - 0x26d0..0x26e4`).
                for (i, v) in [0.5f32, 1.0, 0.1, 0.5, 1.0, 0.1].into_iter().enumerate() {
                    let off = [0x38b0u32, 0x38ac, 0x38a8, 0x38a4, 0x38a0, 0x389c][i];
                    c.bus.write32(GAME_GP - off, f(v));
                    let off = [0x26e4u32, 0x26e0, 0x26dc, 0x26d8, 0x26d4, 0x26d0][i];
                    c.bus.write32(GAME_GP - off, f(v));
                }
                let block = seed / 16;
                let max: i64 = match seed % 16 {
                    0 => 0,
                    1 => -1,
                    _ => 1 + (block % 5) as i64,
                };
                let count = if max <= 0 || seed % 11 == 0 {
                    0
                } else {
                    1 + ((seed / 2) % 5) as u32
                };
                fill(c, &mut r, AP_MGR, 0x300 / 4);
                c.bus.write32(AP_MGR + 0x210, count);
                for j in 0..count {
                    let light = AP_OBJS + AP_LIGHT_SIZE * j;
                    fill(c, &mut r, light, AP_LIGHT_SIZE / 4);
                    let is6 = if block % 3 == 2 {
                        (j + seed / 7) % 3 != 2
                    } else {
                        true
                    };
                    let kind = if is6 { 6 } else { (seed + j) % 6 };
                    c.bus.write32(light + 8, kind);
                    let ty = [2i32, 1, 2, 0, 1, 2, 3, -1][((seed / 3 + j * 3) % 8) as usize];
                    c.bus.write32(light + 0x10, ty as u32);
                    let pick = seed / 5 + j;
                    // Intensity, scale, radius, colour, direction and position.
                    c.bus.write32(
                        light + 0x14,
                        f([0.0f32, 1.0, 2.5, -1.0][(pick % 4) as usize]),
                    );
                    c.bus.write32(
                        light + 0x18,
                        f([0.25f32, 2.0, 5.0, 0.5][((pick / 2) % 4) as usize]),
                    );
                    c.bus.write32(
                        light + 0x1c,
                        f([1.0f32, 4.0, 10.0, 0.1, 20.0][(pick % 5) as usize]),
                    );
                    for k in 0..3u32 {
                        c.bus.write32(light + 0x20 + 4 * k, f(0.25 + k as f32));
                        let d = r.f32(1.0);
                        c.bus.write32(light + 0x2c + 4 * k, d);
                        let p = r.f32(3.0);
                        c.bus.write32(light + 0x38 + 4 * k, p);
                    }
                    c.bus.write32(
                        light + 0x5c,
                        f([0.0f32, 0.3, 0.9, 1.0, -0.5][((pick / 3) % 5) as usize]),
                    );
                    c.bus.write32(
                        light + 0x60,
                        f([0.0f32, 0.1, 0.5, -1.0][((pick / 4) % 4) as usize]),
                    );
                    c.bus.write8(
                        light + 0x64,
                        [0xffu8, 0, 1, 2, 3, 4, 0x7f][((pick / 7) % 7) as usize],
                    );
                    c.bus.write8(
                        light + 0x65,
                        [0u8, 1, 2, 3, 4, 5, 0xfd, 0x80, 7, 0x7f][((pick / 11) % 10) as usize],
                    );
                    c.bus.write32(AP_MGR + 0x214 + 4 * j, light);
                }
                // The point and the set the lights are added into: finite values.
                for k in 0..3u32 {
                    let v = r.f32(3.0);
                    c.bus.write32(AP_POS + 4 * k, v);
                }
                for k in 0..40u32 {
                    let v = r.f32(2.0);
                    c.bus.write32(AP_LIGHTING + 4 * k, v);
                }
                let high_a = high_bits(&mut r, seed);
                let high_b = high_bits(&mut r, seed / 3);
                let high_c = high_bits(&mut r, seed / 5);
                c.g[A0][0] = ptr_hi(AP_SELF, high_a);
                c.g[A1][0] = ptr_hi(AP_POS, high_b);
                c.g[A2][0] = sx(AP_MGR);
                c.g[A3][0] = ptr_hi(AP_LIGHTING, high_c);
                c.g[T0][0] = max as u64;
            },
            add_point_lights_map,
            &[],
        );
    }
}
