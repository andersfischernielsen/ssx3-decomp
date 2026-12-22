//! `particle_3` (renderer), native (`docs/plans/single-loop.md`, cluster n25, list
//! `list-n25-render-particle-3`): the player-shadow helpers (`BoaderShadow_Submit`,
//! `BoaderShadow_ctor`, `BoaderShadow_dtor`, `BoaderShadow_AllocTexture`), the detail-system
//! constructor, and the graphics-manager create/display/view/fog/grid-mesh functions.
//!
//! The shadow object, the graphics manager (`PS2GraphicsMan`), its view stack (`+0x6d20`, stride
//! `0x230`), camera and defer manager pointers, display-mode table, grid-mesh vtable and the
//! `gp`-relative globals stay in guest RAM at their game layout, reached through the named
//! offsets below. Calls into code that is still register-level (the virtual slots' real
//! implementations, `EA_MemAllocNamed`, `TexMan_UnlockVram`, `DeferMan_SetScissor`, the grid
//! mesh constructor, the display-mode queries, `PS2GraphicsMan_UpdateViewMatrices` and
//! `PS2GraphicsMan_CopyViewState`) stay calls by address with whole 64-bit argument lanes where
//! the old body forwards them, and the same register arguments (`t0`..`t2`) are passed on the
//! virtual calls that take them (`AddLight`, `SetViewport`'s `SetScissorClamped`, the display-mode
//! selection and `SetDefaultDisplayMode`).
//!
//! Floats: `PS2GraphicsMan_v27` reproduces the old FPU/VU0 operation order through [`FpuF32`]
//! and [`VuF32`] lane by lane (four-lane matrix-vector `mula`/`madda`/`madda`/`madd`, the camera
//! direction scale and add, the two `div.s` ratios and the `k + depth` sums); `SetViewport`'s
//! clamp uses [`FpuF32`] (`cvt.s.w`, multiply and total-order comparisons); the remaining
//! functions only move raw float words. `BoaderShadow_Submit` builds its colour quad in a private
//! `0x20`-byte scratch frame and lends it to the single `AddLight` call (accepted Rule 4 bridge),
//! and the `PushView`/`PopView` copies use byte-exact `lq`/`sq`/`lqc2`/`sqc2` grouping, including
//! the unaligned scissor doubleword pairs and the `0x6b90` clear.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers (apart from
//! the colour-vec frame), the FPU/VU register leftovers and FPU condition bit, `LO`/`HI`
//! leftovers of `mult`, the stale argument registers left for callees that ignore them, and the
//! incidental `v0` of the void paths. Kernel services: none.

use crate::abi::{arg, arg64, ret};
use crate::call::{call_ptr, gcall, Unwound, JOB_RA};
use crate::ps2f::{FpuF32, VuF32};
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;
type V4 = [VuF32; 4];
type Mat4 = [V4; 4];

// --- Guest functions still called by address. --------------------------------------------------

const TEX_MAN_UNLOCK_VRAM: u32 = 0x0036_7b60;
const BUILTIN_DELETE: u32 = 0x0031_7e50;
const EA_MEM_ALLOC_NAMED: u32 = 0x0031_7d70;
const GRAPHICS_MAN_CTOR: u32 = 0x0039_5288;
const DEFER_MAN_SET_SCISSOR: u32 = 0x0036_4b88;
const PS2_GRAPHICS_MAN_SET_SCISSOR_CLAMPED: u32 = 0x0037_6938;
const PS2_GRAPHICS_MAN_COPY_VIEW_STATE: u32 = 0x0039_50c0;
const PS2_GRAPHICS_MAN_UPDATE_VIEW_MATRICES: u32 = 0x0037_d968;
const GRID_MESH_CTOR: u32 = 0x0038_5138;
const GRAPHICS_MAN_TAG: u32 = 0x0049_2878;
const GRID_MESH_TAG: u32 = 0x0049_28d8;
const GRAPHICS_MAN_SIZE: u32 = 0x75e0;
const GRID_MESH_SIZE: u32 = 0x1cc;

// --- Guest data, fields and constants. ---------------------------------------------------------

/// `gp + 0x2a90`: `cGraphicsMan_TheGraphicsMan` (`D_004A5B80`).
const GP_GRAPHICS_MAN: u32 = 0x2a90;

/// `BoaderShadow` fields.
const SHADOW_COLOR_R: u32 = 0x0c;
const SHADOW_COLOR_G: u32 = 0x10;
const SHADOW_COLOR_B: u32 = 0x14;
const SHADOW_VERTEX_A: u32 = 0x90;
const SHADOW_VERTEX_B: u32 = 0xd0;
const SHADOW_TEXTURE: u32 = 0x170;
const SHADOW_SIZE: u32 = 0x174;
const SHADOW_FORMAT: u32 = 0x178;

/// `PS2GraphicsMan` fields.
const GM_VPTR: u32 = 0x10d8;
const GM_VIEW_DEPTH: u32 = 0x10dc;
const GM_CAMERA: u32 = 0x13e4;
const GM_DEFER: u32 = 0x18f0;
const GM_TEX_MAN: u32 = 0x18f4;
const GM_WORLD: u32 = 0x5780;
const GM_VIEW: u32 = 0x57c0;
const GM_WORLD_VIEW: u32 = 0x5800;
const GM_GUARD_SCALE: u32 = 0x5840;
const GM_GUARD_OFFSET: u32 = 0x5850;
const GM_SCREEN_OFFSET: u32 = 0x5858;
const GM_VIEW_PROJ: u32 = 0x5860;
const GM_WORLD_CLIP: u32 = 0x58a0;
const GM_SCREEN_SCALE: u32 = 0x58e0;
const GM_F58E8: u32 = 0x58e8;
const GM_SCREEN_OFFSET4: u32 = 0x58f0;
const GM_F58F8: u32 = 0x58f8;
const GM_SCISSOR: u32 = 0x5900;
const GM_F5908: u32 = 0x5908;
const GM_F590C: u32 = 0x590c;
const GM_F5910: u32 = 0x5910;
const GM_Q5920: u32 = 0x5920;
const GM_DISPLAY_MODES: u32 = 0x59cc;
const DISPLAY_MODE_STRIDE: u32 = 0xa4;
const GM_MODE: u32 = 0x5a40;
const GM_MATRICES_VALID: u32 = 0x6b90;
const GM_FOG_MODE: u32 = 0x6b94;
const GM_FOG_NEAR: u32 = 0x6b98;
const GM_FOG_FAR: u32 = 0x6b9c;
const GM_FOG_COLOR_A: u32 = 0x6ba0;
const GM_FOG_COLOR_B: u32 = 0x6ba4;
const GM_SCREEN_MATRIX: u32 = 0x6af0;
const GM_SCREEN_OFFSET4_A: u32 = 0x6b70;
const GM_SCREEN_OFFSET4_B: u32 = 0x6b80;
const GM_VIEWS: u32 = 0x6d20;
const VIEW_STRIDE: u32 = 0x230;
const GM_VIEW_FOV: u32 = 0x6d38;

/// `sPtView` fields.
const VW_NEAR: u32 = 0x10;
const VW_PARAM14: u32 = 0x14;
const VW_FOV: u32 = 0x18;
const VW_DEPTH: u32 = 0x1c;
const VW_F24: u32 = 0x24;
const VW_F28: u32 = 0x28;
const VW_F2C: u32 = 0x2c;
const VW_Q30: u32 = 0x30;
const VW_Q40: u32 = 0x40;
const VW_Q50: u32 = 0x50;
const VW_M60: u32 = 0x60;
const VW_MA0: u32 = 0xa0;
const VW_ME0: u32 = 0xe0;
const VW_M120: u32 = 0x120;
const VW_Q160: u32 = 0x160;
const VW_Q170: u32 = 0x170;
const VW_M180: u32 = 0x180;
const VW_M1C0: u32 = 0x1c0;
const VW_Q200: u32 = 0x200;
const VW_Q210: u32 = 0x210;
const VW_SCISSOR: u32 = 0x220;
const VW_KEY: u32 = 0x228;

/// Defer-manager scissor key at `defer + 0x68000 + 0x1cc4`.
const DEFER_KEY_BASE: u32 = 0x68000;
const DEFER_KEY: u32 = 0x1cc4;

/// `gp`-relative depth constants read by `PS2GraphicsMan_v27` (`lwc1 f2, gp - off`).
const GP_DEPTH_BIAS_DEFAULT: u32 = 0x279c;
const GP_DEPTH_BIAS_LARGE: u32 = 0x2798;

/// Display-mode / vtable slot offsets (`{ i16 delta; u16; u32 fn }`).
const GM_SLOT_ADD_LIGHT: u32 = 0x218;
const GM_SLOT_FREE_TEXTURE: u32 = 0x190;
const GM_SLOT_LOCK_TEXTURE: u32 = 0x1a0;
const GM_SLOT_SELECT_MATCHING: u32 = 0x3d0;
const GM_SLOT_FIND_DISPLAY_MODE: u32 = 0x3d8;
const GM_SLOT_SELECT_DISPLAY_MODE: u32 = 0x20;
const GM_SLOT_SCREEN_HEIGHT: u32 = 0x58;

/// `cPS2GridMesh` vtable at `mesh + 4`: slot 2 `IsValid` at `+0x10`, slot 1 dtor at `+0x8`.
const GRID_MESH_VT: u32 = 0x04;
const GRID_SLOT_IS_VALID: u32 = 0x10;
const GRID_SLOT_DTOR: u32 = 0x08;
const GRID_FLAG_INIT_RANGE: u32 = 0x4000_0000;

/// Float bit patterns.
const ONE_F32: u32 = 0x3f80_0000;
const THREE_QUARTERS_F32: u32 = 0x3f40_0000;
const EIGHTH_F32: u32 = 0x3e00_0000;
const MINUS_ONE_F32: u32 = 0xbf80_0000;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

#[inline]
fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

#[inline]
fn rd_fpu(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(rd32(c, a))
}

#[inline]
fn wr_fpu(c: &mut Cpu, a: u32, v: FpuF32) {
    wr32(c, a, v.0);
}

#[inline]
fn copy_q(c: &mut Cpu, from: u32, to: u32) {
    let q = c.bus.read128(from);
    c.bus.write128(to, q);
}

fn copy_mat(c: &mut Cpu, from: u32, to: u32) {
    let q0 = c.bus.read128(from);
    let q1 = c.bus.read128(from.wrapping_add(0x10));
    let q2 = c.bus.read128(from.wrapping_add(0x20));
    let q3 = c.bus.read128(from.wrapping_add(0x30));
    c.bus.write128(to, q0);
    c.bus.write128(to.wrapping_add(0x10), q1);
    c.bus.write128(to.wrapping_add(0x20), q2);
    c.bus.write128(to.wrapping_add(0x30), q3);
}

