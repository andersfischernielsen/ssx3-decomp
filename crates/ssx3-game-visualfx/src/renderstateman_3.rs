//! `renderstateman_3` (visualfx).
//!
//! The world-painter view getters (`GetLightGlow08/10/18/20/30/38`, `GetSurface08`,
//! `GetIrradianceName3`), the two `PS2AIVisualEffectsMan` forwards, the air-streamer
//! constructor/finaliser, `VisualEffectsMan_ctor` and `PS2VisualEffectsMan_ctor`.
//!
//! The world-painter view table (`0x004fa370`, `0xf0` bytes per entry) and its holder/object/
//! v-table layout stay in guest RAM and are read through the named offsets below. Calls into
//! code that is still register-level go by address with whole 64-bit argument lanes.
//!
//! Floats: `WorldPainter_GetSurface08`'s `value * (1.0 - blend)` uses [`FpuF32`] operations in
//! the old order (the other getters return the raw loaded word in `f0`).
//!
//! Accepted stack bridges: the two air-streamer bodies copy and patch the two static tables
//! (`0x4888d0`/`0x488918`) into a scratch frame of the old size (`0x140`/`0x130`), store the
//! scratch pointers into the owner's `+0x6e8`/`+0x6c0` hooks and read them back for the
//! halfword patches, so both use a typed-filled scratch frame of the old size and keep the
//! frame address until the function returns. Not reproduced on purpose: cycle charges, guest
//! stack frames and saved registers (apart from the air-streamer table scratch), stale argument
//! registers for callees that ignore them, and the `f12`/`f13`/`v0` leftovers of the call
//! paths. Kernel services: none.

use crate::abi::{arg, arg64};
use crate::call::{JOB_RA, Unwound, VSlot, call_ptr};
use crate::events::{deliver_event_here, event_due};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::race::rider_handler::{read_air_streamer_fx, with_air_streamer_fx};

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const RIDER_CTOR: u32 = 0x0011_b698;
const RIDER_DTOR: u32 = 0x0011_b978;
const OPERATOR_NEW_NAMED: u32 = 0x0031_7e30;
const EA_MEM_ALLOC_NAMED: u32 = 0x0031_7d70;
const EA_MEM_FREE: u32 = 0x0031_7e98;
const BUILTIN_DELETE: u32 = 0x0031_7e50;
const AIR_STREAMER_FX_RESET: u32 = 0x002e_f6a0;
const VISUAL_EFFECTS_MAN_CTOR: u32 = 0x002e_ff98;
const DETAIL_SYSTEM_CTOR: u32 = 0x0037_59e8;
const PATH_ARROW_CTOR: u32 = 0x0037_2aa0;

// --- Guest data, layouts and constants. --------------------------------------------------------

/// World-painter view table (`D_004FA370`, built as `0x500000 - 0x5c90`).
const WP_TABLE: u32 = 0x004f_a370;
const WP_STRIDE: u32 = 0xf0;
/// View entry: the light-glow/object holder at `+0x8`, the surface holder at `+0x18`, the
/// surface blend at `+0x24`, the irradiance holder at `+0x1c`.
const WP_LIGHT_GLOW: u32 = 0x08;
const WP_SURFACE_HOLDER: u32 = 0x18;
const WP_SURFACE_BLEND: u32 = 0x24;
const WP_IRRADIANCE_HOLDER: u32 = 0x1c;
/// The holder points at the object, whose v-table pointer is at `+0x4`.
const WP_OBJ_VTABLE: u32 = 0x04;
/// V-table slots of the light-glow getters and of the surface/irradiance methods.
const VT_GLOW08: u32 = 0x68;
const VT_GLOW10: u32 = 0x70;
const VT_GLOW18: u32 = 0x78;
const VT_GLOW20: u32 = 0x80;
const VT_GLOW30: u32 = 0x90;
const VT_GLOW38: u32 = 0x98;
const VT_SURFACE08: u32 = 0x120;
const VT_IRRADIANCE_NAME: u32 = 0x140;

/// `gp + 0xa74`: the world painter's "ready" word; `gp + 0x24c0`: the fallback name field.
const GP_PAINTER_READY: u32 = 0xa74;
const GP_PAINTER_NAME: u32 = 0x24c0;

/// `gp + 0x2a90`: the render-state table pointer that `VisualEffectsMan_ctor` fills.
const GP_RENDER_STATE_TABLE: u32 = 0x2a90;
const GP_GLOW_FLAGS: u32 = 0x14e4;
const GP_GLOW_BLEND: u32 = 0x134c;
const GP_VISUAL_EFFECTS_MAN: u32 = 0xa88;

const RSM_ENTRY_2E: u32 = 0x24;
const RSM_ENTRY_2F: u32 = 0x44;
const RSM_ENTRY_31: u32 = 0x84;
const RSM_ENTRY_44: u32 = 0x64;
/// The cleared words of entries 5..=19 in the old store order.
const RSM_CLEARS: [u32; 30] = [
    0xa4, 0xa8, 0xc4, 0xc8, 0xe4, 0xe8, 0x104, 0x108, 0x268, 0x124, 0x128, 0x144, 0x148, 0x164,
    0x168, 0x184, 0x188, 0x1a4, 0x1a8, 0x1c4, 0x1c8, 0x1e4, 0x1e8, 0x204, 0x208, 0x224, 0x228,
    0x244, 0x248, 0x264,
];

/// `VisualEffectsMan` v-table (`D_00487DA0`), and the PS2 manager's v-table (`D_00487D28`).
const VISUAL_EFFECTS_MAN_VTABLE: u32 = 0x0048_7da0;
const PS2_VISUAL_EFFECTS_MAN_VTABLE: u32 = 0x0048_7d28;
const VFX_MAN_VPTR: u32 = 0x44;

/// The 17 owned-object names allocated through `EA_MemAllocNamed` (in call order), the v-table
/// written into each previous object, and its field on the manager.
const VFX_ALLOC_NAMES: [u32; 17] = [
    0x0048_7bb8,
    0x0048_7bc8,
    0x0048_7be0,
    0x004a_3b88,
    0x0048_7bf0,
    0x0048_7c00,
    0x0048_7c10,
    0x0048_7c20,
    0x004a_3b90,
    0x0048_7c30,
    0x0048_7c40,
    0x004a_3b98,
    0x0048_7c50,
    0x0048_7c68,
    0x0048_7c78,
    0x004a_3ba0,
    0x0048_7c88,
];
const VFX_PARTS_BEFORE_DETAIL: [(u32, u32, u32); 6] = [
    (0x0049_31a8, 0x0048_7bc8, 0x00),
    (0x0049_2fd0, 0x0048_7be0, 0x04),
    (0x0048_7eb8, 0x004a_3b88, 0x08),
    (0x0049_3178, 0x0048_7bf0, 0x0c),
    (0x0048_7e88, 0x0048_7c00, 0x10),
    (0x0048_7e58, 0x0048_7c10, 0x14),
];
const VFX_PARTS_AFTER_DETAIL: [(u32, u32, u32); 9] = [
    (0x0049_2fa0, 0x004a_3b90, 0x1c),
    (0x0048_7e28, 0x0048_7c30, 0x20),
    (0x0048_7df8, 0x0048_7c40, 0x24),
    (0x0048_7fa8, 0x004a_3b98, 0x28),
    (0x0048_7dc8, 0x0048_7c50, 0x2c),
    (0x0048_8330, 0x0048_7c68, 0x30),
    (0x0048_8050, 0x0048_7c78, 0x34),
    (0x0048_82b0, 0x004a_3ba0, 0x38),
    (0x0049_30a0, 0x0048_7c88, 0x3c),
];

