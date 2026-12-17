//! `font_4` (renderer), native (`docs/plans/single-loop.md`, cluster n25, list
//! `list-n25-render-font-4`): the light-manager destructor/getter/reset and empty virtuals, the
//! grid-mesh validity query, the renderer static constructor/destructor wrappers, the graphics
//! manager destructor, small accessors and matrix-stack helpers, the view-matrix builder `v33`,
//! and the font glyph loader and texture uploader.
//!
//! Guest objects, font/file headers, the graphics-manager fields and the matrix stack stay in
//! guest RAM at their real layouts, reached through the named offsets below. Calls into code that
//! is still register-level stay `call_full` calls by address with whole 64-bit argument lanes
//! (same-unit calls included so the call logs match the generated twins'). `Font_UploadTexture`
//! keeps its `0x14`-byte stack argument block in a scratch frame the size of the old `0xa0` frame
//! (the accepted Rule 4 bridge for the virtual `AddTexture1` call); `v33` keeps the old `0xe0`
//! frame for the `Math_SinCos` output pair and publishes the VF4..VF15/ACC leftovers the old VU0
//! sequence leaves (its `VF9..VF11`/`VF13..VF15` come from the third rotation, `VF4..VF7` from the
//! matrix rows before the translation row, `VF8` from the negated position and `VF12`/ACC from the
//! translation row).
//!
//! Floats: `v33`'s rotation angles, rotation-matrix entries and translation w negation use
//! [`FpuF32`] (`mul.s`/`add.s`/`sub.s`/`neg.s` in the old order) and its matrix products use
//! [`VuF32`] lane by lane (`mula`/`madda`/`madda`/`madd`); `font_upload_texture` computes the UV
//! scale reciprocals with [`FpuF32::div`] and the glyph-loader pad bytes with [`FpuF32::from_i32`]
//! (`cvt.s.w`).
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers (apart from
//! the stack-argument block of `font_upload_texture` and the `Math_SinCos` output words of `v33`),
//! the old bodies' FPU/VU0 scratch leftovers on early-unwind paths, the `VF1..VF3` leftovers of
//! `v33` (the stale `qmtc2` half is register garbage), event back-edge delivery timing (native
//! code charges no cycles, so the 60 Hz boundary fixtures never make an event due), stale argument
//! registers for callees that ignore them and the stale `a1` scratch of `LightMan_GetInstance`.
//! Kernel services: none.

use crate::abi::{arg, arg64};
use crate::call::{call_ptr, Unwound, JOB_RA};
use crate::ps2f::{vu0_scratch, FpuF32, Vec4, VuF32};
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;
type V4 = [VuF32; 4];
type Mat4 = [V4; 4];

// --- Guest functions still called by address. --------------------------------------------------

const LIGHT_MAN_DTOR: u32 = 0x0038_ae28;
const GRAPHICS_MAN_DTOR: u32 = 0x0036_95d8;
const RENDERER_STATIC_INIT_DESTROY: u32 = 0x0039_3048;
const OPERATOR_NEW: u32 = 0x0031_7e30;
const EA_MEM_FREE: u32 = 0x0031_7e98;
/// `func_003E6448(dst, value, len)` (the zero-fill helper of the font uploader).
const MEM_ZERO: u32 = 0x003e_6448;
/// `func_003E6574(dst, src, len)` (the copy helper of the font uploader).
const MEM_COPY: u32 = 0x003e_6574;
const MATH_SIN_COS: u32 = 0x0031_be50;
const FONT_UPLOAD_TEXTURE: u32 = 0x0039_1a48;

// --- Guest data, layouts and constants. --------------------------------------------------------

/// `LightMan` fields.
const LIGHT_MAN_INSTANCES: u32 = 0x04;
const LIGHT_MAN_NEXT_INDEX: u32 = 0x0c;

/// `cPS2GridMesh::VALID` (the constructor's allocation flag).
const GRID_MESH_VALID: u32 = 0x1c8;

/// The renderer static-constructor priority.
const RENDERER_INIT_PRIORITY: u64 = 0xffff;

/// `PS2GraphicsMan` fields.
const GM_DISPLAY_MODE_COUNT: u32 = 0x59c4;
const GM_CUR_DISPLAY_MODE: u32 = 0x59c8;
const GM_PROGRESSIVE: u32 = 0x5a4c;
const GM_FLIP_COUNT: u32 = 0x5a74;
const GM_LIGHTING: u32 = 0x6bb0;
const GM_V98_FIELD: u32 = 0x6d14;
const GM_CLEAR_LIGHTS: u32 = 0x13ec;
const GM_FOG_STATE: u32 = 0x6b94;
const GM_MATRIX_TOP: u32 = 0x13e4;
const GM_MATRIX_DEPTH: u32 = 0x13e0;
const GM_MATRIX_CACHE_VALID: u32 = 0x6b90;
/// `gp + 0x2a90`: the graphics-manager global slot.
const GM_GP_GFX: u32 = 0x2a90;

/// `v33`'s `.data` tables.
const IDENTITY_MATRIX: u32 = 0x004f_f1a0;
const V33_AXIS_1: u32 = 0x004f_f140;
const V33_AXIS_2: u32 = 0x004f_f160;
const V33_AXIS_3: u32 = 0x004f_f150;

/// `v33`'s old frame layout.
const V33_FRAME: u32 = 0xe0;
const V33_SCRATCH: u32 = 0x0;
const V33_SIN_COS_1: u32 = 0x40;
const V33_SIN_COS_2: u32 = 0x48;
const V33_SIN_COS_3: u32 = 0x50;

/// `Font` / `sGlyphTable` layout.
const FONT_COUNT: u32 = 0x00;
const FONT_TABLE: u32 = 0x04;
const FONT_DEFAULT: u32 = 0x08;
const FONT_FIRST: u32 = 0x0c;
const FONT_LAST: u32 = 0x10;
const FONT_MAX_H: u32 = 0x14;
const FONT_PAD_X: u32 = 0x18;
const FONT_PAD_Y: u32 = 0x1c;
const FONT_UV_U: u32 = 0x20;
const FONT_UV_V: u32 = 0x24;
const FONT_TEXTURE: u32 = 0x60;
const FONT_PALETTE_DST: u32 = 0x64;
const GLYPH_STRIDE: u32 = 0x0c;

/// `FontFile` header layout (`sFontTexHdr` is the texture header at `file + 0x1c`).
const FILE_COUNT: u32 = 0x0a;
const FILE_PAD_X: u32 = 0x10;
const FILE_PAD_Y: u32 = 0x11;
const FILE_GLYPHS: u32 = 0x14;
const FILE_TEX: u32 = 0x1c;
const TEX_WIDTH: u32 = 0x04;
const TEX_HEIGHT: u32 = 0x06;
const TEX_FLAGS: u32 = 0x0c;
const TEX_OFFSET: u32 = 0x10;
const TEX_FLAG_OFFSET: u32 = 0x1000;

/// Graphics-manager vtable and the `AddTexture1` slot (47: `+0x178` delta, `+0x17c` fn).
const GFX_VTABLE: u32 = 0x10d8;
const VTABLE_ADD_TEX_SLOT: u32 = 0x178;
const VTABLE_ADD_TEX_FN: u32 = 0x17c;

/// Allocation tags / flags used by the font loader and texture uploader.
const NEW_TAG_FONT_GLYPHS: u32 = 0x004a_46f8;
const NEW_TAG_TEX_PIXELS: u32 = 0x0049_2f40;
const NEW_TAG_TEX_PALETTE: u32 = 0x0049_2f50;
const NEW_FLAGS: u32 = 0x100;
const PALETTE_BYTES: u32 = 0x40;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.bus.read32(a)
}

fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    for (r, v) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(regs) {
        c.g[r][0] = v;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

/// Run `f` in a scratch frame of `bytes` bytes below `sp`; `sp` is restored on normal return and
/// left lowered on unwind (the old prologue/epilogue).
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

fn read_mat(c: &mut Cpu, at: u32) -> Mat4 {
    [
        rdq(c, at),
        rdq(c, at.wrapping_add(0x10)),
        rdq(c, at.wrapping_add(0x20)),
        rdq(c, at.wrapping_add(0x30)),
    ]
}

fn write_mat(c: &mut Cpu, at: u32, m: Mat4) {
    for (i, row) in m.into_iter().enumerate() {
        wrq(c, at.wrapping_add(0x10 * i as u32), row);
    }
}

fn as_vec4(v: V4) -> Vec4 {
    Vec4 {
        x: v[0],
        y: v[1],
        z: v[2],
        w: v[3],
    }
}

fn publish_vf(c: &mut Cpu, reg: usize, v: V4) {
    vu0_scratch::set_vf(c, reg, 0b1111, as_vec4(v));
}

fn publish_acc(c: &mut Cpu, v: V4) {
    vu0_scratch::set_acc(c, 0b1111, as_vec4(v));
}

/// One VU0 row combination `mula`/`madda`/`madda`/`madd`: `acc` is the first three terms and
/// `out` the full `rows * v` row.
fn row_combine(rows: &Mat4, v: V4) -> (V4, V4) {
    let acc: V4 = std::array::from_fn(|l| {
        let a = rows[0][l] * v[0];
        let a = VuF32::madd(a, rows[1][l], v[1]);
        VuF32::madd(a, rows[2][l], v[2])
    });
    let out: V4 = std::array::from_fn(|l| VuF32::madd(acc[l], rows[3][l], v[3]));
    (acc, out)
}

/// One `v33` rotation: build the axis-angle matrix from the sine/cosine pair at
/// `frame + sin_cos`, write it to the old scratch slot, leave the old FPU register leftovers
/// (`f0..f13`), multiply the current top matrix by it in place and return the scratch rows (for
/// the final VU0 leftovers of the third rotation).
fn rotate_axis(c: &mut Cpu, frame: u32, sin_cos: u32, axis: u32, matrix: u32) -> Mat4 {
    let cos = FpuF32(rd32(c, frame.wrapping_add(sin_cos).wrapping_add(4)));
    let z = FpuF32(rd32(c, axis.wrapping_add(8)));
    let t = FpuF32::ONE - cos;
    let x = FpuF32(rd32(c, axis));
    let y = FpuF32(rd32(c, axis.wrapping_add(4)));
    let sin = FpuF32(rd32(c, frame.wrapping_add(sin_cos)));

    let (tz, tx, ty) = (t * z, t * x, t * y);
    let (sin_z, sin_x) = (sin * z, sin * x);
    let (tzz, txz, tzx, txx) = (tz * z, tx * z, tz * x, tx * x);
    let (tyz, tyx) = (ty * z, ty * x);
    let sin_y = sin * y;
    let (tzy, txy, tyy) = (tz * y, tx * y, ty * y);

    let m02 = tzx + sin_y;
    let m01 = tyx - sin_z;
    let m12 = tzy - sin_x;
    let m22 = tzz + cos;
    let m00 = txx + cos;
    let m10 = txy + sin_z;
    let m20 = txz - sin_y;
    let m11 = tyy + cos;
    let m21 = tyz + sin_x;

    let scratch: Mat4 = [
        [VuF32(m00.0), VuF32(m01.0), VuF32(m02.0), VuF32::ZERO],
        [VuF32(m10.0), VuF32(m11.0), VuF32(m12.0), VuF32::ZERO],
        [VuF32(m20.0), VuF32(m21.0), VuF32(m22.0), VuF32::ZERO],
        [VuF32::ZERO, VuF32::ZERO, VuF32::ZERO, VuF32::ONE],
    ];
    for (i, row) in scratch.iter().enumerate() {
        wrq(
            c,
            frame
                .wrapping_add(V33_SCRATCH)
                .wrapping_add(0x10 * i as u32),
            *row,
        );
    }

    for (reg, v) in [
        (0usize, m01),
        (1, m11),
        (2, m12),
        (3, m21),
        (4, m10),
        (5, m02),
        (6, y),
        (7, m00),
        (8, sin_y),
        (9, m22),
        (10, m20),
        (11, cos),
        (12, sin_x),
        (13, sin_z),
    ] {
        c.f[reg] = v.0;
    }

    let rows = read_mat(c, matrix);
    let result: Mat4 = std::array::from_fn(|i| row_combine(&rows, scratch[i]).1);
    write_mat(c, matrix, result);
    scratch
}

// --- Light-manager and grid-mesh leaves. -------------------------------------------------------

/// `void LightMan_dtor_Wrapper(LightMan* self, int flags)` (0x394c68): forwards `self` and
/// `flags` to `LightMan::~LightMan` (`0x38ae28`); returns the callee's live `v0`.
pub fn light_man_dtor_wrapper(c: &mut Cpu, this: u64, flags: u64) -> R<()> {
    let _ = call_full(c, LIGHT_MAN_DTOR, [this, flags, 0, 0, 0, 0, 0, 0])?;
    Ok(())
}

/// `void** LightMan_GetInstance(LightMan* self, int id)` (0x394c88): address of slot `id` of the
/// instance table at `self + 4` (`id << 2` added to the table's low word).
pub fn light_man_get_instance(c: &mut Cpu, this_full: u64, id: u32) -> u32 {
    let this = this_full as u32;
    let list = rd32(c, this.wrapping_add(LIGHT_MAN_INSTANCES));
    list.wrapping_add(id.wrapping_shl(2))
}

/// `void LightMan_ResetCounter(LightMan* self)` (0x394d10): clear the next index at `+0xc`.
pub fn light_man_reset_counter(c: &mut Cpu, this_full: u64) {
    let this = this_full as u32;
    c.sw(this.wrapping_add(LIGHT_MAN_NEXT_INDEX), 0);
}

/// `void LightMan_v08(LightMan* self)` (0x394d30): empty virtual method.
pub fn light_man_v08() {}

/// `void LightMan_v13(LightMan* self)` (0x394d38): empty virtual method.
pub fn light_man_v13() {}

/// `void LightMan_v14(LightMan* self)` (0x394d40): empty virtual method.
pub fn light_man_v14() {}

/// `void LightMan_v15(LightMan* self)` (0x394d48): empty virtual method.
pub fn light_man_v15() {}

/// `bool cPS2GridMesh_IsValid(cPS2GridMesh* self)` (0x396108): whether the constructor's
/// allocation succeeded (`VALID` at `+0x1c8`).
pub fn c_ps2_grid_mesh_is_valid(c: &mut Cpu, this_full: u64) -> i32 {
    let this = this_full as u32;
    c.lw(this.wrapping_add(GRID_MESH_VALID)) as u32 as i32
}

// --- Renderer static constructors/destructors. -------------------------------------------------

fn renderer_global_xtors(c: &mut Cpu, initialize: u64) -> R<()> {
    let _ = call_full(
        c,
        RENDERER_STATIC_INIT_DESTROY,
        [initialize, RENDERER_INIT_PRIORITY, 0, 0, 0, 0, 0, 0],
    )?;
    Ok(())
}

/// `void Renderer_GlobalCtors()` (0x3970f8): run the renderer unit's static constructors
/// (`Renderer_StaticInitDestroy(1, 0xffff)`).
pub fn renderer_global_ctors(c: &mut Cpu) -> R<()> {
    renderer_global_xtors(c, 1)
}

/// `void Renderer_GlobalDtors()` (0x397118): run the renderer unit's static destructors
/// (`Renderer_StaticInitDestroy(0, 0xffff)`).
pub fn renderer_global_dtors(c: &mut Cpu) -> R<()> {
    renderer_global_xtors(c, 0)
}

// --- Graphics-manager destructor, accessors and matrix stack. ---------------------------------

/// `void PS2GraphicsMan::~PS2GraphicsMan(int flags)` (0x395268): forwards `self` and `flags` to
/// the base `GraphicsMan_dtor` (`0x3695d8`).
pub fn ps2_graphics_man_dtor(c: &mut Cpu, this: u64, flags: u64) -> R<()> {
    let _ = call_full(c, GRAPHICS_MAN_DTOR, [this, flags, 0, 0, 0, 0, 0, 0])?;
    Ok(())
}

/// `int PS2GraphicsMan::GetDisplayModeCount()` (0x395318): the display-mode count at `+0x59c4`.
pub fn ps2_graphics_man_get_display_mode_count(c: &mut Cpu, this_full: u64) -> i32 {
    let this = this_full as u32;
    c.lw(this.wrapping_add(GM_DISPLAY_MODE_COUNT)) as u32 as i32
}

/// `int PS2GraphicsMan::IsProgressive()` (0x395320): the progressive-scan flag at `+0x5a4c`.
pub fn ps2_graphics_man_is_progressive(c: &mut Cpu, this_full: u64) -> i32 {
    let this = this_full as u32;
    c.lw(this.wrapping_add(GM_PROGRESSIVE)) as u32 as i32
}

/// `int PS2GraphicsMan::GetDisplayModeIndex()` (0x395328): the current display mode at
/// `+0x59c8`.
pub fn ps2_graphics_man_get_display_mode_index(c: &mut Cpu, this_full: u64) -> i32 {
    let this = this_full as u32;
    c.lw(this.wrapping_add(GM_CUR_DISPLAY_MODE)) as u32 as i32
}

/// `void* PS2GraphicsMan::GetLighting()` (0x395500): the lighting block at `this + 0x6bb0`.
pub fn ps2_graphics_man_get_lighting(_c: &mut Cpu, this_full: u64) -> u32 {
    let this = this_full as u32;
    this.wrapping_add(GM_LIGHTING)
}

/// `void PS2GraphicsMan::v98(int value)` (0x3956e0): store `value` at `+0x6d14`.
pub fn ps2_graphics_man_v98(c: &mut Cpu, this_full: u64, value: u32) {
    let this = this_full as u32;
    c.sw(this.wrapping_add(GM_V98_FIELD), value as u64);
}

/// `void PS2GraphicsMan::v33(const Vec4* pos, float rx, float ry, float rz)` (0x395750): build
/// the view matrix in the current matrix: the identity with its y and z rows swapped, rotated by
/// `-rx`, `-ry` and `-rz` about the three static axes (one `Math_SinCos` each), then translated by
/// `(-pos.x, -pos.y, -pos.z, pos.w)`; marks the view matrices stale. Returns the old body's live
/// `v0` (the low 64 bits of the negated position vector left by the old `lq`).
pub fn ps2_graphics_man_v33(
    c: &mut Cpu,
    this_full: u64,
    pos_full: u64,
    rx: FpuF32,
    ry: FpuF32,
    rz: FpuF32,
) -> R<u64> {
    let this = this_full as u32;
    let pos = pos_full as u32;
    with_frame(c, V33_FRAME, |c, frame| -> R<u64> {
        let top = c.lw(this.wrapping_add(GM_MATRIX_TOP)) as u32;
        let identity = read_mat(c, IDENTITY_MATRIX);
        write_mat(c, top, identity);
        c.sw(top.wrapping_add(0x14), 0);
        c.sw(top.wrapping_add(0x18), 0x3f80_0000);
        c.sw(top.wrapping_add(0x24), 0x3f80_0000);
        c.sw(top.wrapping_add(0x28), 0);

        // First rotation about axis 1 by -rx.
        c.f[12] = (-rx).0;
        c.f[13] = ry.0;
        let top1 = c.lw(this.wrapping_add(GM_MATRIX_TOP)) as u32;
        let out_sin = frame.wrapping_add(V33_SIN_COS_1);
        let out_cos = out_sin.wrapping_add(4);
        let _ = call_full(
            c,
            MATH_SIN_COS,
            [sx(out_sin), sx(out_cos), 0, 0, 0, 0, 0, 0],
        )?;
        let _ = rotate_axis(c, frame, V33_SIN_COS_1, V33_AXIS_1, top1);

        // Second rotation about axis 2 by -ry.
        c.f[12] = (-ry).0;
        let top2 = c.lw(this.wrapping_add(GM_MATRIX_TOP)) as u32;
        let out_sin = frame.wrapping_add(V33_SIN_COS_2);
        let out_cos = out_sin.wrapping_add(4);
        let _ = call_full(
            c,
            MATH_SIN_COS,
            [sx(out_sin), sx(out_cos), 0, 0, 0, 0, 0, 0],
        )?;
        let _ = rotate_axis(c, frame, V33_SIN_COS_2, V33_AXIS_2, top2);

        // Third rotation about axis 3 by -rz.
        c.f[12] = (-rz).0;
        let top3 = c.lw(this.wrapping_add(GM_MATRIX_TOP)) as u32;
        let out_sin = frame.wrapping_add(V33_SIN_COS_3);
        let out_cos = out_sin.wrapping_add(4);
        let _ = call_full(
            c,
            MATH_SIN_COS,
            [sx(out_sin), sx(out_cos), 0, 0, 0, 0, 0, 0],
        )?;
        let scratch3 = rotate_axis(c, frame, V33_SIN_COS_3, V33_AXIS_3, top3);

        // Translate by v = pos * -1.0 with its w negated back.
        let pos_q = rdq(c, pos);
        let neg_one = VuF32(0xbf80_0000);
        let scaled: V4 = std::array::from_fn(|l| pos_q[l] * neg_one);
        let v_final: V4 = [
            scaled[0],
            scaled[1],
            scaled[2],
            VuF32(scaled[3].0 ^ 0x8000_0000),
        ];
        let live_v0 = (scaled[0].0 as u64) | ((scaled[1].0 as u64) << 32);
        c.f[0] = v_final[3].0;

        let top = c.lw(this.wrapping_add(GM_MATRIX_TOP)) as u32;
        let top_rows = read_mat(c, top);
        let (acc, result_row) = row_combine(&top_rows, v_final);
        wrq(c, top.wrapping_add(0x30), result_row);
        c.sw(this.wrapping_add(GM_MATRIX_CACHE_VALID), 0);

        publish_vf(c, 4, top_rows[0]);
        publish_vf(c, 5, top_rows[1]);
        publish_vf(c, 6, top_rows[2]);
        publish_vf(c, 7, top_rows[3]);
        publish_vf(c, 8, v_final);
        publish_vf(c, 9, scratch3[1]);
        publish_vf(c, 10, scratch3[2]);
        publish_vf(c, 11, scratch3[3]);
        publish_vf(c, 12, result_row);
        publish_vf(c, 13, top_rows[1]);
        publish_vf(c, 14, top_rows[2]);
        publish_vf(c, 15, top_rows[3]);
        publish_acc(c, acc);
        Ok(live_v0)
    })
}

/// `void PS2GraphicsMan::v68()` (0x395fa0): empty virtual method.
pub fn ps2_graphics_man_v68() {}

/// `void* PS2GraphicsMan::GetFogState(gfx)` (0x3953b0): the fog state block at `gfx + 0x6b94`.
pub fn ps2_graphics_man_get_fog_state(_c: &mut Cpu, this_full: u64) -> u32 {
    let this = this_full as u32;
    this.wrapping_add(GM_FOG_STATE)
}

/// `void PS2GraphicsMan::ClearLights(gfx)` (0x395420): zero the light count at `gfx + 0x13ec`.
pub fn ps2_graphics_man_clear_lights(c: &mut Cpu, this_full: u64) {
    let this = this_full as u32;
    c.sw(this.wrapping_add(GM_CLEAR_LIGHTS), 0);
}

/// `void PS2GraphicsMan::v110()` (0x395508): empty virtual slot.
pub fn ps2_graphics_man_v110() {}

/// `int PS2GraphicsMan::GetFlipCount(gfx)` (0x395510): the frame flip counter at `gfx + 0x5a74`.
pub fn ps2_graphics_man_get_flip_count(c: &mut Cpu, this_full: u64) -> i32 {
    let this = this_full as u32;
    c.lw(this.wrapping_add(GM_FLIP_COUNT)) as u32 as i32
}

/// `void PS2GraphicsMan::PopMatrix(this)` (0x395730): drop the top matrix of the view stack
/// (`top -= 0x40`, `depth -= 1`) and clear the stack-dirty word. Returns the old body's live `v0`
/// (the new top pointer).
pub fn ps2_graphics_man_pop_matrix(c: &mut Cpu, this_full: u64) -> u32 {
    let this = this_full as u32;
    let top = rd32(c, this.wrapping_add(GM_MATRIX_TOP));
    let depth = rd32(c, this.wrapping_add(GM_MATRIX_DEPTH));
    let new_top = top.wrapping_sub(0x40);
    c.sw(this.wrapping_add(GM_MATRIX_CACHE_VALID), 0);
    let new_depth = depth.wrapping_sub(1);
    c.sw(this.wrapping_add(GM_MATRIX_TOP), sx(new_top) as u64);
    c.sw(this.wrapping_add(GM_MATRIX_DEPTH), sx(new_depth) as u64);
    new_top
}

/// `float* PS2GraphicsMan::GetMatrix(this)` (0x395c68): the current top matrix of the view stack.
pub fn ps2_graphics_man_get_matrix(c: &mut Cpu, this_full: u64) -> u32 {
    let this = this_full as u32;
    rd32(c, this.wrapping_add(GM_MATRIX_TOP))
}

// --- Font glyph loader and texture uploader. ---------------------------------------------------

#[inline]
fn font_table(c: &mut Cpu, font: u32) -> u32 {
    c.lw(font.wrapping_add(FONT_TABLE)) as u32
}

/// `void Font_ParseGlyphs(Font* font, const FontFile* file, int flags)` (0x391788,
/// reference `cFont_linkFont`): builds the font's glyph table from a font file. Copies the pad
/// floats and count, allocates `count` 12-byte glyph records (`font+4`, passing the incoming
/// `flags` lane to `operator new` in `a2`), copies the 11 meaningful bytes of each record from
/// the file, extends the run of consecutive codes (`font+0x10`), points `font+8` at the glyph of
/// code 0xac, remembers the last glyph of code 0x20 (space) and gives a glyph of code 0xa0
/// (no-break space) that space's metrics, tracks the tallest glyph extent (`font+0x14`), then
/// uploads the font texture `(font, file + file->texOff)`.
pub fn font_parse_glyphs(c: &mut Cpu, font_full: u64, file_full: u64, flags: u64) -> R<()> {
    let font = font_full as u32;
    let file = file_full as u32;

    let pad_x = FpuF32::from_i32(c.lb(file.wrapping_add(FILE_PAD_X)) as i32);
    let pad_y = FpuF32::from_i32(c.lb(file.wrapping_add(FILE_PAD_Y)) as i32);
    let glyph_off = c.lw(file.wrapping_add(FILE_GLYPHS)) as u32;
    let glyphs = file.wrapping_add(glyph_off);
    c.sw(font.wrapping_add(FONT_PAD_X), pad_x.0 as u64);
    c.sw(font.wrapping_add(FONT_PAD_Y), pad_y.0 as u64);

    let count_raw = c.lh(file.wrapping_add(FILE_COUNT));
    c.sw(font.wrapping_add(FONT_COUNT), count_raw);
    let alloc_size = (count_raw as u32 as i32).wrapping_mul(GLYPH_STRIDE as i32);
    let table_ret = call_full(
        c,
        OPERATOR_NEW,
        [
            sx(alloc_size as u32),
            NEW_TAG_FONT_GLYPHS as u64,
            flags,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;
    c.sw(font.wrapping_add(FONT_TABLE), table_ret);
    c.sw(font.wrapping_add(FONT_MAX_H), 0);
    let first_code = c.lhu(glyphs);
    c.sw(font.wrapping_add(FONT_LAST), first_code);
    c.sw(font.wrapping_add(FONT_FIRST), first_code);

    let mut space_index: u32 = 0;
    let mut i: i32 = 0;
    while (i as i64) < (c.lw(font) as i32 as i64) {
        let src_off = (i as u32).wrapping_mul(GLYPH_STRIDE);
        let dst_off = src_off;
        let src = glyphs.wrapping_add(src_off);

        let v = c.lhu(src);
        let dst = font_table(c, font).wrapping_add(dst_off);
        c.sh(dst, v);
        let v = c.lbu(src.wrapping_add(2));
        let dst = font_table(c, font).wrapping_add(dst_off);
        c.sb(dst.wrapping_add(2), v);
        let v = c.lbu(src.wrapping_add(3));
        let dst = font_table(c, font).wrapping_add(dst_off);
        c.sb(dst.wrapping_add(3), v);
        let v = c.lhu(src.wrapping_add(4));
        let dst = font_table(c, font).wrapping_add(dst_off);
        c.sh(dst.wrapping_add(4), v);
        let v = c.lhu(src.wrapping_add(6));
        let dst = font_table(c, font).wrapping_add(dst_off);
        c.sh(dst.wrapping_add(6), v);
        let v = c.lbu(src.wrapping_add(8));
        let dst = font_table(c, font).wrapping_add(dst_off);
        c.sb(dst.wrapping_add(8), v);
        let v = c.lbu(src.wrapping_add(9));
        let dst = font_table(c, font).wrapping_add(dst_off);
        c.sb(dst.wrapping_add(9), v);
        let v = c.lbu(src.wrapping_add(0xa));
        let dst = font_table(c, font).wrapping_add(dst_off);
        c.sb(dst.wrapping_add(0xa), v);

        if i != 0 {
            let dst = font_table(c, font).wrapping_add(dst_off);
            let code = c.lhu(dst) as u32;
            let next = rd32(c, font.wrapping_add(FONT_LAST)).wrapping_add(1);
            if code == next {
                c.sw(font.wrapping_add(FONT_LAST), code as u64);
            }
        }

        let dst = font_table(c, font).wrapping_add(dst_off);
        let code = c.lhu(dst) as u32;
        if code == 0x20 {
            space_index = i as u32;
        }
        if code == 0xac {
            c.sw(font.wrapping_add(FONT_DEFAULT), dst as u64);
        }

        let dst = font_table(c, font).wrapping_add(dst_off);
        let code = c.lhu(dst) as u32;
        if code == 0xa0 {
            let space_src = glyphs.wrapping_add(space_index.wrapping_mul(GLYPH_STRIDE));
            let v = c.lbu(space_src.wrapping_add(2));
            let dst = font_table(c, font).wrapping_add(dst_off);
            c.sb(dst.wrapping_add(2), v);
            let v = c.lbu(space_src.wrapping_add(3));
            let dst = font_table(c, font).wrapping_add(dst_off);
            c.sb(dst.wrapping_add(3), v);
            let v = c.lhu(space_src.wrapping_add(4));
            let dst = font_table(c, font).wrapping_add(dst_off);
            c.sh(dst.wrapping_add(4), v);
            let v = c.lhu(space_src.wrapping_add(6));
            let dst = font_table(c, font).wrapping_add(dst_off);
            c.sh(dst.wrapping_add(6), v);
            let v = c.lbu(space_src.wrapping_add(8));
            let dst = font_table(c, font).wrapping_add(dst_off);
            c.sb(dst.wrapping_add(8), v);
            let v = c.lbu(space_src.wrapping_add(9));
            let dst = font_table(c, font).wrapping_add(dst_off);
            c.sb(dst.wrapping_add(9), v);
            let v = c.lbu(space_src.wrapping_add(0xa));
            let dst = font_table(c, font).wrapping_add(dst_off);
            c.sb(dst.wrapping_add(0xa), v);
        }

        let max_h = c.lw(font.wrapping_add(FONT_MAX_H)) as i32;
        let dst = font_table(c, font).wrapping_add(dst_off);
        let yoff = c.lb(dst.wrapping_add(0xa)) as i32;
        let h = c.lbu(dst.wrapping_add(3)) as i32;
        let height = (h as u32).wrapping_add(yoff as u32) as i32;
        if (max_h as i64) < (height as i64) {
            c.sw(font.wrapping_add(FONT_MAX_H), height as u32 as u64);
        }

        i = i.wrapping_add(1);
    }

    let tex_off = c.lw(file.wrapping_add(FILE_TEX)) as u32;
    let img = sx(file.wrapping_add(tex_off));
    let _ = call_full(c, FONT_UPLOAD_TEXTURE, [font_full, img, 0, 0, 0, 0, 0, 0])?;
    Ok(())
}

/// `void Font_UploadTexture(Font* self, FontTexHdr* img)` (0x391a48,
/// `cFont::downloadTexture`): works out the power-of-two texture height, stores the UV scale
/// (`1/width`, `1/height`) in the font, builds a 4-bit pixel buffer (`w * height / 2` bytes,
/// zeroed then copied from the header's shape data) and a 16-entry grey-alpha palette, uploads
/// both through the graphics manager (`AddTexture1`, slot 47 via the vtable at `gfx + 0x10d8`)
/// and frees the temporaries.
pub fn font_upload_texture(c: &mut Cpu, font_full: u64, img_full: u64) -> R<()> {
    let font = font_full as u32;
    let img = img_full as u32;
    with_frame(c, 0xa0, |c, frame| -> R<()> {
        let gp = c.g[GP][0] as u32;
        let gfx = c.lw(gp.wrapping_add(GM_GP_GFX)) as u32;

        let height = c.lh(img.wrapping_add(TEX_HEIGHT)) as i64;
        let mut p2: i32 = 2;
        while !(height < p2 as i64) {
            p2 = p2.wrapping_shl(1);
        }

        let width = c.lh(img.wrapping_add(TEX_WIDTH)) as i32;
        let one = FpuF32::ONE;
        let inv_h = one.div(FpuF32::from_i32(p2));
        let inv_w = one.div(FpuF32::from_i32(width));
        c.sw(font.wrapping_add(FONT_UV_U), inv_w.0 as u64);
        c.sw(font.wrapping_add(FONT_UV_V), inv_h.0 as u64);

        let width = c.lh(img.wrapping_add(TEX_WIDTH)) as i32;
        let size = (width.wrapping_mul(p2) >> 1) as u32;
        let pix = call_full(
            c,
            OPERATOR_NEW,
            [
                sx(size),
                NEW_TAG_TEX_PIXELS as u64,
                NEW_FLAGS as u64,
                0,
                0,
                0,
                0,
                0,
            ],
        )?;
        let pal = call_full(
            c,
            OPERATOR_NEW,
            [
                PALETTE_BYTES as u64,
                NEW_TAG_TEX_PALETTE as u64,
                NEW_FLAGS as u64,
                0,
                0,
                0,
                0,
                0,
            ],
        )?;

        let width = c.lh(img.wrapping_add(TEX_WIDTH)) as i32;
        let size = (width.wrapping_mul(p2) >> 1) as u32;
        let _ = call_full(c, MEM_ZERO, [pix, 0, sx(size), 0, 0, 0, 0, 0])?;
        let _ = call_full(c, MEM_ZERO, [pal, 0, PALETTE_BYTES as u64, 0, 0, 0, 0, 0])?;

        let flags = c.lw(img.wrapping_add(TEX_FLAGS)) as u32;
        let src = if flags & TEX_FLAG_OFFSET == 0 {
            sx(img.wrapping_add(0x10))
        } else {
            let off = c.lw(img.wrapping_add(TEX_OFFSET)) as u32;
            sx(img.wrapping_add(off))
        };
        let width = c.lh(img.wrapping_add(TEX_WIDTH)) as i32;
        let height = c.lh(img.wrapping_add(TEX_HEIGHT)) as i32;
        let size = (width.wrapping_mul(height) >> 1) as u32;
        let _ = call_full(c, MEM_COPY, [pix, src, sx(size), 0, 0, 0, 0, 0])?;

        let pal_lo = pal as u32;
        for i in 0..16u32 {
            let p = pal_lo.wrapping_add(i.wrapping_mul(4));
            let n = i.wrapping_shl(7) as i32;
            let q = (n / 15) as u8;
            c.sb(p, 0x80);
            c.sb(p.wrapping_add(1), 0x80);
            c.sb(p.wrapping_add(2), 0x80);
            c.sb(p.wrapping_add(3), q as u64);
        }

        let vtable = c.lw(gfx.wrapping_add(GFX_VTABLE)) as u32;
        let delta = c.lh(vtable.wrapping_add(VTABLE_ADD_TEX_SLOT)) as u32;
        let target = c.lw(vtable.wrapping_add(VTABLE_ADD_TEX_FN)) as u32;
        let a0 = sx(gfx.wrapping_add(delta));
        let a2 = sx(font.wrapping_add(FONT_PALETTE_DST));
        let width_full = c.lh(img.wrapping_add(TEX_WIDTH));
        c.sw(frame, pal);
        c.sw(frame.wrapping_add(8), 0);
        c.sw(frame.wrapping_add(0x10), 1);
        c.sw(frame.wrapping_add(0x18), u64::MAX);
        let handle = call_full(
            c,
            target,
            [a0, pix, a2, width_full, sx(p2 as u32), 0, 0xb, 1],
        )?;
        c.sw(font.wrapping_add(FONT_TEXTURE), handle);

        if pix != 0 {
            let _ = call_full(c, EA_MEM_FREE, [pix, 0, 0, 0, 0, 0, 0, 0])?;
        }
        if pal != 0 {
            let _ = call_full(c, EA_MEM_FREE, [pal, 0, 0, 0, 0, 0, 0, 0])?;
        }
        Ok(())
    })
}

// --- Adapters. ---------------------------------------------------------------------------------

fn finish_void(c: &mut Cpu, ra: u64) {
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

fn finish_u64(c: &mut Cpu, ra: u64, v: u64) {
    c.g[V0][0] = v;
    finish_void(c, ra);
}

fn finish_u32(c: &mut Cpu, ra: u64, v: u32) {
    c.g[V0][0] = sx(v);
    finish_void(c, ra);
}

fn finish_i32(c: &mut Cpu, ra: u64, v: i32) {
    c.g[V0][0] = sx(v as u32);
    finish_void(c, ra);
}

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        finish_void(c, ra);
    }
}

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        finish_u64(c, ra, v);
    }
}

