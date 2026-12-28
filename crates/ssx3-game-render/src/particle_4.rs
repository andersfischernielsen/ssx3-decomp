//! `particle_4` (render), native (`docs/plans/single-loop.md`, cluster n25, list
//! `list-n25-render-particle-4`): the graphics manager's brightness setters, texture-table helpers,
//! projective-light helpers, matrix builder, clip test and cull loop, the two VIF packet
//! emitters, model-quad extractor, VIF1 handler and line-strip packet helpers.
//!
//! Guest objects, the graphics manager, vtable slots, texture tables, matrices and packet cursors
//! stay in guest RAM at their original addresses and layouts, reached through the named offsets
//! below. Calls into code that is still register-level stay `call_full`/`gvcall` calls by address
//! with whole 64-bit argument lanes, so the call logs match the generated twins' (same-unit calls
//! included). `PS2GraphicsMan_LoadTexture` copies its four caller stack words into a scratch frame
//! of the old body's size and lends it to the one legacy call (accepted Rule 4 bridge); the box
//! clip asks `vu0lib` for the answer of the VU0 routine the game ran (0x570). Its corners are read
//! typed when the pointers lead into a `tBoundBox` part (`obj_node::BoundBox`, the transform
//! modifiers' and multi nodes' boxes), else as guest bytes, and the test itself is the value core
//! [`clip_test_box`] for callers that hold the corners as values.
//!
//! Floats: the brightness clamps/scale run on [`FpuF32`] in the old `c.le.s`/`min.s`/`mul.s` order,
//! the matrix products on [`VuF32`] in the old `mula`/`madda`/`madda`/`madd` order, and the
//! model-quad maths on the old PS2 float helpers. `__fixunssfsi` and the texture-manager calls are
//! made by address so the tests see the real/faked callees.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers (apart from
//! the typed-owned load-texture scratch frame), VU0 register/FMAC leftovers, GPR scratch leftovers
//! (`lq`/`sq`/`ldl`/`ldr` temporaries), event back-edge delivery timing (the 60 Hz fixtures never
//! make an event due), stale argument registers for callees that ignore them, and the `v0` of the
//! fatal invalid-cause branch of `Renderer_Vif1DmacHandler` (the old body traps there). Kernel
//! services: none.

use crate::abi::{arg, arg64, farg, set_ret};
use crate::call::{JOB_RA, Unwound, call_ptr, gvcall};
use crate::guest::Addr;
use crate::ps2f::{FpuF32, VuF32, madd4, mul4};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::lighting::read_irradiance;
use ssx3_game_base::obj_node::{BoundBox, read_box};
use ssx3_vu::vu::vu0lib::box_outside;

type R<T> = Result<T, Unwound>;
type V4 = [VuF32; 4];
type Mat4 = [V4; 4];

// --- Guest functions still called by address. --------------------------------------------------

const FIXUNSSFSI: u32 = 0x0041_39f8;
const EA_MEMSET: u32 = 0x003e_6448;
const TEX_MAN_SET_ALLOC_FLAGS: u32 = 0x0036_6fe0;
const TEX_MAN_LOAD_TEXTURE: u32 = 0x0036_7440;
const TEX_MAN_FREE_TEXTURE: u32 = 0x0036_7bc0;
const TEX_MAN_UNLOCK_VRAM: u32 = 0x0036_7b60;
const DEFER_MAN_INTERN_MATRIX_RECORD: u32 = 0x0036_45b8;
const GRAPHICS_ON_VIF1_DMA_END: u32 = 0x0038_2688;

// --- Guest layouts and constants. ---------------------------------------------------------------

/// `cPS2GraphicsMan` fields.
const GM_DISPLAY: u32 = 0x10d8;
const GM_CAMERA: u32 = 0x13e4;
const GM_LIGHTS: u32 = 0x13ec;
const GM_PHASE2_Q: u32 = 0x13f0;
const GM_PHASE2_VTX: u32 = 0x1400;
const GM_PHASE2_TEX: u32 = 0x1440;
const GM_PHASE2_F: u32 = 0x1480;
const GM_PHASE2_I: u32 = 0x1484;
const GM_TEXTURES: u32 = 0x18f4;
const GM_DEFER: u32 = 0x18f0;
const GM_LIGHT_STRIDE: u32 = 0xa0;
const GM_SLOTS: u32 = 0x18f8;
const GM_SLOT_COUNT: u32 = 2000;
const GM_USED: u32 = 0x3838;
const GM_USED_BYTES: u32 = 0x1f40;

/// Brightness output words.
const GM_BRIGHT_R: u32 = 0x59ec;
const GM_BRIGHT_G: u32 = 0x59f0;
const GM_BRIGHT_B: u32 = 0x59f4;
const GM_BRIGHT_A: u32 = 0x59f8;

/// View-matrix fields.
const GM_WORLD: u32 = 0x6af0;
const GM_VIEW_PROJ: u32 = 0x6b30;
const GM_CAM_MAT: u32 = 0x5780;
const GM_LOCAL_MAT: u32 = 0x57c0;
const GM_CAM_MAT2: u32 = 0x5800;
const GM_MAT5860: u32 = 0x5860;
const GM_VIEW_MAT: u32 = 0x58a0;
const GM_TEX_READY: u32 = 0x6b90;

/// Vtable slots (`{ i16 delta; i16; u32 fn }`).
const SLOT_50: u32 = 0x190;
const SLOT_52: u32 = 0x1a0;
const SLOT_93: u32 = 0x2e8;

/// `gp`-relative scale constants read by the model-quad extractor.
const GP_POS_SCALE: u32 = 0x2760;
const GP_COL_SCALE: u32 = 0x275c;

/// Line-strip packet header words.
const LINE_TAG_1400: u64 = 0x1400_0000_0000_0001;
const LINE_TAG_4A: u64 = 0x4a;
const LINE_TAG_D000: u64 = 0xd000 << 46;
const LINE_TAG_521: u64 = 0x521;
const LINE_HEADER_TAG: u64 = 0x1000_000f;
const LINE_HEADER_TAG_HI: u64 = 0x6c03_8009_0000_0000;
const LINE_DATA_TAG_HI: u64 = 0x6c0a_800f_0000_0000;
const MODEL_PACKET_TAG_HI: u64 = 0x6c04_8005_0000_0000;
const MODEL_PACKET_FIRST: u128 = 0x1000_0005;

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

/// Run `f` in a scratch frame of `bytes` bytes below `sp`; `sp` is restored on success and left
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

fn v4_from_bits(q: u128) -> V4 {
    [
        VuF32(q as u32),
        VuF32((q >> 32) as u32),
        VuF32((q >> 64) as u32),
        VuF32((q >> 96) as u32),
    ]
}

fn v4_to_u32(v: V4) -> [u32; 4] {
    [v[0].0, v[1].0, v[2].0, v[3].0]
}

fn rd_v4(c: &mut Cpu, a: u32) -> V4 {
    v4_from_bits(c.bus.read128(a))
}

fn wr_v4(c: &mut Cpu, a: u32, v: V4) {
    let q =
        (v[0].0 as u128) | (v[1].0 as u128) << 32 | (v[2].0 as u128) << 64 | (v[3].0 as u128) << 96;
    c.bus.write128(a, q);
}

fn rdq(c: &mut Cpu, a: u32) -> V4 {
    v4_from_bits(c.bus.read128(a))
}

fn wrq(c: &mut Cpu, a: u32, v: V4) {
    wr_v4(c, a, v);
}

fn row_combine(rows: &Mat4, v: V4) -> V4 {
    let acc = mul4(rows[0], vbc(v, 0));
    let acc = madd4(acc, rows[1], vbc(v, 1));
    let acc = madd4(acc, rows[2], vbc(v, 2));
    madd4(acc, rows[3], vbc(v, 3))
}