/// `cAirStreamerFX` tables, hooks, frame sizes and constructor allocation.
const AIR_FX_TABLE1: u32 = 0x0049_0000 - 0x7730;
const AIR_FX_TABLE2: u32 = 0x0049_0000 - 0x76e8;
#[cfg(all(test, feature = "ee-reference"))]
const AIR_FX_TABLE1_LEN: u32 = 0x48;
#[cfg(all(test, feature = "ee-reference"))]
const AIR_FX_TABLE2_LEN: u32 = 0xb0;
const AIR_FX_TABLE2_FILL: u32 = 0xa0;
const AIR_FX_HOOK_6E8: u32 = 0x6e8;
const AIR_FX_HOOK_6D0: u32 = 0x6d0;
const AIR_FX_HOOK_6C0: u32 = 0x6c0;
const AIR_FX_STATIC_6D0: u32 = 0x0046_0000 - 0x6470;
const AIR_FX_OWNER_OFFSET: u32 = 0x20;
#[cfg(all(test, feature = "ee-reference"))]
const AIR_FX_BUFFER_PTR: u32 = 0x04;
/// The size of the `cAirStreamerFX` part, lent to its register-level reset.
const AIR_FX_LEN: u32 = 0x20;
const AIR_FX_CTOR_FRAME: u32 = 0x140;
const AIR_FX_DTOR_FRAME: u32 = 0x130;
const AIR_FX_CTOR_COPY_HEAD: u32 = 0x002e_f430;
const AIR_FX_CTOR_FILL_HEAD: u32 = 0x002e_f494;
const AIR_FX_DTOR_COPY_HEAD: u32 = 0x002e_f594;
const AIR_FX_DTOR_FILL_HEAD: u32 = 0x002e_f5f8;
const AIR_FX_BUFFER_SIZE: u32 = 0x320;
const AIR_FX_BUFFER_NAME: u32 = 0x0048_0000 + 0x7b78;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

#[inline]
fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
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

/// Run `f` in a scratch frame of `bytes` bytes below `sp`; restored when `f` completes normally.
fn with_frame<T>(c: &mut Cpu, bytes: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let old = c.g[SP][0];
    let base = (old as u32).wrapping_sub(bytes);
    c.g[SP][0] = sx(base);
    let r = f(c, base);
    if r.is_ok() {
        c.g[SP][0] = old;
    }
    r
}

/// The world-painter float getters share one body: index the view table, follow
/// `entry->holder -> object -> object->vt`, call slot `slot` with `object + delta`, and return
/// the float at the pointer it answers.
fn painter_view_float(c: &mut Cpu, view: u32, slot: u32) -> R<FpuF32> {
    let entry = WP_TABLE.wrapping_add(view.wrapping_mul(WP_STRIDE));
    let holder = rd32(c, entry.wrapping_add(WP_LIGHT_GLOW));
    let obj = rd32(c, holder);
    let vt = rd32(c, obj.wrapping_add(WP_OBJ_VTABLE));
    let delta = c.lh(vt.wrapping_add(slot));
    let method = rd32(c, vt.wrapping_add(slot.wrapping_add(4)));
    let this = sx(obj.wrapping_add(delta as u32));
    let ptr = call_full(c, method, [this, 0, 0, 0, 0, 0, 0, 0])? as u32;
    Ok(FpuF32(rd32(c, ptr)))
}

/// Copy the two air-streamer tables into `frame`, patch their halfwords with the owner offset,
/// and point the owner hooks `+0x6e8`/`+0x6c0` at the scratch copies (the old inline base
/// unwinding).
fn copy_air_streamer_tables(c: &mut Cpu, frame: u32, this: u32, copy_head: u32, fill_head: u32) {
    let mut src = AIR_FX_TABLE1;
    let mut dst = frame;
    let end = AIR_FX_TABLE1.wrapping_add(0x40);
    loop {
        let mut q = [0u64; 4];
        for (i, word) in q.iter_mut().enumerate() {
            *word = c.ld(src.wrapping_add((i * 8) as u32));
        }
        for (i, word) in q.iter().enumerate() {
            c.sd(dst.wrapping_add((i * 8) as u32), *word);
        }
        src = src.wrapping_add(0x20);
        dst = dst.wrapping_add(0x20);
        if src == end {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, copy_head);
        }
    }
    let tail = c.ld(src);
    c.sd(dst, tail);

    let body1 = rd32(c, this);
    wr32(c, body1.wrapping_add(AIR_FX_HOOK_6E8), frame);
    let body2 = rd32(c, this);
    let delta = this.wrapping_sub(body2.wrapping_sub(AIR_FX_OWNER_OFFSET));
    let patch1 = (c.lhu(AIR_FX_TABLE1.wrapping_add(8)) as u32).wrapping_add(delta);
    c.sh(frame.wrapping_add(8), patch1 as u64);

    let mut src = AIR_FX_TABLE2;
    let mut dst = frame.wrapping_add(0x50);
    let end = AIR_FX_TABLE2.wrapping_add(AIR_FX_TABLE2_FILL);
    loop {
        let mut q = [0u64; 4];
        for (i, word) in q.iter_mut().enumerate() {
            *word = c.ld(src.wrapping_add((i * 8) as u32));
        }
        for (i, word) in q.iter().enumerate() {
            c.sd(dst.wrapping_add((i * 8) as u32), *word);
        }
        src = src.wrapping_add(0x20);
        dst = dst.wrapping_add(0x20);
        if src == end {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, fill_head);
        }
    }
    let w0 = c.ld(src);
    let w1 = c.ld(src.wrapping_add(8));
    c.sd(dst, w0);
    c.sd(dst.wrapping_add(8), w1);

    let body3 = rd32(c, this);
    wr32(
        c,
        body3.wrapping_add(AIR_FX_HOOK_6C0),
        frame.wrapping_add(0x50),
    );
    let patch2 = (c.lhu(AIR_FX_TABLE2.wrapping_add(8)) as u32).wrapping_add(delta);
    c.sh(frame.wrapping_add(0x58), patch2 as u64);
}

// --- WorldPainter_GetLightGlow08 (0x2eedb0). -------------------------------------------------

/// `float WorldPainter_GetLightGlow08(int view)` (0x2eedb0): view `view`'s light-glow float
/// through virtual slot `0x68`.
pub fn world_painter_get_light_glow08(c: &mut Cpu, view: u32) -> R<FpuF32> {
    painter_view_float(c, view, VT_GLOW08)
}

// --- WorldPainter_GetLightGlow10 (0x2eedf8). -------------------------------------------------

/// `float WorldPainter_GetLightGlow10(int i)` (0x2eedf8): view `i`'s light-glow float through
/// virtual slot `0x70`.
pub fn world_painter_get_light_glow10(c: &mut Cpu, view: u32) -> R<FpuF32> {
    painter_view_float(c, view, VT_GLOW10)
}

// --- WorldPainter_GetLightGlow18 (0x2eee40). -------------------------------------------------