fn a_light_man_dtor_wrapper(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = light_man_dtor_wrapper(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_light_man_get_instance(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = light_man_get_instance(c, arg64(c, 0), arg(c, 1));
    finish_u32(c, ra, v);
}

fn a_light_man_reset_counter(c: &mut Cpu) {
    let ra = c.g[RA][0];
    light_man_reset_counter(c, arg64(c, 0));
    finish_void(c, ra);
}

fn a_light_man_v08(c: &mut Cpu) {
    let ra = c.g[RA][0];
    light_man_v08();
    finish_void(c, ra);
}

fn a_light_man_v13(c: &mut Cpu) {
    let ra = c.g[RA][0];
    light_man_v13();
    finish_void(c, ra);
}

fn a_light_man_v14(c: &mut Cpu) {
    let ra = c.g[RA][0];
    light_man_v14();
    finish_void(c, ra);
}

fn a_light_man_v15(c: &mut Cpu) {
    let ra = c.g[RA][0];
    light_man_v15();
    finish_void(c, ra);
}

fn a_c_ps2_grid_mesh_is_valid(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = c_ps2_grid_mesh_is_valid(c, arg64(c, 0));
    finish_i32(c, ra, v);
}

fn a_renderer_global_ctors(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = renderer_global_ctors(c);
    done_void(c, ra, r);
}

fn a_renderer_global_dtors(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = renderer_global_dtors(c);
    done_void(c, ra, r);
}

fn a_ps2_graphics_man_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ps2_graphics_man_dtor(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_ps2_graphics_man_get_display_mode_count(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = ps2_graphics_man_get_display_mode_count(c, arg64(c, 0));
    finish_i32(c, ra, v);
}

fn a_ps2_graphics_man_is_progressive(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = ps2_graphics_man_is_progressive(c, arg64(c, 0));
    finish_i32(c, ra, v);
}

fn a_ps2_graphics_man_get_display_mode_index(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = ps2_graphics_man_get_display_mode_index(c, arg64(c, 0));
    finish_i32(c, ra, v);
}

fn a_ps2_graphics_man_get_lighting(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = ps2_graphics_man_get_lighting(c, arg64(c, 0));
    finish_u32(c, ra, v);
}

fn a_ps2_graphics_man_v98(c: &mut Cpu) {
    let ra = c.g[RA][0];
    ps2_graphics_man_v98(c, arg64(c, 0), arg(c, 1));
    finish_void(c, ra);
}

fn a_ps2_graphics_man_v33(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let rx = FpuF32(c.f[12]);
    let ry = FpuF32(c.f[13]);
    let rz = FpuF32(c.f[14]);
    let r = ps2_graphics_man_v33(c, arg64(c, 0), arg64(c, 1), rx, ry, rz);
    done_u64(c, ra, r);
}

fn a_ps2_graphics_man_v68(c: &mut Cpu) {
    let ra = c.g[RA][0];
    ps2_graphics_man_v68();
    finish_void(c, ra);
}

fn a_ps2_graphics_man_get_fog_state(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = ps2_graphics_man_get_fog_state(c, arg64(c, 0));
    finish_u32(c, ra, v);
}

fn a_ps2_graphics_man_clear_lights(c: &mut Cpu) {
    let ra = c.g[RA][0];
    ps2_graphics_man_clear_lights(c, arg64(c, 0));
    finish_void(c, ra);
}

fn a_ps2_graphics_man_v110(c: &mut Cpu) {
    let ra = c.g[RA][0];
    ps2_graphics_man_v110();
    finish_void(c, ra);
}

fn a_ps2_graphics_man_get_flip_count(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = ps2_graphics_man_get_flip_count(c, arg64(c, 0));
    finish_i32(c, ra, v);
}

fn a_ps2_graphics_man_pop_matrix(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = ps2_graphics_man_pop_matrix(c, arg64(c, 0));
    finish_u32(c, ra, v);
}

fn a_ps2_graphics_man_get_matrix(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = ps2_graphics_man_get_matrix(c, arg64(c, 0));
    finish_u32(c, ra, v);
}

fn a_font_parse_glyphs(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = font_parse_glyphs(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_void(c, ra, r);
}

fn a_font_upload_texture(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = font_upload_texture(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0039_4c68,
        a_light_man_dtor_wrapper,
        "LightMan_dtor_Wrapper",
    ),
    (
        0x0039_4c88,
        a_light_man_get_instance,
        "LightMan_GetInstance",
    ),
    (
        0x0039_4d10,
        a_light_man_reset_counter,
        "LightMan_ResetCounter",
    ),
    (0x0039_4d30, a_light_man_v08, "LightMan_v08"),
    (0x0039_4d38, a_light_man_v13, "LightMan_v13"),
    (0x0039_4d40, a_light_man_v14, "LightMan_v14"),
    (0x0039_4d48, a_light_man_v15, "LightMan_v15"),
    (
        0x0039_6108,
        a_c_ps2_grid_mesh_is_valid,
        "cPS2GridMesh_IsValid",
    ),
    (0x0039_70f8, a_renderer_global_ctors, "Renderer_GlobalCtors"),
    (0x0039_7118, a_renderer_global_dtors, "Renderer_GlobalDtors"),
    (0x0039_5268, a_ps2_graphics_man_dtor, "PS2GraphicsMan_dtor"),
    (
        0x0039_5318,
        a_ps2_graphics_man_get_display_mode_count,
        "PS2GraphicsMan_GetDisplayModeCount",
    ),
    (
        0x0039_5320,
        a_ps2_graphics_man_is_progressive,
        "PS2GraphicsMan_IsProgressive",
    ),
    (
        0x0039_5328,
        a_ps2_graphics_man_get_display_mode_index,
        "PS2GraphicsMan_GetDisplayModeIndex",
    ),
    (
        0x0039_5500,
        a_ps2_graphics_man_get_lighting,
        "PS2GraphicsMan_GetLighting",
    ),
    (0x0039_56e0, a_ps2_graphics_man_v98, "PS2GraphicsMan_v98"),
    (0x0039_5750, a_ps2_graphics_man_v33, "PS2GraphicsMan_v33"),
    (0x0039_5fa0, a_ps2_graphics_man_v68, "PS2GraphicsMan_v68"),
    (
        0x0039_53b0,
        a_ps2_graphics_man_get_fog_state,
        "PS2GraphicsMan_GetFogState",
    ),
    (
        0x0039_5420,
        a_ps2_graphics_man_clear_lights,
        "PS2GraphicsMan_ClearLights",
    ),
    (0x0039_5508, a_ps2_graphics_man_v110, "PS2GraphicsMan_v110"),
    (
        0x0039_5510,
        a_ps2_graphics_man_get_flip_count,
        "PS2GraphicsMan_GetFlipCount",
    ),
    (
        0x0039_5730,
        a_ps2_graphics_man_pop_matrix,
        "PS2GraphicsMan_PopMatrix",
    ),
    (
        0x0039_5c68,
        a_ps2_graphics_man_get_matrix,
        "PS2GraphicsMan_GetMatrix",
    ),
    (0x0039_1788, a_font_parse_glyphs, "Font_ParseGlyphs"),
    (0x0039_1a48, a_font_upload_texture, "Font_UploadTexture"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{fill, Rng, DATA, GAME_GP};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, SP, T0, T1, T2, T3, V0};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_ee_rt::Cpu;
    use std::ptr::addr_of_mut;

    /// This module's gate word and magic (`target/gate/native/n25/gates.tsv` row `font_4`).
    const GATE: u32 = DATA + 0x3780;
    const MAGIC: u32 = 0x5e25_0009;

    // Private fixture range: DATA + 0x90_0000 .. DATA + 0x94_0000.
    const F: u32 = DATA + 0x90_0000;
    const RESULT: u32 = F;
    const VUOUT: u32 = F + 0x0100;
    const OBJ: u32 = F + 0x1000;
    const FONT: u32 = F + 0x8000;
    const IMG: u32 = F + 0x8100;
    const FILE: u32 = F + 0x8200;
    const GLYPHS_SRC: u32 = FILE + 0x100;
    const TABLE: u32 = F + 0xa000;
    const CTRL: u32 = F + 0xd000;
    const ALLOC_CTRL: u32 = CTRL;
    const UNWIND_AT: u32 = CTRL + 0x08;
    const ALLOC_N: u32 = CTRL + 0x0c;
    const CALL_SERIAL: u32 = CTRL + 0x10;
    const JOURNAL: u32 = F + 0xe000;
    const PIX: u32 = F + 0x10000;
    const PAL: u32 = F + 0x10100;
    const MAN: u32 = F + 0x11000;
    const TOP: u32 = F + 0x12000;
    const POS: u32 = F + 0x12100;
    const VT: u32 = F + 0x13000;
    const GFX: u32 = F + 0x14000;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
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

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        let sp = c.g[SP][0] as u32;
        for a in (sp.wrapping_sub(0x1000)..sp).step_by(4) {
            c.bus.write32(a, 0);
        }
        c.bus.write32(GATE, MAGIC);
        for i in 0..0x40u32 {
            c.bus.write32(RESULT + 4 * i, 0);
            c.bus.write32(CTRL + 4 * i, 0);
            c.bus.write32(JOURNAL + 4 * i, 0);
        }
        for i in 0..(0x120u32 / 4) {
            c.bus.write32(VUOUT + 4 * i, 0);
        }
        r
    }

    fn finish(c: &mut Cpu, ra: u64) {
        c.bus.write64(RESULT, c.g[V0][0]);
        c.bus.write64(RESULT + 8, c.pc as u64);
        if c.pc == ra as u32 {
            c.bus.write64(RESULT + 0x10, c.g[SP][0]);
            c.bus.write64(RESULT + 0x18, c.g[RA][0]);
        }
    }

    fn store_vu_subset(c: &mut Cpu) {
        for r in 4..=15usize {
            let v = c.bus.plat.vf(r);
            for l in 0..4u32 {
                c.bus
                    .write32(VUOUT + 0x10 * r as u32 + 4 * l, v[l as usize]);
            }
        }
        let acc = c.bus.plat.acc();
        for l in 0..4u32 {
            c.bus.write32(VUOUT + 0x100 + 4 * l, acc[l as usize]);
        }
    }

    fn finish_v33(c: &mut Cpu, ra: u64) {
        finish(c, ra);
        if c.pc == ra as u32 {
            store_vu_subset(c);
        }
    }

    macro_rules! pair {
        ($old:ident, $new:ident, $oldf:expr, $adm:ident) => {
            fn $old(c: &mut Cpu) {
                let ra = c.g[RA][0];
                ($oldf)(c);
                finish(c, ra);
            }
            fn $new(c: &mut Cpu) {
                let ra = c.g[RA][0];
                $adm(c);
                finish(c, ra);
            }
        };
    }

    // --- Gated fake callees. -------------------------------------------------------------------

    fn bump_call(c: &mut Cpu) -> u32 {
        let n = c.bus.read32(CALL_SERIAL);
        c.bus.write32(CALL_SERIAL, n + 1);
        n
    }

    fn finish_call(c: &mut Cpu, v0: u64, idx: u32) {
        c.g[V0][0] = v0;
        if c.bus.read32(UNWIND_AT) == idx {
            c.pc = 0xdead_0000 | (idx << 4);
        } else {
            c.pc = c.g[RA][0] as u32;
        }
    }

    fn fake_operator_new(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_operator_new),
                ssx3_ee::s10::f_00317e30__generated,
            );
        }
        let idx = bump_call(c);
        let ctrl = c.bus.read32(ALLOC_CTRL);
        let v = if ctrl & 4 != 0 {
            let hi = if ctrl & 8 != 0 {
                0xdead_beef_0000_0000u64
            } else {
                0
            };
            hi | TABLE as u64
        } else {
            let n = c.bus.read32(ALLOC_N);
            c.bus.write32(ALLOC_N, n + 1);
            let zero = if n == 0 { ctrl & 1 != 0 } else { ctrl & 2 != 0 };
            if zero {
                0
            } else {
                let hi_bit = if n == 0 {
                    ctrl & 0x10 != 0
                } else {
                    ctrl & 0x20 != 0
                };
                let hi = if hi_bit { 0xdead_beef_0000_0000u64 } else { 0 };
                let p = if n == 0 { PIX } else { PAL };
                hi | p as u64
            }
        };
        finish_call(c, v, idx);
    }

    fn fake_upload_texture(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_upload_texture),
                ssx3_ee::s12::f_00391a48__generated,
            );
        }
        let idx = bump_call(c);
        finish_call(c, 0, idx);
    }

    fn fake_memset(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_memset),
                ssx3_ee::s14::f_003e6448__generated,
            );
        }
        let idx = bump_call(c);
        finish_call(c, 0, idx);
    }

    fn fake_memcpy(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_memcpy),
                ssx3_ee::s14::f_003e6574__generated,
            );
        }
        let idx = bump_call(c);
        finish_call(c, 0, idx);
    }

    fn fake_free(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(fake_free), ssx3_ee::s10::f_00317e98__generated);
        }
        let idx = bump_call(c);
        finish_call(c, 0, idx);
    }

    fn fake_sin_cos(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_sin_cos),
                ssx3_ee::s10::f_0031be50__generated,
            );
        }
        let idx = bump_call(c);
        let out_sin = c.g[A0][0] as u32;
        let out_cos = c.g[A1][0] as u32;
        let angle = c.f[12];
        const SINS: [u32; 8] = [
            0x3f00_0000,
            0xbe80_0000,
            0x3f40_0000,
            0xbf80_0000,
            0x0000_0000,
            0x3f80_0000,
            0xbf00_0000,
            0x3e80_0000,
        ];
        const COSES: [u32; 8] = [
            0x3f40_0000,
            0x3f00_0000,
            0xbe80_0000,
            0x0000_0000,
            0x3f80_0000,
            0xbf80_0000,
            0x3e00_0000,
            0xbf40_0000,
        ];
        let k = ((angle ^ idx.wrapping_mul(0x9e37_79b9)) as usize) & 7;
        let mant = angle & 0x000f_ffff;
        c.bus.write32(out_sin, SINS[k] ^ mant);
        c.bus.write32(out_cos, COSES[k] ^ mant);
        finish_call(c, 0, idx);
    }

    fn fake_light_dtor(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_light_dtor),
                ssx3_ee::s12::f_0038ae28__generated,
            );
        }
        let idx = bump_call(c);
        let h = (c.g[A0][0] as u32) ^ (c.g[A1][0] as u32) ^ 0x5a5a_0000;
        finish_call(c, sx(h), idx);
    }

    fn fake_graphics_dtor(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_graphics_dtor),
                ssx3_ee::s12::f_003695d8__generated,
            );
        }
        let idx = bump_call(c);
        let h = (c.g[A0][0] as u32) ^ (c.g[A1][0] as u32) ^ 0xa5a5_0000;
        finish_call(c, sx(h), idx);
    }

    fn fake_renderer_init(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_renderer_init),
                ssx3_ee::s13::f_00393048__generated,
            );
        }
        let idx = bump_call(c);
        let h = (c.g[A0][0] as u32) ^ (c.g[A1][0] as u32) ^ 0x1357_9bdf;
        finish_call(c, sx(h), idx);
    }

    /// The virtual `AddTexture1` target is `fakes::FAKE`; journal its unused-by-the-oracle lanes
    /// (`t0..t3` and the four stack argument words) into RAM for the whole-RAM comparison.
    fn miss_virtual(c: &mut Cpu, target: u32) {
        let idx = bump_call(c);
        for (i, r) in [T0, T1, T2, T3].iter().enumerate() {
            c.bus.write64(JOURNAL + 8 * i as u32, c.g[*r][0]);
        }
        let sp = c.g[SP][0] as u32;
        for i in 0..4u32 {
            let v = c.bus.read32(sp.wrapping_add(8 * i));
            c.bus.write32(JOURNAL + 0x20 + 4 * i, v);
        }
        fakes::fake_call(c, target);
        if c.bus.read32(UNWIND_AT) == idx {
            c.pc = 0xdead_0000 | (idx << 4);
        }
    }

    fn install_fakes() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E30),
                fake_operator_new,
                prev_cell(fake_operator_new),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_00391A48),
                fake_upload_texture,
                prev_cell(fake_upload_texture),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003E6448),
                fake_memset,
                prev_cell(fake_memset),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003E6574),
                fake_memcpy,
                prev_cell(fake_memcpy),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E98),
                fake_free,
                prev_cell(fake_free),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_0031BE50),
                fake_sin_cos,
                prev_cell(fake_sin_cos),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_0038AE28),
                fake_light_dtor,
                prev_cell(fake_light_dtor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_003695D8),
                fake_graphics_dtor,
                prev_cell(fake_graphics_dtor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_00393048),
                fake_renderer_init,
                prev_cell(fake_renderer_init),
            );
        });
    }

    // --- LightMan_dtor_Wrapper. -----------------------------------------------------------------
    // Branch: normal call and unwind at call 0; whole self/flags lanes forwarded to the dtor.

    pair!(
        old_light_man_dtor_wrapper,
        new_light_man_dtor_wrapper,
        ssx3_ee::s13::f_00394c68__generated,
        a_light_man_dtor_wrapper
    );

    #[test]
    fn light_man_dtor_wrapper_boundary() {
        install_fakes();
        fakes::boundary(
            old_light_man_dtor_wrapper,
            new_light_man_dtor_wrapper,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0039_4c68);
                put32(c, UNWIND_AT, if seed % 4 == 0 { 0 } else { u32::MAX });
                fill(c, &mut r, OBJ, 0x40 / 4);
                c.g[A0][0] = high_bits(&mut r, seed) | OBJ as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
        );
    }

    // --- LightMan_GetInstance. ------------------------------------------------------------------
    // Straight-line table lookup: base index 0..3, negative and wrap ids, high pointer/id halves
    // ignored for addressing (the old body's stale a1 scratch is not reproduced).

    pair!(
        old_light_man_get_instance,
        new_light_man_get_instance,
        ssx3_ee::s13::f_00394c88__generated,
        a_light_man_get_instance
    );

    #[test]
    fn light_man_get_instance_boundary() {
        install_fakes();
        fakes::boundary_mapped(
            old_light_man_get_instance,
            new_light_man_get_instance,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0039_4c88);
                fill(c, &mut r, OBJ, 0x20 / 4);
                put32(c, OBJ + 4, r.next_u32());
                c.g[A0][0] = high_bits(&mut r, seed) | OBJ as u64;
                let id = match seed % 5 {
                    0 => 0u32,
                    1 => 1,
                    2 => 0x7fff_ffff,
                    3 => 0x8000_0000,
                    _ => r.next_u32(),
                };
                c.g[A1][0] = high_bits(&mut r, seed / 2) | id as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- LightMan_ResetCounter. -----------------------------------------------------------------
    // Straight-line store of zero at +0xc, surrounding words random.

    pair!(
        old_light_man_reset_counter,
        new_light_man_reset_counter,
        ssx3_ee::s13::f_00394d10__generated,
        a_light_man_reset_counter
    );

    #[test]
    fn light_man_reset_counter_boundary() {
        install_fakes();
        fakes::boundary_mapped(
            old_light_man_reset_counter,
            new_light_man_reset_counter,
            24,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0039_4d10);
                fill(c, &mut r, OBJ, 0x20 / 4);
                c.g[A0][0] = high_bits(&mut r, seed) | OBJ as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- LightMan_v08 / v13 / v14 / v15. --------------------------------------------------------
    // Empty virtual methods: only the return to ra (v0 and all RAM unchanged).

    pair!(
        old_light_man_v08,
        new_light_man_v08,
        ssx3_ee::s13::f_00394d30__generated,
        a_light_man_v08
    );

    #[test]
    fn light_man_v08_boundary() {
        install_fakes();
        fakes::boundary_mapped(
            old_light_man_v08,
            new_light_man_v08,
            16,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0039_4d30);
                fill(c, &mut r, OBJ, 0x20 / 4);
                c.g[A0][0] = high_bits(&mut r, seed) | OBJ as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    pair!(
        old_light_man_v13,
        new_light_man_v13,
        ssx3_ee::s13::f_00394d38__generated,
        a_light_man_v13
    );

    #[test]
    fn light_man_v13_boundary() {
        install_fakes();
        fakes::boundary_mapped(
            old_light_man_v13,
            new_light_man_v13,
            16,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0039_4d38);
                fill(c, &mut r, OBJ, 0x20 / 4);
                c.g[A0][0] = high_bits(&mut r, seed) | OBJ as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    pair!(
        old_light_man_v14,
        new_light_man_v14,
        ssx3_ee::s13::f_00394d40__generated,
        a_light_man_v14
    );

    #[test]
    fn light_man_v14_boundary() {
        install_fakes();
        fakes::boundary_mapped(
            old_light_man_v14,
            new_light_man_v14,
            16,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0039_4d40);
                fill(c, &mut r, OBJ, 0x20 / 4);
                c.g[A0][0] = high_bits(&mut r, seed) | OBJ as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    pair!(
        old_light_man_v15,
        new_light_man_v15,
        ssx3_ee::s13::f_00394d48__generated,
        a_light_man_v15
    );

    #[test]
    fn light_man_v15_boundary() {
        install_fakes();
        fakes::boundary_mapped(
            old_light_man_v15,
            new_light_man_v15,
            16,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0039_4d48);
                fill(c, &mut r, OBJ, 0x20 / 4);
                c.g[A0][0] = high_bits(&mut r, seed) | OBJ as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- cPS2GridMesh_IsValid. ------------------------------------------------------------------
    // Straight-line word load at +0x1c8 (positive, negative and high-bit words, high pointer halves
    // ignored for addressing).

    pair!(
        old_c_ps2_grid_mesh_is_valid,
        new_c_ps2_grid_mesh_is_valid,
        ssx3_ee::s13::f_00396108__generated,
        a_c_ps2_grid_mesh_is_valid
    );

    #[test]
    fn c_ps2_grid_mesh_is_valid_boundary() {
        install_fakes();
        fakes::boundary_mapped(
            old_c_ps2_grid_mesh_is_valid,
            new_c_ps2_grid_mesh_is_valid,
            40,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0039_6108);
                fill(c, &mut r, OBJ, 0x200 / 4);
                put32(c, OBJ + GRID_MESH_VALID, r.next_u32());
                c.g[A0][0] = high_bits(&mut r, seed) | OBJ as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- Renderer_GlobalCtors / Renderer_GlobalDtors. ------------------------------------------
    // One call to Renderer_StaticInitDestroy with a0=1/0, a1=0xffff; the gated fake returns a
    // deterministic v0 and either returns or unwinds.

    pair!(
        old_renderer_global_ctors,
        new_renderer_global_ctors,
        ssx3_ee::s13::f_003970f8__generated,
        a_renderer_global_ctors
    );

    #[test]
    fn renderer_global_ctors_boundary() {
        install_fakes();
        fakes::boundary(
            old_renderer_global_ctors,
            new_renderer_global_ctors,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0039_70f8);
                put32(c, UNWIND_AT, if seed % 4 == 0 { 0 } else { u32::MAX });
                c.g[A0][0] = full64(&mut r);
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
        );
    }

    pair!(
        old_renderer_global_dtors,
        new_renderer_global_dtors,
        ssx3_ee::s13::f_00397118__generated,
        a_renderer_global_dtors
    );

    #[test]
    fn renderer_global_dtors_boundary() {
        install_fakes();
        fakes::boundary(
            old_renderer_global_dtors,
            new_renderer_global_dtors,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0039_7118);
                put32(c, UNWIND_AT, if seed % 4 == 0 { 0 } else { u32::MAX });
                c.g[A0][0] = full64(&mut r);
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
        );
    }

    // --- PS2GraphicsMan_dtor. -------------------------------------------------------------------
    // One call to GraphicsMan_dtor (0x3695d8) forwarding whole self/flags; normal return or
    // unwind at call 0.

    pair!(
        old_ps2_graphics_man_dtor,
        new_ps2_graphics_man_dtor,
        ssx3_ee::s13::f_00395268__generated,
        a_ps2_graphics_man_dtor
    );

    #[test]
    fn ps2_graphics_man_dtor_boundary() {
        install_fakes();
        fakes::boundary(
            old_ps2_graphics_man_dtor,
            new_ps2_graphics_man_dtor,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0039_5268);
                put32(c, UNWIND_AT, if seed % 4 == 0 { 0 } else { u32::MAX });
                fill(c, &mut r, OBJ, 0x40 / 4);
                c.g[A0][0] = high_bits(&mut r, seed) | OBJ as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
        );
    }

    // --- PS2GraphicsMan accessors and v98. -------------------------------------------------------
    // Straight-line field loads/stores at +0x59c4, +0x59c8, +0x5a4c, +0x6d14 and pointer sums at
    // +0x6bb0; surrounding words random both signs, high pointer/value halves exercised.

    pair!(
        old_ps2_graphics_man_get_display_mode_count,
        new_ps2_graphics_man_get_display_mode_count,
        ssx3_ee::s13::f_00395318__generated,
        a_ps2_graphics_man_get_display_mode_count
    );

    #[test]
    fn ps2_graphics_man_get_display_mode_count_boundary() {
        install_fakes();
        fakes::boundary_mapped(
            old_ps2_graphics_man_get_display_mode_count,
            new_ps2_graphics_man_get_display_mode_count,
            40,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0039_5318);
                fill(c, &mut r, OBJ, 0x6d20 / 4);
                put32(c, OBJ + GM_DISPLAY_MODE_COUNT, r.next_u32());
                c.g[A0][0] = high_bits(&mut r, seed) | OBJ as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    pair!(
        old_ps2_graphics_man_is_progressive,
        new_ps2_graphics_man_is_progressive,
        ssx3_ee::s13::f_00395320__generated,
        a_ps2_graphics_man_is_progressive
    );

    #[test]
    fn ps2_graphics_man_is_progressive_boundary() {
        install_fakes();
        fakes::boundary_mapped(
            old_ps2_graphics_man_is_progressive,
            new_ps2_graphics_man_is_progressive,
            40,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0039_5320);
                fill(c, &mut r, OBJ, 0x6d20 / 4);
                put32(c, OBJ + GM_PROGRESSIVE, r.next_u32());
                c.g[A0][0] = high_bits(&mut r, seed) | OBJ as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    pair!(
        old_ps2_graphics_man_get_display_mode_index,
        new_ps2_graphics_man_get_display_mode_index,
        ssx3_ee::s13::f_00395328__generated,
        a_ps2_graphics_man_get_display_mode_index
    );

    #[test]
    fn ps2_graphics_man_get_display_mode_index_boundary() {
        install_fakes();
        fakes::boundary_mapped(
            old_ps2_graphics_man_get_display_mode_index,
            new_ps2_graphics_man_get_display_mode_index,
            40,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0039_5328);
                fill(c, &mut r, OBJ, 0x6d20 / 4);
                put32(c, OBJ + GM_CUR_DISPLAY_MODE, r.next_u32());
                c.g[A0][0] = high_bits(&mut r, seed) | OBJ as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    pair!(
        old_ps2_graphics_man_get_lighting,
        new_ps2_graphics_man_get_lighting,
        ssx3_ee::s13::f_00395500__generated,
        a_ps2_graphics_man_get_lighting
    );

    #[test]
    fn ps2_graphics_man_get_lighting_boundary() {
        install_fakes();
        fakes::boundary_mapped(
            old_ps2_graphics_man_get_lighting,
            new_ps2_graphics_man_get_lighting,
            40,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0039_5500);
                fill(c, &mut r, OBJ, 0x40 / 4);
                c.g[A0][0] = high_bits(&mut r, seed) | OBJ as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    pair!(
        old_ps2_graphics_man_v98,
        new_ps2_graphics_man_v98,
        ssx3_ee::s13::f_003956e0__generated,
        a_ps2_graphics_man_v98
    );

    #[test]
    fn ps2_graphics_man_v98_boundary() {
        install_fakes();
        fakes::boundary_mapped(
            old_ps2_graphics_man_v98,
            new_ps2_graphics_man_v98,
            40,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0039_56e0);
                fill(c, &mut r, OBJ, 0x6d20 / 4);
                put32(c, OBJ + GM_V98_FIELD, r.next_u32());
                c.g[A0][0] = high_bits(&mut r, seed) | OBJ as u64;
                c.g[A1][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- PS2GraphicsMan_v33. --------------------------------------------------------------------
    // Branches: all three Math_SinCos calls reached with normal output writes; unwind at call 0,
    // 1 and 2; normal completion (also with edge-case float angles/positions/axes); the returned
    // live v0, the final matrix top, stack SP/RA restoration and the VF4..VF15/ACC leftovers are
    // compared. The old initial identity copy and the four top-field stores are exercised.
    fn old_v33(c: &mut Cpu) {
        let ra = c.g[RA][0];
        ssx3_ee::s13::f_00395750__generated(c);
        finish_v33(c, ra);
    }

    fn new_v33(c: &mut Cpu) {
        let ra = c.g[RA][0];
        a_ps2_graphics_man_v33(c);
        finish_v33(c, ra);
    }

    #[test]
    fn ps2_graphics_man_v33_boundary() {
        install_fakes();
        fakes::boundary(old_v33, new_v33, 160, &|c, seed| {
            let mut r = prepare(c, seed, 0x0039_5750);
            let unwind = match seed % 4 {
                0 => 0u32,
                1 => 1,
                2 => 2,
                _ => u32::MAX,
            };
            put32(c, UNWIND_AT, unwind);

            // Actual constants the old body copies/reads.
            for i in 0..16u32 {
                let identity = if i % 5 == 0 { 0x3f80_0000 } else { 0 };
                put32(c, IDENTITY_MATRIX + 4 * i, identity);
            }
            for base in [V33_AXIS_1, V33_AXIS_2, V33_AXIS_3] {
                for k in 0..4u32 {
                    put32(c, base + 4 * k, r.f32(1.5));
                }
            }
            // Manager, top matrix and position.
            put32(c, MAN + GM_MATRIX_TOP, TOP);
            put32(c, MAN + GM_MATRIX_DEPTH, r.next_u32());
            put32(c, MAN + GM_MATRIX_CACHE_VALID, r.next_u32() | 1);
            fill(c, &mut r, TOP, 0x40 / 4);
            fill(c, &mut r, POS, 0x10 / 4);
            let edge = (seed / 4) % 3 == 0;
            for k in 0..4u32 {
                let v = if edge { r.edge_f32() } else { r.f32(100.0) };
                put32(c, POS + 4 * k, v);
            }
            for f in 12..15 {
                c.f[f] = if edge { r.edge_f32() } else { r.f32(7.0) };
            }
            c.g[A0][0] = high_bits(&mut r, seed) | MAN as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 2) | POS as u64;
        });
    }

    // --- PS2GraphicsMan_v68 / v110 / GetFogState / ClearLights / GetFlipCount. ------------------
    // v68/v110: empty virtuals. GetFogState/GetLighting: pointer sums from low word with high pointer
    // halves. ClearLights: store zero at +0x13ec. GetFlipCount: signed word at +0x5a74.

    pair!(
        old_ps2_graphics_man_v68,
        new_ps2_graphics_man_v68,
        ssx3_ee::s13::f_00395fa0__generated,
        a_ps2_graphics_man_v68
    );

    #[test]
    fn ps2_graphics_man_v68_boundary() {
        install_fakes();
        fakes::boundary_mapped(
            old_ps2_graphics_man_v68,
            new_ps2_graphics_man_v68,
            16,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0039_5fa0);
                c.g[A0][0] = high_bits(&mut r, seed) | OBJ as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    pair!(
        old_ps2_graphics_man_get_fog_state,
        new_ps2_graphics_man_get_fog_state,
        ssx3_ee::s13::f_003953b0__generated,
        a_ps2_graphics_man_get_fog_state
    );

    #[test]
    fn ps2_graphics_man_get_fog_state_boundary() {
        install_fakes();
        fakes::boundary_mapped(
            old_ps2_graphics_man_get_fog_state,
            new_ps2_graphics_man_get_fog_state,
            40,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0039_53b0);
                fill(c, &mut r, OBJ, 0x40 / 4);
                c.g[A0][0] = high_bits(&mut r, seed) | OBJ as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    pair!(
        old_ps2_graphics_man_clear_lights,
        new_ps2_graphics_man_clear_lights,
        ssx3_ee::s13::f_00395420__generated,
        a_ps2_graphics_man_clear_lights
    );

    #[test]
    fn ps2_graphics_man_clear_lights_boundary() {
        install_fakes();
        fakes::boundary_mapped(
            old_ps2_graphics_man_clear_lights,
            new_ps2_graphics_man_clear_lights,
            40,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0039_5420);
                fill(c, &mut r, OBJ, 0x1400 / 4);
                put32(c, OBJ + GM_CLEAR_LIGHTS, r.next_u32() | 1);
                c.g[A0][0] = high_bits(&mut r, seed) | OBJ as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    pair!(
        old_ps2_graphics_man_v110,
        new_ps2_graphics_man_v110,
        ssx3_ee::s13::f_00395508__generated,
        a_ps2_graphics_man_v110
    );

    #[test]
    fn ps2_graphics_man_v110_boundary() {
        install_fakes();
        fakes::boundary_mapped(
            old_ps2_graphics_man_v110,
            new_ps2_graphics_man_v110,
            16,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0039_5508);
                c.g[A0][0] = high_bits(&mut r, seed) | OBJ as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    pair!(
        old_ps2_graphics_man_get_flip_count,
        new_ps2_graphics_man_get_flip_count,
        ssx3_ee::s13::f_00395510__generated,
        a_ps2_graphics_man_get_flip_count
    );

    #[test]
    fn ps2_graphics_man_get_flip_count_boundary() {
        install_fakes();
        fakes::boundary_mapped(
            old_ps2_graphics_man_get_flip_count,
            new_ps2_graphics_man_get_flip_count,
            40,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0039_5510);
                fill(c, &mut r, OBJ, 0x6d20 / 4);
                put32(c, OBJ + GM_FLIP_COUNT, r.next_u32());
                c.g[A0][0] = high_bits(&mut r, seed) | OBJ as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- PS2GraphicsMan_PopMatrix / GetMatrix. --------------------------------------------------
    // PopMatrix: top -= 0x40, depth -= 1 (wrap values included), cache-valid word cleared, live v0
    // = new top. GetMatrix: load top pointer word from +0x13e4 with high pointer halves ignored.

    pair!(
        old_ps2_graphics_man_pop_matrix,
        new_ps2_graphics_man_pop_matrix,
        ssx3_ee::s13::f_00395730__generated,
        a_ps2_graphics_man_pop_matrix
    );

    #[test]
    fn ps2_graphics_man_pop_matrix_boundary() {
        install_fakes();
        fakes::boundary_mapped(
            old_ps2_graphics_man_pop_matrix,
            new_ps2_graphics_man_pop_matrix,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0039_5730);
                fill(c, &mut r, OBJ, 0x1400 / 4);
                let top = match seed % 4 {
                    0 => 0u32,
                    1 => 0x40,
                    2 => 0x8000_0010,
                    _ => r.next_u32(),
                };
                put32(c, OBJ + GM_MATRIX_TOP, top);
                put32(c, OBJ + GM_MATRIX_DEPTH, r.next_u32());
                put32(c, OBJ + GM_MATRIX_CACHE_VALID, r.next_u32() | 1);
                c.g[A0][0] = high_bits(&mut r, seed) | OBJ as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    pair!(
        old_ps2_graphics_man_get_matrix,
        new_ps2_graphics_man_get_matrix,
        ssx3_ee::s13::f_00395c68__generated,
        a_ps2_graphics_man_get_matrix
    );

    #[test]
    fn ps2_graphics_man_get_matrix_boundary() {
        install_fakes();
        fakes::boundary_mapped(
            old_ps2_graphics_man_get_matrix,
            new_ps2_graphics_man_get_matrix,
            40,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0039_5c68);
                fill(c, &mut r, OBJ, 0x1400 / 4);
                put32(c, OBJ + GM_MATRIX_TOP, r.next_u32());
                c.g[A0][0] = high_bits(&mut r, seed) | OBJ as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- Font_ParseGlyphs. ----------------------------------------------------------------------
    // Branches: count 0 and negative (loop skipped), positive counts 1..6 with prefix truncation;
    // first record and later records; consecutive-code extension true and false; space, 0xa0
    // (before and after a space, copying from glyph 0 when no space was seen), 0xac default
    // overwrite; maxH update true and false including negative yoff; flags lane zero/nonzero and
    // noncanonical high bits forwarded to operator new; high font pointer halves forwarded whole
    // to Font_UploadTexture; table allocation pointer high halves truncated at the font field;
    // unwind at operator new (call 0), at Font_UploadTexture (call 1) and normal completion.

    pair!(
        old_font_parse_glyphs,
        new_font_parse_glyphs,
        ssx3_ee::s12::f_00391788__generated,
        a_font_parse_glyphs
    );

    #[test]
    fn font_parse_glyphs_boundary() {
        install_fakes();
        fakes::boundary(
            old_font_parse_glyphs,
            new_font_parse_glyphs,
            120,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0039_1788);
                put32(
                    c,
                    UNWIND_AT,
                    match seed % 6 {
                        0 => 0,
                        1 => 1,
                        _ => u32::MAX,
                    },
                );
                put32(c, ALLOC_CTRL, 4 | if seed % 2 == 0 { 8 } else { 0 });
                fill(c, &mut r, FONT, 0x80 / 4);
                fill(c, &mut r, FILE, 0x40 / 4);
                fill(c, &mut r, GLYPHS_SRC, 0x100 / 4);
                fill(c, &mut r, TABLE, 0x100 / 4);

                const PATTERNS: [&[u16]; 8] = [
                    &[0x20, 0xa0, 0xac, 0x20],
                    &[0x41, 0x42, 0x43, 0xa0, 0x20],
                    &[0x20, 0x21, 0x22, 0x23],
                    &[0xac, 0xa0, 0x20, 0xac],
                    &[0x10, 0x11, 0x20, 0x21, 0xa0, 0xac],
                    &[0x20, 0x21, 0xa0, 0x22],
                    &[0x80, 0x80, 0x20, 0xac, 0xa0],
                    &[0x41, 0x40, 0x42],
                ];
                let mode = seed % 10;
                let (count, take) = match mode {
                    8 => (0u16, 0usize),
                    9 => (0x8000u16, 0usize),
                    _ => {
                        let p = PATTERNS[(mode as usize) % 8];
                        let take = 1 + ((seed / 10) as usize % p.len());
                        (take as u16, take)
                    }
                };
                let p = PATTERNS[(mode as usize) % 8];
                for i in 0..6usize {
                    let g = GLYPHS_SRC + 12 * i as u32;
                    if i < take && i < p.len() {
                        c.bus.write16(g, p[i]);
                    } else if i == 0 {
                        c.bus.write16(g, 0x20);
                    }
                    let h: u8 = match i {
                        0 => 10,
                        1 => 20,
                        2 => 5,
                        3 => 40,
                        4 => 30,
                        _ => 0,
                    } + (seed % 3) as u8;
                    let yoff = match i {
                        0 => 0i8,
                        1 => 5,
                        2 => -50,
                        3 => -10,
                        4 => 100,
                        _ => -128,
                    };
                    c.bus.write8(g + 3, h);
                    c.bus.write8(g + 0xa, yoff as u8);
                }
                c.bus.write16(FILE + FILE_COUNT, count);
                c.bus.write8(FILE + FILE_PAD_X, r.next_u32() as u8);
                c.bus.write8(FILE + FILE_PAD_Y, r.next_u32() as u8);
                put32(c, FILE + FILE_GLYPHS, 0x100);
                put32(c, FILE + FILE_TEX, 0x400);
                c.g[A0][0] = high_bits(&mut r, seed) | FONT as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | FILE as u64;
                let flags = match seed % 3 {
                    0 => 0u64,
                    1 => full64(&mut r),
                    _ => 0x0000_0001_0000_0000u64 | (r.next_u32() as u64),
                };
                c.g[A2][0] = flags;
                c.g[A3][0] = full64(&mut r);
            },
        );
    }

    // --- Font_UploadTexture. --------------------------------------------------------------------
    // Branches: power-of-two height loop with 0..15 doublings (height 0,1,2,3,4,7,8,15,16,31,64,
    // 100,200,-1,32767); width 0/negative/small/large with signed arithmetic sizes and signed
    // UV division; flags bit 0x1000 clear (source +0x10) and set (source + offset); both allocations
    // nonzero/zero in all four combinations (skipping frees); high pointer halves forwarded whole
    // to the memory helpers/upload/free; vtable delta and signed lh; virtual AddTexture1 target
    // journals t0..t3 and the four stack argument words; unwind at each call index 0..7 and normal
    // completion.

    pair!(
        old_font_upload_texture,
        new_font_upload_texture,
        ssx3_ee::s12::f_00391a48__generated,
        a_font_upload_texture
    );

    #[test]
    fn font_upload_texture_boundary() {
        install_fakes();
        fakes::boundary(
            old_font_upload_texture,
            new_font_upload_texture,
            240,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0039_1a48);
                put32(
                    c,
                    UNWIND_AT,
                    match seed % 9 {
                        0..=7 => (seed % 9) as u32,
                        _ => u32::MAX,
                    },
                );
                let combo = seed % 4;
                let hb = (seed / 4) % 4;
                let mut ctrl = 0u32;
                if combo & 1 != 0 {
                    ctrl |= 1;
                }
                if combo & 2 != 0 {
                    ctrl |= 2;
                }
                if hb & 1 != 0 {
                    ctrl |= 0x10;
                }
                if hb & 2 != 0 {
                    ctrl |= 0x20;
                }
                put32(c, ALLOC_CTRL, ctrl);

                fill(c, &mut r, FONT, 0x80 / 4);
                fill(c, &mut r, IMG, 0x80 / 4);
                fill(c, &mut r, VT, 0x200 / 4);
                fill(c, &mut r, PIX, 0x80 / 4);
                fill(c, &mut r, PAL, 0x80 / 4);

                const HEIGHTS: [i32; 15] =
                    [0, 1, 2, 3, 4, 7, 8, 15, 16, 31, 64, 100, 200, -1, 32767];
                const WIDTHS: [i32; 8] = [2, 1, 63, 64, -1, -32768, 0, 5];
                let h = HEIGHTS[(seed % HEIGHTS.len() as u32) as usize];
                let w = WIDTHS[((seed / HEIGHTS.len() as u32) % WIDTHS.len() as u32) as usize];
                c.bus.write16(IMG + TEX_WIDTH, w as u16);
                c.bus.write16(IMG + TEX_HEIGHT, h as u16);
                let flag_on = (seed / 13) % 2 == 0;
                let flags = if flag_on {
                    0x1000u32
                } else {
                    r.next_u32() & !0x1000
                };
                put32(c, IMG + TEX_FLAGS, flags);
                let off = if flag_on {
                    0x20 + (r.next_u32() & 0x1f)
                } else {
                    r.next_u32()
                };
                put32(c, IMG + TEX_OFFSET, off);

                put32(c, GAME_GP + GM_GP_GFX, GFX);
                put32(c, GFX + GFX_VTABLE, VT);
                let delta = [0i32, 4, -4, 0x7ffc, i16::MIN as i32][(seed % 5) as usize];
                c.bus.write16(VT + VTABLE_ADD_TEX_SLOT, delta as u16);
                put32(c, VT + VTABLE_ADD_TEX_FN, fakes::FAKE);
                c.hooks.miss = miss_virtual;

                c.g[A0][0] = high_bits(&mut r, seed) | FONT as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | IMG as u64;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
        );
    }
}