fn mat_mul(a: &Mat4, b: &Mat4) -> Mat4 {
    std::array::from_fn(|i| row_combine(a, b[i]))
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

/// Copy four 16-byte rows read before any write (the old four `lqc2` then four `sqc2`).
fn copy_rows4(c: &mut Cpu, src: u32, dst: u32) {
    let q = [
        c.bus.read128(src),
        c.bus.read128(src.wrapping_add(0x10)),
        c.bus.read128(src.wrapping_add(0x20)),
        c.bus.read128(src.wrapping_add(0x30)),
    ];
    for (i, x) in q.into_iter().enumerate() {
        c.bus.write128(dst.wrapping_add(0x10 * i as u32), x);
    }
}

fn vbc(v: V4, lane: usize) -> V4 {
    [v[lane]; 4]
}

// --- PS2GraphicsMan_SetBrightnessRGB (0x37c570). ----------------------------------------------

/// `void PS2GraphicsMan_SetBrightnessRGB(PS2GraphicsMan* self, const float rgb[3])` (0x37c570):
/// store `__fixunssfsi(clamp(rgb[c], 0..1) * 128)` at `+0x59ec/+0x59f0/+0x59f4`.
pub fn ps2_graphics_man_set_brightness_rgb(c: &mut Cpu, this: u32, rgb: u32) -> R<()> {
    let zero = FpuF32::ZERO;
    let one = FpuF32::ONE;
    let scale = FpuF32::from_f32(128.0);
    for off in [0u32, 4, 8] {
        let value = FpuF32(c.bus.read32(rgb.wrapping_add(off)));
        let clamped = if zero.le(value) { value.min(one) } else { zero };
        c.f[12] = (clamped * scale).0;
        call_full(c, FIXUNSSFSI, [0; 8])?;
        let dst = match off {
            0 => GM_BRIGHT_R,
            4 => GM_BRIGHT_G,
            _ => GM_BRIGHT_B,
        };
        c.sw(this.wrapping_add(dst), c.g[V0][0]);
    }
    Ok(())
}

// --- PS2GraphicsMan_SetBrightnessAlpha (0x37c720). --------------------------------------------

/// `void PS2GraphicsMan_SetBrightnessAlpha(PS2GraphicsMan* self, float a)` (0x37c720): store
/// `__fixunssfsi((1 - clamp(a, 0..1)) * 128)` at `+0x59f8`.
pub fn ps2_graphics_man_set_brightness_alpha(c: &mut Cpu, this: u32, alpha: FpuF32) -> R<()> {
    let zero = FpuF32::ZERO;
    let one = FpuF32::ONE;
    let scale = FpuF32::from_f32(128.0);
    let clamped = if zero.le(alpha) { alpha.min(one) } else { zero };
    let value = (one - clamped) * scale;
    c.f[12] = value.0;
    call_full(c, FIXUNSSFSI, [0; 8])?;
    c.sw(this.wrapping_add(GM_BRIGHT_A), c.g[V0][0]);
    Ok(())
}

// --- PS2GraphicsMan_ResetTextureSlots (0x37c7c0). ----------------------------------------------

/// `void PS2GraphicsMan_ResetTextureSlots(PS2GraphicsMan* self, int flags)` (0x37c7c0): clear the
/// `0x1f40`-byte used-texture flags at `+0x3838`, then set the texture manager's alloc flags.
pub fn ps2_graphics_man_reset_texture_slots(c: &mut Cpu, this: u32, flags: u64) -> R<()> {
    call_full(
        c,
        EA_MEMSET,
        [
            sx(this.wrapping_add(GM_USED)) as u64,
            0,
            GM_USED_BYTES as u64,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;
    let texman = c.lw(this.wrapping_add(GM_TEXTURES));
    call_full(
        c,
        TEX_MAN_SET_ALLOC_FLAGS,
        [texman, flags, 0, 0, 0, 0, 0, 0],
    )?;
    Ok(())
}

// --- PS2GraphicsMan_FreeAllTextures (0x37c830). ------------------------------------------------

/// `void PS2GraphicsMan_FreeAllTextures(PS2GraphicsMan* self)` (0x37c830): for each of the 2000
/// texture slots at `+0x18f8`, if non-null call vtable slot 50 with the slot index. Leaves 0 in
/// `v0`.
pub fn ps2_graphics_man_free_all_textures(c: &mut Cpu, this: u32) -> R<u32> {
    for i in 0..GM_SLOT_COUNT {
        let slot = c.lw(this.wrapping_add(GM_SLOTS).wrapping_add(i.wrapping_mul(4)));
        if slot != 0 {
            gvcall(c, this, GM_DISPLAY, 50, &[i])?;
        }
    }
    Ok(0)
}

// --- PS2GraphicsMan_SetTexAllocFlags (0x37c8a0). ----------------------------------------------

/// `void PS2GraphicsMan_SetTexAllocFlags(PS2GraphicsMan* self)` (0x37c8a0): forward the texture
/// manager at `+0x18f4` and the incoming flags to `TexMan_SetAllocFlags`.
pub fn ps2_graphics_man_set_tex_alloc_flags(c: &mut Cpu, this: u32, flags: u64) -> R<()> {
    let texman = c.lw(this.wrapping_add(GM_TEXTURES));
    call_full(
        c,
        TEX_MAN_SET_ALLOC_FLAGS,
        [texman, flags, 0, 0, 0, 0, 0, 0],
    )?;
    Ok(())
}

// --- PS2GraphicsMan_LoadTexture (0x37caf8). ----------------------------------------------------

/// `int PS2GraphicsMan_LoadTexture(self, pixels, name, w, h, mips, fmt, clutFmt, clut, vramMode,
/// owned, id)` (0x37caf8): copy the four caller stack arguments into the old `0x40`-byte scratch
/// frame, call `TexMan_LoadTexture(texMan, a1..a3, t0..t3)`, mark the returned slot's used flag at
/// `self + 0x3838 + 4*id`, and return the callee's whole `v0`.
pub fn ps2_graphics_man_load_texture(
    c: &mut Cpu,
    this: u32,
    a1: u64,
    a2: u64,
    a3: u64,
    t0: u64,
    t1: u64,
    t2: u64,
    t3: u64,
) -> R<u64> {
    with_frame(c, 0x40, |c, frame| -> R<u64> {
        let arg_hi = c.lw(frame.wrapping_add(0x48));
        let arg_lo = c.lw(frame.wrapping_add(0x40));
        let arg_t4 = c.lw(frame.wrapping_add(0x50));
        let arg_t5 = c.lw(frame.wrapping_add(0x58));
        let texman = c.lw(this.wrapping_add(GM_TEXTURES));
        c.sw(frame.wrapping_add(0x8), arg_hi);
        c.sw(frame, arg_lo);
        c.sw(frame.wrapping_add(0x10), arg_t4);
        c.sw(frame.wrapping_add(0x18), arg_t5);
        let ret = call_full(
            c,
            TEX_MAN_LOAD_TEXTURE,
            [texman, a1, a2, a3, t0, t1, t2, t3],
        )?;
        let idx = ret as u32;
        let slot = this.wrapping_add(idx.wrapping_shl(2));
        c.sw(slot.wrapping_add(GM_USED), 1);
        Ok(ret)
    })
}

// --- PS2GraphicsMan_FreeTexture (0x37cb50). ---------------------------------------------------

/// `void PS2GraphicsMan_FreeTexture(PS2GraphicsMan* self, int idx)` (0x37cb50): free slot `idx`
/// through `TexMan_FreeTexture(texMan, idx)` and clear its table entry at `+0x18f8`.
pub fn ps2_graphics_man_free_texture(c: &mut Cpu, this: u32, idx: u64) -> R<()> {
    let texman = c.lw(this.wrapping_add(GM_TEXTURES));
    call_full(c, TEX_MAN_FREE_TEXTURE, [texman, idx, 0, 0, 0, 0, 0, 0])?;
    let slot = this.wrapping_add((idx as u32).wrapping_shl(2));
    c.sw(slot.wrapping_add(GM_SLOTS), 0);
    Ok(())
}

// --- PS2GraphicsMan_IsTextureValid (0x37cb90). ------------------------------------------------

/// `int PS2GraphicsMan_IsTextureValid(PS2GraphicsMan* self, long idx)` (0x37cbc8/0x37cb90):
/// negative indices are valid (1), indices `>= 2000` invalid (0), otherwise whether the table
/// entry at `texMan + 8 + 4*idx` is non-null. The whole 64-bit index is tested.
pub fn ps2_graphics_man_is_texture_valid(c: &mut Cpu, gm: u32, idx: u64) -> u32 {
    let table = c.lw(gm.wrapping_add(GM_TEXTURES));
    if (idx as i64) < 0 {
        return 1;
    }
    if !((idx as i64) < GM_SLOT_COUNT as i64) {
        return 0;
    }
    let at = (table as u32)
        .wrapping_add((idx as u32).wrapping_shl(2))
        .wrapping_add(8);
    let entry = c.lw(at);
    (entry != 0) as u32
}

// --- PS2GraphicsMan_v59 (0x37cbe8). -----------------------------------------------------------

/// `void PS2GraphicsMan_v59(self, out, a2, a3)` (0x37cbe8): call vtable slot 52 of the display
/// object with `(this+delta, a2, a3, 0)` and store the low word of its `v0` at `out+4`; returns the
/// callee's whole `v0`.
pub fn ps2_graphics_man_v59(c: &mut Cpu, this: u32, out: u32, a2: u64, a3: u64) -> R<()> {
    let vt = c.lw(this.wrapping_add(GM_DISPLAY)) as u32;
    let delta = c.lh(vt.wrapping_add(SLOT_52)) as u32;
    let func = c.lw(vt.wrapping_add(SLOT_52).wrapping_add(4)) as u32;
    let adjusted = sx(this.wrapping_add(delta)) as u64;
    let ret = call_full(c, func, [adjusted, a2, a3, 0, 0, 0, 0, 0])?;
    c.sw(out.wrapping_add(4), ret);
    Ok(())
}

// --- PS2GraphicsMan_v60 (0x37cc30). -----------------------------------------------------------

/// `void PS2GraphicsMan_v60(self, item)` (0x37cc30): when `item->+4` is not -1, unlock the VRAM
/// block through `TexMan_UnlockVram(texMan, id)`, call vtable slot 50 with `(this+delta, id)`,
/// and set `item->+4 = -1`.
pub fn ps2_graphics_man_v60(c: &mut Cpu, this: u32, item: u32) -> R<()> {
    let id = c.lw(item.wrapping_add(4));
    if id == u64::MAX {
        return Ok(());
    }
    let texman = c.lw(this.wrapping_add(GM_TEXTURES));
    call_full(c, TEX_MAN_UNLOCK_VRAM, [texman, id, 0, 0, 0, 0, 0, 0])?;
    let vt = c.lw(this.wrapping_add(GM_DISPLAY)) as u32;
    let id2 = c.lw(item.wrapping_add(4));
    let delta = c.lh(vt.wrapping_add(SLOT_50)) as u32;
    let func = c.lw(vt.wrapping_add(SLOT_50).wrapping_add(4)) as u32;
    let adjusted = sx(this.wrapping_add(delta)) as u64;
    call_full(c, func, [adjusted, id2, 0, 0, 0, 0, 0, 0])?;
    c.sw(item.wrapping_add(4), u64::MAX);
    Ok(())
}

// --- PS2GraphicsMan_AddLight (0x37d758). -------------------------------------------------------

/// `void PS2GraphicsMan_AddLight(self, quad, m0, m1, float f, int i)` (0x37d758): append the
/// quad, two 4x4 matrices, float and int at `self + count*0xa0` offsets `+0x13f0`..`+0x1484`,
/// re-reading the count before each piece, and increment the count. Returns the new count.
pub fn ps2_graphics_man_add_light(
    c: &mut Cpu,
    gm: u32,
    quad: u32,
    m0: u32,
    m1: u32,
    f: FpuF32,
    i: u32,
) -> u32 {
    let count = c.lw(gm.wrapping_add(GM_LIGHTS));
    let q = c.bus.read128(quad);
    let entry = gm.wrapping_add((count as u32).wrapping_mul(GM_LIGHT_STRIDE));
    c.bus.write128(entry.wrapping_add(GM_PHASE2_Q), q);

    let count = c.lw(gm.wrapping_add(GM_LIGHTS));
    let entry = gm.wrapping_add((count as u32).wrapping_mul(GM_LIGHT_STRIDE));
    copy_rows4(c, m0, entry.wrapping_add(GM_PHASE2_VTX));

    let count = c.lw(gm.wrapping_add(GM_LIGHTS));
    let entry = gm.wrapping_add((count as u32).wrapping_mul(GM_LIGHT_STRIDE));
    copy_rows4(c, m1, entry.wrapping_add(GM_PHASE2_TEX));

    let count = c.lw(gm.wrapping_add(GM_LIGHTS));
    let entry = gm.wrapping_add((count as u32).wrapping_mul(GM_LIGHT_STRIDE));
    c.bus.write32(entry.wrapping_add(GM_PHASE2_F), f.0);

    let count = c.lw(gm.wrapping_add(GM_LIGHTS));
    let entry = gm.wrapping_add((count as u32).wrapping_mul(GM_LIGHT_STRIDE));
    c.sw(entry.wrapping_add(GM_PHASE2_I), i as u64);

    let count = c.lw(gm.wrapping_add(GM_LIGHTS));
    let next = sx((count as u32).wrapping_add(1));
    c.sw(gm.wrapping_add(GM_LIGHTS), next);
    next as u32
}

// --- PS2GraphicsMan_GetTextureWidth / Height (0x37d908 / 0x37d938). ---------------------------

fn texture_size(c: &mut Cpu, gm: u32, idx: u32, shift: u32) -> u32 {
    let table = c.lw(gm.wrapping_add(GM_TEXTURES));
    let at = (table as u32)
        .wrapping_add(idx.wrapping_shl(2))
        .wrapping_add(8);
    let entry = c.lw(at);
    let tex0 = c.ld((entry as u32).wrapping_add(0x38));
    let field = ((tex0 >> shift) & 0xf) as u32;
    1u32.wrapping_shl(field & 31)
}

/// `int PS2GraphicsMan_GetTextureWidth(self, idx)` (0x37d908): `1 << tex0.TW`.
pub fn ps2_graphics_man_get_texture_width(c: &mut Cpu, gm: u32, idx: u32) -> u32 {
    texture_size(c, gm, idx, 26)
}

/// `int PS2GraphicsMan_GetTextureHeight(self, idx)` (0x37d938): `1 << tex0.TH`.
pub fn ps2_graphics_man_get_texture_height(c: &mut Cpu, gm: u32, idx: u32) -> u32 {
    texture_size(c, gm, idx, 30)
}

// --- PS2GraphicsMan_UpdateViewMatrices (0x37d968). --------------------------------------------

/// `void PS2GraphicsMan_UpdateViewMatrices(PS2GraphicsMan* self)` (0x37d968): mark the matrices
/// current, rebuild view-projection (`world * camera`), copy camera to `+0x5780`, and rebuild the
/// two products with the local and `+0x5860` matrices, then intern `self+0x5780` with the defer
/// manager.
pub fn ps2_graphics_man_update_view_matrices(c: &mut Cpu, gfx: u32) -> R<()> {
    c.sw(gfx.wrapping_add(GM_TEX_READY), 1);
    let world = read_mat(c, gfx.wrapping_add(GM_WORLD));
    let cam_ptr = c.lw(gfx.wrapping_add(GM_CAMERA)) as u32;
    let cam = read_mat(c, cam_ptr);
    let view_proj = mat_mul(&world, &cam);
    write_mat(c, gfx.wrapping_add(GM_VIEW_PROJ), view_proj);
    let cam_ptr = c.lw(gfx.wrapping_add(GM_CAMERA)) as u32;
    let cam = read_mat(c, cam_ptr);
    write_mat(c, gfx.wrapping_add(GM_CAM_MAT), cam);
    let local = read_mat(c, gfx.wrapping_add(GM_LOCAL_MAT));
    let cam_mat = read_mat(c, gfx.wrapping_add(GM_CAM_MAT));
    let prod = mat_mul(&local, &cam_mat);
    write_mat(c, gfx.wrapping_add(GM_CAM_MAT2), prod);
    let m5860 = read_mat(c, gfx.wrapping_add(GM_MAT5860));
    let cam_mat = read_mat(c, gfx.wrapping_add(GM_CAM_MAT));
    let prod = mat_mul(&m5860, &cam_mat);
    write_mat(c, gfx.wrapping_add(GM_VIEW_MAT), prod);
    let defer = c.lw(gfx.wrapping_add(GM_DEFER));
    let rec = sx(gfx.wrapping_add(GM_CAM_MAT)) as u64;
    call_full(
        c,
        DEFER_MAN_INTERN_MATRIX_RECORD,
        [defer, rec, 0, 0, 0, 0, 0, 0],
    )?;
    Ok(())
}

// --- PS2GraphicsMan_ClipTestBox (0x37de88). ---------------------------------------------------

/// `int PS2GraphicsMan_ClipTestBox(void*, const float* lo, const float* hi, const Mat4* m)`
/// (0x37de88): 1 when all corners of the box are outside one side of the clip volume of `m`, 2 for
/// a straddling box, else 0. The corners are read where the pointers lead ([`box_corner`]: a
/// typed `tBoundBox` or the guest bytes); [`clip_test_box`] does the test.
pub fn ps2_graphics_man_clip_test_box(c: &mut Cpu, lo_at: u32, hi_at: u32, m_at: u32) -> u32 {
    let lo = box_corner(c, lo_at);
    let hi = box_corner(c, hi_at);
    clip_test_box(c, lo, hi, m_at)
}

/// The quad the old `lqc2` at `at` loaded (the address aligned down to 16 bytes): the `min` or
/// `max` corner of the typed box ([`BoundBox`], keyed at its own address) when `at` is one of
/// them, else the guest bytes (stack boxes, instance records, a rider's bounds, emitter boxes).
fn box_corner(c: &mut Cpu, at: u32) -> [f32; 4] {
    let at = at & !0xf;
    if c.live_object::<BoundBox>(at).is_some() {
        return read_box(c, at, |b| b.min);
    }
    let base = at.wrapping_sub(0x10);
    if c.live_object::<BoundBox>(base).is_some() {
        return read_box(c, base, |b| b.max);
    }
    v4_to_u32(rd_v4(c, at)).map(f32::from_bits)
}

/// The box clip of `PS2GraphicsMan_ClipTestBox` on corner values: the box `lo`..`hi` (the bits
/// the VU loads) against the clip volume of the matrix at `m_at` (guest RAM). 1 when every
/// corner is outside one side, 2 when the box straddles a side, else 0.
pub fn clip_test_box(c: &mut Cpu, lo: [f32; 4], hi: [f32; 4], m_at: u32) -> u32 {
    let lo = lo.map(f32::to_bits);
    let hi = hi.map(f32::to_bits);
    let outside = box_outside(&read_mat(c, m_at).map(v4_to_u32), lo, hi);
    if outside.all != 0 {
        1
    } else if outside.any != 0 {
        2
    } else {
        0
    }
}

// --- PS2GraphicsMan_CullAgainstLights (0x37df88). ---------------------------------------------

/// `unsigned int PS2GraphicsMan_CullAgainstLights(self, const Vec4* a, const Vec4* b)`
/// (0x37df88): call vtable slot 93 (the box clip) for each of `count` `0xa0`-byte items at
/// `+0x1400` with `(this+delta, a, b, item)` and return a bitmask of the items whose answer was
/// not 1 (re-reading the count each round).
pub fn ps2graphics_man_cull_against_lights(c: &mut Cpu, this: u32, a1: u64, a2: u64) -> R<u32> {
    let count = c.lw(this.wrapping_add(GM_LIGHTS));
    let mut mask = 0u32;
    if count != 0 {
        let mut i: u32 = 0;
        loop {
            let vt = c.lw(this.wrapping_add(GM_DISPLAY)) as u32;
            let delta = c.lh(vt.wrapping_add(SLOT_93)) as u32;
            let func = c.lw(vt.wrapping_add(SLOT_93).wrapping_add(4)) as u32;
            let adjusted = sx(this.wrapping_add(delta)) as u64;
            let item = this
                .wrapping_add(GM_PHASE2_VTX)
                .wrapping_add(i.wrapping_mul(GM_LIGHT_STRIDE));
            let item_arg = sx(item) as u64;
            let v = call_full(c, func, [adjusted, a1, a2, item_arg, 0, 0, 0, 0])?;
            if v != 1 {
                mask |= 1u32.wrapping_shl(i & 31);
            }
            let next = i.wrapping_add(1);
            let count_now = c.lw(this.wrapping_add(GM_LIGHTS));
            let more = (sx(next) as u64) < count_now;
            if !more {
                break;
            }
            i = next;
        }
    }
    Ok(mask)
}

// --- PS2GraphicsMan_EmitModelMatrix2 (0x37e040). ----------------------------------------------

/// `void PS2GraphicsMan_EmitModelMatrix2(const Mat4* m, char** pp)` (0x37e040): append the
/// `0x60`-byte matrix-upload packet at `*pp` (header word, zero/tag qwords, four matrix rows) and
/// advance `*pp` by `0x60`. Returns the new cursor.
pub fn ps2_graphics_man_emit_model_matrix2(c: &mut Cpu, mat: u32, pp: u32) -> u32 {
    let packet = c.lw(pp) as u32;
    let new_cursor = ps2_graphics_man_emit_model_matrix2_value(c, mat, packet);
    c.sw(pp, sx(new_cursor));
    new_cursor
}

/// [`ps2_graphics_man_emit_model_matrix2`] on a cursor value: the packet goes at `packet` and
/// the cursor past it is returned.
pub fn ps2_graphics_man_emit_model_matrix2_value(c: &mut Cpu, mat: u32, packet: u32) -> u32 {
    c.bus.write128(packet, MODEL_PACKET_FIRST);
    let dst = packet.wrapping_add(0x20);
    c.sd(packet.wrapping_add(0x18), MODEL_PACKET_TAG_HI);
    c.sd(packet.wrapping_add(0x10), 0);
    let rows = [
        c.bus.read128(mat),
        c.bus.read128(mat.wrapping_add(0x10)),
        c.bus.read128(mat.wrapping_add(0x20)),
        c.bus.read128(mat.wrapping_add(0x30)),
    ];
    for (i, q) in rows.into_iter().enumerate() {
        c.bus.write128(dst.wrapping_add(0x10 * i as u32), q);
    }
    packet.wrapping_add(0x60)
}

// --- PS2GraphicsMan_EmitModelLighting (0x37e098). ---------------------------------------------

/// `void PS2GraphicsMan_EmitModelLighting(const void* src, const Mat4* model, char** pp)`
/// (0x37e098): append the `0x60`-byte model-lighting header (three model rows in VF-style
/// qwords) and ten `src` quads at `*pp`, then advance `*pp` by `0x100`. Returns the old live `v0`
/// (the low 64 bits of the last `src` quad the old `lq 2` left in V0).
pub fn ps2_graphics_man_emit_model_lighting(c: &mut Cpu, src: u32, model: u32, pp: u32) -> u64 {
    let packet = c.lw(pp) as u32;
    let (new_cursor, last_low) = ps2_graphics_man_emit_model_lighting_value(c, src, model, packet);
    c.sw(pp, sx(new_cursor));
    last_low
}

/// [`ps2_graphics_man_emit_model_lighting`] on a cursor value: the header and the ten `src` quads
/// go at `packet`; returns the cursor past them and the old live `v0`.
pub fn ps2_graphics_man_emit_model_lighting_value(
    c: &mut Cpu,
    src: u32,
    model: u32,
    packet: u32,
) -> (u32, u64) {
    c.sd(packet, LINE_HEADER_TAG);
    c.sd(packet.wrapping_add(0x18), LINE_HEADER_TAG_HI);
    c.sd(packet.wrapping_add(0x8), 0);
    c.sd(packet.wrapping_add(0x10), 0);
    let q0 = c.bus.read128(model);
    c.bus.write128(packet.wrapping_add(0x20), q0);
    let q1 = c.bus.read128(model.wrapping_add(0x10));
    c.bus.write128(packet.wrapping_add(0x30), q1);
    let q2 = c.bus.read128(model.wrapping_add(0x20));
    c.sd(packet.wrapping_add(0x58), LINE_DATA_TAG_HI);
    c.bus.write128(packet.wrapping_add(0x40), q2);
    c.sd(packet.wrapping_add(0x50), 0);
    // The set is read once, as a value, after the header is written. It is an irradiance set (the
    // manager's real-time set or a view), never part of the packet, so the quads it holds are the
    // ones written.
    let set = read_irradiance(c, src, |i| i.qwords());
    for (k, q) in set.into_iter().enumerate() {
        c.bus
            .write128(packet.wrapping_add(0x60).wrapping_add(0x10 * k as u32), q);
    }
    (packet.wrapping_add(0x100), set[9] as u64)
}

// --- PS2GraphicsMan_v97 (0x380380). -----------------------------------------------------------

/// `void PS2GraphicsMan_v97(PS2GraphicsMan* self, const void* obj, int idx, float* pos,
/// float* uv, float* col)` (0x380380): extract the four vertices of quad `idx` from the model
/// chain under `obj`, writing positions, UVs and packed colours; returns the last colour's alpha
/// bit (the old live `v0`).
pub fn ps2_graphics_man_v97(c: &mut Cpu, obj: u32, idx: u32, pos: u32, uv: u32, col: u32) -> u32 {
    let model = c.lw(obj.wrapping_add(0x80)) as u32;
    let idx_off = idx.wrapping_shl(4);
    let table = c.lw(model.wrapping_add(0x8)) as u32;
    let extra = c.lw(obj.wrapping_add(0x98)) as u32;
    let entry = idx_off.wrapping_add(table);
    let vertex_off = c.lw(model.wrapping_add(0x24)) as u32;
    let sub = c.lw(entry.wrapping_add(4)) as u32;
    let gp = c.g[GP][0] as u32;
    let pos_scale = FpuF32(c.bus.read32(gp.wrapping_sub(GP_POS_SCALE)));
    let a0 = c.lw(sub.wrapping_add(0x20)) as u32;
    let uv_scale = FpuF32(0x3980_0000);
    let v1 = c.lw(a0) as u32;
    let col_scale = FpuF32(c.bus.read32(gp.wrapping_sub(GP_COL_SCALE)));
    let base = c.lw(v1.wrapping_add(4)) as u32;
    let data_ptr = base.wrapping_add(extra);
    let vertex_base = base.wrapping_add(vertex_off);
    let colour_at = c.lw(data_ptr.wrapping_add(0x14)) as u32;
    let vertex_data = c.lw(vertex_base.wrapping_add(4)) as u32;
    let scale_q = Addr(model.wrapping_add(0x18)).read_u64_unaligned(c);
    let scale_x = FpuF32(scale_q as u32);
    let scale_y = FpuF32((scale_q >> 32) as u32);
    let scale_z = FpuF32(c.bus.read32(model.wrapping_add(0x20)));
    let kx = scale_x * pos_scale;
    let ky = scale_y * pos_scale;
    let kz = scale_z * pos_scale;
    let mut colour_ptr = colour_at.wrapping_add(0x10);
    let mut p_src = vertex_data.wrapping_add(0xa0);
    let mut t_src = vertex_data.wrapping_add(0x80);
    let mut pos_out = pos;
    let mut uv_out = uv;
    let mut col_out = col;
    let mut last_alpha = 0u32;
    for _ in 0..4 {
        let x = c.lh(p_src) as i32;
        let fx = FpuF32::from_i32(x) * kx;
        c.bus.write32(pos_out, fx.0);
        let y = c.lh(p_src.wrapping_add(2)) as i32;
        let fy = FpuF32::from_i32(y) * ky;
        c.bus.write32(pos_out.wrapping_add(4), fy.0);
        let z = c.lh(p_src.wrapping_add(4)) as i32;
        p_src = p_src.wrapping_add(6);
        let fz = FpuF32::from_i32(z) * kz;
        c.bus.write32(pos_out.wrapping_add(8), fz.0);
        pos_out = pos_out.wrapping_add(0xc);

        let u = c.lh(t_src) as i32;
        let fu = FpuF32::from_i32(u) * uv_scale;
        c.bus.write32(uv_out, fu.0);
        let v = c.lh(t_src.wrapping_add(2)) as i32;
        t_src = t_src.wrapping_add(4);
        let fv = FpuF32::from_i32(v) * uv_scale;
        c.bus.write32(uv_out.wrapping_add(4), fv.0);
        uv_out = uv_out.wrapping_add(8);

        let packed = c.lhu(colour_ptr) as u32;
        let red = FpuF32::from_i32((packed & 0x1f) as i32) * col_scale;
        c.bus.write32(col_out.wrapping_add(4), red.0);
        let packed = c.lhu(colour_ptr) as u32;
        let green = FpuF32::from_i32(((packed >> 5) & 0x1f) as i32) * col_scale;
        c.bus.write32(col_out.wrapping_add(8), green.0);
        let packed = c.lhu(colour_ptr) as u32;
        let blue = FpuF32::from_i32(((packed >> 10) & 0x1f) as i32) * col_scale;
        c.bus.write32(col_out.wrapping_add(0xc), blue.0);
        let packed = c.lhu(colour_ptr) as u32;
        colour_ptr = colour_ptr.wrapping_add(2);
        last_alpha = packed >> 15;
        let alpha = FpuF32::from_i32(last_alpha as i32);
        c.bus.write32(col_out, alpha.0);
        col_out = col_out.wrapping_add(0x10);
    }
    last_alpha
}

// --- Renderer_Vif1DmacHandler (0x382650). -----------------------------------------------------

/// `int Renderer_Vif1DmacHandler(int cause, PS2GraphicsMan* man)` (0x382650): when the whole
/// 64-bit cause is 1, call `PS2GraphicsMan_OnVif1DmaEnd(man)`, restore interrupt enable, and
/// return 1; any other cause is a fatal trap.
pub fn renderer_vif1_dmac_handler(c: &mut Cpu, cause: u64, man: u64) -> R<u32> {
    if cause != 1 {
        (c.hooks.fatal)(
            c,
            0x0038_2660,
            "Renderer_Vif1DmacHandler: cause is not VIF1",
        );
        return Err(Unwound);
    }
    call_full(c, GRAPHICS_ON_VIF1_DMA_END, [man, 0, 0, 0, 0, 0, 0, 0])?;
    c.ei();
    Ok(1)
}

// --- LineStrip_Init / LineStrip_Close (0x384d98 / 0x384dc0). ----------------------------------

/// `void* LineStrip_Init(LineStrip* s, unsigned* buffer)` (0x384d98): store the buffer pointer,
/// `*buffer | 0x30000000` at `+4`, clear the two counts, and return `s` (whole incoming `a0`).
pub fn line_strip_init(c: &mut Cpu, this_full: u64, buffer: u32) -> u64 {
    let this = this_full as u32;
    c.sw(this, buffer as u64);
    let first = c.lw(buffer);
    c.sw(this.wrapping_add(8), 0);
    let tagged = (first as u32) | 0x3000_0000;
    c.sw(this.wrapping_add(0xc), 0);
    c.sw(this.wrapping_add(4), tagged as u64);
    this_full
}

/// `void LineStrip_Close(LineStrip* s)` (0x384dc0): optionally append a zero closing vertex
/// (when flags bit 0 is set), then write the `0x30`-byte primitive header at the header cursor
/// and advance it. Returns the new cursor.
pub fn line_strip_close(c: &mut Cpu, this: u32) -> u32 {
    let cursor = if (c.lw(this.wrapping_add(0x10)) & 1) == 0 {
        c.lw(this.wrapping_add(0xc)) as u32
    } else {
        let buf = c.lw(this.wrapping_add(4)) as u32;
        c.sd(buf, 0);
        let next_buf = sx(buf.wrapping_add(8));
        c.sw(this.wrapping_add(4), next_buf);
        c.lw(this.wrapping_add(0xc)) as u32
    };
    c.sd(cursor, LINE_TAG_1400);
    let cur = c.lw(this.wrapping_add(0xc)) as u32;
    c.sd(cur.wrapping_add(8), 0);
    let cur = c.lw(this.wrapping_add(0xc)) as u32;
    c.sd(cur.wrapping_add(0x10), LINE_TAG_4A);
    let cur = c.lw(this.wrapping_add(0xc)) as u32;
    c.sd(cur.wrapping_add(0x18), 0);
    let flags = c.lw(this.wrapping_add(0x10));
    let cur = c.lw(this.wrapping_add(0xc)) as u32;
    let word = (flags | 0x8000) | LINE_TAG_D000;
    c.sd(cur.wrapping_add(0x20), word);
    let cur = c.lw(this.wrapping_add(0xc)) as u32;
    c.sd(cur.wrapping_add(0x28), LINE_TAG_521);
    let cur = c.lw(this.wrapping_add(0xc)) as u32;
    let new_cursor = sx(cur.wrapping_add(0x30));
    c.sw(this.wrapping_add(0xc), new_cursor);
    new_cursor as u32
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u32(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        c.g[V0][0] = sx(v);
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

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_ps2_graphics_man_set_brightness_rgb(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let a0 = arg(c, 0);
    let a1 = arg(c, 1);
    let r = ps2_graphics_man_set_brightness_rgb(c, a0, a1);
    done_void(c, ra, r);
}

fn a_ps2_graphics_man_set_brightness_alpha(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let a0 = arg(c, 0);
    let a1 = farg(c, 0);
    let r = ps2_graphics_man_set_brightness_alpha(c, a0, a1);
    done_void(c, ra, r);
}

fn a_ps2_graphics_man_reset_texture_slots(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let a0 = arg(c, 0);
    let a1 = arg64(c, 1);
    let r = ps2_graphics_man_reset_texture_slots(c, a0, a1);
    done_void(c, ra, r);
}

fn a_ps2_graphics_man_free_all_textures(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let a0 = arg(c, 0);
    let r = ps2_graphics_man_free_all_textures(c, a0);
    done_u32(c, ra, r);
}

fn a_ps2_graphics_man_set_tex_alloc_flags(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let a0 = arg(c, 0);
    let a1 = arg64(c, 1);
    let r = ps2_graphics_man_set_tex_alloc_flags(c, a0, a1);
    done_void(c, ra, r);
}

fn a_ps2_graphics_man_load_texture(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let a0 = arg(c, 0);
    let a1 = arg64(c, 1);
    let a2 = arg64(c, 2);
    let a3 = arg64(c, 3);
    let t0 = arg64(c, 4);
    let t1 = arg64(c, 5);
    let t2 = arg64(c, 6);
    let t3 = arg64(c, 7);
    let r = ps2_graphics_man_load_texture(c, a0, a1, a2, a3, t0, t1, t2, t3);
    done_u64(c, ra, r);
}

fn a_ps2_graphics_man_free_texture(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let a0 = arg(c, 0);
    let a1 = arg64(c, 1);
    let r = ps2_graphics_man_free_texture(c, a0, a1);
    done_void(c, ra, r);
}

fn a_ps2_graphics_man_is_texture_valid(c: &mut Cpu) {
    let v = ps2_graphics_man_is_texture_valid(c, arg(c, 0), arg64(c, 1));
    set_ret(c, v);
    c.pc = c.g[RA][0] as u32;
}

fn a_ps2_graphics_man_v59(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let a0 = arg(c, 0);
    let a1 = arg(c, 1);
    let a2 = arg64(c, 2);
    let a3 = arg64(c, 3);
    let r = ps2_graphics_man_v59(c, a0, a1, a2, a3);
    done_void(c, ra, r);
}

fn a_ps2_graphics_man_v60(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let a0 = arg(c, 0);
    let a1 = arg(c, 1);
    let r = ps2_graphics_man_v60(c, a0, a1);
    done_void(c, ra, r);
}

fn a_ps2_graphics_man_add_light(c: &mut Cpu) {
    let v = ps2_graphics_man_add_light(
        c,
        arg(c, 0),
        arg(c, 1),
        arg(c, 2),
        arg(c, 3),
        farg(c, 0),
        arg(c, 4),
    );
    set_ret(c, v);
    c.pc = c.g[RA][0] as u32;
}

fn a_ps2_graphics_man_get_texture_width(c: &mut Cpu) {
    let v = ps2_graphics_man_get_texture_width(c, arg(c, 0), arg(c, 1));
    set_ret(c, v);
    c.pc = c.g[RA][0] as u32;
}

fn a_ps2_graphics_man_get_texture_height(c: &mut Cpu) {
    let v = ps2_graphics_man_get_texture_height(c, arg(c, 0), arg(c, 1));
    set_ret(c, v);
    c.pc = c.g[RA][0] as u32;
}

fn a_ps2_graphics_man_update_view_matrices(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let a0 = arg(c, 0);
    let r = ps2_graphics_man_update_view_matrices(c, a0);
    done_void(c, ra, r);
}

fn a_ps2_graphics_man_clip_test_box(c: &mut Cpu) {
    let v = ps2_graphics_man_clip_test_box(c, arg(c, 1), arg(c, 2), arg(c, 3));
    set_ret(c, v);
    c.pc = c.g[RA][0] as u32;
}

fn a_ps2graphics_man_cull_against_lights(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let a0 = arg(c, 0);
    let a1 = arg64(c, 1);
    let a2 = arg64(c, 2);
    let r = ps2graphics_man_cull_against_lights(c, a0, a1, a2);
    done_u32(c, ra, r);
}

fn a_ps2_graphics_man_emit_model_matrix2(c: &mut Cpu) {
    let v = ps2_graphics_man_emit_model_matrix2(c, arg(c, 0), arg(c, 1));
    set_ret(c, v);
    c.pc = c.g[RA][0] as u32;
}

fn a_ps2_graphics_man_emit_model_lighting(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = ps2_graphics_man_emit_model_lighting(c, arg(c, 0), arg(c, 2), arg(c, 3));
    c.g[V0][0] = v;
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

fn a_ps2_graphics_man_v97(c: &mut Cpu) {
    let v = ps2_graphics_man_v97(c, arg(c, 1), arg(c, 2), arg(c, 3), arg(c, 4), arg(c, 5));
    set_ret(c, v);
    c.pc = c.g[RA][0] as u32;
}

fn a_renderer_vif1_dmac_handler(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let a0 = arg64(c, 0);
    let a1 = arg64(c, 1);
    let r = renderer_vif1_dmac_handler(c, a0, a1);
    done_u32(c, ra, r);
}

fn a_line_strip_init(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = line_strip_init(c, arg64(c, 0), arg(c, 1));
    c.g[V0][0] = v;
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

fn a_line_strip_close(c: &mut Cpu) {
    let v = line_strip_close(c, arg(c, 0));
    set_ret(c, v);
    c.pc = c.g[RA][0] as u32;
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0037_c570,
        a_ps2_graphics_man_set_brightness_rgb,
        "PS2GraphicsMan_SetBrightnessRGB",
    ),
    (
        0x0037_c720,
        a_ps2_graphics_man_set_brightness_alpha,
        "PS2GraphicsMan_SetBrightnessAlpha",
    ),
    (
        0x0037_c7c0,
        a_ps2_graphics_man_reset_texture_slots,
        "PS2GraphicsMan_ResetTextureSlots",
    ),
    (
        0x0037_c830,
        a_ps2_graphics_man_free_all_textures,
        "PS2GraphicsMan_FreeAllTextures",
    ),
    (
        0x0037_c8a0,
        a_ps2_graphics_man_set_tex_alloc_flags,
        "PS2GraphicsMan_SetTexAllocFlags",
    ),
    (
        0x0037_caf8,
        a_ps2_graphics_man_load_texture,
        "PS2GraphicsMan_LoadTexture",
    ),
    (
        0x0037_cb50,
        a_ps2_graphics_man_free_texture,
        "PS2GraphicsMan_FreeTexture",
    ),
    (
        0x0037_cb90,
        a_ps2_graphics_man_is_texture_valid,
        "PS2GraphicsMan_IsTextureValid",
    ),
    (0x0037_cbe8, a_ps2_graphics_man_v59, "PS2GraphicsMan_v59"),
    (0x0037_cc30, a_ps2_graphics_man_v60, "PS2GraphicsMan_v60"),
    (
        0x0037_d758,
        a_ps2_graphics_man_add_light,
        "PS2GraphicsMan_AddLight",
    ),
    (
        0x0037_d908,
        a_ps2_graphics_man_get_texture_width,
        "PS2GraphicsMan_GetTextureWidth",
    ),
    (
        0x0037_d938,
        a_ps2_graphics_man_get_texture_height,
        "PS2GraphicsMan_GetTextureHeight",
    ),
    (
        0x0037_d968,
        a_ps2_graphics_man_update_view_matrices,
        "PS2GraphicsMan_UpdateViewMatrices",
    ),
    (
        0x0037_de88,
        a_ps2_graphics_man_clip_test_box,
        "PS2GraphicsMan_ClipTestBox",
    ),
    (
        0x0037_df88,
        a_ps2graphics_man_cull_against_lights,
        "PS2GraphicsMan_CullAgainstLights",
    ),
    (
        0x0037_e040,
        a_ps2_graphics_man_emit_model_matrix2,
        "PS2GraphicsMan_EmitModelMatrix2",
    ),
    (
        0x0037_e098,
        a_ps2_graphics_man_emit_model_lighting,
        "PS2GraphicsMan_EmitModelLighting",
    ),
    (0x0038_0380, a_ps2_graphics_man_v97, "PS2GraphicsMan_v97"),
    (
        0x0038_2650,
        a_renderer_vif1_dmac_handler,
        "Renderer_Vif1DmacHandler",
    ),
    (0x0038_4d98, a_line_strip_init, "LineStrip_Init"),
    (0x0038_4dc0, a_line_strip_close, "LineStrip_Close"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, fill};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::sx;
    use std::ptr::addr_of_mut;

    /// This module's gate word and magic (`target/gate/native/n25/gates.tsv` row `particle_4`).
    const GATE: u32 = DATA + 0x38d0;
    const MAGIC: u32 = 0x5e25_001e;
    /// This module's private fixture block: `DATA+0xe4_0000..DATA+0xe8_0000`.
    const FIX: u32 = DATA + 0xe4_0000;
    const RESULT: u32 = FIX;
    const JOURNAL: u32 = FIX + 0x40;
    const CFG: u32 = FIX + 0x100;
    const CFG_RET: u32 = CFG;
    const CFG_UNWIND: u32 = CFG + 8;
    const CFG_WRITE_ADDR: u32 = CFG + 0x10;
    const CFG_WRITE_VAL: u32 = CFG + 0x14;

    /// The real function used as a controllable virtual/fixture target (`OnVif1DmaEnd`).
    const FIXTURE_TARGET: u32 = GRAPHICS_ON_VIF1_DMA_END;

    fn w16(c: &mut Cpu, a: u32, v: u16) {
        c.bus.write16(a, v);
    }

    fn w32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn w64(c: &mut Cpu, a: u32, v: u64) {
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

    fn set_cfg(c: &mut Cpu, ret: u64, unwind: bool) {
        w64(c, CFG_RET, ret);
        w32(c, CFG_UNWIND, unwind as u32);
        w32(c, CFG_WRITE_ADDR, 0);
        w32(c, CFG_WRITE_VAL, 0);
    }

    fn set_slot(c: &mut Cpu, vt: u32, off: u32, delta: i16, target: u32) {
        w16(c, vt + off, delta as u16);
        w32(c, vt + off + 4, target);
    }

    fn fake_ret(c: &mut Cpu) {
        let wa = c.bus.read32(CFG_WRITE_ADDR);
        if wa != 0 {
            let v = c.bus.read32(CFG_WRITE_VAL);
            c.bus.write32(wa, v);
        }
        c.g[V0][0] = c.bus.read64(CFG_RET);
        c.pc = if c.bus.read32(CFG_UNWIND) != 0 {
            0xdead_0000
        } else {
            c.g[RA][0] as u32
        };
    }

    // --- Gated fake callees. ------------------------------------------------------------------

    fn fake_fixture(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_fixture),
                ssx3_ee::s12::f_00382688__generated,
            );
        }
        fake_ret(c);
    }

    fn fake_intern(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_intern),
                ssx3_ee::s12::f_003645b8__generated,
            );
        }
        fake_ret(c);
    }

    fn fake_tex_free(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_tex_free),
                ssx3_ee::s12::f_00367bc0__generated,
            );
        }
        fake_ret(c);
    }

    fn fake_tex_unlock(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_tex_unlock),
                ssx3_ee::s12::f_00367b60__generated,
            );
        }
        fake_ret(c);
    }

    fn fake_tex_load(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_tex_load),
                ssx3_ee::s12::f_00367440__generated,
            );
        }
        for (i, reg) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().enumerate() {
            c.bus.write64(JOURNAL + 8 * i as u32, c.g[reg][0]);
        }
        let sp = c.g[SP][0] as u32;
        for i in 0..4u32 {
            let v = c.bus.read32(sp.wrapping_add(8 * i)) as u64;
            c.bus.write64(JOURNAL + 0x40 + 8 * i, v);
        }
        c.g[V0][0] = c.bus.read64(CFG_RET);
        c.pc = if c.bus.read32(CFG_UNWIND) != 0 {
            0xdead_0000
        } else {
            c.g[RA][0] as u32
        };
    }

    fn arm() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_00382688),
                fake_fixture,
                prev_cell(fake_fixture),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_003645B8),
                fake_intern,
                prev_cell(fake_intern),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_00367BC0),
                fake_tex_free,
                prev_cell(fake_tex_free),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_00367B60),
                fake_tex_unlock,
                prev_cell(fake_tex_unlock),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_00367440),
                fake_tex_load,
                prev_cell(fake_tex_load),
            );
        });
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        w64(c, RESULT, 0);
        w32(c, GATE, MAGIC);
        arm();
        r
    }

    macro_rules! pair {
        ($old:ident, $new:ident, $oldf:expr, $adm:ident) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
                c.bus.write64(RESULT, c.g[V0][0]);
            }
            fn $new(c: &mut Cpu) {
                $adm(c);
                c.bus.write64(RESULT, c.g[V0][0]);
            }
        };
    }

    fn put_v4(c: &mut Cpu, a: u32, v: [u32; 4]) {
        for (i, x) in v.into_iter().enumerate() {
            w32(c, a + 4 * i as u32, x);
        }
    }

    // --- PS2GraphicsMan_SetBrightnessRGB. -----------------------------------------------------
    // Branches: negative channel (clamp to 0), 0..1 channel, >1 channel (clamp to 1), random
    // edge/denormal/NaN bits, and an rgb pointer aliasing the output words.

    pair!(
        old_set_brightness_rgb,
        new_set_brightness_rgb,
        ssx3_ee::s12::f_0037c570__generated,
        a_ps2_graphics_man_set_brightness_rgb
    );

    #[test]
    fn ps2_graphics_man_set_brightness_rgb_boundary() {
        fakes::boundary(
            old_set_brightness_rgb,
            new_set_brightness_rgb,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0037_c570);
                let this = FIX + 0x1_0000;
                let rgb = FIX + 0x3000;
                fill(c, &mut r, this, 0x6000 / 4);
                let vals = match seed % 5 {
                    0 => [0xbf00_0000, 0x3f00_0000, 0x3fc0_0000],
                    1 => [0xbf80_0000, 0x4000_0000, 0x3e80_0000],
                    2 => [r.edge_f32(), r.edge_f32(), r.edge_f32()],
                    3 => {
                        let ptr = this + GM_BRIGHT_R;
                        w32(c, ptr, r.edge_f32());
                        w32(c, ptr + 4, r.edge_f32());
                        w32(c, ptr + 8, r.edge_f32());
                        c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
                        c.g[A1][0] = high_bits(&mut r, seed / 2) | ptr as u64;
                        return;
                    }
                    _ => [r.edge_f32(), r.edge_f32(), r.edge_f32()],
                };
                for (i, v) in vals.into_iter().enumerate() {
                    w32(c, rgb + 4 * i as u32, v);
                }
                c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | rgb as u64;
            },
        );
    }

    // --- PS2GraphicsMan_SetBrightnessAlpha. ---------------------------------------------------
    // Branches: alpha negative, 0, 0..1, 1, >1, random edge bits.

    pair!(
        old_set_brightness_alpha,
        new_set_brightness_alpha,
        ssx3_ee::s12::f_0037c720__generated,
        a_ps2_graphics_man_set_brightness_alpha
    );

    #[test]
    fn ps2_graphics_man_set_brightness_alpha_boundary() {
        fakes::boundary(
            old_set_brightness_alpha,
            new_set_brightness_alpha,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0037_c720);
                let this = FIX + 0x1_0000;
                fill(c, &mut r, this, 0x6000 / 4);
                c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
                c.f[12] = match seed % 6 {
                    0 => 0xbf80_0000,
                    1 => 0,
                    2 => 0x3f00_0000,
                    3 => 0x3f80_0000,
                    4 => 0x4000_0000,
                    _ => r.edge_f32(),
                };
            },
        );
    }

    // --- PS2GraphicsMan_ResetTextureSlots. ----------------------------------------------------
    // Straight line: EA_MemSet(self+0x3838, 0, 0x1f40) then TexMan_SetAllocFlags(texMan, flags).

    pair!(
        old_reset_texture_slots,
        new_reset_texture_slots,
        ssx3_ee::s12::f_0037c7c0__generated,
        a_ps2_graphics_man_reset_texture_slots
    );

    #[test]
    fn ps2_graphics_man_reset_texture_slots_boundary() {
        fakes::boundary(
            old_reset_texture_slots,
            new_reset_texture_slots,
            24,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0037_c7c0);
                let this = FIX + 0x1_0000;
                let texman = FIX + 0x3_0000;
                fill(c, &mut r, this, 0x6000 / 4);
                fill(c, &mut r, texman, 0x2000 / 4);
                w32(c, this + GM_TEXTURES, texman);
                c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
                c.g[A1][0] = full64(&mut r);
            },
        );
    }

    // --- PS2GraphicsMan_FreeAllTextures. ------------------------------------------------------
    // Branches: zero count path (all 2000 slots null), sparse non-null slots including the last
    // index, signed vtable deltas, kept (v0==1) and rejected answers, and a fake unwind.

    pair!(
        old_free_all_textures,
        new_free_all_textures,
        ssx3_ee::s12::f_0037c830__generated,
        a_ps2_graphics_man_free_all_textures
    );

    #[test]
    fn ps2_graphics_man_free_all_textures_boundary() {
        fakes::boundary(
            old_free_all_textures,
            new_free_all_textures,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0037_c830);
                let this = FIX + 0x2_0000;
                let vt = FIX + 0x2_8000;
                fill(c, &mut r, this, 0x4000 / 4);
                fill(c, &mut r, vt, 0x400 / 4);
                w32(c, this + GM_DISPLAY, vt);
                let delta = match seed % 4 {
                    0 => 0i16,
                    1 => 4,
                    2 => -4,
                    _ => (r.next_u32() as i16) & !3,
                };
                set_slot(c, vt, SLOT_50, delta, FIXTURE_TARGET);
                if seed % 6 != 0 {
                    let n = 1 + (seed % 4);
                    for k in 0..n {
                        let at = ((seed / 3 + k * 37) % GM_SLOT_COUNT) as u32;
                        w32(c, this + GM_SLOTS + 4 * at, r.next_u32() | 1);
                    }
                    w32(
                        c,
                        this + GM_SLOTS + 4 * (GM_SLOT_COUNT - 1),
                        r.next_u32() | 1,
                    );
                }
                let ret = match seed % 5 {
                    0 => 1,
                    1 => 0,
                    2 => 2,
                    3 => 0x1_0000_0001,
                    _ => full64(&mut r),
                };
                set_cfg(c, ret, seed % 13 == 7);
                c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
            },
        );
    }

    // --- PS2GraphicsMan_SetTexAllocFlags. -----------------------------------------------------
    // Straight-line forwarding wrapper: texMan pointer from +0x18f4 and the full 64-bit flags lane.

    pair!(
        old_set_tex_alloc_flags,
        new_set_tex_alloc_flags,
        ssx3_ee::s12::f_0037c8a0__generated,
        a_ps2_graphics_man_set_tex_alloc_flags
    );

    #[test]
    fn ps2_graphics_man_set_tex_alloc_flags_boundary() {
        fakes::boundary(
            old_set_tex_alloc_flags,
            new_set_tex_alloc_flags,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0037_c8a0);
                let this = FIX + 0x1_0000;
                let texman = FIX + 0x2_0000;
                fill(c, &mut r, this, 0x200 / 4);
                fill(c, &mut r, texman, 0x2000 / 4);
                w32(c, this + GM_TEXTURES, texman);
                c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
                c.g[A1][0] = if seed % 3 == 0 {
                    full64(&mut r)
                } else {
                    (seed as u64) << 4
                };
            },
        );
    }

    // --- PS2GraphicsMan_LoadTexture. ----------------------------------------------------------
    // Branches: all 8 register argument lanes and the four stack arguments forwarded; slot ids 0,
    // 1, 3, wrapped 0xffffffff; whole 64-bit return value; fake unwind.

    pair!(
        old_load_texture,
        new_load_texture,
        ssx3_ee::s12::f_0037caf8__generated,
        a_ps2_graphics_man_load_texture
    );

    #[test]
    fn ps2_graphics_man_load_texture_boundary() {
        fakes::boundary(old_load_texture, new_load_texture, 48, &|c, seed| {
            let mut r = prepare(c, seed, 0x0037_caf8);
            let this = FIX + 0x1_0000;
            let texman = FIX + 0x3_0000;
            fill(c, &mut r, this, 0x6000 / 4);
            fill(c, &mut r, texman, 0x2000 / 4);
            w32(c, this + GM_TEXTURES, texman);
            let sp = c.g[SP][0] as u32;
            for i in 0..4u32 {
                w32(c, sp + 8 * i, r.next_u32());
            }
            let id = match seed % 5 {
                0 => 0u32,
                1 => 1,
                2 => 3,
                3 => 0xffff_ffff,
                _ => r.next_u32() % 2000,
            };
            let ret = high_bits(&mut r, seed) | id as u64;
            set_cfg(c, ret, seed % 11 == 4);
            c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
            for reg in [A1, A2, A3, T0, T1, T2, T3] {
                c.g[reg][0] = full64(&mut r);
            }
        });
    }

    // --- PS2GraphicsMan_FreeTexture. ----------------------------------------------------------
    // Branches: slot index 0/1/3/32-bit high-bit/wrapped values, full 64-bit idx forwarding,
    // clearing `+0x18f8+4*idx`, whole 64-bit callee v0, and fake unwind.

    pair!(
        old_free_texture,
        new_free_texture,
        ssx3_ee::s12::f_0037cb50__generated,
        a_ps2_graphics_man_free_texture
    );

    #[test]
    fn ps2_graphics_man_free_texture_boundary() {
        fakes::boundary(old_free_texture, new_free_texture, 32, &|c, seed| {
            let mut r = prepare(c, seed, 0x0037_cb50);
            let this = FIX + 0x1_0000;
            let texman = FIX + 0x2_0000;
            fill(c, &mut r, this, 0x4000 / 4);
            fill(c, &mut r, texman, 0x2000 / 4);
            w32(c, this + GM_TEXTURES, texman);
            let idx = match seed % 5 {
                0 => 0x0000_0000_0000_0000u64,
                1 => 0x0000_0001_0000_0001,
                2 => 0x0000_0000_0000_0003,
                3 => 0xffff_ffff_ffff_ffff,
                4 => 0x0000_0002_3fff_ffff,
                _ => {
                    let hi = high_bits(&mut r, seed);
                    hi | match seed % 2 {
                        0 => 0x4000_0000,
                        _ => 0xffff_ffff,
                    }
                }
            };
            set_cfg(c, full64(&mut r), seed % 9 == 3);
            c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
            c.g[A1][0] = idx;
        });
    }

    // --- PS2GraphicsMan_IsTextureValid. -------------------------------------------------------
    // Leaf. Branches: negative whole-64 index (including high-word sign bits), >=2000, in-range
    // 0..1999 with null and non-null entries (including a 0x80000000 entry word).

    pair!(
        old_is_texture_valid,
        new_is_texture_valid,
        ssx3_ee::s12::f_0037cb90__generated,
        a_ps2_graphics_man_is_texture_valid
    );

    #[test]
    fn ps2_graphics_man_is_texture_valid_boundary() {
        fakes::boundary_mapped(
            old_is_texture_valid,
            new_is_texture_valid,
            96,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0037_cb90);
                let gm = FIX + 0x1000;
                let table = FIX + 0x2000;
                fill(c, &mut r, gm, 0x400 / 4);
                fill(c, &mut r, table, 0x2000 / 4);
                w32(c, gm + GM_TEXTURES, table);
                let (idx, entry) = match seed % 8 {
                    0 => (0x0000_0000_0000_0000, 0u32),
                    1 => (0x0000_0000_0000_0001, r.next_u32() | 1),
                    2 => (0x0000_0000_0000_07cf, r.next_u32() | 1),
                    3 => (0xffff_ffff_ffff_ffff, 0),
                    4 => (0x8000_0000_0000_0000, 1),
                    5 => (0x0000_0000_0000_07d0, 1),
                    6 => (0x0000_0001_0000_0002, 0),
                    _ => ((r.next_u32() % 2000) as u64, r.next_u32()),
                };
                if idx < 2000 {
                    let at = table + 8 + 4 * idx as u32;
                    w32(c, at, entry);
                }
                c.g[A0][0] = high_bits(&mut r, seed) | gm as u64;
                c.g[A1][0] = idx;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- PS2GraphicsMan_v59. -------------------------------------------------------------------
    // Branches: signed vtable delta, a2/a3 forwarded whole, low 32-bit store at out+4, whole v0
    // returned, and fake unwind.

    pair!(
        old_v59,
        new_v59,
        ssx3_ee::s12::f_0037cbe8__generated,
        a_ps2_graphics_man_v59
    );

    #[test]
    fn ps2_graphics_man_v59_boundary() {
        fakes::boundary(old_v59, new_v59, 48, &|c, seed| {
            let mut r = prepare(c, seed, 0x0037_cbe8);
            let this = FIX + 0x1000;
            let out = FIX + 0x2000;
            let vt = FIX + 0x3000;
            fill(c, &mut r, this, 0x400 / 4);
            fill(c, &mut r, out, 0x100 / 4);
            fill(c, &mut r, vt, 0x400 / 4);
            w32(c, this + GM_DISPLAY, vt);
            let delta = match seed % 4 {
                0 => 0i16,
                1 => 8,
                2 => -8,
                _ => (r.next_u32() as i16) & !3,
            };
            set_slot(c, vt, SLOT_52, delta, FIXTURE_TARGET);
            set_cfg(c, full64(&mut r), seed % 9 == 4);
            c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 2) | out as u64;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- PS2GraphicsMan_v60. --------------------------------------------------------------------
    // Branches: item id -1 (skip), valid id through UnlockVram and slot 50, id reloaded after
    // UnlockVram, item+4 set to -1, and unwind at both calls.

    pair!(
        old_v60,
        new_v60,
        ssx3_ee::s12::f_0037cc30__generated,
        a_ps2_graphics_man_v60
    );

    #[test]
    fn ps2_graphics_man_v60_boundary() {
        fakes::boundary(old_v60, new_v60, 48, &|c, seed| {
            let mut r = prepare(c, seed, 0x0037_cc30);
            let this = FIX + 0x1000;
            let item = FIX + 0x2000;
            let vt = FIX + 0x3000;
            let texman = FIX + 0x4000;
            fill(c, &mut r, this, 0x400 / 4);
            fill(c, &mut r, item, 0x100 / 4);
            fill(c, &mut r, vt, 0x400 / 4);
            fill(c, &mut r, texman, 0x100 / 4);
            w32(c, this + GM_DISPLAY, vt);
            w32(c, this + GM_TEXTURES, texman);
            let delta = match seed % 3 {
                0 => 0i16,
                1 => 4,
                _ => -4,
            };
            set_slot(c, vt, SLOT_50, delta, FIXTURE_TARGET);
            let id = if seed % 7 == 0 {
                0xffff_ffffu32
            } else if seed % 5 == 0 {
                0
            } else {
                r.next_u32() & 0x7fff_ffff
            };
            w32(c, item + 4, id);
            set_cfg(c, full64(&mut r), seed % 11 == 5);
            c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 2) | item as u64;
        });
    }

    // --- PS2GraphicsMan_AddLight. -------------------------------------------------------------
    // Leaf. Branches: count -1, 0, 1 and 3; unaligned/matrix/quad pointers; exact 16-byte row
    // copies; re-reading the count between pieces; all stores in the light record.

    pair!(
        old_add_light,
        new_add_light,
        ssx3_ee::s12::f_0037d758__generated,
        a_ps2_graphics_man_add_light
    );

    #[test]
    fn ps2_graphics_man_add_light_boundary() {
        fakes::boundary_mapped(
            old_add_light,
            new_add_light,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0037_d758);
                let gm = FIX + 0x8000;
                let quad = FIX + 0x1000;
                let m0 = FIX + 0x1100;
                let m1 = FIX + 0x1200;
                fill(c, &mut r, gm, 0x3000 / 4);
                fill(c, &mut r, quad - 0x20, 0x100 / 4);
                fill(c, &mut r, m0 - 0x20, 0x100 / 4);
                fill(c, &mut r, m1 - 0x20, 0x100 / 4);
                let count = match seed % 5 {
                    0 => -1i32,
                    1 => 0,
                    2 => 1,
                    3 => 3,
                    _ => (seed % 4) as i32,
                };
                w32(c, gm + GM_LIGHTS, count as u32);
                let unaligned = seed % 3 == 1;
                let (q, a, b) = if unaligned {
                    (quad + 8, m0 + 4, m1 + 4)
                } else {
                    (quad, m0, m1)
                };
                c.g[A0][0] = high_bits(&mut r, seed) | gm as u64;
                c.g[A1][0] = q as u64;
                c.g[A2][0] = a as u64;
                c.g[A3][0] = b as u64;
                c.g[T0][0] = full64(&mut r);
                c.f[12] = r.edge_f32();
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- PS2GraphicsMan_GetTextureWidth / Height. --------------------------------------------
    // Leaf. Branches: tex0.TW/TH fields 0..15, table-index wrapping (0x40000000, 0x3fffffff,
    // 0xffffffff), out-of-range 2000 and random edge tex0 words.

    fn fixture_texture_size(c: &mut Cpu, seed: u32, entry: u32, shift: u32) -> Rng {
        let mut r = prepare(c, seed, entry);
        let gm = FIX + 0x1000;
        let table = FIX + 0x2000;
        fill(c, &mut r, gm, 0x400 / 4);
        fill(c, &mut r, table, 0x2000 / 4);
        w32(c, gm + GM_TEXTURES, table);
        let idx = match seed % 7 {
            0 => 0u32,
            1 => 1,
            2 => 2,
            3 => 2000,
            4 => 0x4000_0000,
            5 => 0x3fff_ffff,
            _ => 0xffff_ffff,
        };
        // table+8+4*idx for idx=2000 is table+0x1f48; the wrapped indices read table+8 or +4.
        let mut ptrs = [0u32; 4];
        for (i, p) in ptrs.iter_mut().enumerate() {
            let obj = FIX + 0x5000 + 0x40 * i as u32;
            fill(c, &mut r, obj, 0x40 / 4);
            *p = obj;
            w32(c, table + 4 * i as u32, obj);
            w32(c, table + 8 + 4 * i as u32, obj);
            let field = (seed / 2 + i as u32) % 16;
            let mask = 0xfu64 << shift;
            let q = (full64(&mut r) & !mask) | ((field as u64) << shift);
            w64(c, obj + 0x38, q);
        }
        w32(c, table + 4, ptrs[0]);
        w32(c, table + 0x1f48, ptrs[1]);
        c.g[A0][0] = high_bits(&mut r, seed) | gm as u64;
        c.g[A1][0] = high_bits(&mut r, seed / 2) | idx as u64;
        r
    }

    pair!(
        old_get_texture_width,
        new_get_texture_width,
        ssx3_ee::s12::f_0037d908__generated,
        a_ps2_graphics_man_get_texture_width
    );

    #[test]
    fn ps2_graphics_man_get_texture_width_boundary() {
        fakes::boundary_mapped(
            old_get_texture_width,
            new_get_texture_width,
            112,
            &|c, seed| {
                fixture_texture_size(c, seed, 0x0037_d908, 26);
            },
            fakes::kernel_map,
            &[],
        );
    }

    pair!(
        old_get_texture_height,
        new_get_texture_height,
        ssx3_ee::s12::f_0037d938__generated,
        a_ps2_graphics_man_get_texture_height
    );

    #[test]
    fn ps2_graphics_man_get_texture_height_boundary() {
        fakes::boundary_mapped(
            old_get_texture_height,
            new_get_texture_height,
            112,
            &|c, seed| {
                fixture_texture_size(c, seed, 0x0037_d938, 30);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- PS2GraphicsMan_UpdateViewMatrices. ---------------------------------------------------
    // Branches: normal and overlapping camera matrices (camera pointer to +0x5800, +0x6b30 or
    // +0x5780), matrix products, TEX_READY, intern call and fake unwind.

    pair!(
        old_update_view_matrices,
        new_update_view_matrices,
        ssx3_ee::s12::f_0037d968__generated,
        a_ps2_graphics_man_update_view_matrices
    );

    #[test]
    fn ps2_graphics_man_update_view_matrices_boundary() {
        fakes::boundary(
            old_update_view_matrices,
            new_update_view_matrices,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0037_d968);
                let gfx = FIX + 0x3_0000;
                let cam = FIX + 0x1_0000;
                fill(c, &mut r, gfx, 0x6c00 / 4);
                fill(c, &mut r, cam, 0x100 / 4);
                let cam_ptr = match seed % 4 {
                    0 => cam,
                    1 => gfx + GM_CAM_MAT2,
                    2 => gfx + GM_VIEW_PROJ,
                    _ => gfx + GM_CAM_MAT,
                };
                w32(c, gfx + GM_CAMERA, cam_ptr);
                w32(c, gfx + GM_DEFER, FIX + 0x2_0000);
                set_cfg(c, full64(&mut r), seed % 9 == 6);
                c.g[A0][0] = high_bits(&mut r, seed) | gfx as u64;
            },
        );
    }

    // --- PS2GraphicsMan_ClipTestBox. ----------------------------------------------------------
    // Leaf (VU microprogram 0x570). Branches: inside (0), all-outside (1), straddling (2), negative
    // w and random edge floats, unaligned input pointers. Seeds 6..11 of every 12 put the corners
    // in one typed box (`hi = lo + 0x10`, adopted stale) so the entry reads both corners typed (the
    // unaligned seeds among them too: the loads align down onto the box).

    pair!(
        old_clip_test_box,
        new_clip_test_box,
        ssx3_ee::s12::f_0037de88__generated,
        a_ps2_graphics_man_clip_test_box
    );

    /// The value core on its own: the corners read as the guest bytes the old `lqc2` loads.
    fn new_clip_test_box_core(c: &mut Cpu) {
        let (lo_at, hi_at, m_at) = (arg(c, 1), arg(c, 2), arg(c, 3));
        let lo = v4_to_u32(rd_v4(c, lo_at)).map(f32::from_bits);
        let hi = v4_to_u32(rd_v4(c, hi_at)).map(f32::from_bits);
        let v = clip_test_box(c, lo, hi, m_at);
        set_ret(c, v);
        c.pc = c.g[RA][0] as u32;
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    fn clip_test_box_fixture(c: &mut Cpu, seed: u32, typed: bool) {
        let mut r = prepare(c, seed, 0x0037_de88);
        // The old twin runs VU0 program 0x570 through vcallmsr; the fresh test machine has
        // no uploaded code segment, so route its microprogram through the hand-written VU0
        // routine (what the game's uploaded segment selects by hash).
        ssx3_ps2::platform::machine_of(&mut c.bus.plat)
            .hw
            .vu0
            .fallback = Some(ssx3_ps2::vu::vu0lib::run);
        let lo = FIX + 0x1000;
        let hi = FIX + 0x1100;
        let m = FIX + 0x1200;
        fill(c, &mut r, lo - 0x20, 0x100 / 4);
        fill(c, &mut r, hi - 0x20, 0x100 / 4);
        fill(c, &mut r, m - 0x20, 0x100 / 4);
        let one = 0x3f80_0000u32;
        let zero = 0u32;
        let lo_v: [u32; 4];
        let hi_v: [u32; 4];
        let mut mat = [
            [one, zero, zero, zero],
            [zero, one, zero, zero],
            [zero, zero, one, zero],
            [zero, zero, zero, one],
        ];
        match seed % 6 {
            0 => {
                lo_v = [0xbf80_0000, 0xbf80_0000, 0xbf80_0000, 0];
                hi_v = [one, one, one, 0];
            }
            1 => {
                lo_v = [0xbf80_0000, 0xbf80_0000, 0xbf80_0000, 0];
                hi_v = [one, one, one, 0];
                mat[3] = [0x4120_0000, 0, 0, one];
            }
            2 => {
                lo_v = [0xc000_0000, 0xbf80_0000, 0xbf80_0000, 0];
                hi_v = [0x4000_0000, one, one, 0];
            }
            3 => {
                lo_v = [r.edge_f32(), r.edge_f32(), r.edge_f32(), r.edge_f32()];
                hi_v = [r.edge_f32(), r.edge_f32(), r.edge_f32(), r.edge_f32()];
                for row in mat.iter_mut() {
                    *row = [r.edge_f32(), r.edge_f32(), r.edge_f32(), r.edge_f32()];
                }
            }
            4 => {
                // Past the far side only.
                lo_v = [0xbf80_0000, 0xbf80_0000, 0x4000_0000, 0];
                hi_v = [one, one, 0x4040_0000, 0];
            }
            _ => {
                lo_v = [0xc000_0000, 0xbf80_0000, 0xbf80_0000, 0];
                hi_v = [0x4000_0000, one, one, 0];
                mat[3] = [0x3f00_0000, 0, 0, one];
            }
        }
        // A typed box holds both corners: its maximum sits right after its minimum.
        let boxed = typed && (seed / 6) % 2 == 1;
        let hi = if boxed { lo + 0x10 } else { hi };
        put_v4(c, lo, lo_v);
        put_v4(c, hi, hi_v);
        for (i, row) in mat.into_iter().enumerate() {
            put_v4(c, m + 0x10 * i as u32, row);
        }
        let unaligned = seed % 4 == 3;
        let (la, ha, ma) = if unaligned {
            (lo + 8, hi + 4, m + 12)
        } else {
            (lo, hi, m)
        };
        c.g[A0][0] = full64(&mut r);
        c.g[A1][0] = la as u64;
        c.g[A2][0] = ha as u64;
        c.g[A3][0] = ma as u64;
        if boxed {
            crate::difftest::adopt_stale::<BoundBox>(c, lo);
        }
    }

    #[test]
    fn ps2_graphics_man_clip_test_box_boundary() {
        fakes::boundary_mapped(
            old_clip_test_box,
            new_clip_test_box,
            96,
            &|c, seed| clip_test_box_fixture(c, seed, true),
            fakes::kernel_map,
            &[],
        );
    }

    /// The value core against the entry it was cut from, on the same fixture (guest corners).
    #[test]
    fn clip_test_box_core_boundary() {
        fakes::boundary_mapped(
            old_clip_test_box,
            new_clip_test_box_core,
            96,
            &|c, seed| clip_test_box_fixture(c, seed, false),
            fakes::kernel_map,
            &[],
        );
    }

    // --- PS2GraphicsMan_CullAgainstLights. ----------------------------------------------------
    // Branches: count 0 (no calls), count 1/2/3/35, signed vtable delta, kept answer 1 vs other
    // whole-64 answers, count re-read after a callee write, and fake unwind.

    pair!(
        old_cull_against_lights,
        new_cull_against_lights,
        ssx3_ee::s12::f_0037df88__generated,
        a_ps2graphics_man_cull_against_lights
    );

    #[test]
    fn ps2graphics_man_cull_against_lights_boundary() {
        fakes::boundary(
            old_cull_against_lights,
            new_cull_against_lights,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0037_df88);
                let this = FIX + 0x4000;
                let vt = FIX + 0x8000;
                fill(c, &mut r, this, 0x3000 / 4);
                fill(c, &mut r, vt, 0x400 / 4);
                w32(c, this + GM_DISPLAY, vt);
                let delta = match seed % 8 {
                    0 | 3 => 0i16,
                    1 | 5 => 8,
                    2 | 6 => -8,
                    _ => (r.next_u32() as i16) & !3,
                };
                set_slot(c, vt, SLOT_93, delta, FIXTURE_TARGET);
                let count = match seed % 6 {
                    0 => 0u32,
                    1 => 1,
                    2 => 2,
                    3 => 3,
                    4 => 35,
                    _ => (seed % 4) + 1,
                };
                w32(c, this + GM_LIGHTS, count);
                let ret = match seed % 5 {
                    0 => 1u64,
                    1 => 0,
                    2 => 2,
                    3 => 0x1_0000_0001,
                    _ => full64(&mut r),
                };
                set_cfg(c, ret, seed % 17 == 9);
                if seed % 8 == 3 && delta == 0 {
                    w32(c, CFG_WRITE_ADDR, this + GM_LIGHTS);
                    w32(c, CFG_WRITE_VAL, 1);
                }
                c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | (FIX + 0x100) as u64;
                c.g[A2][0] = high_bits(&mut r, seed / 3) | (FIX + 0x200) as u64;
            },
        );
    }

    // --- PS2GraphicsMan_EmitModelMatrix2. -----------------------------------------------------
    // Leaf. Branches: aligned and unaligned packet/matrix pointers, matrix aliasing packet header
    // (+0x10/+0x20), pp pointing inside the packet, and the returned new cursor.

    pair!(
        old_emit_model_matrix2,
        new_emit_model_matrix2,
        ssx3_ee::s12::f_0037e040__generated,
        a_ps2_graphics_man_emit_model_matrix2
    );

    #[test]
    fn ps2_graphics_man_emit_model_matrix2_boundary() {
        fakes::boundary_mapped(
            old_emit_model_matrix2,
            new_emit_model_matrix2,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0037_e040);
                let pp = FIX + 0x300;
                let packet = FIX + 0x2_0000;
                let mat = FIX + 0x2_1000;
                fill(c, &mut r, pp - 0x20, 0x100 / 4);
                fill(c, &mut r, packet - 0x20, 0x400 / 4);
                fill(c, &mut r, mat, 0x100 / 4);
                let (ptr, mat_ptr, pp_ptr) = match seed % 5 {
                    0 => (packet, mat, pp),
                    1 => (packet + 12, mat + 4, pp),
                    2 => (packet, packet + 0x20, pp),
                    3 => (packet, packet + 0x10, pp),
                    _ => (packet + 4, mat + 8, packet + 0x58),
                };
                w32(c, pp_ptr, ptr);
                c.g[A0][0] = high_bits(&mut r, seed) | mat_ptr as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | pp_ptr as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- PS2GraphicsMan_EmitModelLighting. ----------------------------------------------------
    // Leaf. Branches: aligned/unaligned packet/model/source pointers, model aliasing packet rows,
    // a source beside the packet, the source set adopted on half the seeds (the old body reads
    // the block, so it is released first), and the returned last-source-qword low lane.

    /// The three places the source takes (`src`, `+0x10`, `+0x20`): the old wrapper releases an
    /// adopted set at any of them before the old body reads the block.
    const EMIT_SRC: u32 = FIX + 0x2_2000;

    fn old_emit_model_lighting(c: &mut Cpu) {
        for at in [EMIT_SRC, EMIT_SRC + 0x10, EMIT_SRC + 0x20] {
            c.release_object(at);
        }
        ssx3_ee::s12::f_0037e098__generated(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    fn new_emit_model_lighting(c: &mut Cpu) {
        a_ps2_graphics_man_emit_model_lighting(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    #[test]
    fn ps2_graphics_man_emit_model_lighting_boundary() {
        use ssx3_game_base::lighting::Irradiance;
        fakes::boundary_mapped(
            old_emit_model_lighting,
            new_emit_model_lighting,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0037_e098);
                let pp = FIX + 0x300;
                let packet = FIX + 0x2_0000;
                let src = EMIT_SRC;
                let model = FIX + 0x2_3000;
                fill(c, &mut r, pp - 0x20, 0x100 / 4);
                fill(c, &mut r, packet - 0x20, 0x400 / 4);
                fill(c, &mut r, src - 0x20, 0x300 / 4);
                fill(c, &mut r, model - 0x20, 0x100 / 4);
                let (packet_ptr, src_ptr, model_ptr) = match seed % 4 {
                    0 => (packet, src, model),
                    1 => (packet + 4, src + 0x10, model),
                    2 => (packet, src, packet + 0x20),
                    _ => (packet + 12, src + 0x20, model + 8),
                };
                w32(c, pp, packet_ptr);
                c.g[A0][0] = high_bits(&mut r, seed) | src_ptr as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = high_bits(&mut r, seed / 2) | model_ptr as u64;
                c.g[A3][0] = high_bits(&mut r, seed / 3) | pp as u64;
                // Half the seeds hold the set as a typed irradiance object.
                if seed % 2 == 0 {
                    c.object::<Irradiance>(src_ptr);
                }
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- PS2GraphicsMan_v97. ------------------------------------------------------------------
    // Leaf. Branches: four vertices, signed/unsigned shorts, packed colour channels/alpha,
    // unaligned model scale ldl/ldr, gp constants read from guest memory, and the last alpha bit.

    pair!(
        old_v97,
        new_v97,
        ssx3_ee::s12::f_00380380__generated,
        a_ps2_graphics_man_v97
    );

    #[test]
    fn ps2_graphics_man_v97_boundary() {
        fakes::boundary_mapped(
            old_v97,
            new_v97,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0038_0380);
                let obj = FIX + 0x1000;
                let model = FIX + 0x1204; // 4-byte aligned, not 8: scale read uses ldl/ldr
                let table = FIX + 0x1400;
                let ptr1 = FIX + 0x1500;
                let ptr2 = FIX + 0x1600;
                let ptr3 = FIX + 0x1700;
                let root = FIX + 0x1800;
                let colour_base = FIX + 0x1a00;
                let vbase = FIX + 0x1c00;
                let pos = FIX + 0x1e00;
                let uv = FIX + 0x1f00;
                let col = FIX + 0x2000;
                fill(c, &mut r, obj, 0x100 / 4);
                fill(c, &mut r, model, 0x40 / 4);
                fill(c, &mut r, table, 0x100 / 4);
                fill(c, &mut r, ptr1, 0x40 / 4);
                fill(c, &mut r, ptr2, 0x40 / 4);
                fill(c, &mut r, ptr3, 0x40 / 4);
                fill(c, &mut r, root, 0x100 / 4);
                fill(c, &mut r, colour_base, 0x40 / 4);
                fill(c, &mut r, vbase, 0x100 / 4);
                fill(c, &mut r, pos, 0x60 / 4);
                fill(c, &mut r, uv, 0x40 / 4);
                fill(c, &mut r, col, 0x60 / 4);
                w32(c, obj + 0x80, model);
                w32(c, obj + 0x98, 0x20);
                w32(c, model + 8, table);
                w32(c, model + 0x24, 0x40);
                w32(c, model + 0x18, r.edge_f32());
                w32(c, model + 0x1c, r.edge_f32());
                w32(c, model + 0x20, r.edge_f32());
                w32(c, ptr1 + 0x20, ptr2);
                w32(c, ptr2, ptr3);
                w32(c, ptr3 + 4, root);
                w32(c, root + 0x20 + 0x14, colour_base);
                w32(c, root + 0x40 + 4, vbase);
                for k in 0..4u32 {
                    w32(c, table + 16 * k + 4, ptr1);
                }
                if seed % 4 == 0 {
                    for (i, v) in [0x8000u16, 0x7fff, 0xffff, 1, 0x8001, 0x7ffe]
                        .into_iter()
                        .enumerate()
                    {
                        w16(c, vbase + 0xa0 + 2 * i as u32, v);
                    }
                    for (i, v) in [0x8000u16, 0x7fff, 0xffff, 0].into_iter().enumerate() {
                        w16(c, vbase + 0x80 + 2 * i as u32, v);
                    }
                }
                let col0 = if seed % 3 == 0 {
                    0x8001u32
                } else {
                    r.next_u32()
                };
                w16(c, colour_base + 0x10, col0 as u16);
                w16(c, colour_base + 0x12, (r.next_u32() & 0x7fff) as u16);
                w16(c, colour_base + 0x14, r.next_u32() as u16);
                w16(c, colour_base + 0x16, r.next_u32() as u16);
                let pos_scale = if seed % 3 == 0 {
                    0x3800_0000u32
                } else {
                    r.edge_f32()
                };
                let col_scale = if seed % 3 == 0 {
                    0x3d04_2108u32
                } else {
                    r.edge_f32()
                };
                w32(c, GAME_GP.wrapping_sub(GP_POS_SCALE), pos_scale);
                w32(c, GAME_GP.wrapping_sub(GP_COL_SCALE), col_scale);
                let idx = (seed % 4) as u32;
                c.g[A0][0] = full64(&mut r);
                c.g[A1][0] = high_bits(&mut r, seed) | obj as u64;
                c.g[A2][0] = idx as u64;
                c.g[A3][0] = high_bits(&mut r, seed / 2) | pos as u64;
                c.g[T0][0] = high_bits(&mut r, seed / 3) | uv as u64;
                c.g[T1][0] = high_bits(&mut r, seed / 4) | col as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- Renderer_Vif1DmacHandler. ------------------------------------------------------------
    // Branches: valid cause 1 calls OnVif1DmaEnd with whole 64-bit man pointer, returns 1 and
    // restores interrupt enable; fake unwind. The invalid-cause branch is a fatal trap (untested).

    pair!(
        old_vif1_dmac,
        new_vif1_dmac,
        ssx3_ee::s12::f_00382650__generated,
        a_renderer_vif1_dmac_handler
    );

    #[test]
    fn renderer_vif1_dmac_handler_boundary() {
        fakes::boundary(old_vif1_dmac, new_vif1_dmac, 48, &|c, seed| {
            let mut r = prepare(c, seed, 0x0038_2650);
            let man = FIX + 0x1000;
            fill(c, &mut r, man, 0x100 / 4);
            set_cfg(c, full64(&mut r), seed % 7 == 3);
            c.g[A0][0] = 1;
            c.g[A1][0] = high_bits(&mut r, seed) | man as u64;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- LineStrip_Init. ----------------------------------------------------------------------
    // Leaf. Branches: buffer aliasing this, this+4, this+8, this+0xc and separate storage; whole
    // incoming a0 returned.

    pair!(
        old_line_strip_init,
        new_line_strip_init,
        ssx3_ee::s12::f_00384d98__generated,
        a_line_strip_init
    );

    #[test]
    fn line_strip_init_boundary() {
        fakes::boundary_mapped(
            old_line_strip_init,
            new_line_strip_init,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0038_4d98);
                let this = FIX + 0x1000;
                let buffer = FIX + 0x1100;
                fill(c, &mut r, this, 0x40 / 4);
                fill(c, &mut r, buffer, 0x40 / 4);
                let buf = match seed % 5 {
                    0 => this,
                    1 => this + 4,
                    2 => this + 8,
                    3 => this + 0xc,
                    _ => buffer,
                };
                c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | buf as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- LineStrip_Close. ---------------------------------------------------------------------
    // Leaf. Branches: flags bit 0 clear (no closing vertex), flags bit 0 set (zero vertex and
    // buffer cursor +8), flag words with bit 31 set, unaligned header pointers, and header cursor
    // aliasing the flags word; returned new cursor.

    pair!(
        old_line_strip_close,
        new_line_strip_close,
        ssx3_ee::s12::f_00384dc0__generated,
        a_line_strip_close
    );

    #[test]
    fn line_strip_close_boundary() {
        fakes::boundary_mapped(
            old_line_strip_close,
            new_line_strip_close,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0038_4dc0);
                let this = FIX + 0x1000;
                let buffer = FIX + 0x1200;
                let header = FIX + 0x2000;
                fill(c, &mut r, this, 0x100 / 4);
                fill(c, &mut r, buffer, 0x40 / 4);
                fill(c, &mut r, header, 0x200 / 4);
                let (flags, buf, hdr) = match seed % 4 {
                    0 => (0u32, buffer, header),
                    1 => (1u32, buffer, header),
                    2 => (0x8000_0001u32, buffer, header + 4),
                    _ => (r.next_u32() | 1, buffer, this + 0x10),
                };
                w32(c, this + 4, buf);
                w32(c, this + 0xc, hdr);
                w32(c, this + 0x10, flags);
                c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }
}