/// `float WorldPainter_GetLightGlow18(int world)` (0x2eee40): view `world`'s light-glow float
/// through virtual slot `0x78`.
pub fn world_painter_get_light_glow18(c: &mut Cpu, view: u32) -> R<FpuF32> {
    painter_view_float(c, view, VT_GLOW18)
}

// --- WorldPainter_GetLightGlow20 (0x2eee88). -------------------------------------------------

/// `float WorldPainter_GetLightGlow20(int index)` (0x2eee88): view `index`'s light-glow float
/// through virtual slot `0x80`.
pub fn world_painter_get_light_glow20(c: &mut Cpu, view: u32) -> R<FpuF32> {
    painter_view_float(c, view, VT_GLOW20)
}

// --- WorldPainter_GetLightGlow30 (0x2eef18). -------------------------------------------------

/// `float WorldPainter_GetLightGlow30(int i)` (0x2eef18): view `i`'s light-glow float through
/// virtual slot `0x90`.
pub fn world_painter_get_light_glow30(c: &mut Cpu, view: u32) -> R<FpuF32> {
    painter_view_float(c, view, VT_GLOW30)
}

// --- WorldPainter_GetLightGlow38 (0x2eef60). -------------------------------------------------

/// `float WorldPainter_GetLightGlow38(int view)` (0x2eef60): view `view`'s light-glow float
/// through virtual slot `0x98`.
pub fn world_painter_get_light_glow38(c: &mut Cpu, view: u32) -> R<FpuF32> {
    painter_view_float(c, view, VT_GLOW38)
}

// --- WorldPainter_GetSurface08 (0x2ef038). ---------------------------------------------------

/// `float WorldPainter_GetSurface08(int i)` (0x2ef038): view `i`'s surface value: call virtual
/// slot `0x120` of the object behind `views[i].holder`, read the float it points at, and return
/// it times `1.0 - views[i].blend` in PS2 FPU arithmetic.
pub fn world_painter_get_surface08(c: &mut Cpu, view: u32) -> R<FpuF32> {
    let entry = WP_TABLE.wrapping_add(view.wrapping_mul(WP_STRIDE));
    let holder = rd32(c, entry.wrapping_add(WP_SURFACE_HOLDER));
    let obj = rd32(c, holder);
    let vt = rd32(c, obj.wrapping_add(WP_OBJ_VTABLE));
    let delta = c.lh(vt.wrapping_add(VT_SURFACE08));
    let method = rd32(c, vt.wrapping_add(VT_SURFACE08.wrapping_add(4)));
    let this = sx(obj.wrapping_add(delta as u32));
    let ptr = call_full(c, method, [this, 0, 0, 0, 0, 0, 0, 0])? as u32;
    let blend = FpuF32(rd32(c, entry.wrapping_add(WP_SURFACE_BLEND)));
    let value = FpuF32(rd32(c, ptr));
    Ok(value * (FpuF32::ONE - blend))
}

// --- PS2AIVisualEffectsMan_Update (0x2f04b0). ------------------------------------------------

/// `void PS2AIVisualEffectsMan_Update(PS2AIVisualEffectsMan* self)` (0x2f04b0): forward the
/// frame update to `(*self)`'s virtual method in slot `2` (`vt + 0x10`). Returns the callee's
/// whole `v0`.
pub fn ps2_ai_visual_effects_man_update(c: &mut Cpu, self_full: u64) -> R<u64> {
    let imp = rd32(c, self_full as u32);
    let vt = rd32(c, imp);
    let slot = VSlot::read(c, vt as u64, 0x10);
    let this = sx(imp.wrapping_add(slot.delta as u32));
    call_full(c, slot.func as u32, [this, 0, 0, 0, 0, 0, 0, 0])
}

// --- PS2AIVisualEffectsMan_Render (0x2f04e0). ------------------------------------------------

/// `void PS2AIVisualEffectsMan_Render(PS2AIVisualEffectsMan* self)` (0x2f04e0): forward rendering
/// to `(*self)`'s virtual method in slot `3` (`vt + 0x18`). Returns the callee's whole `v0`.
pub fn ps2_ai_visual_effects_man_render(c: &mut Cpu, self_full: u64) -> R<u64> {
    let imp = rd32(c, self_full as u32);
    let vt = rd32(c, imp);
    let slot = VSlot::read(c, vt as u64, 0x18);
    let this = sx(imp.wrapping_add(slot.delta as u32));
    call_full(c, slot.func as u32, [this, 0, 0, 0, 0, 0, 0, 0])
}

// --- cAirStreamerFX_ctor (0x2ef3b0). ---------------------------------------------------------

/// `cAirStreamerFX* cAirStreamerFX_ctor(cAirStreamerFX* self, int is_derived)` (0x2ef3b0):
/// with nonzero `a1` run the rider base constructor on `self + 0x20` and store that pointer at
/// `self + 0`; install the FX tables in the owner's three hook slots and, when `a1 == 0`, copy
/// and patch the two tables into the scratch frame and point `+0x6e8`/`+0x6c0` at it; allocate
/// the 0x320-byte buffer into `self + 4`, reset the FX and return `self`.
pub fn c_air_streamer_fx_ctor(c: &mut Cpu, this_full: u64, a1_full: u64) -> R<u64> {
    let this = this_full as u32;
    with_frame(c, AIR_FX_CTOR_FRAME, |c, frame| {
        if a1_full != 0 {
            let sub = this.wrapping_add(AIR_FX_OWNER_OFFSET);
            wr32(c, this, sub);
            call_full(c, RIDER_CTOR, [sx(sub), 0, 0, 0, 0, 0, 0, 0])?;
        }
        let body1 = rd32(c, this);
        wr32(c, body1.wrapping_add(AIR_FX_HOOK_6E8), AIR_FX_TABLE1);
        let body2 = rd32(c, this);
        wr32(c, body2.wrapping_add(AIR_FX_HOOK_6D0), AIR_FX_STATIC_6D0);
        let body3 = rd32(c, this);
        wr32(c, body3.wrapping_add(AIR_FX_HOOK_6C0), AIR_FX_TABLE2);
        if a1_full == 0 {
            copy_air_streamer_tables(c, frame, this, AIR_FX_CTOR_COPY_HEAD, AIR_FX_CTOR_FILL_HEAD);
        }
        let alloc = call_full(
            c,
            OPERATOR_NEW_NAMED,
            [
                AIR_FX_BUFFER_SIZE as u64,
                AIR_FX_BUFFER_NAME as u64,
                0,
                0,
                0,
                0,
                0,
                0,
            ],
        )?;
        with_air_streamer_fx(c, this, |x| x.stream_buf = alloc as u32);
        c.lend_span(this, AIR_FX_LEN, |c| {
            call_full(c, AIR_STREAMER_FX_RESET, [this_full, 0, 0, 0, 0, 0, 0, 0])
        })?;
        Ok(this_full)
    })
}

// --- VisualEffectsMan_ctor (0x002eff98). -----------------------------------------------------