/// Run `f` in a scratch frame of `bytes` bytes below `sp`; `sp` is restored on success and left
/// lowered on unwind (the old prologue/epilogue).
fn with_frame<T>(c: &mut Cpu, bytes: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let old = c.g[SP][0];
    let frame = (old as u32).wrapping_sub(bytes);
    c.g[SP][0] = sx(frame);
    let r = f(c, frame);
    if r.is_ok() {
        c.g[SP][0] = old;
    }
    r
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

#[inline]
fn read_vec4(c: &mut Cpu, at: u32) -> V4 {
    let q = c.bus.read128(at);
    [
        VuF32(q as u32),
        VuF32((q >> 32) as u32),
        VuF32((q >> 64) as u32),
        VuF32((q >> 96) as u32),
    ]
}

fn read_mat(c: &mut Cpu, at: u32) -> Mat4 {
    [
        read_vec4(c, at),
        read_vec4(c, at.wrapping_add(0x10)),
        read_vec4(c, at.wrapping_add(0x20)),
        read_vec4(c, at.wrapping_add(0x30)),
    ]
}

/// The old VU0 `mula`/`madda`/`madda`/`madd` matrix-vector product.
fn mat_vec(m: &Mat4, v: V4) -> V4 {
    std::array::from_fn(|l| {
        let a0 = m[0][l] * v[0];
        let a1 = VuF32::madd(a0, m[1][l], v[1]);
        let a2 = VuF32::madd(a1, m[2][l], v[2]);
        VuF32::madd(a2, m[3][l], v[3])
    })
}

#[inline]
fn view_at(this: u32, index: u32) -> u32 {
    this.wrapping_add(index.wrapping_mul(VIEW_STRIDE))
        .wrapping_add(GM_VIEWS)
}

#[inline]
fn vtable_slot(c: &mut Cpu, vt: u32, slot: u32) -> (u64, u32) {
    let at = vt.wrapping_add(slot);
    let delta = c.lh(at) as u32;
    let target = c.lw(at.wrapping_add(4)) as u32;
    (sx(delta) as u64, target)
}

// --- BoaderShadow_Submit (0x00375890). ---------------------------------------------------------

/// `void BoaderShadow_Submit(Shadow* self)` (0x375890; `cPlayerShadow_AddShadow`): submit the
/// quad colour `(self+0xc, self+0x10, self+0x14, 1.0)` with the two vertices at `+0x90`/`+0xd0`
/// and the texture/flag word at `+0x170` through the graphics manager's slot 67 (`AddLight`).
pub fn boader_shadow_submit(c: &mut Cpu, this: u32) -> R<()> {
    with_frame(c, 0x20, |c, frame| {
        let gp = c.g[GP][0] as u32;
        let gfx = c.lw(gp.wrapping_add(GP_GRAPHICS_MAN)) as u32;
        let vt = c.lw(gfx.wrapping_add(GM_VPTR)) as u32;
        let r = rd32(c, this.wrapping_add(SHADOW_COLOR_R));
        let g = rd32(c, this.wrapping_add(SHADOW_COLOR_G));
        let b = rd32(c, this.wrapping_add(SHADOW_COLOR_B));
        let delta = c.lh(vt.wrapping_add(GM_SLOT_ADD_LIGHT)) as u32;
        wr32(c, frame, r);
        wr32(c, frame.wrapping_add(4), g);
        wr32(c, frame.wrapping_add(8), b);
        wr32(c, frame.wrapping_add(0xc), ONE_F32);
        let target = c.lw(vt.wrapping_add(GM_SLOT_ADD_LIGHT + 4)) as u32;
        let texture = c.lw(this.wrapping_add(SHADOW_TEXTURE));
        let a0 = sx(gfx.wrapping_add(delta)) as u64;
        let a1 = sx(frame) as u64;
        let a2 = sx(this.wrapping_add(SHADOW_VERTEX_A)) as u64;
        let a3 = sx(this.wrapping_add(SHADOW_VERTEX_B)) as u64;
        c.f[12] = ONE_F32;
        let _ = call_full(c, target, [a0, a1, a2, a3, texture, 0, 0, 0])?;
        Ok(())
    })
}

// --- BoaderShadow_ctor (0x003758f8). -----------------------------------------------------------

/// `BoaderShadow* BoaderShadow_ctor(BoaderShadow* s)` (0x3758f8): texture handle `-1`, size and
/// format `0x80`; returns `self` whole 64-bit.
pub fn boader_shadow_ctor(c: &mut Cpu, this: u64) -> u64 {
    let at = this as u32;
    c.sw(at.wrapping_add(SHADOW_TEXTURE), 0xffff_ffff);
    c.sw(at.wrapping_add(SHADOW_FORMAT), 0x80);
    c.sw(at.wrapping_add(SHADOW_SIZE), 0x80);
    this
}

// --- BoaderShadow_dtor (0x00375918). -----------------------------------------------------------

/// `void BoaderShadow_dtor(self, flags)` (0x375918): release a live texture through
/// `TexMan_UnlockVram` and the graphics manager's slot 50 (`FreeTexture`), then delete the
/// object when `flags & 1`.
pub fn boader_shadow_dtor(c: &mut Cpu, this: u64, flags: u64) -> R<()> {
    let at = this as u32;
    let handle = c.lw(at.wrapping_add(SHADOW_TEXTURE));
    if (handle as i64) >= 0 {
        let gp = c.g[GP][0] as u32;
        let mgr = c.lw(gp.wrapping_add(GP_GRAPHICS_MAN)) as u32;
        let tex_man = c.lw(mgr.wrapping_add(GM_TEX_MAN));
        let _ = gcall(c, TEX_MAN_UNLOCK_VRAM, [tex_man as u32, handle as u32])?;
        let mgr = c.lw(gp.wrapping_add(GP_GRAPHICS_MAN)) as u32;
        let handle = c.lw(at.wrapping_add(SHADOW_TEXTURE));
        let vt = c.lw(mgr.wrapping_add(GM_VPTR)) as u32;
        let (delta, target) = vtable_slot(c, vt, GM_SLOT_FREE_TEXTURE);
        let a0 = sx(mgr.wrapping_add(delta as u32)) as u64;
        let _ = call_full(c, target, [a0, handle, 0, 0, 0, 0, 0, 0])?;
        c.sw(at.wrapping_add(SHADOW_TEXTURE), 0xffff_ffff);
    }
    c.g[V0][0] = flags & 1;
    if flags & 1 != 0 {
        let _ = call_full(c, BUILTIN_DELETE, [this, 0, 0, 0, 0, 0, 0, 0])?;
    }
    Ok(())
}

// --- BoaderShadow_AllocTexture (0x00375990). ---------------------------------------------------

/// `void BoaderShadow_AllocTexture(BoaderShadow* self)` (0x375990): when the handle at `+0x170`
/// is negative, allocate it through the graphics manager's slot 52 (`LockTexture`, with the
/// stored size/format and `2`) and store the low word.
pub fn boader_shadow_alloc_texture(c: &mut Cpu, this: u32) -> R<()> {
    let handle = c.lw(this.wrapping_add(SHADOW_TEXTURE));
    if (handle as i64) >= 0 {
        c.g[V0][0] = handle;
        return Ok(());
    }
    let gp = c.g[GP][0] as u32;
    let mgr = c.lw(gp.wrapping_add(GP_GRAPHICS_MAN)) as u32;
    let size = c.lw(this.wrapping_add(SHADOW_SIZE));
    let vt = c.lw(mgr.wrapping_add(GM_VPTR)) as u32;
    let format = c.lw(this.wrapping_add(SHADOW_FORMAT));
    let (delta, target) = vtable_slot(c, vt, GM_SLOT_LOCK_TEXTURE);
    let a0 = sx(mgr.wrapping_add(delta as u32)) as u64;
    let result = call_full(c, target, [a0, size, format, 2, 0, 0, 0, 0])?;
    c.sw(this.wrapping_add(SHADOW_TEXTURE), result as u32 as u64);
    Ok(())
}

// --- DetailSystem_ctor (0x003759e8). -----------------------------------------------------------

/// `DetailSystem* DetailSystem_ctor(DetailSystem* s)` (0x3759e8): install vtable `0x493000` and
/// return `self` whole 64-bit.
pub fn detail_system_ctor(c: &mut Cpu, this: u64) -> u64 {
    c.sw(this as u32, 0x0049_3000);
    this
}

// --- PS2GraphicsMan_Create (0x00375a08). -------------------------------------------------------

/// `PS2GraphicsMan* PS2GraphicsMan_Create()` (0x375a08): allocate the `0x75e0`-byte manager with
/// its named tag and construct it; both results stay whole 64-bit.
pub fn ps2_graphics_man_create(c: &mut Cpu) -> R<u64> {
    let obj = call_full(
        c,
        EA_MEM_ALLOC_NAMED,
        [
            GRAPHICS_MAN_SIZE as u64,
            GRAPHICS_MAN_TAG as u64,
            0,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;
    call_full(c, GRAPHICS_MAN_CTOR, [obj, 0, 0, 0, 0, 0, 0, 0])
}

// --- PS2GraphicsMan_SelectMatchingDisplayMode (0x00376468). -----------------------------------

/// `void* PS2GraphicsMan_SelectMatchingDisplayMode(self, w, h, bpp, ...)` (0x376468): call the
/// manager's slot 123 (`FindDisplayMode`) forwarding the incoming argument lanes whole; when it
/// answers a nonnegative index, call slot 4 (`SelectDisplayMode(self, idx)`) and return its whole
/// result, else 0.
pub fn ps2_graphics_man_select_matching_display_mode(
    c: &mut Cpu,
    this: u32,
    a1: u64,
    a2: u64,
    a3: u64,
    t0: u64,
    t1: u64,
    t2: u64,
) -> R<u64> {
    let vt = c.lw(this.wrapping_add(GM_VPTR)) as u32;
    let (delta, target) = vtable_slot(c, vt, GM_SLOT_FIND_DISPLAY_MODE);
    let a0 = sx(this.wrapping_add(delta as u32)) as u64;
    let found = call_full(c, target, [a0, a1, a2, a3, t0, t1, t2, 0])?;
    if (found as i64) < 0 {
        return Ok(0);
    }
    let vt = c.lw(this.wrapping_add(GM_VPTR)) as u32;
    let (delta, target) = vtable_slot(c, vt, GM_SLOT_SELECT_DISPLAY_MODE);
    let a0 = sx(this.wrapping_add(delta as u32)) as u64;
    call_full(c, target, [a0, found, 0, 0, 0, 0, 0, 0])
}

// --- PS2GraphicsMan_GetDisplayModeInfo (0x00376560). -------------------------------------------

/// `DisplayMode* PS2GraphicsMan_GetDisplayModeInfo(self, idx)` (0x376560): the display-mode
/// record at `table + idx * 0xa4` (sign-extended pointer).
pub fn ps2_graphics_man_get_display_mode_info(c: &mut Cpu, this: u32, idx: u32) -> u64 {
    let table = c.lw(this.wrapping_add(GM_DISPLAY_MODES)) as u32;
    let offset = idx.wrapping_mul(DISPLAY_MODE_STRIDE);
    sx(table.wrapping_add(offset)) as u64
}

// --- PS2GraphicsMan_SetDefaultDisplayMode (0x00376578). ----------------------------------------

/// `int PS2GraphicsMan_SetDefaultDisplayMode(self, mode)` (0x376578): call slot 122
/// (`SelectMatchingDisplayMode`) with the default `0x200 x 0x1c0 x 0x18` display layout,
/// `t0 = 0x20`, `t1 = 0x18` and `t2 = mode`; its whole `v0` stays as the return value.
pub fn ps2_graphics_man_set_default_display_mode(c: &mut Cpu, this: u32, mode: u64) -> R<()> {
    let vt = c.lw(this.wrapping_add(GM_VPTR)) as u32;
    let (delta, target) = vtable_slot(c, vt, GM_SLOT_SELECT_MATCHING);
    let a0 = sx(this.wrapping_add(delta as u32)) as u64;
    let _ = call_full(c, target, [a0, 0x200, 0x1c0, 0x18, 0x20, 0x18, mode, 0])?;
    Ok(())
}

// --- PS2GraphicsMan_PushView (0x003765b8). ----------------------------------------------------

/// `void PS2GraphicsMan_PushView(PS2GraphicsMan* g)` (0x3765b8): save the current view state into
/// `views[curView]`, increment the index and copy that view state into the new view through
/// `PS2GraphicsMan_CopyViewState(newView, oldView)`.
pub fn ps2_graphics_man_push_view(c: &mut Cpu, this: u32) -> R<()> {
    let cur = c.lw(this.wrapping_add(GM_VIEW_DEPTH)) as u32;
    let view = view_at(this, cur);

    // The old body copies the unaligned 8-byte scissor first (ldl/ldr -> sdl/sdr).
    let sc = unaligned_load64(c, this.wrapping_add(GM_SCISSOR));
    unaligned_store64(c, view.wrapping_add(VW_SCISSOR), sc);
    let defer = c.lw(this.wrapping_add(GM_DEFER)) as u32;
    let key = c.lw(defer.wrapping_add(DEFER_KEY_BASE).wrapping_add(DEFER_KEY));
    c.sw(view.wrapping_add(VW_KEY), key);
    let f24 = rd32(c, this.wrapping_add(GM_F590C));
    wr32(c, view.wrapping_add(VW_F24), f24);
    let f28 = rd32(c, this.wrapping_add(GM_F5908));
    wr32(c, view.wrapping_add(VW_F28), f28);
    copy_mat(
        c,
        this.wrapping_add(GM_SCREEN_MATRIX),
        view.wrapping_add(VW_M60),
    );
    copy_q(
        c,
        this.wrapping_add(GM_SCREEN_OFFSET4_A),
        view.wrapping_add(VW_Q30),
    );
    copy_q(
        c,
        this.wrapping_add(GM_SCREEN_OFFSET4_B),
        view.wrapping_add(VW_Q40),
    );
    copy_mat(c, this.wrapping_add(GM_WORLD), view.wrapping_add(VW_MA0));
    copy_mat(c, this.wrapping_add(GM_VIEW), view.wrapping_add(VW_ME0));
    copy_mat(
        c,
        this.wrapping_add(GM_WORLD_VIEW),
        view.wrapping_add(VW_M120),
    );
    copy_q(
        c,
        this.wrapping_add(GM_GUARD_SCALE),
        view.wrapping_add(VW_Q160),
    );
    copy_q(
        c,
        this.wrapping_add(GM_GUARD_OFFSET),
        view.wrapping_add(VW_Q170),
    );
    copy_mat(
        c,
        this.wrapping_add(GM_VIEW_PROJ),
        view.wrapping_add(VW_M180),
    );
    copy_mat(
        c,
        this.wrapping_add(GM_WORLD_CLIP),
        view.wrapping_add(VW_M1C0),
    );
    copy_q(
        c,
        this.wrapping_add(GM_SCREEN_SCALE),
        view.wrapping_add(VW_Q200),
    );
    copy_q(
        c,
        this.wrapping_add(GM_SCREEN_OFFSET4),
        view.wrapping_add(VW_Q210),
    );
    let f2c = rd32(c, this.wrapping_add(GM_F5910));
    wr32(c, view.wrapping_add(VW_F2C), f2c);
    copy_q(c, this.wrapping_add(GM_Q5920), view.wrapping_add(VW_Q50));

    let cur_now = c.lw(this.wrapping_add(GM_VIEW_DEPTH)) as u32;
    let new_cur = cur_now.wrapping_add(1);
    let new_offset = new_cur.wrapping_mul(VIEW_STRIDE);
    c.sw(this.wrapping_add(GM_VIEW_DEPTH), new_cur as u64);
    let new_view = this.wrapping_add(new_offset).wrapping_add(GM_VIEWS);
    call_full(
        c,
        PS2_GRAPHICS_MAN_COPY_VIEW_STATE,
        [sx(new_view) as u64, sx(view) as u64, 0, 0, 0, 0, 0, 0],
    )?;
    Ok(())
}

// --- PS2GraphicsMan_PopView (0x00376768). -----------------------------------------------------

/// `void PS2GraphicsMan_PopView(PS2GraphicsMan* g)` (0x376768): decrement the view index, restore
/// the saved view state from `views[curView]`, restore the scissor (through `DeferMan_SetScissor`
/// when the saved key is `-1`, else directly into the defer key word) and clear the matrices
/// valid flag.
pub fn ps2_graphics_man_pop_view(c: &mut Cpu, this: u32) -> R<()> {
    let cur = c.lw(this.wrapping_add(GM_VIEW_DEPTH)) as u32;
    let new_cur = cur.wrapping_sub(1);
    let new_offset = new_cur.wrapping_mul(VIEW_STRIDE);
    c.sw(this.wrapping_add(GM_VIEW_DEPTH), new_cur as u64);
    let view = this.wrapping_add(new_offset).wrapping_add(GM_VIEWS);

    let sc = unaligned_load64(c, view.wrapping_add(VW_SCISSOR));
    unaligned_store64(c, this.wrapping_add(GM_SCISSOR), sc);
    let key = c.lw(view.wrapping_add(VW_KEY));
    let scissor = sx(this.wrapping_add(GM_SCISSOR)) as u64;
    if key == 0xffff_ffff_ffff_ffff {
        let defer = c.lw(this.wrapping_add(GM_DEFER));
        let _ = call_full(c, DEFER_MAN_SET_SCISSOR, [defer, scissor, 0, 0, 0, 0, 0, 0])?;
    } else {
        let defer = c.lw(this.wrapping_add(GM_DEFER)) as u32;
        c.sw(
            defer.wrapping_add(DEFER_KEY_BASE).wrapping_add(DEFER_KEY),
            key as u32 as u64,
        );
    }
    let f24 = rd32(c, view.wrapping_add(VW_F24));
    wr32(c, this.wrapping_add(GM_F590C), f24);
    let f28 = rd32(c, view.wrapping_add(VW_F28));
    wr32(c, this.wrapping_add(GM_F5908), f28);
    copy_mat(
        c,
        view.wrapping_add(VW_M60),
        this.wrapping_add(GM_SCREEN_MATRIX),
    );
    copy_q(
        c,
        view.wrapping_add(VW_Q30),
        this.wrapping_add(GM_SCREEN_OFFSET4_A),
    );
    copy_q(
        c,
        view.wrapping_add(VW_Q40),
        this.wrapping_add(GM_SCREEN_OFFSET4_B),
    );
    copy_mat(c, view.wrapping_add(VW_MA0), this.wrapping_add(GM_WORLD));
    copy_mat(c, view.wrapping_add(VW_ME0), this.wrapping_add(GM_VIEW));
    copy_mat(
        c,
        view.wrapping_add(VW_M120),
        this.wrapping_add(GM_WORLD_VIEW),
    );
    copy_q(
        c,
        view.wrapping_add(VW_Q160),
        this.wrapping_add(GM_GUARD_SCALE),
    );
    copy_q(
        c,
        view.wrapping_add(VW_Q170),
        this.wrapping_add(GM_GUARD_OFFSET),
    );
    copy_mat(
        c,
        view.wrapping_add(VW_M180),
        this.wrapping_add(GM_VIEW_PROJ),
    );
    copy_mat(
        c,
        view.wrapping_add(VW_M1C0),
        this.wrapping_add(GM_WORLD_CLIP),
    );
    copy_q(
        c,
        view.wrapping_add(VW_Q200),
        this.wrapping_add(GM_SCREEN_SCALE),
    );
    copy_q(
        c,
        view.wrapping_add(VW_Q210),
        this.wrapping_add(GM_SCREEN_OFFSET4),
    );
    let f2c = rd32(c, view.wrapping_add(VW_F2C));
    wr32(c, this.wrapping_add(GM_F5910), f2c);
    let q50 = c.bus.read128(view.wrapping_add(VW_Q50));
    wr32(c, this.wrapping_add(GM_MATRICES_VALID), 0);
    c.bus.write128(this.wrapping_add(GM_Q5920), q50);
    Ok(())
}

// --- PS2GraphicsMan_SetViewport (0x00376a70). --------------------------------------------------

/// `void PS2GraphicsMan_SetViewport(g, x, y, w, h)` (0x376a70): query the display height through
/// slot 11, clamp `y`/`h` by `clampTop`/`clampBottom` when the clamp/fog mode is 0..2, store the
/// rectangle in `views[curView]`, then call `PS2GraphicsMan_SetScissorClamped` (forwarding the
/// incoming `a2`, `a3`, `t0` lanes as the old body does) and `DeferMan_SetScissor`.
pub fn ps2_graphics_man_set_viewport(
    c: &mut Cpu,
    this_full: u64,
    a1_full: u64,
    a2_full: u64,
    a3_full: u64,
    t0_full: u64,
    x: FpuF32,
    mut y: FpuF32,
    w: FpuF32,
    mut h: FpuF32,
) -> R<()> {
    let this = this_full as u32;
    let vt = c.lw(this.wrapping_add(GM_VPTR)) as u32;
    let (delta, target) = vtable_slot(c, vt, GM_SLOT_SCREEN_HEIGHT);
    let a0 = sx(this.wrapping_add(delta as u32)) as u64;
    let height = call_full(c, target, [a0, a1_full, a2_full, a3_full, 0, 0, 0, 0])?;
    let fh = FpuF32::from_i32(height as u32 as i32);
    let mode = c.lw(this.wrapping_add(GM_FOG_MODE)) as i64;
    if (0..3).contains(&mode) {
        let top = rd_fpu(c, this.wrapping_add(GM_FOG_NEAR)) * fh;
        if y.lt(top) {
            y = top;
        }
        let bottom = rd_fpu(c, this.wrapping_add(GM_FOG_FAR)) * fh;
        if bottom.lt(h) {
            h = bottom;
        }
    }
    let cur = c.lw(this.wrapping_add(GM_VIEW_DEPTH)) as u32;
    let view = view_at(this, cur);
    c.f[12] = x.0;
    c.f[13] = y.0;
    c.f[14] = w.0;
    c.f[15] = h.0;
    wr_fpu(c, view, x);
    let cur = c.lw(this.wrapping_add(GM_VIEW_DEPTH)) as u32;
    let view = view_at(this, cur);
    wr_fpu(c, view.wrapping_add(4), y);
    let cur = c.lw(this.wrapping_add(GM_VIEW_DEPTH)) as u32;
    let view = view_at(this, cur);
    wr_fpu(c, view.wrapping_add(8), w);
    let cur = c.lw(this.wrapping_add(GM_VIEW_DEPTH)) as u32;
    let view = view_at(this, cur);
    wr_fpu(c, view.wrapping_add(0xc), h);
    let _ = call_full(
        c,
        PS2_GRAPHICS_MAN_SET_SCISSOR_CLAMPED,
        [this_full, 0x230, a2_full, a3_full, t0_full, 0, 0, 0],
    )?;
    let defer = c.lw(this.wrapping_add(GM_DEFER));
    let scissor = sx(this.wrapping_add(GM_SCISSOR)) as u64;
    let _ = call_full(c, DEFER_MAN_SET_SCISSOR, [defer, scissor, 0, 0, 0, 0, 0, 0])?;
    Ok(())
}

// --- PS2GraphicsMan_GetViewport (0x00376b90). -------------------------------------------------

/// Core of `PS2GraphicsMan_GetViewport`: display mode `gm+0x10dc`'s four viewport floats
/// (x, y, z, w) converted to signed integers and back to floats.
pub fn ps2_graphics_man_get_viewport_value(c: &mut Cpu, this: u32) -> [FpuF32; 4] {
    let mode = c.lw(this.wrapping_add(GM_VIEW_DEPTH)) as u32;
    let vp = view_at(this, mode);
    let w = rd32(c, vp.wrapping_add(0xc));
    let x = rd32(c, vp);
    let y = rd32(c, vp.wrapping_add(4));
    let z = rd32(c, vp.wrapping_add(8));
    [x, y, z, w].map(|v| FpuF32::from_i32(FpuF32(v).to_i32()))
}

/// `void* PS2GraphicsMan_GetViewport(out, gm)` (0x376b90): store the viewport core's four floats
/// into `out`; returns `out` whole.
pub fn ps2_graphics_man_get_viewport(c: &mut Cpu, out_full: u64, this: u32) -> u64 {
    let out = out_full as u32;
    let [xf, yf, zf, wf] = ps2_graphics_man_get_viewport_value(c, this);
    wr32(c, out, xf.0);
    wr32(c, out.wrapping_add(4), yf.0);
    wr32(c, out.wrapping_add(8), zf.0);
    wr32(c, out.wrapping_add(0xc), wf.0);
    out_full
}

// --- PS2GraphicsMan_GetFov (0x00376c10). -------------------------------------------------------

/// `float PS2GraphicsMan_GetFov(gm)` (0x376c10): the field of view at `view[curView]+0x18`.
pub fn ps2_graphics_man_get_fov(c: &mut Cpu, this: u32) -> FpuF32 {
    let mode = c.lw(this.wrapping_add(GM_VIEW_DEPTH)) as u32;
    let ptr = this.wrapping_add(mode.wrapping_mul(VIEW_STRIDE));
    rd_fpu(c, ptr.wrapping_add(GM_VIEW_FOV))
}

// --- PS2GraphicsMan_GetNearFarAspect (0x00376c28). ----------------------------------------------

/// `void PS2GraphicsMan_GetNearFarAspect(gm, a, b, c)` (0x376c28): write the three view-record
/// floats at `+0x18`, `+0x10` and `+0x14` to `a`, `b`, `c` in that order.
pub fn ps2_graphics_man_get_near_far_aspect(
    c: &mut Cpu,
    this: u32,
    out_a: u32,
    out_b: u32,
    out_c: u32,
) {
    let mode = c.lw(this.wrapping_add(GM_VIEW_DEPTH)) as u32;
    let rp = view_at(this, mode);
    let a = rd32(c, rp.wrapping_add(VW_FOV));
    wr32(c, out_a, a);
    let b = rd32(c, rp.wrapping_add(VW_NEAR));
    wr32(c, out_b, b);
    let d = rd32(c, rp.wrapping_add(VW_PARAM14));
    wr32(c, out_c, d);
}

// --- PS2GraphicsMan_v27 (0x00377278). ---------------------------------------------------------

/// `void PS2GraphicsMan_v27(g, pos, dist)` (0x377278): project `pos` and
/// `pos + dist * cameraDirection` through the world-to-clip matrix, derive the view depth
/// `(z1/w1 - z0/w0) * gm+0x58e8` when both ratios lie in `[-1, 1]`, and when it differs from the
/// saved view depth store `k + depth` (k from `gp - 0x279c`, or `gp - 0x2798` in mode `0x31`) into
/// `gm+0x58f8`/`gm+0x5858` and clear the matrices-valid flag.
pub fn ps2_graphics_man_v27(c: &mut Cpu, this_full: u64, pos: u32, dist: FpuF32) -> R<()> {
    let this = this_full as u32;
    let gp = c.g[GP][0] as u32;
    let cur = c.lw(this.wrapping_add(GM_VIEW_DEPTH)) as u32;
    let view = view_at(this, cur);
    let valid = c.lw(this.wrapping_add(GM_MATRICES_VALID));
    if valid == 0 {
        let _ = call_full(
            c,
            PS2_GRAPHICS_MAN_UPDATE_VIEW_MATRICES,
            [this_full, 0, 0, 0, 0, 0, 0, 0],
        )?;
    }

    let depth;
    if dist.eq_s(FpuF32::ZERO) {
        depth = FpuF32::ZERO;
    } else {
        let cam = c.lw(this.wrapping_add(GM_CAMERA)) as u32;
        // The camera direction: f2 = camera+0x28, f0 = camera+0x8, f1 = camera+0x18; the
        // vector's w lane is f3 = 0.0, while f4 = -1.0 is the depth range bound.
        let cam_z = rd32(c, cam.wrapping_add(0x28));
        let cam_x = rd32(c, cam.wrapping_add(0x8));
        let cam_y = rd32(c, cam.wrapping_add(0x18));
        let dir = [VuF32(cam_x), VuF32(cam_y), VuF32(cam_z), VuF32::ZERO];

        let p0 = read_vec4(c, pos);
        let rows = read_mat(c, this.wrapping_add(GM_WORLD_CLIP));
        let proj0 = mat_vec(&rows, p0);

        let scale = VuF32(dist.0);
        let scaled = [
            dir[0] * scale,
            dir[1] * scale,
            dir[2] * scale,
            dir[3] * scale,
        ];
        let p1 = read_vec4(c, pos);
        let p2 = [
            p1[0] + scaled[0],
            p1[1] + scaled[1],
            p1[2] + scaled[2],
            p1[3] + scaled[3],
        ];
        let rows2 = read_mat(c, this.wrapping_add(GM_WORLD_CLIP));
        let proj1 = mat_vec(&rows2, p2);

        let f2 = FpuF32(proj0[2].0).div(FpuF32(proj0[3].0));
        let f1 = FpuF32(proj1[2].0).div(FpuF32(proj1[3].0));
        let minus_one = FpuF32(MINUS_ONE_F32);
        let one = FpuF32::ONE;
        depth = if minus_one.le(f2) && f2.le(one) && minus_one.le(f1) && f1.le(one) {
            let s = rd_fpu(c, this.wrapping_add(GM_F58E8));
            s * (f1 - f2)
        } else {
            FpuF32::ZERO
        };
    }

    let saved = rd_fpu(c, view.wrapping_add(VW_DEPTH));
    if !depth.eq_s(saved) {
        wr_fpu(c, view.wrapping_add(VW_DEPTH), depth);
        let mut k = FpuF32(rd32(c, gp.wrapping_sub(GP_DEPTH_BIAS_DEFAULT)));
        if rd32(c, this.wrapping_add(GM_MODE)) == 0x31 {
            k = FpuF32(rd32(c, gp.wrapping_sub(GP_DEPTH_BIAS_LARGE)));
        }
        let value = k + depth;
        wr_fpu(c, this.wrapping_add(GM_F58F8), value);
        let depth_again = rd_fpu(c, view.wrapping_add(VW_DEPTH));
        wr32(c, this.wrapping_add(GM_MATRICES_VALID), 0);
        let value2 = k + depth_again;
        wr_fpu(c, this.wrapping_add(GM_SCREEN_OFFSET), value2);
    }
    Ok(())
}

// --- PS2GraphicsMan_SetFogMode (0x00377950). --------------------------------------------------

/// `void PS2GraphicsMan_SetFogMode(gm, mode)` (0x377950): store the fog mode and set the three
/// fog colour scales/offsets for modes 0, 1 and 2 (the whole 64-bit mode picks the branch).
pub fn ps2_graphics_man_set_fog_mode(c: &mut Cpu, this: u32, mode: u64) {
    c.sw(this.wrapping_add(GM_FOG_MODE), mode);
    if mode == 1 {
        let a = FpuF32(THREE_QUARTERS_F32);
        let b = FpuF32(EIGHTH_F32);
        wr_fpu(c, this.wrapping_add(GM_FOG_COLOR_B), a);
        wr_fpu(c, this.wrapping_add(GM_FOG_NEAR), b);
        wr_fpu(c, this.wrapping_add(GM_FOG_FAR), a);
        wr_fpu(c, this.wrapping_add(GM_FOG_COLOR_A), a);
        return;
    }
    if (mode as i64) < 2 {
        if mode == 0 {
            c.sw(this.wrapping_add(GM_FOG_NEAR), 0);
            let one = FpuF32(ONE_F32);
            wr_fpu(c, this.wrapping_add(GM_FOG_COLOR_B), one);
            wr_fpu(c, this.wrapping_add(GM_FOG_FAR), one);
            wr_fpu(c, this.wrapping_add(GM_FOG_COLOR_A), one);
        }
        return;
    }
    if mode == 2 {
        let one = FpuF32(ONE_F32);
        let a = FpuF32(THREE_QUARTERS_F32);
        wr_fpu(c, this.wrapping_add(GM_FOG_COLOR_B), one);
        wr_fpu(c, this.wrapping_add(GM_FOG_COLOR_A), a);
        c.sw(this.wrapping_add(GM_FOG_NEAR), 0);
        wr_fpu(c, this.wrapping_add(GM_FOG_FAR), one);
    }
}

// --- PS2GraphicsMan_SetFogParams (0x003779e0). ------------------------------------------------

/// `void PS2GraphicsMan_SetFogParams(gm, src)` (0x3779e0): copy the 20-byte fog record from
/// `src` to `gm+0x6b94` (two unaligned 8-byte pairs and one word), reading all before storing.
pub fn ps2_graphics_man_set_fog_params(c: &mut Cpu, this: u32, src: u32) {
    let lo = unaligned_load64(c, src);
    let hi = unaligned_load64(c, src.wrapping_add(8));
    let word = c.lw(src.wrapping_add(0x10)) as u32;
    let dst = this.wrapping_add(GM_FOG_MODE);
    unaligned_store64(c, dst, lo);
    unaligned_store64(c, dst.wrapping_add(8), hi);
    c.sw(dst.wrapping_add(0x10), word as u64);
}

// --- PS2GraphicsMan_CreateGridMesh (0x0037a540). ----------------------------------------------

/// `cPS2GridMesh* PS2GraphicsMan_CreateGridMesh(self, a1, a2, flags)` (0x37a540): allocate and
/// construct the grid mesh; when `flags & 0x40000000` is set, check `IsValid` (slot 2) and, if it
/// is false, call the slot-1 destructor with flag `3` and return 0.
pub fn ps2_graphics_man_create_grid_mesh(
    c: &mut Cpu,
    self_full: u64,
    a1: u64,
    a2: u64,
    flags: u64,
) -> R<u64> {
    let obj = call_full(
        c,
        EA_MEM_ALLOC_NAMED,
        [
            GRID_MESH_SIZE as u64,
            GRID_MESH_TAG as u64,
            flags,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;
    let e = call_full(c, GRID_MESH_CTOR, [obj, a1, a2, self_full, flags, 0, 0, 0])?;
    if flags & GRID_FLAG_INIT_RANGE as u64 == 0 {
        return Ok(e);
    }
    if e == 0 {
        return Ok(0);
    }
    let e32 = e as u32;
    let vt = c.lw(e32.wrapping_add(GRID_MESH_VT)) as u32;
    let (delta, target) = vtable_slot(c, vt, GRID_SLOT_IS_VALID);
    let a0 = sx(e32.wrapping_add(delta as u32)) as u64;
    let valid = call_full(c, target, [a0, 0, 0, 0, 0, 0, 0, 0])?;
    if valid != 0 {
        return Ok(e);
    }
    let vt = c.lw(e32.wrapping_add(GRID_MESH_VT)) as u32;
    let (delta, target) = vtable_slot(c, vt, GRID_SLOT_DTOR);
    let a0 = sx(e32.wrapping_add(delta as u32)) as u64;
    let _ = call_full(c, target, [a0, 3, 0, 0, 0, 0, 0, 0])?;
    Ok(0)
}

// --- Unaligned 64-bit pair helpers. ------------------------------------------------------------

/// `ldl rt, a+7; ldr rt, a` for any alignment (high aligned block first, then low).
fn unaligned_load64(c: &mut Cpu, a: u32) -> u64 {
    let hi = c.bus.read64(a.wrapping_add(7) & !7);
    let lo = c.bus.read64(a & !7);
    let s = a & 7;
    if s == 0 {
        lo
    } else {
        (lo >> (s * 8)) | (hi << ((8 - s) * 8))
    }
}

/// `sdl rt, a+7; sdr rt, a` for any alignment (high read-modify-write first, then low).
fn unaligned_store64(c: &mut Cpu, a: u32, v: u64) {
    let hi_at = a.wrapping_add(7);
    let s = hi_at & 7;
    let mem = c.bus.read64(hi_at & !7);
    let keep = if s == 7 { 0 } else { u64::MAX << ((s + 1) * 8) };
    c.bus
        .write64(hi_at & !7, (mem & keep) | (v >> (56 - s * 8)));
    let s = a & 7;
    let mem = c.bus.read64(a & !7);
    let keep = if s == 0 { 0 } else { u64::MAX >> ((8 - s) * 8) };
    c.bus.write64(a & !7, (mem & keep) | (v << (s * 8)));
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

fn a_boader_shadow_submit(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = boader_shadow_submit(c, arg(c, 0));
    done_void(c, ra, r);
}

fn a_boader_shadow_ctor(c: &mut Cpu) {
    let v = boader_shadow_ctor(c, arg64(c, 0));
    c.g[V0][0] = v;
    ret(c);
}

fn a_boader_shadow_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = boader_shadow_dtor(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_boader_shadow_alloc_texture(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = boader_shadow_alloc_texture(c, arg(c, 0));
    done_void(c, ra, r);
}

fn a_detail_system_ctor(c: &mut Cpu) {
    let v = detail_system_ctor(c, arg64(c, 0));
    c.g[V0][0] = v;
    ret(c);
}

fn a_ps2_graphics_man_create(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ps2_graphics_man_create(c);
    done_u64(c, ra, r);
}

fn a_ps2_graphics_man_select_matching_display_mode(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ps2_graphics_man_select_matching_display_mode(
        c,
        arg(c, 0),
        arg64(c, 1),
        arg64(c, 2),
        arg64(c, 3),
        arg64(c, 4),
        arg64(c, 5),
        arg64(c, 6),
    );
    done_u64(c, ra, r);
}

fn a_ps2_graphics_man_get_display_mode_info(c: &mut Cpu) {
    let v = ps2_graphics_man_get_display_mode_info(c, arg(c, 0), arg(c, 1));
    c.g[V0][0] = v;
    ret(c);
}

fn a_ps2_graphics_man_set_default_display_mode(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ps2_graphics_man_set_default_display_mode(c, arg(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_ps2_graphics_man_push_view(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ps2_graphics_man_push_view(c, arg(c, 0));
    done_void(c, ra, r);
}

fn a_ps2_graphics_man_pop_view(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ps2_graphics_man_pop_view(c, arg(c, 0));
    done_void(c, ra, r);
}

fn a_ps2_graphics_man_set_viewport(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ps2_graphics_man_set_viewport(
        c,
        arg64(c, 0),
        arg64(c, 1),
        arg64(c, 2),
        arg64(c, 3),
        arg64(c, 4),
        FpuF32(c.f[12]),
        FpuF32(c.f[13]),
        FpuF32(c.f[14]),
        FpuF32(c.f[15]),
    );
    done_void(c, ra, r);
}

fn a_ps2_graphics_man_get_viewport(c: &mut Cpu) {
    let v = ps2_graphics_man_get_viewport(c, arg64(c, 0), arg(c, 1));
    c.g[V0][0] = v;
    ret(c);
}

fn a_ps2_graphics_man_get_fov(c: &mut Cpu) {
    let v = ps2_graphics_man_get_fov(c, arg(c, 0));
    c.f[0] = v.0;
    ret(c);
}

fn a_ps2_graphics_man_get_near_far_aspect(c: &mut Cpu) {
    ps2_graphics_man_get_near_far_aspect(c, arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3));
    ret(c);
}

fn a_ps2_graphics_man_v27(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ps2_graphics_man_v27(c, arg64(c, 0), arg(c, 1), FpuF32(c.f[12]));
    done_void(c, ra, r);
}

fn a_ps2_graphics_man_set_fog_mode(c: &mut Cpu) {
    ps2_graphics_man_set_fog_mode(c, arg(c, 0), arg64(c, 1));
    ret(c);
}

fn a_ps2_graphics_man_set_fog_params(c: &mut Cpu) {
    ps2_graphics_man_set_fog_params(c, arg(c, 0), arg(c, 1));
    ret(c);
}

fn a_ps2_graphics_man_create_grid_mesh(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r =
        ps2_graphics_man_create_grid_mesh(c, arg64(c, 0), arg64(c, 1), arg64(c, 2), arg64(c, 3));
    done_u64(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0037_5890, a_boader_shadow_submit, "BoaderShadow_Submit"),
    (0x0037_58f8, a_boader_shadow_ctor, "BoaderShadow_ctor"),
    (0x0037_5918, a_boader_shadow_dtor, "BoaderShadow_dtor"),
    (
        0x0037_5990,
        a_boader_shadow_alloc_texture,
        "BoaderShadow_AllocTexture",
    ),
    (0x0037_59e8, a_detail_system_ctor, "DetailSystem_ctor"),
    (
        0x0037_5a08,
        a_ps2_graphics_man_create,
        "PS2GraphicsMan_Create",
    ),
    (
        0x0037_6468,
        a_ps2_graphics_man_select_matching_display_mode,
        "PS2GraphicsMan_SelectMatchingDisplayMode",
    ),
    (
        0x0037_6560,
        a_ps2_graphics_man_get_display_mode_info,
        "PS2GraphicsMan_GetDisplayModeInfo",
    ),
    (
        0x0037_6578,
        a_ps2_graphics_man_set_default_display_mode,
        "PS2GraphicsMan_SetDefaultDisplayMode",
    ),
    (
        0x0037_65b8,
        a_ps2_graphics_man_push_view,
        "PS2GraphicsMan_PushView",
    ),
    (
        0x0037_6768,
        a_ps2_graphics_man_pop_view,
        "PS2GraphicsMan_PopView",
    ),
    (
        0x0037_6a70,
        a_ps2_graphics_man_set_viewport,
        "PS2GraphicsMan_SetViewport",
    ),
    (
        0x0037_6b90,
        a_ps2_graphics_man_get_viewport,
        "PS2GraphicsMan_GetViewport",
    ),
    (
        0x0037_6c10,
        a_ps2_graphics_man_get_fov,
        "PS2GraphicsMan_GetFov",
    ),
    (
        0x0037_6c28,
        a_ps2_graphics_man_get_near_far_aspect,
        "PS2GraphicsMan_GetNearFarAspect",
    ),
    (0x0037_7278, a_ps2_graphics_man_v27, "PS2GraphicsMan_v27"),
    (
        0x0037_7950,
        a_ps2_graphics_man_set_fog_mode,
        "PS2GraphicsMan_SetFogMode",
    ),
    (
        0x0037_79e0,
        a_ps2_graphics_man_set_fog_params,
        "PS2GraphicsMan_SetFogParams",
    ),
    (
        0x0037_a540,
        a_ps2_graphics_man_create_grid_mesh,
        "PS2GraphicsMan_CreateGridMesh",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{fill, Rng, DATA, GAME_GP, SP as TEST_SP};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, GP, RA, SP as SP_REG, T0, T1, T2, V0};
    use ssx3_ee_rt::cpu::sx;
    use std::ptr::addr_of_mut;

    /// This module's gate word and magic (`target/gate/native/n25/gates.tsv`).
    const GATE: u32 = DATA + 0x38c0;
    const MAGIC: u32 = 0x5e25_001d;

    /// Private fixture window: DATA+0xe0_0000 .. DATA+0xe4_0000.
    const F: u32 = DATA + 0xe0_0000;
    const CFG: u32 = F;
    const CFG_ALLOC_RET: u32 = CFG + 0x00;
    const CFG_ALLOC_UNWIND: u32 = CFG + 0x08;
    const CFG_CTOR_UNWIND: u32 = CFG + 0x0c;
    const CFG_LOCK_RET: u32 = CFG + 0x10;
    const CFG_LOCK_UNWIND: u32 = CFG + 0x18;
    const CFG_FIND_RET: u32 = CFG + 0x20;
    const CFG_FIND_UNWIND: u32 = CFG + 0x28;
    const CFG_SELECT_RET: u32 = CFG + 0x30;
    const CFG_SELECT_UNWIND: u32 = CFG + 0x38;
    const CFG_DEFER_UNWIND: u32 = CFG + 0x3c;
    const CFG_HEIGHT_RET: u32 = CFG + 0x40;
    const CFG_HEIGHT_UNWIND: u32 = CFG + 0x48;
    const CFG_SSC_UNWIND: u32 = CFG + 0x4c;
    const CFG_UPD_UNWIND: u32 = CFG + 0x50;
    const CFG_COPY_UNWIND: u32 = CFG + 0x54;
    const CFG_DTOR_UNWIND: u32 = CFG + 0x58;
    const CFG_VALID_RET: u32 = CFG + 0x60;
    const CFG_VALID_UNWIND: u32 = CFG + 0x68;
    const CFG_CTOR_RET: u32 = CFG + 0x70;
    const CFG_GRID_CTOR_UNWIND: u32 = CFG + 0x78;
    const CFG_TEX_UNWIND: u32 = CFG + 0x80;
    const CFG_FREE_UNWIND: u32 = CFG + 0x84;
    const CFG_DELETE_UNWIND: u32 = CFG + 0x88;
    const CFG_SMD_RET: u32 = CFG + 0x90;
    const CFG_SMD_UNWIND: u32 = CFG + 0x98;
    const CFG_ADD_UNWIND: u32 = CFG + 0x9c;
    const RESULT: u32 = F + 0x200;
    const LOG_T0: u32 = F + 0x800;
    const LOG_FIND: u32 = F + 0x820;
    const LOG_SMD: u32 = F + 0x840;
    const LOG_SSC: u32 = F + 0x860;
    const LOG_GRID_CTOR: u32 = F + 0x880;
    const VT: u32 = F + 0x4000;
    const OBJ: u32 = F + 0x10000;
    const OBJ2: u32 = F + 0x20000;
    const OBJ3: u32 = F + 0x30000;
    const KEY_FIELD: u32 = F + 0x1cc4;
    const UNWIND_PC: u32 = 0x00de_ad00;
    const UNWIND_MARKER: u64 = 0xdead_beef_0000_0000;

    fn unwind(c: &mut Cpu) {
        c.g[V0][0] = UNWIND_MARKER;
        c.pc = UNWIND_PC;
    }

    fn return_now(c: &mut Cpu) {
        c.pc = c.g[RA][0] as u32;
    }

    fn high64(r: &mut Rng) -> u64 {
        (r.next_u32() as u64) << 32
    }

    fn full64(r: &mut Rng) -> u64 {
        ((r.next_u32() as u64) << 32) | r.next_u32() as u64
    }

    // --- Gated fakes at the real virtual/direct callee implementations. ---------------------

    fn fake_add_light(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_add_light),
                ssx3_ee::s12::f_0037d758__generated,
            );
        }
        c.bus.write64(LOG_T0, c.g[T0][0]);
        if c.bus.read32(CFG + CFG_ADD_UNWIND) != 0 {
            unwind(c);
        } else {
            return_now(c);
        }
    }

    fn fake_ea_mem_alloc_named(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_ea_mem_alloc_named),
                ssx3_ee::s10::f_00317d70__generated,
            );
        }
        if c.bus.read32(CFG + CFG_ALLOC_UNWIND) != 0 {
            unwind(c);
        } else {
            c.g[V0][0] = c.bus.read64(CFG + CFG_ALLOC_RET);
            return_now(c);
        }
    }

    fn fake_graphics_man_ctor(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_graphics_man_ctor),
                ssx3_ee::s13::f_00395288__generated,
            );
        }
        if c.bus.read32(CFG + CFG_CTOR_UNWIND) != 0 {
            unwind(c);
        } else {
            c.g[V0][0] = c.g[A0][0];
            return_now(c);
        }
    }

    fn fake_tex_man_unlock_vram(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_tex_man_unlock_vram),
                ssx3_ee::s12::f_00367b60__generated,
            );
        }
        if c.bus.read32(CFG + CFG_TEX_UNWIND) != 0 {
            unwind(c);
        } else {
            return_now(c);
        }
    }

    fn fake_free_texture(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_free_texture),
                ssx3_ee::s12::f_0037cb50__generated,
            );
        }
        if c.bus.read32(CFG + CFG_FREE_UNWIND) != 0 {
            unwind(c);
        } else {
            return_now(c);
        }
    }

    fn fake_builtin_delete(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_builtin_delete),
                ssx3_ee::s10::f_00317e50__generated,
            );
        }
        if c.bus.read32(CFG + CFG_DELETE_UNWIND) != 0 {
            unwind(c);
        } else {
            return_now(c);
        }
    }

    fn fake_lock_texture(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_lock_texture),
                ssx3_ee::s12::f_0037d738__generated,
            );
        }
        if c.bus.read32(CFG + CFG_LOCK_UNWIND) != 0 {
            unwind(c);
        } else {
            c.g[V0][0] = c.bus.read64(CFG + CFG_LOCK_RET);
            return_now(c);
        }
    }

    fn fake_select_matching_display_mode(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_select_matching_display_mode),
                ssx3_ee::s12::f_00376468__generated,
            );
        }
        c.bus.write64(LOG_SMD, c.g[T0][0]);
        c.bus.write64(LOG_SMD + 8, c.g[T1][0]);
        c.bus.write64(LOG_SMD + 0x10, c.g[T2][0]);
        if c.bus.read32(CFG + CFG_SMD_UNWIND) != 0 {
            unwind(c);
        } else {
            c.g[V0][0] = c.bus.read64(CFG + CFG_SMD_RET);
            return_now(c);
        }
    }

    fn fake_find_display_mode(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_find_display_mode),
                ssx3_ee::s12::f_003762f8__generated,
            );
        }
        c.bus.write64(LOG_FIND, c.g[T0][0]);
        c.bus.write64(LOG_FIND + 8, c.g[T1][0]);
        c.bus.write64(LOG_FIND + 0x10, c.g[T2][0]);
        if c.bus.read32(CFG + CFG_FIND_UNWIND) != 0 {
            unwind(c);
        } else {
            c.g[V0][0] = c.bus.read64(CFG + CFG_FIND_RET);
            return_now(c);
        }
    }

    fn fake_select_display_mode(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_select_display_mode),
                ssx3_ee::s12::f_003764c0__generated,
            );
        }
        if c.bus.read32(CFG + CFG_SELECT_UNWIND) != 0 {
            unwind(c);
        } else {
            c.g[V0][0] = c.bus.read64(CFG + CFG_SELECT_RET);
            return_now(c);
        }
    }

    fn fake_get_screen_height(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_get_screen_height),
                ssx3_ee::s13::f_00395350__generated,
            );
        }
        if c.bus.read32(CFG + CFG_HEIGHT_UNWIND) != 0 {
            unwind(c);
        } else {
            c.g[V0][0] = c.bus.read64(CFG + CFG_HEIGHT_RET);
            return_now(c);
        }
    }

    fn fake_set_scissor_clamped(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_set_scissor_clamped),
                ssx3_ee::s12::f_00376938__generated,
            );
        }
        c.bus.write64(LOG_SSC, c.g[T0][0]);
        c.bus.write32(LOG_SSC + 8, c.f[12]);
        c.bus.write32(LOG_SSC + 0xc, c.f[13]);
        c.bus.write32(LOG_SSC + 0x10, c.f[14]);
        c.bus.write32(LOG_SSC + 0x14, c.f[15]);
        if c.bus.read32(CFG + CFG_SSC_UNWIND) != 0 {
            unwind(c);
        } else {
            return_now(c);
        }
    }

    fn fake_defer_man_set_scissor(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_defer_man_set_scissor),
                ssx3_ee::s12::f_00364b88__generated,
            );
        }
        if c.bus.read32(CFG + CFG_DEFER_UNWIND) != 0 {
            unwind(c);
        } else {
            return_now(c);
        }
    }

    fn fake_update_view_matrices(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_update_view_matrices),
                ssx3_ee::s12::f_0037d968__generated,
            );
        }
        if c.bus.read32(CFG + CFG_UPD_UNWIND) != 0 {
            unwind(c);
        } else {
            return_now(c);
        }
    }

    fn fake_copy_view_state(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_copy_view_state),
                ssx3_ee::s13::f_003950c0__generated,
            );
        }
        if c.bus.read32(CFG + CFG_COPY_UNWIND) != 0 {
            unwind(c);
        } else {
            return_now(c);
        }
    }

    fn fake_is_valid(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_is_valid),
                ssx3_ee::s13::f_00396108__generated,
            );
        }
        if c.bus.read32(CFG + CFG_VALID_UNWIND) != 0 {
            unwind(c);
        } else {
            c.g[V0][0] = c.bus.read64(CFG + CFG_VALID_RET);
            return_now(c);
        }
    }

    fn fake_grid_mesh_ctor(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_grid_mesh_ctor),
                ssx3_ee::s12::f_00385138__generated,
            );
        }
        c.bus.write64(LOG_GRID_CTOR, c.g[T0][0]);
        if c.bus.read32(CFG + CFG_GRID_CTOR_UNWIND) != 0 {
            unwind(c);
        } else {
            c.g[V0][0] = c.bus.read64(CFG + CFG_CTOR_RET);
            return_now(c);
        }
    }

    fn fake_grid_mesh_dtor(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_grid_mesh_dtor),
                ssx3_ee::s12::f_00385290__generated,
            );
        }
        if c.bus.read32(CFG + CFG_DTOR_UNWIND) != 0 {
            unwind(c);
        } else {
            return_now(c);
        }
    }

    fn arm() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_0037D758),
                fake_add_light,
                prev_cell(fake_add_light),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317D70),
                fake_ea_mem_alloc_named,
                prev_cell(fake_ea_mem_alloc_named),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E50),
                fake_builtin_delete,
                prev_cell(fake_builtin_delete),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_00367B60),
                fake_tex_man_unlock_vram,
                prev_cell(fake_tex_man_unlock_vram),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_00395288),
                fake_graphics_man_ctor,
                prev_cell(fake_graphics_man_ctor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_0037CB50),
                fake_free_texture,
                prev_cell(fake_free_texture),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_0037D738),
                fake_lock_texture,
                prev_cell(fake_lock_texture),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_00376468),
                fake_select_matching_display_mode,
                prev_cell(fake_select_matching_display_mode),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_003762F8),
                fake_find_display_mode,
                prev_cell(fake_find_display_mode),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_003764C0),
                fake_select_display_mode,
                prev_cell(fake_select_display_mode),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_00395350),
                fake_get_screen_height,
                prev_cell(fake_get_screen_height),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_00376938),
                fake_set_scissor_clamped,
                prev_cell(fake_set_scissor_clamped),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_00364B88),
                fake_defer_man_set_scissor,
                prev_cell(fake_defer_man_set_scissor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_0037D968),
                fake_update_view_matrices,
                prev_cell(fake_update_view_matrices),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003950C0),
                fake_copy_view_state,
                prev_cell(fake_copy_view_state),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_00396108),
                fake_is_valid,
                prev_cell(fake_is_valid),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_00385138),
                fake_grid_mesh_ctor,
                prev_cell(fake_grid_mesh_ctor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_00385290),
                fake_grid_mesh_dtor,
                prev_cell(fake_grid_mesh_dtor),
            );
        });
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.g[SP_REG][0] = sx(TEST_SP);
        for a in (TEST_SP - 0x1000..TEST_SP).step_by(4) {
            c.bus.write32(a, 0);
        }
        for a in (F..F + 0x1000).step_by(4) {
            c.bus.write32(a, 0);
        }
        c.bus.write32(GATE, MAGIC);
        c.g[GP][0] = GAME_GP as u64;
        arm();
        r
    }

    // --- BoaderShadow_Submit. ----------------------------------------------------------------
    // Branches: straight line (slot delta 0/positive/negative/0x8000 sign-extended, colour and
    // texture words varied, colour frame written, f12 = 1.0) and unwinding of the AddLight call.
    #[test]
    fn boader_shadow_submit_boundary() {
        fakes::boundary(
            ssx3_ee::s12::f_00375890__generated,
            a_boader_shadow_submit,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0037_5890);
                let gfx = OBJ;
                let shadow = OBJ2;
                fill(c, &mut r, gfx, 0x200 / 4);
                c.bus.write32(gfx + GM_VPTR, VT);
                let delta: i16 = match seed % 5 {
                    0 => 0,
                    1 => 8,
                    2 => -8,
                    3 => 0x7fff,
                    _ => i16::MIN,
                };
                c.bus.write16(VT + GM_SLOT_ADD_LIGHT, delta as u16);
                c.bus.write32(VT + GM_SLOT_ADD_LIGHT + 4, 0x0037_d758);
                fill(c, &mut r, shadow, 0x200 / 4);
                c.bus.write32(GAME_GP.wrapping_add(GP_GRAPHICS_MAN), gfx);
                c.bus.write32(CFG + CFG_ADD_UNWIND, (seed % 7 == 0) as u32);
                c.f[13] = r.edge_f32();
                c.g[A0][0] = sx(shadow) as u64;
            },
        );
    }

    // --- BoaderShadow_ctor. -------------------------------------------------------------------
    // Branches: none; stores -1/size/format and returns the whole incoming self.
    fn old_boader_shadow_ctor(c: &mut Cpu) {
        ssx3_ee::s12::f_003758f8__generated(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    fn new_boader_shadow_ctor(c: &mut Cpu) {
        a_boader_shadow_ctor(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    #[test]
    fn boader_shadow_ctor_boundary() {
        fakes::boundary_mapped(
            old_boader_shadow_ctor,
            new_boader_shadow_ctor,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0037_58f8);
                fill(c, &mut r, OBJ, 0x200 / 4);
                c.g[A0][0] = high64(&mut r) | OBJ as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- BoaderShadow_dtor. -------------------------------------------------------------------
    // Branches: negative/positive handle, odd/even flags, unwinding TexMan_UnlockVram,
    // FreeTexture and delete. Nonnegative handles call both the direct unlock and slot 50.
    #[test]
    fn boader_shadow_dtor_boundary() {
        fakes::boundary(
            ssx3_ee::s12::f_00375918__generated,
            a_boader_shadow_dtor,
            80,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0037_5918);
                let shadow = OBJ2;
                let gfx = OBJ;
                fill(c, &mut r, shadow, 0x200 / 4);
                fill(c, &mut r, gfx, 0x200 / 4);
                let handle: u32 = match seed % 6 {
                    0 => 0xffff_ffff,
                    1 => 0x8000_0000,
                    2 => 0,
                    3 => 5,
                    4 => 0x7fff_ffff,
                    _ => r.next_u32() & 0x7fff_ffff,
                };
                c.bus.write32(shadow + SHADOW_TEXTURE, handle);
                c.bus.write32(gfx + GM_VPTR, VT);
                c.bus.write32(gfx + GM_TEX_MAN, OBJ3);
                let delta: i16 = match seed % 5 {
                    0 => 0,
                    1 => 8,
                    2 => -8,
                    3 => 0x7fff,
                    _ => i16::MIN,
                };
                c.bus.write16(VT + GM_SLOT_FREE_TEXTURE, delta as u16);
                c.bus.write32(VT + GM_SLOT_FREE_TEXTURE + 4, 0x0037_cb50);
                c.bus.write32(GAME_GP.wrapping_add(GP_GRAPHICS_MAN), gfx);
                c.bus.write32(CFG + CFG_TEX_UNWIND, (seed % 11 == 0) as u32);
                c.bus
                    .write32(CFG + CFG_FREE_UNWIND, (seed % 13 == 0) as u32);
                c.bus
                    .write32(CFG + CFG_DELETE_UNWIND, (seed % 17 == 0) as u32);
                let flags = high64(&mut r) | ((seed % 4) as u64);
                c.g[A0][0] = high64(&mut r) | shadow as u64;
                c.g[A1][0] = flags;
            },
        );
    }

    // --- BoaderShadow_AllocTexture. -----------------------------------------------------------
    // Branches: handle already nonnegative (skip), negative handle (LockTexture call), varied
    // delta/size/format, whole lock result stored low and unwinding of the lock call.
    #[test]
    fn boader_shadow_alloc_texture_boundary() {
        fakes::boundary(
            ssx3_ee::s12::f_00375990__generated,
            a_boader_shadow_alloc_texture,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0037_5990);
                let gfx = OBJ;
                let shadow = OBJ2;
                fill(c, &mut r, gfx, 0x200 / 4);
                fill(c, &mut r, shadow, 0x200 / 4);
                let handle: u32 = match seed % 4 {
                    0 => 0xffff_ffff,
                    1 => 0x8000_0000,
                    2 => 0xffff_0000,
                    _ => 0x1234,
                };
                c.bus.write32(shadow + SHADOW_TEXTURE, handle);
                c.bus.write32(shadow + SHADOW_SIZE, r.next_u32());
                c.bus.write32(shadow + SHADOW_FORMAT, r.next_u32());
                c.bus.write32(gfx + GM_VPTR, VT);
                let delta: i16 = match seed % 5 {
                    0 => 0,
                    1 => 8,
                    2 => -8,
                    3 => 0x7fff,
                    _ => i16::MIN,
                };
                c.bus.write16(VT + GM_SLOT_LOCK_TEXTURE, delta as u16);
                c.bus.write32(VT + GM_SLOT_LOCK_TEXTURE + 4, 0x0037_d738);
                c.bus.write32(GAME_GP.wrapping_add(GP_GRAPHICS_MAN), gfx);
                c.bus.write64(CFG + CFG_LOCK_RET, full64(&mut r));
                c.bus.write32(CFG + CFG_LOCK_UNWIND, (seed % 9 == 0) as u32);
                c.g[A0][0] = sx(shadow) as u64;
            },
        );
    }

    // --- DetailSystem_ctor. -------------------------------------------------------------------
    // Branches: none; stores vtable 0x493000 and returns whole incoming self.
    fn old_detail_system_ctor(c: &mut Cpu) {
        ssx3_ee::s12::f_003759e8__generated(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    fn new_detail_system_ctor(c: &mut Cpu) {
        a_detail_system_ctor(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    #[test]
    fn detail_system_ctor_boundary() {
        fakes::boundary_mapped(
            old_detail_system_ctor,
            new_detail_system_ctor,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0037_59e8);
                fill(c, &mut r, OBJ, 0x40 / 4);
                c.g[A0][0] = high64(&mut r) | OBJ as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- PS2GraphicsMan_Create. --------------------------------------------------------------
    // Branches: allocation result and unwinding of either the allocator or the constructor;
    // whole 64-bit pointer returned into RESULT.
    fn old_ps2_graphics_man_create(c: &mut Cpu) {
        ssx3_ee::s12::f_00375a08__generated(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    fn new_ps2_graphics_man_create(c: &mut Cpu) {
        a_ps2_graphics_man_create(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    #[test]
    fn ps2_graphics_man_create_boundary() {
        fakes::boundary(
            old_ps2_graphics_man_create,
            new_ps2_graphics_man_create,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0037_5a08);
                c.bus.write64(CFG + CFG_ALLOC_RET, full64(&mut r));
                c.bus
                    .write32(CFG + CFG_ALLOC_UNWIND, (seed % 11 == 0) as u32);
                c.bus
                    .write32(CFG + CFG_CTOR_UNWIND, (seed % 13 == 0) as u32);
            },
        );
    }

    // --- PS2GraphicsMan_SelectMatchingDisplayMode. -------------------------------------------
    // Branches: slot 123 answer negative/zero/positive (whole 64-bit compare), second slot 4
    // call, both calls unwinding, whole argument forwarding of a1..a3/t0..t2 (journaled).
    fn old_select_matching(c: &mut Cpu) {
        ssx3_ee::s12::f_00376468__generated(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    fn new_select_matching(c: &mut Cpu) {
        a_ps2_graphics_man_select_matching_display_mode(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    #[test]
    fn ps2_graphics_man_select_matching_display_mode_boundary() {
        fakes::boundary(old_select_matching, new_select_matching, 96, &|c, seed| {
            let mut r = prepare(c, seed, 0x0037_6468);
            let this = OBJ;
            fill(c, &mut r, this, 0x200 / 4);
            c.bus.write32(this + GM_VPTR, VT);
            let delta1: i16 = match seed % 5 {
                0 => 0,
                1 => 8,
                2 => -8,
                3 => 0x7fff,
                _ => i16::MIN,
            };
            let delta2: i16 = match (seed / 2) % 5 {
                0 => 0,
                1 => -16,
                2 => 16,
                3 => 0x7fff,
                _ => i16::MIN,
            };
            c.bus.write16(VT + GM_SLOT_FIND_DISPLAY_MODE, delta1 as u16);
            c.bus
                .write32(VT + GM_SLOT_FIND_DISPLAY_MODE + 4, 0x0037_62f8);
            c.bus
                .write16(VT + GM_SLOT_SELECT_DISPLAY_MODE, delta2 as u16);
            c.bus
                .write32(VT + GM_SLOT_SELECT_DISPLAY_MODE + 4, 0x0037_64c0);
            let found = match seed % 6 {
                0 => 0xffff_ffff_ffff_ffff,
                1 => 0x8000_0000_0000_0000,
                2 => 0,
                3 => 1,
                4 => high64(&mut r) | 5,
                _ => full64(&mut r),
            };
            c.bus.write64(CFG + CFG_FIND_RET, found);
            c.bus
                .write32(CFG + CFG_FIND_UNWIND, (seed % 17 == 0) as u32);
            c.bus.write64(CFG + CFG_SELECT_RET, full64(&mut r));
            c.bus
                .write32(CFG + CFG_SELECT_UNWIND, (seed % 19 == 0) as u32);
            c.g[A0][0] = sx(this) as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
            c.g[T0][0] = full64(&mut r);
            c.g[T1][0] = full64(&mut r);
            c.g[T2][0] = full64(&mut r);
        });
    }

    // --- PS2GraphicsMan_GetDisplayModeInfo. ---------------------------------------------------
    // Branches: none; table pointer sign-extension, idx products including negative/large wrap.
    fn old_get_display_mode_info(c: &mut Cpu) {
        ssx3_ee::s12::f_00376560__generated(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    fn new_get_display_mode_info(c: &mut Cpu) {
        a_ps2_graphics_man_get_display_mode_info(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    #[test]
    fn ps2_graphics_man_get_display_mode_info_boundary() {
        fakes::boundary_mapped(
            old_get_display_mode_info,
            new_get_display_mode_info,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0037_6560);
                let this = OBJ;
                fill(c, &mut r, this, 0x6000 / 4);
                let table: u32 = match seed % 4 {
                    0 => OBJ2,
                    1 => 0xffff_f000,
                    2 => 0x0000_1000,
                    _ => r.next_u32(),
                };
                let idx: u32 = match (seed / 3) % 5 {
                    0 => 0,
                    1 => 1,
                    2 => 0xffff_ffff,
                    3 => 17,
                    _ => r.next_u32(),
                };
                c.bus.write32(this + GM_DISPLAY_MODES, table);
                c.g[A0][0] = high64(&mut r) | this as u64;
                c.g[A1][0] = high64(&mut r) | idx as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- PS2GraphicsMan_SetDefaultDisplayMode. ------------------------------------------------
    // Branches: none; slot 122 argument constants plus whole t2=mode forwarding (journaled),
    // whole v0 returned from the call, and unwinding of the call.
    fn old_set_default_display_mode(c: &mut Cpu) {
        ssx3_ee::s12::f_00376578__generated(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    fn new_set_default_display_mode(c: &mut Cpu) {
        a_ps2_graphics_man_set_default_display_mode(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    #[test]
    fn ps2_graphics_man_set_default_display_mode_boundary() {
        fakes::boundary(
            old_set_default_display_mode,
            new_set_default_display_mode,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0037_6578);
                let this = OBJ;
                fill(c, &mut r, this, 0x200 / 4);
                c.bus.write32(this + GM_VPTR, VT);
                let delta: i16 = match seed % 5 {
                    0 => 0,
                    1 => 8,
                    2 => -8,
                    3 => 0x7fff,
                    _ => i16::MIN,
                };
                c.bus.write16(VT + GM_SLOT_SELECT_MATCHING, delta as u16);
                c.bus.write32(VT + GM_SLOT_SELECT_MATCHING + 4, 0x0037_6468);
                let mode = match seed % 6 {
                    0 => 0,
                    1 => 1,
                    2 => 0xffff_ffff_ffff_ffff,
                    3 => high64(&mut r) | 0x200,
                    _ => full64(&mut r),
                };
                c.bus.write64(CFG + CFG_SMD_RET, full64(&mut r));
                c.bus.write32(CFG + CFG_SMD_UNWIND, (seed % 13 == 0) as u32);
                c.g[A0][0] = sx(this) as u64;
                c.g[A1][0] = mode;
            },
        );
    }

    // --- PS2GraphicsMan_PushView. -------------------------------------------------------------
    // Branches: none in the body (curView 0..2, varied source/object words); unwinding of the
    // CopyViewState call. The whole copied view state is compared byte for byte.
    #[test]
    fn ps2_graphics_man_push_view_boundary() {
        fakes::boundary(
            ssx3_ee::s12::f_003765b8__generated,
            a_ps2_graphics_man_push_view,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0037_65b8);
                let gfx = OBJ;
                fill(c, &mut r, gfx, 0x8000 / 4);
                let cur = (seed % 3) as u32;
                c.bus.write32(gfx + GM_VIEW_DEPTH, cur);
                let defer = F.wrapping_sub(DEFER_KEY_BASE);
                c.bus.write32(gfx + GM_DEFER, defer);
                c.bus.write32(KEY_FIELD, r.next_u32());
                c.bus
                    .write32(CFG + CFG_COPY_UNWIND, (seed % 11 == 0) as u32);
                c.g[A0][0] = sx(gfx) as u64;
            },
        );
    }

    // --- PS2GraphicsMan_PopView. --------------------------------------------------------------
    // Branches: saved key == -1 (DeferMan_SetScissor call) vs other key (direct defer-key store),
    // curView 1..3, and unwinding of the scissor call.
    #[test]
    fn ps2_graphics_man_pop_view_boundary() {
        fakes::boundary(
            ssx3_ee::s12::f_00376768__generated,
            a_ps2_graphics_man_pop_view,
            80,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0037_6768);
                let gfx = OBJ;
                fill(c, &mut r, gfx, 0x8000 / 4);
                let cur = 1 + (seed % 3) as u32;
                c.bus.write32(gfx + GM_VIEW_DEPTH, cur);
                let view = view_at(gfx, cur - 1);
                let key = if seed % 2 == 0 {
                    0xffff_ffff
                } else {
                    r.next_u32()
                };
                c.bus.write32(view + VW_KEY, key);
                let defer = F.wrapping_sub(DEFER_KEY_BASE);
                c.bus.write32(gfx + GM_DEFER, defer);
                c.bus.write32(KEY_FIELD, r.next_u32());
                c.bus
                    .write32(CFG + CFG_DEFER_UNWIND, (seed % 13 == 0) as u32);
                c.g[A0][0] = sx(gfx) as u64;
            },
        );
    }

    // --- PS2GraphicsMan_SetViewport. ----------------------------------------------------------
    // Branches: clamp mode 0..2 vs negative/3/large (skip), y < top and bottom < h both arms,
    // height query return classes, incoming a1..a3/t0 forwarding, f12..f15, and unwinding of the
    // height query, SetScissorClamped and DeferMan_SetScissor calls.
    #[test]
    fn ps2_graphics_man_set_viewport_boundary() {
        fakes::boundary(
            ssx3_ee::s12::f_00376a70__generated,
            a_ps2_graphics_man_set_viewport,
            128,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0037_6a70);
                let gfx = OBJ;
                fill(c, &mut r, gfx, 0x8000 / 4);
                c.bus.write32(gfx + GM_VPTR, VT);
                let delta: i16 = match seed % 5 {
                    0 => 0,
                    1 => 8,
                    2 => -8,
                    3 => 0x7fff,
                    _ => i16::MIN,
                };
                c.bus.write16(VT + GM_SLOT_SCREEN_HEIGHT, delta as u16);
                c.bus.write32(VT + GM_SLOT_SCREEN_HEIGHT + 4, 0x0039_5350);
                let cur = (seed % 3) as u32;
                c.bus.write32(gfx + GM_VIEW_DEPTH, cur);
                let mode: u32 = match seed % 7 {
                    0 => 0,
                    1 => 1,
                    2 => 2,
                    3 => 3,
                    4 => 0xffff_ffff,
                    5 => 0x8000_0000,
                    _ => r.next_u32(),
                };
                c.bus.write32(gfx + GM_FOG_MODE, mode);
                let (top, bottom, y, h) = match seed % 4 {
                    0 => (0x3f80_0000u32, 0x3e80_0000, 0x3f00_0000, 0x3f80_0000),
                    1 => (0x3f80_0000, 0x3e80_0000, 0x4000_0000, 0x3dcc_cccd),
                    2 => (0, 0x4000_0000, 0xbf80_0000, 0x4040_0000),
                    _ => (0xbf80_0000, 0xbf80_0000, 0x3f00_0000, 0x3f00_0000),
                };
                let (top, bottom, y, h) = if seed % 5 == 0 {
                    (r.edge_f32(), r.edge_f32(), r.edge_f32(), r.edge_f32())
                } else {
                    (top, bottom, y, h)
                };
                c.bus.write32(gfx + GM_FOG_NEAR, top);
                c.bus.write32(gfx + GM_FOG_FAR, bottom);
                c.bus.write32(gfx + GM_DEFER, OBJ3);
                let height_ret = match seed % 6 {
                    0 => 0,
                    1 => 448,
                    2 => 0xffff_ffff_8000_0000,
                    3 => high64(&mut r) | 448,
                    4 => full64(&mut r),
                    _ => (r.next_u32() & 0xffff) as u64,
                };
                c.bus.write64(CFG + CFG_HEIGHT_RET, height_ret);
                c.bus
                    .write32(CFG + CFG_HEIGHT_UNWIND, (seed % 17 == 0) as u32);
                c.bus.write32(CFG + CFG_SSC_UNWIND, (seed % 19 == 0) as u32);
                c.bus
                    .write32(CFG + CFG_DEFER_UNWIND, (seed % 23 == 0) as u32);
                c.g[A0][0] = high64(&mut r) | gfx as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
                c.g[T0][0] = full64(&mut r);
                c.f[12] = r.edge_f32();
                c.f[13] = y;
                c.f[14] = r.edge_f32();
                c.f[15] = h;
            },
        );
    }

    // --- PS2GraphicsMan_GetViewport. ----------------------------------------------------------
    // Branches: none; mode 0..3, float->int->float conversion of varied edge patterns, whole
    // out pointer returned through v0.
    fn old_get_viewport(c: &mut Cpu) {
        ssx3_ee::s12::f_00376b90__generated(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    fn new_get_viewport(c: &mut Cpu) {
        a_ps2_graphics_man_get_viewport(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    #[test]
    fn ps2_graphics_man_get_viewport_boundary() {
        fakes::boundary_mapped(
            old_get_viewport,
            new_get_viewport,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0037_6b90);
                let gfx = OBJ;
                fill(c, &mut r, gfx, 0x8000 / 4);
                let out = OBJ2;
                fill(c, &mut r, out, 0x40 / 4);
                let mode = (seed % 4) as u32;
                c.bus.write32(gfx + GM_VIEW_DEPTH, mode);
                let vp = view_at(gfx, mode);
                for i in 0..4u32 {
                    let v = match (seed + i as u32) % 4 {
                        0 => r.edge_f32(),
                        1 => ((r.next_u32() % 2000) as f32).to_bits(),
                        _ => r.next_u32(),
                    };
                    c.bus.write32(vp.wrapping_add(4 * i), v);
                }
                c.g[A0][0] = high64(&mut r) | out as u64;
                c.g[A1][0] = high64(&mut r) | gfx as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    #[test]
    fn ps2_graphics_man_get_viewport_value_matches_adapter() {
        for seed in 0..32u32 {
            let mut c = crate::difftest::fresh();
            let mut r = prepare(&mut c, seed, 0x0037_6b90);
            let gfx = OBJ;
            fill(&mut c, &mut r, gfx, 0x8000 / 4);
            let out = OBJ2;
            let mode = seed % 4;
            c.bus.write32(gfx + GM_VIEW_DEPTH, mode);
            let vp = view_at(gfx, mode);
            for i in 0..4u32 {
                let v = if (seed + i) % 2 == 0 {
                    r.edge_f32()
                } else {
                    r.next_u32()
                };
                c.bus.write32(vp.wrapping_add(4 * i), v);
            }
            let value = ps2_graphics_man_get_viewport_value(&mut c, gfx);
            let ret = ps2_graphics_man_get_viewport(&mut c, out as u64, gfx);
            assert_eq!(ret, out as u64);
            for (i, f) in value.iter().enumerate() {
                assert_eq!(
                    c.bus.read32(out + 4 * i as u32),
                    f.0,
                    "seed {seed} lane {i}"
                );
            }
        }
    }

    // --- PS2GraphicsMan_GetFov. ---------------------------------------------------------------
    // Branches: none; mode 0..3 and varied float bits returned in f0.
    fn old_get_fov(c: &mut Cpu) {
        ssx3_ee::s12::f_00376c10__generated(c);
        c.bus.write64(RESULT, c.f[0] as u64);
    }

    fn new_get_fov(c: &mut Cpu) {
        a_ps2_graphics_man_get_fov(c);
        c.bus.write64(RESULT, c.f[0] as u64);
    }

    #[test]
    fn ps2_graphics_man_get_fov_boundary() {
        fakes::boundary_mapped(
            old_get_fov,
            new_get_fov,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0037_6c10);
                let gfx = OBJ;
                fill(c, &mut r, gfx, 0x8000 / 4);
                let mode = (seed % 4) as u32;
                c.bus.write32(gfx + GM_VIEW_DEPTH, mode);
                let vp = view_at(gfx, mode);
                c.bus.write32(vp.wrapping_add(VW_FOV), r.edge_f32());
                c.g[A0][0] = high64(&mut r) | gfx as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- PS2GraphicsMan_GetNearFarAspect. -----------------------------------------------------
    // Branches: none; mode 0..3, sequential read/write order including output pointers aliasing
    // the view record.
    #[test]
    fn ps2_graphics_man_get_near_far_aspect_boundary() {
        fakes::boundary_mapped(
            ssx3_ee::s12::f_00376c28__generated,
            a_ps2_graphics_man_get_near_far_aspect,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0037_6c28);
                let gfx = OBJ;
                fill(c, &mut r, gfx, 0x8000 / 4);
                let mode = (seed % 4) as u32;
                c.bus.write32(gfx + GM_VIEW_DEPTH, mode);
                let rp = view_at(gfx, mode);
                let (out_a, out_b, out_c) = if seed % 4 == 0 {
                    (rp + VW_NEAR, rp + VW_PARAM14, rp + VW_FOV)
                } else {
                    fill(c, &mut r, OBJ2, 0x40 / 4);
                    (OBJ2, OBJ2 + 8, OBJ2 + 0x10)
                };
                c.g[A0][0] = high64(&mut r) | gfx as u64;
                c.g[A1][0] = high64(&mut r) | out_a as u64;
                c.g[A2][0] = high64(&mut r) | out_b as u64;
                c.g[A3][0] = high64(&mut r) | out_c as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- PS2GraphicsMan_v27. ------------------------------------------------------------------
    // Branches: matrices-valid flag zero (UpdateViewMatrices call, including unwind) vs nonzero;
    // dist == 0 / denormal / negative zero (at-camera) vs nonzero; all four `[-1,1]` depth
    // conditions true and each failing; depth equal/unequal to the saved view depth; mode 0x31
    // vs other; both gp-relative biases; whole self forwarded to the update call.
    fn set_identity(c: &mut Cpu, at: u32) {
        for i in 0..4u32 {
            for k in 0..4u32 {
                let v = if i == k { 0x3f80_0000u32 } else { 0 };
                c.bus.write32(at + 0x10 * i + 4 * k, v);
            }
        }
    }

    fn set_mat(c: &mut Cpu, r: &mut Rng, at: u32) {
        for i in 0..0x40 / 4 {
            c.bus.write32(at.wrapping_add(4 * i), r.edge_f32());
        }
    }

    #[test]
    fn ps2_graphics_man_v27_boundary() {
        fakes::boundary(
            ssx3_ee::s12::f_00377278__generated,
            a_ps2_graphics_man_v27,
            96,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0037_7278);
                let gfx = OBJ;
                fill(c, &mut r, gfx, 0x8000 / 4);
                let cam = OBJ2;
                fill(c, &mut r, cam, 0x100 / 4);
                let pos = OBJ3;
                fill(c, &mut r, pos, 0x100 / 4);
                let class = seed % 12;
                let cur = (seed % 3) as u32;
                c.bus.write32(gfx + GM_VIEW_DEPTH, cur);
                let view = view_at(gfx, cur);
                c.bus.write32(gfx + GM_CAMERA, cam);
                c.bus
                    .write32(gfx + GM_MATRICES_VALID, (seed % 2 == 0) as u32);
                c.bus.write32(CFG + CFG_UPD_UNWIND, (seed % 11 == 0) as u32);
                c.bus
                    .write32(gfx + GM_MODE, if seed % 5 == 0 { 0x31 } else { 0x30 });
                c.bus.write32(gfx + GM_F58E8, r.edge_f32());
                c.bus.write32(gfx + GM_F58F8, r.next_u32());
                c.bus.write32(gfx + GM_SCREEN_OFFSET, r.next_u32());
                c.bus
                    .write32(GAME_GP.wrapping_sub(GP_DEPTH_BIAS_DEFAULT), r.edge_f32());
                c.bus
                    .write32(GAME_GP.wrapping_sub(GP_DEPTH_BIAS_LARGE), r.edge_f32());
                let dist: u32;
                match class {
                    0 => {
                        dist = 0;
                        c.bus.write32(view + VW_DEPTH, 0x3f80_0000);
                    }
                    1 => {
                        dist = 0x8000_0000;
                        c.bus.write32(view + VW_DEPTH, 0);
                    }
                    2 => {
                        dist = 0x3f80_0000;
                        set_identity(c, gfx + GM_WORLD_CLIP);
                        for i in 0..4 {
                            c.bus.write32(cam + 0x8 + 0x10 * i as u32, 0);
                            c.bus.write32(pos + 4 * i as u32, 0);
                        }
                        c.bus.write32(pos + 0xc, 0x3f80_0000);
                        c.bus.write32(view + VW_DEPTH, 0);
                    }
                    3 => {
                        dist = 0x3f80_0000;
                        set_identity(c, gfx + GM_WORLD_CLIP);
                        for i in 0..4 {
                            c.bus.write32(cam + 0x8 + 0x10 * i as u32, 0);
                            c.bus.write32(pos + 4 * i as u32, 0);
                        }
                        c.bus.write32(pos + 0xc, 0x3f80_0000);
                        c.bus.write32(view + VW_DEPTH, 0x3f80_0000);
                    }
                    4 => {
                        dist = 0x3f80_0000;
                        set_identity(c, gfx + GM_WORLD_CLIP);
                        for i in 0..4 {
                            c.bus.write32(cam + 0x8 + 0x10 * i as u32, 0);
                        }
                        c.bus.write32(pos, 0);
                        c.bus.write32(pos + 4, 0);
                        c.bus.write32(pos + 8, 0x4000_0000);
                        c.bus.write32(pos + 0xc, 0x3f80_0000);
                        c.bus.write32(view + VW_DEPTH, r.next_u32());
                    }
                    5 => {
                        dist = 0x3f80_0000;
                        set_identity(c, gfx + GM_WORLD_CLIP);
                        for i in 0..4 {
                            c.bus.write32(cam + 0x8 + 0x10 * i as u32, 0);
                        }
                        c.bus.write32(pos, 0);
                        c.bus.write32(pos + 4, 0);
                        c.bus.write32(pos + 8, 0xc000_0000);
                        c.bus.write32(pos + 0xc, 0x3f80_0000);
                        c.bus.write32(view + VW_DEPTH, r.next_u32());
                    }
                    6 => {
                        dist = 0x4000_0000;
                        set_identity(c, gfx + GM_WORLD_CLIP);
                        for i in 0..4 {
                            c.bus.write32(cam + 0x8 + 0x10 * i as u32, 0);
                            c.bus.write32(pos + 4 * i as u32, 0);
                        }
                        c.bus.write32(cam + 0x28, 0x3f80_0000);
                        c.bus.write32(pos + 0xc, 0x3f80_0000);
                        c.bus.write32(view + VW_DEPTH, r.next_u32());
                    }
                    7 => {
                        dist = 0x4000_0000;
                        set_identity(c, gfx + GM_WORLD_CLIP);
                        for i in 0..4 {
                            c.bus.write32(cam + 0x8 + 0x10 * i as u32, 0);
                            c.bus.write32(pos + 4 * i as u32, 0);
                        }
                        c.bus.write32(cam + 0x28, 0xbf80_0000);
                        c.bus.write32(pos + 0xc, 0x3f80_0000);
                        c.bus.write32(view + VW_DEPTH, r.next_u32());
                    }
                    8 => {
                        dist = 0x3f80_0000;
                        set_identity(c, gfx + GM_WORLD_CLIP);
                        c.bus.write32(cam + 0x8, 0);
                        c.bus.write32(cam + 0x18, 0);
                        c.bus.write32(cam + 0x28, 0);
                        c.bus.write32(pos, 0);
                        c.bus.write32(pos + 4, 0);
                        c.bus.write32(pos + 8, 0);
                        c.bus.write32(pos + 0xc, 0);
                        c.bus.write32(view + VW_DEPTH, r.next_u32());
                    }
                    9 => {
                        dist = 0xff80_0000;
                        set_mat(c, &mut r, gfx + GM_WORLD_CLIP);
                        c.bus.write32(cam + 0x8, r.edge_f32());
                        c.bus.write32(cam + 0x18, r.edge_f32());
                        c.bus.write32(cam + 0x28, r.edge_f32());
                        for i in 0..4 {
                            c.bus.write32(pos + 4 * i as u32, r.edge_f32());
                        }
                        c.bus.write32(view + VW_DEPTH, r.next_u32());
                    }
                    10 => {
                        dist = r.edge_f32();
                        set_mat(c, &mut r, gfx + GM_WORLD_CLIP);
                        c.bus.write32(cam + 0x8, r.edge_f32());
                        c.bus.write32(cam + 0x18, r.edge_f32());
                        c.bus.write32(cam + 0x28, r.edge_f32());
                        for i in 0..4 {
                            c.bus.write32(pos + 4 * i as u32, r.edge_f32());
                        }
                        c.bus.write32(view + VW_DEPTH, r.next_u32());
                    }
                    _ => {
                        dist = 0x0000_0001;
                        set_mat(c, &mut r, gfx + GM_WORLD_CLIP);
                        for i in 0..4 {
                            c.bus.write32(pos + 4 * i as u32, r.edge_f32());
                        }
                        c.bus.write32(view + VW_DEPTH, r.next_u32());
                    }
                }
                c.f[12] = dist;
                c.f[13] = r.edge_f32();
                c.g[A0][0] = high64(&mut r) | gfx as u64;
                c.g[A1][0] = high64(&mut r) | pos as u64;
            },
        );
    }

    // --- PS2GraphicsMan_SetFogMode. -----------------------------------------------------------
    // Branches: mode whole 64-bit 0, 1, 2, negative (< 2), other >= 2, high-half noncanonical; all
    // three write-order paths.
    fn old_set_fog_mode(c: &mut Cpu) {
        ssx3_ee::s12::f_00377950__generated(c);
    }

    fn new_set_fog_mode(c: &mut Cpu) {
        a_ps2_graphics_man_set_fog_mode(c);
    }

    #[test]
    fn ps2_graphics_man_set_fog_mode_boundary() {
        fakes::boundary_mapped(
            old_set_fog_mode,
            new_set_fog_mode,
            72,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0037_7950);
                let gfx = OBJ;
                fill(c, &mut r, gfx + GM_FOG_MODE, 0x18 / 4);
                let mode = match seed % 9 {
                    0 => 0,
                    1 => 1,
                    2 => 2,
                    3 => 3,
                    4 => 5,
                    5 => u64::MAX,
                    6 => 0x0000_0001_0000_0000,
                    7 => 0x0000_0001_0000_0001,
                    _ => full64(&mut r),
                };
                c.g[A0][0] = high64(&mut r) | gfx as u64;
                c.g[A1][0] = mode;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- PS2GraphicsMan_SetFogParams. ---------------------------------------------------------
    // Branches: none; aligned and 4-mod-8 source pointers, unaligned pair copies and word copy.
    #[test]
    fn ps2_graphics_man_set_fog_params_boundary() {
        fakes::boundary_mapped(
            ssx3_ee::s12::f_003779e0__generated,
            a_ps2_graphics_man_set_fog_params,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0037_79e0);
                let gfx = OBJ;
                fill(c, &mut r, gfx + GM_FOG_MODE - 4, 0x20 / 4);
                let src = OBJ2 + if seed % 2 == 0 { 0 } else { 4 };
                fill(c, &mut r, OBJ2, 0x20 / 4);
                c.g[A0][0] = high64(&mut r) | gfx as u64;
                c.g[A1][0] = high64(&mut r) | src as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- PS2GraphicsMan_CreateGridMesh. -------------------------------------------------------
    // Branches: flags bit 0x40000000 clear (return e) vs set; e == 0 (return 0); IsValid result
    // zero/nonzero (whole compare) including high-only nonzero; dtor path with a1=3; unwinding of
    // allocator, ctor, IsValid and dtor; whole a0..a3/t0 forwarding (ctor t0 journaled).
    fn old_create_grid_mesh(c: &mut Cpu) {
        ssx3_ee::s12::f_0037a540__generated(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    fn new_create_grid_mesh(c: &mut Cpu) {
        a_ps2_graphics_man_create_grid_mesh(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    #[test]
    fn ps2_graphics_man_create_grid_mesh_boundary() {
        fakes::boundary(
            old_create_grid_mesh,
            new_create_grid_mesh,
            96,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0037_a540);
                let e_full = if seed % 9 == 0 {
                    0
                } else {
                    high64(&mut r) | OBJ2 as u64
                };
                let obj_full = full64(&mut r);
                c.bus.write64(CFG + CFG_ALLOC_RET, obj_full);
                c.bus
                    .write32(CFG + CFG_ALLOC_UNWIND, (seed % 17 == 0) as u32);
                c.bus.write64(CFG + CFG_CTOR_RET, e_full);
                c.bus
                    .write32(CFG + CFG_GRID_CTOR_UNWIND, (seed % 19 == 0) as u32);
                fill(c, &mut r, OBJ2, 0x100 / 4);
                c.bus.write32(OBJ2 + GRID_MESH_VT, VT);
                let delta_valid: i16 = match seed % 5 {
                    0 => 0,
                    1 => 8,
                    2 => -8,
                    3 => 0x7fff,
                    _ => i16::MIN,
                };
                let delta_dtor: i16 = match (seed / 2) % 5 {
                    0 => 0,
                    1 => -16,
                    2 => 16,
                    3 => 0x7fff,
                    _ => i16::MIN,
                };
                c.bus.write16(VT + GRID_SLOT_IS_VALID, delta_valid as u16);
                c.bus.write32(VT + GRID_SLOT_IS_VALID + 4, 0x0039_6108);
                c.bus.write16(VT + GRID_SLOT_DTOR, delta_dtor as u16);
                c.bus.write32(VT + GRID_SLOT_DTOR + 4, 0x0038_5290);
                let valid = match seed % 6 {
                    0 => 0,
                    1 => 1,
                    2 => 0xffff_ffff_0000_0000,
                    3 => high64(&mut r),
                    4 => high64(&mut r) | 0,
                    _ => full64(&mut r),
                };
                c.bus.write64(CFG + CFG_VALID_RET, valid);
                c.bus
                    .write32(CFG + CFG_VALID_UNWIND, (seed % 23 == 0) as u32);
                c.bus
                    .write32(CFG + CFG_DTOR_UNWIND, (seed % 29 == 0) as u32);
                let flags = match seed % 8 {
                    0 => 0,
                    1 => 0x4000_0000,
                    2 => 0x8000_0000,
                    3 => 0xffff_ffff,
                    4 => high64(&mut r) | 0x4000_0000,
                    5 => high64(&mut r),
                    6 => high64(&mut r) | 0x4000_0000,
                    _ => full64(&mut r),
                };
                c.g[A0][0] = high64(&mut r) | OBJ as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = flags;
            },
        );
    }
}