/// `cVisualEffectsMan::cVisualEffectsMan(this)` (0x2eff98): install v-table `0x487da0`, clear
/// the 17 fields, register the manager in `gp + 0xa88`, set `gp + 0x14e4 = 0x37` and
/// `gp + 0x134c = 0x30`, and fill the render-state table at `gp + 0x2a90` (entries 1..4 get the
/// texture ids, entries 5..19 are cleared). Returns the whole incoming `this`.
pub fn visual_effects_man_ctor(c: &mut Cpu, this_full: u64) -> u64 {
    let this = this_full as u32;
    let gp = c.g[GP][0] as u32;
    let rs = rd32(c, gp.wrapping_add(GP_RENDER_STATE_TABLE));
    wr32(c, this, 0);
    wr32(
        c,
        this.wrapping_add(VFX_MAN_VPTR),
        VISUAL_EFFECTS_MAN_VTABLE,
    );
    for off in (0x04u32..=0x18).step_by(4) {
        wr32(c, this.wrapping_add(off), 0);
    }
    for off in (0x1cu32..=0x40).step_by(4) {
        wr32(c, this.wrapping_add(off), 0);
    }
    wr32(c, gp.wrapping_add(GP_GLOW_FLAGS), 0x37);
    wr32(c, gp.wrapping_add(GP_GLOW_BLEND), 0x30);
    wr32(c, gp.wrapping_add(GP_VISUAL_EFFECTS_MAN), this);
    wr32(c, rs.wrapping_add(RSM_ENTRY_2E), 0x2e);
    wr32(c, rs.wrapping_add(RSM_ENTRY_2F), 0x31);
    wr32(c, rs.wrapping_add(RSM_ENTRY_31), 0x2f);
    wr32(c, rs.wrapping_add(RSM_ENTRY_44), 0x44);
    for off in RSM_CLEARS {
        wr32(c, rs.wrapping_add(off), 0);
    }
    this_full
}

// --- WorldPainter_GetIrradianceName3 (0x2ef1f0). ---------------------------------------------

/// `tWPNameField* WorldPainter_GetIrradianceName3(int i)` (0x2ef1f0): when `gp + 0xa74` is set
/// return `gp + 0x24c0`; otherwise call virtual slot `0x140` of the object behind
/// `views[i].holder + 0x1c` and return its whole answer.
pub fn world_painter_get_irradiance_name3(c: &mut Cpu, view: u32) -> R<u64> {
    let gp = c.g[GP][0] as u32;
    if rd32(c, gp.wrapping_add(GP_PAINTER_READY)) != 0 {
        return Ok(sx(gp.wrapping_add(GP_PAINTER_NAME)));
    }
    let entry = WP_TABLE.wrapping_add(view.wrapping_mul(WP_STRIDE));
    let holder = rd32(c, entry.wrapping_add(WP_IRRADIANCE_HOLDER));
    let obj = rd32(c, holder);
    let vt = rd32(c, obj.wrapping_add(WP_OBJ_VTABLE));
    let delta = c.lh(vt.wrapping_add(VT_IRRADIANCE_NAME));
    let method = rd32(c, vt.wrapping_add(VT_IRRADIANCE_NAME.wrapping_add(4)));
    let this = sx(obj.wrapping_add(delta as u32));
    call_full(c, method, [this, 0, 0, 0, 0, 0, 0, 0])
}

// --- cAirStreamerFX_dtor (0x2ef530). ---------------------------------------------------------

/// `void cAirStreamerFX_dtor(cAirStreamerFX* self, int flags)` (0x2ef530): install the FX
/// tables in the owner's three hook slots; with `flags == 0` copy and patch the two tables
/// into the scratch frame and point `+0x6e8`/`+0x6c0` at it; free the buffer at `self + 4` when
/// set; destroy the owner (`*self`) with flag 2; delete `self` with flag 1. Returns the delete
/// callee's whole `v0`, or 0 when it is not called.
pub fn c_air_streamer_fx_dtor(c: &mut Cpu, this_full: u64, flags_full: u64) -> R<u64> {
    let this = this_full as u32;
    with_frame(c, AIR_FX_DTOR_FRAME, |c, frame| {
        let body1 = rd32(c, this);
        wr32(c, body1.wrapping_add(AIR_FX_HOOK_6E8), AIR_FX_TABLE1);
        let body2 = rd32(c, this);
        wr32(c, body2.wrapping_add(AIR_FX_HOOK_6D0), AIR_FX_STATIC_6D0);
        let body3 = rd32(c, this);
        wr32(c, body3.wrapping_add(AIR_FX_HOOK_6C0), AIR_FX_TABLE2);
        if flags_full == 0 {
            copy_air_streamer_tables(c, frame, this, AIR_FX_DTOR_COPY_HEAD, AIR_FX_DTOR_FILL_HEAD);
        }
        let saved = read_air_streamer_fx(c, this, |x| x.stream_buf) as i32 as i64 as u64;
        if saved != 0 {
            call_full(c, EA_MEM_FREE, [saved, 0, 0, 0, 0, 0, 0, 0])?;
        }
        if (flags_full & 0x2) != 0 {
            let owner = c.lw(this);
            call_full(c, RIDER_DTOR, [owner, 0, 0, 0, 0, 0, 0, 0])?;
        }
        if (flags_full & 0x1) != 0 {
            return call_full(c, BUILTIN_DELETE, [this_full, 0, 0, 0, 0, 0, 0, 0]);
        }
        Ok(0)
    })
}

// --- PS2VisualEffectsMan_ctor (0x002f0548). --------------------------------------------------

/// `PS2VisualEffectsMan* PS2VisualEffectsMan_ctor(PS2VisualEffectsMan* self)` (0x2f0548): the
/// base `VisualEffectsMan_ctor`, the PS2 v-table at `+0x44`, then the 17 owned objects:
/// 15 four-byte v-table-only allocations, `DetailSystem` at `+0x18` and `PathArrow` at `+0x40`.
/// Returns the whole incoming `self`.
pub fn ps2_visual_effects_man_ctor(c: &mut Cpu, this_full: u64) -> R<u64> {
    let this = this_full as u32;
    call_full(c, VISUAL_EFFECTS_MAN_CTOR, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
    wr32(
        c,
        this.wrapping_add(VFX_MAN_VPTR),
        PS2_VISUAL_EFFECTS_MAN_VTABLE,
    );
    let mut obj = call_full(
        c,
        EA_MEM_ALLOC_NAMED,
        [4, VFX_ALLOC_NAMES[0] as u64, 0, 0, 0, 0, 0, 0],
    )?;
    for (vtable, name, field) in VFX_PARTS_BEFORE_DETAIL {
        wr32(c, obj as u32, vtable);
        wr32(c, this.wrapping_add(field), obj as u32);
        obj = call_full(c, EA_MEM_ALLOC_NAMED, [4, name as u64, 0, 0, 0, 0, 0, 0])?;
    }
    let detail = call_full(c, DETAIL_SYSTEM_CTOR, [obj, 0, 0, 0, 0, 0, 0, 0])?;
    wr32(c, this.wrapping_add(0x18), detail as u32);
    let mut obj = call_full(
        c,
        EA_MEM_ALLOC_NAMED,
        [4, VFX_ALLOC_NAMES[7] as u64, 0, 0, 0, 0, 0, 0],
    )?;
    for (vtable, name, field) in VFX_PARTS_AFTER_DETAIL {
        wr32(c, obj as u32, vtable);
        wr32(c, this.wrapping_add(field), obj as u32);
        obj = call_full(c, EA_MEM_ALLOC_NAMED, [4, name as u64, 0, 0, 0, 0, 0, 0])?;
    }
    let path = call_full(c, PATH_ARROW_CTOR, [obj, 0, 0, 0, 0, 0, 0, 0])?;
    wr32(c, this.wrapping_add(0x40), path as u32);
    Ok(this_full)
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_float(c: &mut Cpu, ra: u64, r: R<FpuF32>) {
    if let Ok(v) = r {
        c.f[0] = v.0;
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

fn a_world_painter_get_light_glow08(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = world_painter_get_light_glow08(c, arg(c, 0));
    done_float(c, ra, r);
}

fn a_world_painter_get_light_glow10(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = world_painter_get_light_glow10(c, arg(c, 0));
    done_float(c, ra, r);
}

fn a_world_painter_get_light_glow18(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = world_painter_get_light_glow18(c, arg(c, 0));
    done_float(c, ra, r);
}

fn a_world_painter_get_light_glow20(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = world_painter_get_light_glow20(c, arg(c, 0));
    done_float(c, ra, r);
}

fn a_world_painter_get_light_glow30(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = world_painter_get_light_glow30(c, arg(c, 0));
    done_float(c, ra, r);
}

fn a_world_painter_get_light_glow38(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = world_painter_get_light_glow38(c, arg(c, 0));
    done_float(c, ra, r);
}

fn a_world_painter_get_surface08(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = world_painter_get_surface08(c, arg(c, 0));
    done_float(c, ra, r);
}

fn a_ps2_ai_visual_effects_man_update(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ps2_ai_visual_effects_man_update(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_ps2_ai_visual_effects_man_render(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ps2_ai_visual_effects_man_render(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_c_air_streamer_fx_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_air_streamer_fx_ctor(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_visual_effects_man_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = visual_effects_man_ctor(c, arg64(c, 0));
    c.g[V0][0] = v;
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

fn a_world_painter_get_irradiance_name3(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = world_painter_get_irradiance_name3(c, arg(c, 0));
    done_u64(c, ra, r);
}

fn a_c_air_streamer_fx_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_air_streamer_fx_dtor(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_ps2_visual_effects_man_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ps2_visual_effects_man_ctor(c, arg64(c, 0));
    done_u64(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x002e_edb0,
        a_world_painter_get_light_glow08,
        "WorldPainter_GetLightGlow08",
    ),
    (
        0x002e_edf8,
        a_world_painter_get_light_glow10,
        "WorldPainter_GetLightGlow10",
    ),
    (
        0x002e_ee40,
        a_world_painter_get_light_glow18,
        "WorldPainter_GetLightGlow18",
    ),
    (
        0x002e_ee88,
        a_world_painter_get_light_glow20,
        "WorldPainter_GetLightGlow20",
    ),
    (
        0x002e_ef18,
        a_world_painter_get_light_glow30,
        "WorldPainter_GetLightGlow30",
    ),
    (
        0x002e_ef60,
        a_world_painter_get_light_glow38,
        "WorldPainter_GetLightGlow38",
    ),
    (
        0x002e_f038,
        a_world_painter_get_surface08,
        "WorldPainter_GetSurface08",
    ),
    (
        0x002f_04b0,
        a_ps2_ai_visual_effects_man_update,
        "PS2AIVisualEffectsMan_Update",
    ),
    (
        0x002f_04e0,
        a_ps2_ai_visual_effects_man_render,
        "PS2AIVisualEffectsMan_Render",
    ),
    (0x002e_f3b0, a_c_air_streamer_fx_ctor, "cAirStreamerFX_ctor"),
    (
        0x002e_ff98,
        a_visual_effects_man_ctor,
        "VisualEffectsMan_ctor",
    ),
    (
        0x002e_f1f0,
        a_world_painter_get_irradiance_name3,
        "WorldPainter_GetIrradianceName3",
    ),
    (0x002e_f530, a_c_air_streamer_fx_dtor, "cAirStreamerFX_dtor"),
    (
        0x002f_0548,
        a_ps2_visual_effects_man_ctor,
        "PS2VisualEffectsMan_ctor",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, FAKE, Map, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, fill};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, RA, V0};

    /// This module's gate word and magic (`target/gate/native/n27/gates.tsv` row `renderstateman_3`).
    const GATE: u32 = DATA + 0x3f10;
    const MAGIC: u32 = 0x5e27_0029;

    /// Fixture range for this module: `DATA + 0x1740000 .. 0x1780000`.
    const FIX: u32 = DATA + 0x174_0000;
    const RESULT: u32 = FIX;
    const VALUE: u32 = FIX + 0x10;
    const HOLDER_BASE: u32 = FIX + 0x1000;
    const OBJ_BASE: u32 = FIX + 0x2000;
    const VT_BASE: u32 = FIX + 0x3000;
    const AIR_SELF: u32 = FIX + 0x4000;
    const AIR_BODY: u32 = FIX + 0x8000;
    const DTOR_BODY: u32 = FIX + 0x9000;
    const DTOR_SELF: u32 = FIX + 0xc000;
    const DTOR_ARG: u32 = FIX + 0x1_0000;
    const AI_SELF: u32 = FIX + 0x1_1000;
    const AI_IMP: u32 = FIX + 0x1_1100;
    const AI_VT: u32 = FIX + 0x1_1200;
    const VEF_SELF: u32 = FIX + 0x1_2000;
    const VEF_TABLE: u32 = FIX + 0x1_3000;
    const PS2_SELF: u32 = FIX + 0x1_4000;
    const ALLOC_BASE: u32 = FIX + 0x2_0000;

    fn prepare(c: &mut Cpu, seed: u32, salt: u64) -> Rng {
        let r = fakes::machine(c, seed, salt, 0);
        c.bus.write64(RESULT, 0);
        r
    }

    fn value_map(c: &mut Cpu, rec: &[u64; 7]) -> Map {
        if rec[0] as u32 == FAKE {
            Map::AsWith(*rec, VALUE as u64)
        } else {
            fakes::kernel_map(c, rec)
        }
    }

    fn air_ctor_map(c: &mut Cpu, rec: &[u64; 7]) -> Map {
        match rec[0] as u32 {
            0x0011_b698 => Map::AsWith(*rec, rec[1]),
            0x0031_7e30 => Map::AsWith(*rec, ALLOC_BASE as u64),
            _ => fakes::kernel_map(c, rec),
        }
    }

    fn ps2_ctor_map(c: &mut Cpu, rec: &[u64; 7]) -> Map {
        match rec[0] as u32 {
            0x0031_7d70 => {
                let off = match rec[2] as u32 {
                    0x0048_7bb8 => 0x000,
                    0x0048_7bc8 => 0x010,
                    0x0048_7be0 => 0x020,
                    0x004a_3b88 => 0x030,
                    0x0048_7bf0 => 0x040,
                    0x0048_7c00 => 0x050,
                    0x0048_7c10 => 0x060,
                    0x0048_7c20 => 0x070,
                    0x004a_3b90 => 0x080,
                    0x0048_7c30 => 0x090,
                    0x0048_7c40 => 0x0a0,
                    0x004a_3b98 => 0x0b0,
                    0x0048_7c50 => 0x0c0,
                    0x0048_7c68 => 0x0d0,
                    0x0048_7c78 => 0x0e0,
                    0x004a_3ba0 => 0x0f0,
                    0x0048_7c88 => 0x100,
                    _ => 0x1f0,
                };
                Map::AsWith(*rec, (ALLOC_BASE + off) as u64)
            }
            0x0037_59e8 | 0x0037_2aa0 => Map::AsWith(*rec, rec[1]),
            _ => fakes::kernel_map(c, rec),
        }
    }

    // --- Gated fake callees. -------------------------------------------------------------------

    macro_rules! gated {
        ($fake:ident, $addr:literal, $shard:ident, $slot:ident, $gen:ident) => {
            fn $fake(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c, prev_cell($fake), ssx3_ee::$shard::$gen);
                }
                let ra = c.g[RA][0] as u32;
                fakes::fake(c, $addr, ra);
            }
        };
    }

    gated!(
        fake_rider_ctor,
        0x0011_b698,
        s00,
        OVERRIDE_0011B698,
        f_0011b698__generated
    );
    gated!(
        fake_rider_dtor,
        0x0011_b978,
        s00,
        OVERRIDE_0011B978,
        f_0011b978__generated
    );
    gated!(
        fake_alloc_named,
        0x0031_7e30,
        s10,
        OVERRIDE_00317E30,
        f_00317e30__generated
    );
    gated!(
        fake_ea_mem_alloc_named,
        0x0031_7d70,
        s10,
        OVERRIDE_00317D70,
        f_00317d70__generated
    );
    gated!(
        fake_ea_mem_free,
        0x0031_7e98,
        s10,
        OVERRIDE_00317E98,
        f_00317e98__generated
    );
    gated!(
        fake_builtin_delete,
        0x0031_7e50,
        s10,
        OVERRIDE_00317E50,
        f_00317e50__generated
    );
    gated!(
        fake_air_streamer_reset,
        0x002e_f6a0,
        s09,
        OVERRIDE_002EF6A0,
        f_002ef6a0__generated
    );
    gated!(
        fake_visual_effects_man_ctor,
        0x002e_ff98,
        s09,
        OVERRIDE_002EFF98,
        f_002eff98__generated
    );
    gated!(
        fake_detail_system_ctor,
        0x0037_59e8,
        s12,
        OVERRIDE_003759E8,
        f_003759e8__generated
    );
    gated!(
        fake_path_arrow_ctor,
        0x0037_2aa0,
        s12,
        OVERRIDE_00372AA0,
        f_00372aa0__generated
    );

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            use std::ptr::addr_of_mut;
            hook(
                addr_of_mut!(ssx3_ee::s00::OVERRIDE_0011B698),
                fake_rider_ctor,
                prev_cell(fake_rider_ctor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s00::OVERRIDE_0011B978),
                fake_rider_dtor,
                prev_cell(fake_rider_dtor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E30),
                fake_alloc_named,
                prev_cell(fake_alloc_named),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317D70),
                fake_ea_mem_alloc_named,
                prev_cell(fake_ea_mem_alloc_named),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E98),
                fake_ea_mem_free,
                prev_cell(fake_ea_mem_free),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E50),
                fake_builtin_delete,
                prev_cell(fake_builtin_delete),
            );
            hook(
                addr_of_mut!(ssx3_ee::s09::OVERRIDE_002EF6A0),
                fake_air_streamer_reset,
                prev_cell(fake_air_streamer_reset),
            );
            hook(
                addr_of_mut!(ssx3_ee::s09::OVERRIDE_002EFF98),
                fake_visual_effects_man_ctor,
                prev_cell(fake_visual_effects_man_ctor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_003759E8),
                fake_detail_system_ctor,
                prev_cell(fake_detail_system_ctor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_00372AA0),
                fake_path_arrow_ctor,
                prev_cell(fake_path_arrow_ctor),
            );
        });
        c.bus.write32(GATE, MAGIC);
    }

    macro_rules! pair_u64 {
        ($old:ident, $new:ident, $oldf:expr, $a:ident) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
                c.bus.write64(RESULT, c.g[V0][0]);
            }
            fn $new(c: &mut Cpu) {
                $a(c);
                c.bus.write64(RESULT, c.g[V0][0]);
            }
        };
    }

    macro_rules! pair_float {
        ($old:ident, $new:ident, $oldf:expr, $a:ident) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
                c.bus.write32(RESULT, c.f[0]);
            }
            fn $new(c: &mut Cpu) {
                $a(c);
                c.bus.write32(RESULT, c.f[0]);
            }
        };
    }

    // --- WorldPainter getters. -----------------------------------------------------------------

    fn view_setup(c: &mut Cpu, seed: u32, slot: u32) {
        let mut r = prepare(c, seed, 0x1700_0000u64 ^ slot as u64);
        let i = seed % 4;
        let holder = HOLDER_BASE + i * 0x100;
        let obj = OBJ_BASE + i * 0x100;
        let vt = VT_BASE + i * 0x100;
        let entry = WP_TABLE + i * WP_STRIDE;
        c.bus.write32(entry + WP_LIGHT_GLOW, holder);
        c.bus.write32(holder, obj);
        c.bus.write32(obj + WP_OBJ_VTABLE, vt);
        let delta = (r.next_u32() as i16) as u16;
        c.bus.write16(vt + slot, delta);
        c.bus.write32(vt + slot + 4, FAKE);
        c.bus.write32(VALUE, r.edge_f32());
        c.g[A0][0] = ((r.next_u32() as u64) << 32) | i as u64;
    }

    pair_float!(
        old_glow08,
        new_glow08,
        ssx3_ee::s09::f_002eedb0__generated,
        a_world_painter_get_light_glow08
    );

    /// One path: the view entry holder at +0x8, the object and v-table, slot 0x68 a fake
    /// returning a float pointer; the unwind path of the call is not reached by boundary
    /// (fake_det never unwinds).
    #[test]
    fn world_painter_get_light_glow08_boundary() {
        fakes::boundary_mapped(
            old_glow08,
            new_glow08,
            64,
            &|c, seed| view_setup(c, seed, VT_GLOW08),
            value_map,
            &[],
        );
    }

    pair_float!(
        old_glow10,
        new_glow10,
        ssx3_ee::s09::f_002eedf8__generated,
        a_world_painter_get_light_glow10
    );

    /// One path: the view entry holder at +0x8, the object and v-table, slot 0x70 a fake
    /// returning a float pointer; the unwind path of the call is not reached by boundary
    /// (fake_det never unwinds).
    #[test]
    fn world_painter_get_light_glow10_boundary() {
        fakes::boundary_mapped(
            old_glow10,
            new_glow10,
            64,
            &|c, seed| view_setup(c, seed, VT_GLOW10),
            value_map,
            &[],
        );
    }

    pair_float!(
        old_glow18,
        new_glow18,
        ssx3_ee::s09::f_002eee40__generated,
        a_world_painter_get_light_glow18
    );

    /// One path: the view entry holder at +0x8, the object and v-table, slot 0x78 a fake
    /// returning a float pointer; the unwind path of the call is not reached by boundary
    /// (fake_det never unwinds).
    #[test]
    fn world_painter_get_light_glow18_boundary() {
        fakes::boundary_mapped(
            old_glow18,
            new_glow18,
            64,
            &|c, seed| view_setup(c, seed, VT_GLOW18),
            value_map,
            &[],
        );
    }

    pair_float!(
        old_glow20,
        new_glow20,
        ssx3_ee::s09::f_002eee88__generated,
        a_world_painter_get_light_glow20
    );

    /// One path: the view entry holder at +0x8, the object and v-table, slot 0x80 a fake
    /// returning a float pointer; the unwind path of the call is not reached by boundary
    /// (fake_det never unwinds).
    #[test]
    fn world_painter_get_light_glow20_boundary() {
        fakes::boundary_mapped(
            old_glow20,
            new_glow20,
            64,
            &|c, seed| view_setup(c, seed, VT_GLOW20),
            value_map,
            &[],
        );
    }

    pair_float!(
        old_glow30,
        new_glow30,
        ssx3_ee::s09::f_002eef18__generated,
        a_world_painter_get_light_glow30
    );

    /// One path: the view entry holder at +0x8, the object and v-table, slot 0x90 a fake
    /// returning a float pointer; the unwind path of the call is not reached by boundary
    /// (fake_det never unwinds).
    #[test]
    fn world_painter_get_light_glow30_boundary() {
        fakes::boundary_mapped(
            old_glow30,
            new_glow30,
            64,
            &|c, seed| view_setup(c, seed, VT_GLOW30),
            value_map,
            &[],
        );
    }

    pair_float!(
        old_glow38,
        new_glow38,
        ssx3_ee::s09::f_002eef60__generated,
        a_world_painter_get_light_glow38
    );

    /// One path: the view entry holder at +0x8, the object and v-table, slot 0x98 a fake
    /// returning a float pointer; the unwind path of the call is not reached by boundary
    /// (fake_det never unwinds).
    #[test]
    fn world_painter_get_light_glow38_boundary() {
        fakes::boundary_mapped(
            old_glow38,
            new_glow38,
            64,
            &|c, seed| view_setup(c, seed, VT_GLOW38),
            value_map,
            &[],
        );
    }

    // --- WorldPainter_GetSurface08. ------------------------------------------------------------

    fn surface_setup(c: &mut Cpu, seed: u32) {
        let mut r = prepare(c, seed, 0x2ef038);
        let i = seed % 4;
        let holder = HOLDER_BASE + i * 0x100;
        let obj = OBJ_BASE + i * 0x100;
        let vt = VT_BASE + i * 0x100;
        let entry = WP_TABLE + i * WP_STRIDE;
        c.bus.write32(entry + WP_SURFACE_HOLDER, holder);
        c.bus.write32(holder, obj);
        c.bus.write32(obj + WP_OBJ_VTABLE, vt);
        let delta = (r.next_u32() as i16) as u16;
        c.bus.write16(vt + VT_SURFACE08, delta);
        c.bus.write32(vt + VT_SURFACE08 + 4, FAKE);
        c.bus.write32(entry + WP_SURFACE_BLEND, r.edge_f32());
        c.bus.write32(VALUE, r.edge_f32());
        c.g[A0][0] = ((r.next_u32() as u64) << 32) | i as u64;
    }

    pair_float!(
        old_surface08,
        new_surface08,
        ssx3_ee::s09::f_002ef038__generated,
        a_world_painter_get_surface08
    );

    /// One path: read the surface holder, call slot 0x120, read the blend at `+0x24` and the
    /// value, return `value * (1 - blend)` with edge-case floats on both inputs. The call's
    /// unwind path is not reached by boundary (fake_det never unwinds).
    #[test]
    fn world_painter_get_surface08_boundary() {
        fakes::boundary_mapped(
            old_surface08,
            new_surface08,
            64,
            &|c, seed| surface_setup(c, seed),
            value_map,
            &[],
        );
    }

    // --- PS2AIVisualEffectsMan forwards. -------------------------------------------------------

    fn ai_fx_setup(c: &mut Cpu, seed: u32, slot: u32) {
        let mut r = prepare(c, seed, 0x2f0400u64 ^ slot as u64);
        c.bus.write32(AI_SELF, AI_IMP);
        c.bus.write32(AI_IMP, AI_VT);
        c.bus.write16(AI_VT + slot, (r.next_u32() as i16) as u16);
        c.bus.write32(AI_VT + slot + 4, FAKE);
        c.g[A0][0] = ((r.next_u32() as u64) << 32) | AI_SELF as u64;
    }

    pair_u64!(
        old_update,
        new_update,
        ssx3_ee::s09::f_002f04b0__generated,
        a_ps2_ai_visual_effects_man_update
    );

    /// One path: load the implementation pointer, call its v-table slot 0x10 and return the
    /// callee's whole answer. The call's unwind path is not reached by boundary.
    #[test]
    fn ps2_ai_visual_effects_man_update_boundary() {
        fakes::boundary_mapped(
            old_update,
            new_update,
            64,
            &|c, seed| ai_fx_setup(c, seed, 0x10),
            value_map,
            &[],
        );
    }

    pair_u64!(
        old_render,
        new_render,
        ssx3_ee::s09::f_002f04e0__generated,
        a_ps2_ai_visual_effects_man_render
    );

    /// One path: load the implementation pointer, call its v-table slot 0x18 and return the
    /// callee's whole answer. The call's unwind path is not reached by boundary.
    #[test]
    fn ps2_ai_visual_effects_man_render_boundary() {
        fakes::boundary_mapped(
            old_render,
            new_render,
            64,
            &|c, seed| ai_fx_setup(c, seed, 0x18),
            value_map,
            &[],
        );
    }

    // --- cAirStreamerFX_ctor. ------------------------------------------------------------------

    fn air_ctor_setup(c: &mut Cpu, seed: u32) {
        let mut r = prepare(c, seed, 0x2ef3b0);
        arm(c);
        fill(c, &mut r, AIR_SELF, 0x800 / 4);
        fill(c, &mut r, AIR_BODY, 0x800 / 4);
        c.bus.write32(AIR_SELF, AIR_BODY);
        fill(c, &mut r, AIR_FX_TABLE1, AIR_FX_TABLE1_LEN / 4);
        fill(c, &mut r, AIR_FX_TABLE2, AIR_FX_TABLE2_LEN / 4);
        c.g[A0][0] = ((r.next_u32() as u64) << 32) | AIR_SELF as u64;
        c.g[A1][0] = if seed % 2 == 0 {
            0
        } else {
            ((r.next_u32() as u64) << 32) | (r.next_u32() | 1) as u64
        };
    }

    pair_u64!(
        old_air_ctor,
        new_air_ctor,
        ssx3_ee::s09::f_002ef3b0__generated,
        a_c_air_streamer_fx_ctor
    );

    /// Both `a1` modes: nonzero runs `Rider_ctor` on `self + 0x20`, stores that pointer at
    /// `self + 0` and skips the table copies; zero copies and patches both static tables into
    /// the scratch frame and points `+0x6e8`/`+0x6c0` at it. Both then allocate the buffer into
    /// `self + 4`, call `cAirStreamerFX_Reset` and return the whole `self`. The call unwind
    /// paths and the loop event back edges are not reached (fake_det never unwinds; no cycles
    /// are charged).
    #[test]
    fn c_air_streamer_fx_ctor_boundary() {
        fakes::boundary_mapped(
            old_air_ctor,
            new_air_ctor,
            48,
            &|c, seed| air_ctor_setup(c, seed),
            air_ctor_map,
            &[],
        );
    }

    // --- VisualEffectsMan_ctor. ----------------------------------------------------------------

    fn vef_setup(c: &mut Cpu, seed: u32) {
        let mut r = prepare(c, seed, 0x2eff98);
        c.pc = 0x002e_ff98;
        fill(c, &mut r, VEF_SELF, 0x80 / 4);
        fill(c, &mut r, VEF_TABLE, 0x300 / 4);
        c.bus.write32(GAME_GP + GP_RENDER_STATE_TABLE, VEF_TABLE);
        c.bus.write32(GAME_GP + GP_GLOW_FLAGS, r.next_u32());
        c.bus.write32(GAME_GP + GP_GLOW_BLEND, r.next_u32());
        c.bus.write32(GAME_GP + GP_VISUAL_EFFECTS_MAN, r.next_u32());
        c.g[A0][0] = ((r.next_u32() as u64) << 32) | VEF_SELF as u64;
    }

    pair_u64!(
        old_vef,
        new_vef,
        ssx3_ee::s09::f_002eff98__generated,
        a_visual_effects_man_ctor
    );

    /// Leaf straight line (no calls, no branches at the entry): the 17 cleared fields, v-table,
    /// the three `gp` stores and the four texture ids plus 30 cleared words of the render-state
    /// table. The dispatcher's other resume entries are unreachable from the entry.
    #[test]
    fn visual_effects_man_ctor_boundary() {
        fakes::boundary_mapped(
            old_vef,
            new_vef,
            64,
            &|c, seed| vef_setup(c, seed),
            fakes::kernel_map,
            &[],
        );
    }

    // --- WorldPainter_GetIrradianceName3. ------------------------------------------------------

    fn irradiance_setup(c: &mut Cpu, seed: u32) {
        let mut r = prepare(c, seed, 0x2ef1f0);
        let k = (r.next_u32() % 4) as u32;
        let ready = seed % 2 == 0;
        c.bus.write32(
            GAME_GP + GP_PAINTER_READY,
            if ready { 1 + (r.next_u32() & 7) } else { 0 },
        );
        let holder = HOLDER_BASE + k * 0x100;
        let obj = OBJ_BASE + k * 0x100;
        let vt = VT_BASE + k * 0x100;
        let entry = WP_TABLE + k * WP_STRIDE;
        c.bus.write32(entry + WP_IRRADIANCE_HOLDER, holder);
        c.bus.write32(holder, obj);
        c.bus.write32(obj + WP_OBJ_VTABLE, vt);
        c.bus
            .write16(vt + VT_IRRADIANCE_NAME, (r.next_u32() as i16) as u16);
        c.bus.write32(vt + VT_IRRADIANCE_NAME + 4, FAKE);
        c.bus.write32(VALUE, r.edge_f32());
        c.g[A0][0] = ((r.next_u32() as u64) << 32) | k as u64;
    }

    pair_u64!(
        old_irradiance,
        new_irradiance,
        ssx3_ee::s09::f_002ef1f0__generated,
        a_world_painter_get_irradiance_name3
    );

    /// Both branches: `gp + 0xa74 != 0` returns `gp + 0x24c0`; zero follows
    /// `views[i].holder(+0x1c) -> object -> v-table slot 0x140` and returns the callee's pointer.
    /// The call's unwind path is not reached by boundary.
    #[test]
    fn world_painter_get_irradiance_name3_boundary() {
        fakes::boundary_mapped(
            old_irradiance,
            new_irradiance,
            64,
            &|c, seed| irradiance_setup(c, seed),
            value_map,
            &[],
        );
    }

    // --- cAirStreamerFX_dtor. ------------------------------------------------------------------

    fn air_dtor_setup(c: &mut Cpu, seed: u32) {
        let mut r = prepare(c, seed, 0x2ef530);
        arm(c);
        fill(c, &mut r, DTOR_SELF, 0x40 / 4);
        fill(c, &mut r, DTOR_BODY, 0x800 / 4);
        fill(c, &mut r, AIR_FX_TABLE1, AIR_FX_TABLE1_LEN / 4);
        fill(c, &mut r, AIR_FX_TABLE2, AIR_FX_TABLE2_LEN / 4);
        c.bus.write32(DTOR_SELF, DTOR_BODY);
        let has_buf = (seed / 12) % 2 != 0;
        c.bus.write32(
            DTOR_SELF + AIR_FX_BUFFER_PTR,
            if has_buf { DTOR_ARG } else { 0 },
        );
        let flags: u64 = match seed % 12 {
            0 => 0,
            1 => 1,
            2 => 2,
            3 => 3,
            4 => 4,
            5 => 5,
            6 => 6,
            7 => 7,
            8 => 0x0000_0001_0000_0000,
            9 => 0xffff_ffff_0000_0000,
            10 => 0x0000_0001_0000_0003,
            _ => 0x0000_0001_0000_0002,
        };
        c.g[A0][0] = ((r.next_u32() as u64) << 32) | DTOR_SELF as u64;
        c.g[A1][0] = flags;
    }

    pair_u64!(
        old_air_dtor,
        new_air_dtor,
        ssx3_ee::s09::f_002ef530__generated,
        a_c_air_streamer_fx_dtor
    );

    /// Branches: flags zero copies/patches the two tables and points `+0x6e8`/`+0x6c0` at the
    /// frame (with the buffer pointer null and nonzero); flags nonzero skips the copies (low
    /// and high-only flag words); buffer pointer null/nonzero picks `EA_MemFree`; bit 2 picks
    /// `Rider_dtor` on `*self`; bit 1 (`__builtin_delete`) returns its whole answer. The call
    /// unwind paths and the copy-loop event back edges are not reached by boundary.
    #[test]
    fn c_air_streamer_fx_dtor_boundary() {
        fakes::boundary(old_air_dtor, new_air_dtor, 96, &|c, seed| {
            air_dtor_setup(c, seed)
        });
    }

    // --- PS2VisualEffectsMan_ctor. -------------------------------------------------------------

    fn ps2_ctor_setup(c: &mut Cpu, seed: u32) {
        let mut r = prepare(c, seed, 0x2f0548);
        arm(c);
        fill(c, &mut r, PS2_SELF, 0x80 / 4);
        fill(c, &mut r, ALLOC_BASE, 0x200 / 4);
        c.g[A0][0] = ((r.next_u32() as u64) << 32) | PS2_SELF as u64;
    }

    pair_u64!(
        old_ps2_ctor,
        new_ps2_ctor,
        ssx3_ee::s09::f_002f0548__generated,
        a_ps2_visual_effects_man_ctor
    );

    /// One straight-line path: base `VisualEffectsMan_ctor`, PS2 v-table at `+0x44`, 17
    /// allocations with 16 v-table stores/field stores, `DetailSystem_ctor` into `+0x18` and
    /// `PathArrow_ctor` into `+0x40`, returning the whole incoming `self`. The call unwind paths
    /// are not reached by boundary.
    #[test]
    fn ps2_visual_effects_man_ctor_boundary() {
        fakes::boundary_mapped(
            old_ps2_ctor,
            new_ps2_ctor,
            32,
            &|c, seed| ps2_ctor_setup(c, seed),
            ps2_ctor_map,
            &[],
        );
    }
}
