//! `particle_10` (render), native (`docs/plans/single-loop.md`, cluster n25, list
//! `list-n25-render-particle-10`): the graphics-manager screen projection and texture-function
//! wrappers, the soft-float `__fixunssfdi`, the deferred-manager frame reset, dynamic-emitter
//! rendering, normal GIF DMA, the Bezier cache UV tessellators/aging/marking, the tube colour
//! table refresh, the view-effects reset, the tube update tail wrapper and the VBlank-start
//! interrupt handler.
//!
//! Guest objects, the graphics manager, the particle context, the Bezier cache, the live
//! deferred manager (`0x0080_95f0`), the tube vertex table (`0x0050_1440`) and the render-state
//! stack stay in guest RAM at their real layouts, reached through named offsets. Calls into code
//! that is still register-level (including already-installed owners) stay `call_full` calls by
//! address with whole 64-bit argument lanes, so the call logs match the generated twins'.
//!
//! Floats: screen projection (`half` conversion, `x/y` translation and truncation, 24-bit depth
//! clamp) uses [`FpuF32`] in the old instruction order; the Bezier UV tessellators use [`FpuF32`]
//! subtraction/multiplication/addition in the old operation order (including repeated `p += d`
//! and row-edge accumulation); the tube colour compare uses [`FpuF32::eq_s`] (denormals flushed,
//! `-0 == +0`).
//!
//! Rule 4 bridges: `PS2GraphicsMan_v92` keeps the old `0x50`-byte stack frame for its `Vec4`
//! scratch (the projection writes it, the body truncates x/y/z and copies all 16 bytes out
//! including the callee's `w`); `DynamicEmitter_Render` copies the live `0x14`-byte render-state
//! record unaligned exactly as the old `ldl/ldr`/`sdl/sdr` pairs did.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers (apart from
//! the v92 vector frame), stale argument registers for callees that ignore them, incidental `v0`
//! of void leaf bodies, the old `LO/HI`/FPU scratch leftovers (the soft-float callees compute
//! their own), and event back-edge delivery timing (native code charges no cycles; the 60 Hz
//! boundary fixtures never make an event due). Kernel services: the deferred-frame `InvalidDCache`
//! and `EA_MemSet` calls are forwarded by address to the installed wrappers; `Dma_SendGifNormal`
//! polls the GIF channel register with a bounded wait that advances through the machine's events
//! instead of spinning forever (the test hardware model completes a start immediately).

use crate::abi::{arg, arg64, farg, ret};
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::events::{deliver_event_here, event_due};
use crate::ps2f::FpuF32;
use crate::waits::{At, pass_to_event};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::emitter::{read_dyn_emitter, with_dyn_emitter};

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const UPDATE_VIEW_MATRICES: u32 = 0x0037_d968;
const PROJECT_POINT: u32 = 0x0037_dee0;
const TEX_MAN_SET_TEX_FUNCTION: u32 = 0x0036_91b0;

const GCC_EXTENDSFDF2: u32 = 0x0041_3af8;
const GCC_CMPDF2: u32 = 0x0041_2500;
const GCC_MULDF3: u32 = 0x0041_1fd8;
const GCC_FIXUNSDFSI: u32 = 0x0041_26a0;
const GCC_FLOATDIDF: u32 = 0x0041_1438;
const GCC_ADDDF3: u32 = 0x0041_1f18;
const GCC_SUBDF3: u32 = 0x0041_1f70;

const INVALID_DCACHE: u32 = 0x0042_47d8;
const EA_MEMSET: u32 = 0x003e_6448;
const SPR_STREAM_DOWNLOAD: u32 = 0x0038_f738;

const RESET_DEPTH_FOG: u32 = 0x0036_aba0;
const RESET_COLOR_FILTER: u32 = 0x0039_0458;
const RESET_BLOOM: u32 = 0x0036_c740;

const VFX_TUBE_UPDATE_COLOR_TABLE: u32 = 0x0037_25b0;
const ON_VBLANK_START: u32 = 0x0038_25f8;

// --- Guest data, layouts and constants. --------------------------------------------------------

/// `PS2GraphicsMan` fields used by the projection wrapper.
const GM_CLIP_VALID: u32 = 0x6b90;
const GM_WIDTH: u32 = 0x5a30;
const GM_HEIGHT: u32 = 0x5a34;
const GS_CENTRE: u32 = 0x4500_0000;
const Z_MAX: u64 = 0x00ff_ffff;
const V92_FRAME: u32 = 0x50;

/// `PS2GraphicsMan::texMan` at `+0x18f4`.
const TEX_MAN_PTR: u32 = 0x18f4;

/// Deferred manager (`0x6b100` bytes live at `0x0080_95f0`).
const DEFER_COUNT: u32 = 0x0;
const DEFER_RESET_FROM: u32 = 0x5_7484;
const DEFER_RESET_TO: u32 = 0x5_1480;
const DEFER_57494: u32 = 0x5_7494;
const DEFER_BUF_A: u32 = 0x6_74a0;
const DEFER_BUF_B: u32 = 0x6_78a0;
const DEFER_67CA4: u32 = 0x6_7ca4;
const DEFER_RECORD: u32 = 0x6_9ca8;
const DEFER_RECORD_TEMPLATE: u32 = 0x0050_1420;
const DEFER_RECORD_SIZE: u32 = 0x14;
const DEFER_HI: u32 = 0x6_8000;
const DEFER_69CC0: u32 = 0x1cc0;
const DEFER_69CC4: u32 = 0x1cc4;
const DEFER_69CC8: u32 = 0x1cc8;
const DEFER_6AED0: u32 = 0x2ed0;
const GP_SPR_FREE: u32 = 0x2a94;

/// Dynamic emitter fields.
#[cfg(test)]
const EM_TEX_BASE: u32 = 0x04;
#[cfg(test)]
const EM_KIND: u32 = 0x08;
#[cfg(test)]
const EM_FRAME: u32 = 0x10;
#[cfg(test)]
const EM_ACTIVE: u32 = 0x174;
#[cfg(test)]
const EM_PARTICLES: u32 = 0x1e0;
const KIND_BLEND: u32 = 0x0044_b420;

/// Particle context and render-state stack.
const PT_CTX: u32 = 0x2a90;
const PT_TEX_IDS: u32 = 0xf50;
const PT_RS_TOP: u32 = 0xe84;
const PT_VTABLE: u32 = 0x10d8;
const PT_VT_DRAW: u32 = 0x298;
const RS_SIZE: u32 = 0x14;
const RS_WORD: u32 = 0x10;

/// Bezier patch/cache layout.
const PATCH_TESS_LEVELS: u32 = 0x19c;
const SRC_CORNER_UV: u32 = 0x20;
const CACHE_COUNT: u32 = 0x0;
const CACHE_ENTRIES: u32 = 0x18;
const CACHE_FREE_LIST: u32 = 0x30;
const CACHE_FREE_COUNT: u32 = 0x3c;
const CACHE_SLOT_LIST: u32 = 0x1cc;
const CACHE_SLOT_COUNT: u32 = 0x1d8;
const ENTRY_OWNER: u32 = 0x0;
const ENTRY_FLAGS: u32 = 0x4;
const ENTRY_SLOT: u32 = 0x8;
const ENTRY_SIZE: u32 = 0xc;
const OWNER_SLOT: u32 = 0x1a6;
const ITEM_SIZE: u32 = 0x14;
const ITEM_PATCH: u32 = 0xc;
const RECORD_SIZE: u32 = 0xc;
const RECORD_FLAGS: u32 = 0x4;

/// Tube colour globals and vertex table.
const TUBE_COLOR_INT: u32 = 0x10f0;
const TUBE_COLOR_LAST: u32 = 0x1140;
const TUBE_VERTS: u32 = 0x0050_1440;
const TUBE_VERT_SIZE: u32 = 0x30;
const TUBE_VERTS_END: u32 = TUBE_VERTS + 0x106 * TUBE_VERT_SIZE;
const TUBE_VERT_R: u32 = 0x10;
const TUBE_VERTS_COUNT: u32 = 0x106;

/// GIF DMA channel 2 registers and VIF1 FIFO/mode.
const GIF_CHCR: u32 = 0x1000_a000;
const GIF_MADR: u32 = 0x1000_a010;
const GIF_QWC: u32 = 0x1000_a020;
const DMA_CHCR_STR: u64 = 0x100;
const VIF1_FIFO: u32 = 0x1000_5000;
const GIF_MODE: u32 = 0x1000_3010;
const GIF_SEND_VIF_PREFIX: u32 = 0x0044_b430;
const GIF_WAIT_BEFORE: u32 = 4;
const GIF_WAIT_AFTER: u32 = 2;

/// The bounded wait for the GIF channel (about a second of scanlines).
const WAIT_LINES: u32 = 263 * 60;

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
/// lowered when `f` unwinds.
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

/// Read eight bytes without alignment requirements (the old `ldl`/`ldr` pair).
fn rd64_unaligned(c: &mut Cpu, a: u32) -> u64 {
    let mut b = [0u8; 8];
    for (i, byte) in b.iter_mut().enumerate() {
        *byte = c.bus.read8(a.wrapping_add(i as u32));
    }
    u64::from_le_bytes(b)
}

/// Write eight bytes without alignment requirements (the old `sdl`/`sdr` pair).
fn wr64_unaligned(c: &mut Cpu, a: u32, v: u64) {
    let b = v.to_le_bytes();
    for (i, byte) in b.into_iter().enumerate() {
        c.bus.write8(a.wrapping_add(i as u32), byte);
    }
}

/// Read one `{u, v}` UV pair (two little-endian floats).
fn read_uv(c: &mut Cpu, a: u32) -> (FpuF32, FpuF32) {
    let q = rd64_unaligned(c, a);
    (FpuF32(q as u32), FpuF32((q >> 32) as u32))
}

/// Write one `{u, v}` UV pair (unaligned, as the old `copy_uv` did).
fn write_uv(c: &mut Cpu, a: u32, u: FpuF32, v: FpuF32) {
    let q = (u.0 as u64) | ((v.0 as u64) << 32);
    wr64_unaligned(c, a, q);
}

/// Copy one `0x14`-byte render state: two unaligned qwords and the word at `+0x10`. Returns the
/// word read (the old `copy_render_state_5` left it in `a2`).
fn copy_render_state(c: &mut Cpu, src: u32, dst: u32) -> u64 {
    let q0 = rd64_unaligned(c, src);
    let q1 = rd64_unaligned(c, src.wrapping_add(8));
    let w = c.lw(src.wrapping_add(RS_WORD));
    wr64_unaligned(c, dst, q0);
    wr64_unaligned(c, dst.wrapping_add(8), q1);
    c.sw(dst.wrapping_add(RS_WORD), w);
    w
}

/// `(float)half` for a `u32 >> 1` as gcc's `cvt.s.w` converts it; the input is nonnegative after
/// the logical shift, so the halve-convert-double branch is the generic fallback kept for parity.
fn half_to_float(half: u64, whole: u64) -> FpuF32 {
    if (half as i64) >= 0 {
        FpuF32::from_i32(half as i32)
    } else {
        let v = (half & 1) | sx((whole as u32) >> 2);
        let f = FpuF32::from_i32(v as i32);
        f + f
    }
}

// --- PS2GraphicsMan_v92 (0x37dd20). ------------------------------------------------------------

/// `Vec4 PS2GraphicsMan_v92(PS2GraphicsMan* gm, const Vec4* p)` (0x37dd20, hidden result pointer
/// in `a0`): refresh the view matrices if stale, project `p` into a stack vector, move x and y
/// from the 2048-centred GS area to pixels (truncating toward zero), clamp z to the 24-bit depth
/// range, copy all 16 bytes (including the callee's w) to `out`, and return the whole incoming
/// result pointer lane.
pub fn ps2_graphics_man_v92(c: &mut Cpu, out_full: u64, gm_full: u64, p_full: u64) -> R<u64> {
    let gm = gm_full as u32;
    with_frame(c, V92_FRAME, |c, frame| {
        if c.lw(gm.wrapping_add(GM_CLIP_VALID)) == 0 {
            let _ = call_full(c, UPDATE_VIEW_MATRICES, [gm_full, 0, 0, 0, 0, 0, 0, 0])?;
        }
        let _ = call_full(
            c,
            PROJECT_POINT,
            [sx(frame), gm_full, p_full, 0, 0, 0, 0, 0],
        )?;

        let width = c.lw(gm.wrapping_add(GM_WIDTH));
        let half_w = sx((width as u32) >> 1);
        let half_w = half_to_float(half_w, width);
        let left = FpuF32(GS_CENTRE) - half_w;
        let x = FpuF32(c.bus.read32(frame)) - left;
        let height = c.lw(gm.wrapping_add(GM_HEIGHT));
        let half_h = sx((height as u32) >> 1);
        let xi = x.to_i32();
        let x_word = FpuF32::from_i32(xi);
        c.bus.write32(frame, x_word.0);
        let half_h = half_to_float(half_h, height);
        let top = FpuF32(GS_CENTRE) - half_h;
        let y = FpuF32(c.bus.read32(frame.wrapping_add(4))) - top;
        let yi = y.to_i32();
        let y_word = FpuF32::from_i32(yi);
        c.bus.write32(frame.wrapping_add(4), y_word.0);
        let z = FpuF32(c.bus.read32(frame.wrapping_add(8)));
        let zi = z.to_i32();
        let depth = if zi < 0 {
            0
        } else if Z_MAX < sx(zi as u32) {
            Z_MAX
        } else {
            sx(zi as u32)
        };
        let z_word = FpuF32::from_i32(depth as i32);
        c.bus.write32(frame.wrapping_add(8), z_word.0);

        let v = c.bus.read128(frame);
        c.bus.write128(out_full as u32, v);
        Ok(out_full)
    })
}

// --- PS2GraphicsMan_SetTexFunction (0x37cbc8). -------------------------------------------------

/// `void PS2GraphicsMan_SetTexFunction(PS2GraphicsMan* g, int tex, int fn)` (0x37cbc8): forward
/// `g->texMan`, `tex` and `fn` (whole incoming lanes) to `TexMan_SetTexFunction` and return the
/// callee's whole 64-bit `v0`.
pub fn ps2_graphics_man_set_tex_function(
    c: &mut Cpu,
    this_full: u64,
    tex: u64,
    fn_: u64,
) -> R<u64> {
    let tex_man = c.lw((this_full as u32).wrapping_add(TEX_MAN_PTR));
    call_full(
        c,
        TEX_MAN_SET_TEX_FUNCTION,
        [tex_man, tex, fn_, 0, 0, 0, 0, 0],
    )
}

// --- __fixunssfdi (0x411340). ------------------------------------------------------------------

/// `unsigned long long __fixunssfdi(float x)` (0x411340, libgcc): widen the float to a soft
/// double, return 0 for negative values, take the high 32 bits via `__fixunsdfsi(d * 2^-32)`,
/// convert the high word back (halving first when it is >= 2^63), subtract it from `d` and add
/// (or subtract) the remaining low word. The rest-negative subtraction arm is kept as in the
/// original, though truncation makes the high part never exceed `d`.
pub fn fixunssfdi(c: &mut Cpu, x: FpuF32) -> R<u64> {
    c.f[12] = x.0;
    // Keep the old 0x40-byte frame so the legacy soft-float callees' frames land at the same
    // guest stack depth and observe the same uninitialised-frame bytes (e.g. `__unpack_f`
    // leaves fields that `__extendsfdf2` passes on to `__make_dp`).
    with_frame(c, 0x40, |c, _frame| {
        let d = call_full(c, GCC_EXTENDSFDF2, [0; 8])?;
        let negative = call_full(c, GCC_CMPDF2, [d, 0, 0, 0, 0, 0, 0, 0])?;
        if (negative as i64) < 0 {
            return Ok(0);
        }

        let scaled = call_full(c, GCC_MULDF3, [d, 0xf7c0u64 << 46, 0, 0, 0, 0, 0, 0])?;
        let fixed = call_full(c, GCC_FIXUNSDFSI, [scaled, 0, 0, 0, 0, 0, 0, 0])?;
        let mut hi = fixed << 32;
        let high_part = if (hi as i64) >= 0 {
            call_full(c, GCC_FLOATDIDF, [hi, 0, 0, 0, 0, 0, 0, 0])?
        } else {
            let half_fixed = (hi >> 1) | (hi & 1);
            let half = call_full(c, GCC_FLOATDIDF, [half_fixed, 0, 0, 0, 0, 0, 0, 0])?;
            call_full(c, GCC_ADDDF3, [half, half, 0, 0, 0, 0, 0, 0])?
        };

        let rest = call_full(c, GCC_SUBDF3, [d, high_part, 0, 0, 0, 0, 0, 0])?;
        let rest_cmp = call_full(c, GCC_CMPDF2, [rest, 0, 0, 0, 0, 0, 0, 0])?;
        if (rest_cmp as i64) >= 0 {
            let low = call_full(c, GCC_FIXUNSDFSI, [rest, 0, 0, 0, 0, 0, 0, 0])?;
            let low = (low << 32) >> 32;
            hi = hi.wrapping_add(low);
        } else {
            let positive = call_full(c, GCC_SUBDF3, [0, rest, 0, 0, 0, 0, 0, 0])?;
            let low = call_full(c, GCC_FIXUNSDFSI, [positive, 0, 0, 0, 0, 0, 0, 0])?;
            let low = (low << 32) >> 32;
            hi = hi.wrapping_sub(low);
        }
        Ok(hi)
    })
}

// --- DeferMan_ResetFrame (0x362cc8). -----------------------------------------------------------

/// `void DeferMan::ResetFrame(DeferMan* dm)` (0x362cc8): zero the item count and `+0x57494`,
/// restore `+0x51480` from `+0x57484`, invalidate the data cache over both `0x400`-byte buffers,
/// clear and DMA the free scratchpad over both buffers, copy the 20-byte template into the
/// record at `+0x69ca8` and reset the trailing fields.
pub fn defer_man_reset_frame(c: &mut Cpu, dm: u32) -> R<()> {
    let f = |off: u32| dm.wrapping_add(off);
    c.sw(f(DEFER_COUNT), 0);
    c.sw(f(DEFER_57494), 0);
    let start = c.lw(f(DEFER_RESET_FROM));
    c.sw(f(DEFER_RESET_TO), start);

    let buf_a = f(DEFER_BUF_A);
    let buf_b = f(DEFER_BUF_B);
    let _ = call_full(
        c,
        INVALID_DCACHE,
        [sx(buf_a), sx(buf_a.wrapping_add(0x3ff)), 0, 0, 0, 0, 0, 0],
    )?;
    let _ = call_full(
        c,
        INVALID_DCACHE,
        [sx(buf_b), sx(buf_b.wrapping_add(0x3ff)), 0, 0, 0, 0, 0, 0],
    )?;

    let gp = c.g[GP][0] as u32;
    let spr = c.lw(gp.wrapping_add(GP_SPR_FREE));
    let _ = call_full(c, EA_MEMSET, [spr, 0, 0x400, 0, 0, 0, 0, 0])?;
    let _ = call_full(c, SPR_STREAM_DOWNLOAD, [sx(buf_a), 0x400, 2, 0, 0, 0, 0, 0])?;
    let _ = call_full(c, SPR_STREAM_DOWNLOAD, [sx(buf_b), 0x400, 2, 0, 0, 0, 0, 0])?;

    c.sw(f(DEFER_67CA4), 0);
    let record = f(DEFER_RECORD);
    let t = DEFER_RECORD_TEMPLATE;
    let q0 = rd64_unaligned(c, t);
    let q1 = rd64_unaligned(c, t.wrapping_add(8));
    let last = c.lw(t.wrapping_add(DEFER_RECORD_SIZE - 4));
    wr64_unaligned(c, record, q0);
    wr64_unaligned(c, record.wrapping_add(8), q1);
    c.sw(record.wrapping_add(DEFER_RECORD_SIZE - 4), last);

    let hi = f(DEFER_HI);
    c.sw(hi.wrapping_add(DEFER_69CC4), u64::MAX);
    c.sw(hi.wrapping_add(DEFER_6AED0), 0);
    c.sw(hi.wrapping_add(DEFER_69CC0), u64::MAX);
    c.sw(hi.wrapping_add(DEFER_69CC8), 0);
    Ok(())
}

// --- DynamicEmitter_Render (0x371380). ---------------------------------------------------------

/// `void DynamicEmitter_Render(Emitter* self, int blend)` (0x371380): if the emitter is active,
/// has particles and its current animation frame has a non-negative texture, fold the kind's
/// blend mode and `blend` into its render state, push a copy of that state on the particle
/// context's render-state stack, draw through the renderer's `vt+0x298` slot and pop the stack.
/// The virtual call keeps the old scratch lanes (`this + delta`, whole emitter, the state word
/// read at `+0x1f4`, and the masked blend word).
pub fn dynamic_emitter_render(c: &mut Cpu, em_full: u64, blend: u32) -> R<()> {
    let em = em_full as u32;
    let (active, particles, time, base, kind) = read_dyn_emitter(c, em, |d| {
        (
            d.enabled,
            d.enabled_count,
            d.current_flip_texture,
            d.texture_id as u32,
            d.blend_mode,
        )
    });
    if active == 0 || particles == 0 {
        return Ok(());
    }
    let gp = c.g[GP][0] as u32;
    let ctx = c.lw(gp.wrapping_add(PT_CTX)) as u32;
    let frame = FpuF32(time.to_bits()).to_i32() as u32;
    let index = base.wrapping_add(frame);
    let tex = c.lw(ctx
        .wrapping_add(PT_TEX_IDS)
        .wrapping_add(index.wrapping_shl(2)));
    if (tex as i64) < 0 {
        return Ok(());
    }

    let mode = c.lw(KIND_BLEND.wrapping_add(kind.wrapping_shl(2))) as u32;
    let masked_blend = (blend << 5) & 0x3e0;
    // Patch the layer, blend and texture bits; the render state is the patched draw state.
    let (state, state_word) = with_dyn_emitter(c, em, |d| {
        d.draw_bits[1] = (d.draw_bits[1] & !0x7c) | ((mode << 2) & 0x7c);
        d.draw_bits[2] = (d.draw_bits[2] & !0x3e0) | masked_blend;
        d.draw_ids[0] = tex as u16;
        let mut state = [0u8; RS_SIZE as usize];
        for (k, w) in d.draw_bits.iter().enumerate() {
            state[4 * k..4 * k + 4].copy_from_slice(&w.to_le_bytes());
        }
        state[0x10..0x12].copy_from_slice(&d.draw_ids[0].to_le_bytes());
        state[0x12..0x14].copy_from_slice(&d.draw_ids[1].to_le_bytes());
        let word = u32::from_le_bytes(state[0x10..0x14].try_into().expect("word"));
        (state, word as u64)
    });

    let top = c.lw(ctx.wrapping_add(PT_RS_TOP)) as u32;
    let _ = copy_render_state(c, top, top.wrapping_add(RS_SIZE));
    let top = c.lw(ctx.wrapping_add(PT_RS_TOP)) as u32;
    let new_top = top.wrapping_add(RS_SIZE);
    c.sw(ctx.wrapping_add(PT_RS_TOP), new_top as u64);
    let q = |at: usize| u64::from_le_bytes(state[at..at + 8].try_into().expect("qword"));
    wr64_unaligned(c, new_top, q(0));
    wr64_unaligned(c, new_top.wrapping_add(8), q(8));
    c.sw(new_top.wrapping_add(RS_WORD), state_word);

    let vt = c.lw(ctx.wrapping_add(PT_VTABLE)) as u32;
    let delta = c.lh(vt.wrapping_add(PT_VT_DRAW)) as u32;
    let target = c.lw(vt.wrapping_add(PT_VT_DRAW + 4)) as u32;
    let receiver = sx(ctx.wrapping_add(delta));
    let _ = call_full(
        c,
        target,
        [
            receiver,
            em_full,
            state_word,
            masked_blend as u64,
            0,
            0,
            0,
            0,
        ],
    )?;

    let top = c.lw(ctx.wrapping_add(PT_RS_TOP)) as u32;
    c.sw(
        ctx.wrapping_add(PT_RS_TOP),
        top.wrapping_sub(RS_SIZE) as u64,
    );
    Ok(())
}

// --- Dma_SendGifNormal (0x371940). -------------------------------------------------------------

/// Wait for GIF DMA channel 2's start bit to clear, advancing through scanlines (and delivering
/// due events) and halting after about a second if it never does.
fn wait_gif_idle(c: &mut Cpu, head: u32) -> R<()> {
    let mut lines = 0u32;
    while c.lw(GIF_CHCR) & DMA_CHCR_STR != 0 {
        if lines >= WAIT_LINES {
            c.fatal(head, "Dma_SendGifNormal: the GIF channel stays busy");
            return Err(Unwound);
        }
        lines += 1;
        let pc = c.pc;
        pass_to_event(c, At::Head(head));
        c.pc = pc;
    }
    Ok(())
}

/// `void Dma_SendGifNormal(void* madr, int qwc, int flags)` (0x371940): send `qwc` quadwords at
/// `madr` to the GIF through DMA channel 2 in normal mode; `flags & 4` waits for idle first,
/// pushes the `MSKPATH3` quadword at `0x44b430` into the VIF1 FIFO, sets `GIF_MODE = 4`, programs
/// MADR (scratchpad addresses above `0x6fffffff` become `(madr & 0x3ff0) | 0x80000000`), QWC and
/// `CHCR = 0x101`, and `flags & 2` waits for completion.
pub fn dma_send_gif_normal(c: &mut Cpu, madr: u64, qwc: u32, flags: u32) -> R<()> {
    if flags & GIF_WAIT_BEFORE != 0 {
        wait_gif_idle(c, 0x0037_1970)?;
    }
    let prefix = c.bus.read128(GIF_SEND_VIF_PREFIX);
    c.bus.write128(VIF1_FIFO, prefix);
    c.sw(GIF_MODE, 4);
    let address = if madr > 0x6fff_ffff {
        ((madr as u32) & 0x3ff0) | 0x8000_0000
    } else {
        madr as u32
    };
    c.sw(GIF_MADR, address as u64);
    c.sw(GIF_QWC, qwc as u64);
    c.sw(GIF_CHCR, 0x101);
    if flags & GIF_WAIT_AFTER != 0 {
        wait_gif_idle(c, 0x0037_1a30)?;
    }
    Ok(())
}

// --- BezierPatchCache_TessUVs (0x374298). -----------------------------------------------------

/// `void BezierPatchCache_TessUVs(Patch* self, Src* src, UV* out, int lod)` (0x374298): read the
/// four corner UVs, advance the left/right row edges by `(corner - corner) / (n - 1)` and emit an
/// `n x n` grid row by row, each row advancing from the left edge to the right edge by repeated
/// addition.
pub fn bezier_patch_cache_tess_uvs(c: &mut Cpu, patch: u32, src: u32, out: u32, lod: u32) {
    let level = patch.wrapping_add(lod.wrapping_shl(2));
    let n_word = c.lw(level.wrapping_add(PATCH_TESS_LEVELS));
    let n = n_word as u32;
    let corners = src.wrapping_add(SRC_CORNER_UV);
    let (mut c0u, mut c0v) = read_uv(c, corners);
    let (mut c1u, mut c1v) = read_uv(c, corners.wrapping_add(8));
    let (c2u, c2v) = read_uv(c, corners.wrapping_add(0x10));
    let (c3u, c3v) = read_uv(c, corners.wrapping_add(0x18));
    let n1 = FpuF32::from_i32(n.wrapping_sub(1) as i32);
    let step = FpuF32::ONE.div(n1);
    let dlu = (c2u - c0u) * step;
    let dlv = (c2v - c0v) * step;
    let dru = (c3u - c1u) * step;
    let drv = (c3v - c1v) * step;

    let mut out = out;
    if (n_word as i64) > 0 {
        for _ in 0..n {
            let ru = c1u - c0u;
            let rv = c1v - c0v;
            let du = ru * step;
            let dv = rv * step;
            let mut pu = c0u;
            let mut pv = c0v;
            for _ in 0..n {
                write_uv(c, out, pu, pv);
                out = out.wrapping_add(8);
                pu = pu + du;
                pv = pv + dv;
            }
            c0u = c0u + dlu;
            c0v = c0v + dlv;
            c1u = c1u + dru;
            c1v = c1v + drv;
        }
    }
}

// --- BezierPatchCache_ReleaseUnused (0x374b38). -----------------------------------------------

/// `void BezierPatchCache_ReleaseUnused(BezierPatchCache* cache)` (0x374b38): age each level's
/// entries: flag 4 (used this frame) clears to flag-free, else flag 8 (used last frame) clears,
/// else any other non-empty entry is released (owner slot becomes -1, its slot returns to the
/// slot list when non-negative, and its index returns to the free list).
pub fn bezier_patch_cache_release_unused(c: &mut Cpu, cache: u32) {
    for level in 0..3u32 {
        let count = c.lw(cache.wrapping_add(CACHE_COUNT).wrapping_add(level << 2));
        let entries = c.lw(cache.wrapping_add(CACHE_ENTRIES).wrapping_add(level << 2)) as u32;
        if (count as i64) <= 0 {
            continue;
        }
        let free_count = cache
            .wrapping_add(CACHE_FREE_COUNT)
            .wrapping_add(level << 2);
        let free_list = cache.wrapping_add(CACHE_FREE_LIST).wrapping_add(level << 2);
        let slot_count = cache
            .wrapping_add(CACHE_SLOT_COUNT)
            .wrapping_add(level << 2);
        let slot_list = cache.wrapping_add(CACHE_SLOT_LIST).wrapping_add(level << 2);
        let mut entry = entries;
        let mut j: u64 = 0;
        loop {
            let flags = c.lw(entry.wrapping_add(ENTRY_FLAGS));
            if flags & 4 != 0 {
                c.sw(entry.wrapping_add(ENTRY_FLAGS), flags & !4);
            } else if flags & 8 != 0 {
                c.sw(entry.wrapping_add(ENTRY_FLAGS), flags & !8);
            } else if flags != 0 {
                let owner = c.lw(entry.wrapping_add(ENTRY_OWNER)) as u32;
                c.sw(entry.wrapping_add(ENTRY_FLAGS), 0);
                c.sh(
                    owner.wrapping_add(level << 1).wrapping_add(OWNER_SLOT),
                    0xffff,
                );
                let slot = c.lw(entry.wrapping_add(ENTRY_SLOT));
                if (slot as i64) >= 0 {
                    let n = c.lw(slot_count) as u32;
                    let list = c.lw(slot_list) as u32;
                    c.sw(list.wrapping_add(n.wrapping_shl(2)), slot);
                    c.sw(slot_count, n.wrapping_add(1) as u64);
                    c.sw(entry.wrapping_add(ENTRY_SLOT), u64::MAX);
                }
                let n = c.lw(free_count) as u32;
                let list = c.lw(free_list) as u32;
                c.sw(list.wrapping_add(n.wrapping_shl(2)), j);
                c.sw(free_count, n.wrapping_add(1) as u64);
            }
            j = sx((j as u32).wrapping_add(1));
            entry = entry.wrapping_add(ENTRY_SIZE);
            if !((j as i64) < (count as i64)) {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, 0x0037_4bc0);
            }
        }
        if level + 1 < 3 && event_due(c) {
            deliver_event_here(c, 0x0037_4b78);
        }
    }
}

// --- VfxTube_UpdateColorTable (0x3725b0). -----------------------------------------------------

/// `void VfxTube_UpdateColorTable()` (0x3725b0): when the three wanted integer colours at
/// `gp+0x10f0..` converted to float differ (PS2 compare) from the floats last applied at
/// `gp+0x1140..`, write the colour words into all `0x106` vertices of the tube table at
/// `0x00501440` and remember the converted floats. A leaf.
pub fn vfx_tube_update_color_table(c: &mut Cpu) {
    let gp = c.g[GP][0] as u32;
    let int_addr = |i: u32| gp.wrapping_add(TUBE_COLOR_INT).wrapping_add(4 * i);
    let last_addr = |i: u32| gp.wrapping_add(TUBE_COLOR_LAST).wrapping_add(4 * i);
    let want_r = FpuF32::from_i32(c.bus.read32(int_addr(0)) as i32);
    let last_r = FpuF32(c.bus.read32(last_addr(0)));
    let want_g = FpuF32::from_i32(c.bus.read32(int_addr(1)) as i32);
    let last_g = FpuF32(c.bus.read32(last_addr(1)));
    let want_b = FpuF32::from_i32(c.bus.read32(int_addr(2)) as i32);
    let last_b = FpuF32(c.bus.read32(last_addr(2)));
    if last_r.eq_s(want_r) && last_g.eq_s(want_g) && last_b.eq_s(want_b) {
        return;
    }

    let r = c.lw(int_addr(0));
    let g = c.lw(int_addr(1));
    let b = c.lw(int_addr(2));
    let mut v = TUBE_VERTS;
    c.sw(v.wrapping_add(TUBE_VERT_R), r);
    loop {
        c.sw(v.wrapping_add(TUBE_VERT_R + 4), g);
        c.sw(v.wrapping_add(TUBE_VERT_R + 8), b);
        v = v.wrapping_add(TUBE_VERT_SIZE);
        if v < TUBE_VERTS_END {
            c.sw(v.wrapping_add(TUBE_VERT_R), r);
            if event_due(c) {
                deliver_event_here(c, 0x0037_2618);
            }
            continue;
        }
        break;
    }
    let _ = TUBE_VERTS_COUNT;

    let f0 = FpuF32::from_i32(c.bus.read32(int_addr(0)) as i32);
    let f1 = FpuF32::from_i32(c.bus.read32(int_addr(1)) as i32);
    let f2 = FpuF32::from_i32(c.bus.read32(int_addr(2)) as i32);
    c.bus.write32(last_addr(0), f0.0);
    c.bus.write32(last_addr(1), f1.0);
    c.bus.write32(last_addr(2), f2.0);
}

// --- BezierPatchCache_TessUV2 (0x374440). -----------------------------------------------------

/// `void BezierPatchCache_TessUV2(BezierPatchCache* self, const Rect* uv, Vec2* out, int level)`
/// (0x374440): emit an `n x n` grid (`n = self->tess_n[level]`) over the rectangle origin at
/// `uv+0x10` and size at `uv+0x18`, step = size / (n - 1); the first coordinate advances by row
/// (repeated addition) and the second by cell within each row.
pub fn bezier_patch_cache_tess_uv2(c: &mut Cpu, patch: u32, rect: u32, out: u32, lod: u32) {
    let level = patch.wrapping_add(lod.wrapping_shl(2));
    let n_word = c.lw(level.wrapping_add(PATCH_TESS_LEVELS));
    let n = n_word as u32;
    let (mut pos_u, pos_v) = read_uv(c, rect.wrapping_add(0x10));
    let (size_u, size_v) = read_uv(c, rect.wrapping_add(0x18));
    let inv = FpuF32::ONE.div(FpuF32::from_i32(n.wrapping_sub(1) as i32));
    let step_v = size_v * inv;
    let step_u = size_u * inv;
    let mut out = out;
    if (n_word as i64) > 0 {
        for _ in 0..n {
            let mut cur_v = pos_v;
            for _ in 0..n {
                write_uv(c, out, pos_u, cur_v);
                out = out.wrapping_add(8);
                cur_v = cur_v + step_v;
            }
            pos_u = pos_u + step_u;
        }
    }
}

// --- BezierPatchCache_MarkUsed2 (0x374ae0). ---------------------------------------------------

/// `void BezierPatchCache_MarkUsed2(cache, int count, Item* items, int lod, int bit)`
/// (0x374ae0): OR `(1 << (bit & 31)) | 0xc` into the flags word of each non-negative patch
/// record `items[i].patch` (`short` at `+0xc`, stride `0x14`) in `cache->lists[lod]`.
pub fn bezier_patch_cache_mark_used2(
    c: &mut Cpu,
    cache: u32,
    count_full: u64,
    items: u32,
    lod: u32,
    bit: u32,
) {
    let mask = (1u32 << (bit & 31)) | 0xc;
    if (count_full as i64) <= 0 {
        return;
    }
    let list_slot = cache
        .wrapping_add(CACHE_ENTRIES)
        .wrapping_add(lod.wrapping_shl(2));
    let mut remaining = count_full;
    let mut item = items;
    loop {
        let patch = c.lh(item.wrapping_add(ITEM_PATCH));
        if (patch as i64) >= 0 {
            let offset = (patch as u32).wrapping_mul(RECORD_SIZE);
            let list = c.lw(list_slot) as u32;
            let record = list.wrapping_add(offset);
            let old = c.lw(record.wrapping_add(RECORD_FLAGS)) as u32;
            c.sw(record.wrapping_add(RECORD_FLAGS), (old | mask) as u64);
        }
        remaining = sx((remaining as u32).wrapping_sub(1));
        item = item.wrapping_add(ITEM_SIZE);
        if remaining == 0 {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, 0x0037_4b00);
        }
    }
}

// --- PS2GraphicsMan_v115 (0x386640). -----------------------------------------------------------

/// `void PS2GraphicsMan::v115(int view)` (0x386640): reset view `view`'s depth fog, colour
/// filter and bloom screen effects to their defaults, forwarding the whole incoming `self` and
/// `view` lanes to each callee.
pub fn ps2_graphics_man_reset_view_effects(c: &mut Cpu, this_full: u64, view_full: u64) -> R<()> {
    let _ = call_full(c, RESET_DEPTH_FOG, [this_full, view_full, 0, 0, 0, 0, 0, 0])?;
    let _ = call_full(
        c,
        RESET_COLOR_FILTER,
        [this_full, view_full, 0, 0, 0, 0, 0, 0],
    )?;
    let _ = call_full(c, RESET_BLOOM, [this_full, view_full, 0, 0, 0, 0, 0, 0])?;
    Ok(())
}

// --- VfxTube_Update (0x372500). ---------------------------------------------------------------

/// `void VfxTube_Update(void)` (0x372500): tail wrapper that refreshes the tube colour table and
/// returns the callee's whole `v0`.
pub fn vfx_tube_update(c: &mut Cpu) -> R<u64> {
    call_full(c, VFX_TUBE_UPDATE_COLOR_TABLE, [0; 8])
}

// --- Renderer_VBlankStartIntc (0x3825c0). ------------------------------------------------------

/// `int Renderer_VBlankStartIntc(int cause, PS2GraphicsMan* man)` (0x3825c0): the VBlank-start
/// interrupt handler. Cause 2 (whole 64-bit compare) runs the graphics manager's VBlank hook
/// with the whole `man` lane, re-enables interrupts and returns 1; any other cause is a fatal
/// assertion (the original's `break 0`).
pub fn renderer_vblank_start_intc(c: &mut Cpu, cause_full: u64, man_full: u64) -> R<u64> {
    const VBLANK_START: u64 = 2;
    if cause_full != VBLANK_START {
        c.fatal(
            0x0038_25d0,
            "Renderer_VBlankStartIntc: cause is not VBlank start",
        );
        return Err(Unwound);
    }
    let _ = call_full(c, ON_VBLANK_START, [man_full, 0, 0, 0, 0, 0, 0, 0])?;
    c.ei();
    Ok(1)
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

fn a_ps2_graphics_man_v92(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ps2_graphics_man_v92(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_ps2_graphics_man_set_tex_function(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ps2_graphics_man_set_tex_function(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_fixunssfdi(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = fixunssfdi(c, farg(c, 0));
    done_u64(c, ra, r);
}

fn a_defer_man_reset_frame(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = defer_man_reset_frame(c, arg(c, 0));
    done_void(c, ra, r);
}

fn a_dynamic_emitter_render(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = dynamic_emitter_render(c, arg64(c, 0), arg(c, 1));
    done_void(c, ra, r);
}

fn a_dma_send_gif_normal(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = dma_send_gif_normal(c, arg64(c, 0), arg(c, 1), arg(c, 2));
    done_void(c, ra, r);
}

fn a_bezier_patch_cache_tess_uvs(c: &mut Cpu) {
    bezier_patch_cache_tess_uvs(c, arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3));
    ret(c);
}

fn a_bezier_patch_cache_release_unused(c: &mut Cpu) {
    bezier_patch_cache_release_unused(c, arg(c, 0));
    ret(c);
}

fn a_vfx_tube_update_color_table(c: &mut Cpu) {
    vfx_tube_update_color_table(c);
    ret(c);
}

fn a_bezier_patch_cache_tess_uv2(c: &mut Cpu) {
    bezier_patch_cache_tess_uv2(c, arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3));
    ret(c);
}

fn a_bezier_patch_cache_mark_used2(c: &mut Cpu) {
    bezier_patch_cache_mark_used2(c, arg(c, 0), arg64(c, 1), arg(c, 2), arg(c, 3), arg(c, 4));
    ret(c);
}

fn a_ps2_graphics_man_reset_view_effects(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ps2_graphics_man_reset_view_effects(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_vfx_tube_update(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = vfx_tube_update(c);
    done_u64(c, ra, r);
}

fn a_renderer_vblank_start_intc(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = renderer_vblank_start_intc(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0037_dd20, a_ps2_graphics_man_v92, "PS2GraphicsMan_v92"),
    (
        0x0037_cbc8,
        a_ps2_graphics_man_set_tex_function,
        "PS2GraphicsMan_SetTexFunction",
    ),
    (0x0041_1340, a_fixunssfdi, "__fixunssfdi"),
    (0x0036_2cc8, a_defer_man_reset_frame, "DeferMan_ResetFrame"),
    (
        0x0037_1380,
        a_dynamic_emitter_render,
        "DynamicEmitter_Render",
    ),
    (0x0037_1940, a_dma_send_gif_normal, "Dma_SendGifNormal"),
    (
        0x0037_4298,
        a_bezier_patch_cache_tess_uvs,
        "BezierPatchCache_TessUVs",
    ),
    (
        0x0037_4b38,
        a_bezier_patch_cache_release_unused,
        "BezierPatchCache_ReleaseUnused",
    ),
    (
        0x0037_25b0,
        a_vfx_tube_update_color_table,
        "VfxTube_UpdateColorTable",
    ),
    (
        0x0037_4440,
        a_bezier_patch_cache_tess_uv2,
        "BezierPatchCache_TessUV2",
    ),
    (
        0x0037_4ae0,
        a_bezier_patch_cache_mark_used2,
        "BezierPatchCache_MarkUsed2",
    ),
    (
        0x0038_6640,
        a_ps2_graphics_man_reset_view_effects,
        "PS2GraphicsMan_v115",
    ),
    (0x0037_2500, a_vfx_tube_update, "VfxTube_Update"),
    (
        0x0038_25c0,
        a_renderer_vblank_start_intc,
        "Renderer_VBlankStartIntc",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, fill};
    use crate::ssx3_ee;
    use ssx3_ee_rt::Cpu;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, V0};
    use ssx3_ee_rt::cpu::sx;
    use std::ptr::addr_of_mut;

    /// This module's gate word and magic (`target/gate/native/n25/gates.tsv` row `particle_10`).
    const GATE: u32 = DATA + 0x3930;
    const MAGIC: u32 = 0x5e25_0024;

    /// Private fixture range: `DATA + 0xfc_0000 .. DATA + 0x100_0000`.
    const BASE: u32 = DATA + 0xfc_0000;
    const RESULT: u32 = BASE + 0x3_ff00;

    const V92_CTRL: u32 = BASE + 0x80;

    /// The live DeferMan allocation (`EA_MemAllocNamed(0x6b100, "DEFER MAN")`, render.md); its
    /// fields span more than the private fixture window, so the live object is seeded at its real
    /// address as the other render units do.
    const LIVE_DEFER: u32 = 0x0080_95f0;
    const DEFER_TEMPLATE: u32 = 0x0050_1420;

    fn put16(c: &mut Cpu, a: u32, v: u16) {
        c.bus.write16(a, v);
    }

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
        c.bus.write64(RESULT, 0);
        c.bus.write32(GATE, MAGIC);
        r
    }

    // --- Gated fake callees. -------------------------------------------------------------------

    fn fake_update_view_matrices(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_update_view_matrices),
                ssx3_ee::s12::f_0037d968__generated,
            );
        }
        c.g[V0][0] = 0x1111_2222_3333_4444;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_project_point(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_project_point),
                ssx3_ee::s12::f_0037dee0__generated,
            );
        }
        let mode = c.bus.read32(V92_CTRL) % 6;
        let vals: [u32; 4] = match mode {
            0 => [
                (2100.5f32).to_bits(),
                (1900.25f32).to_bits(),
                (12.75f32).to_bits(),
                (7.5f32).to_bits(),
            ],
            1 => [
                (1000.0f32).to_bits(),
                (100.0f32).to_bits(),
                (-12.5f32).to_bits(),
                (-3.25f32).to_bits(),
            ],
            2 => [
                (2048.0f32).to_bits(),
                (2048.0f32).to_bits(),
                (16777216.0f32).to_bits(),
                0.0f32.to_bits(),
            ],
            3 => [
                (2048.0f32).to_bits(),
                (2048.0f32).to_bits(),
                (16777215.0f32).to_bits(),
                1.0f32.to_bits(),
            ],
            4 => [
                (2048.0f32).to_bits(),
                (2048.0f32).to_bits(),
                (-0.5f32).to_bits(),
                2.0f32.to_bits(),
            ],
            _ => [
                (2048.0f32).to_bits(),
                (2048.0f32).to_bits(),
                (1.5e9f32).to_bits(),
                3.0f32.to_bits(),
            ],
        };
        let out = c.g[A0][0] as u32;
        for (i, v) in vals.into_iter().enumerate() {
            c.bus.write32(out.wrapping_add(4 * i as u32), v);
        }
        c.g[V0][0] = out as u64;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_tex_man_set_tex_function(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_tex_man_set_tex_function),
                ssx3_ee::s12::f_003691b0__generated,
            );
        }
        let h = c.g[A0][0] ^ c.g[A1][0].rotate_left(13) ^ c.g[A2][0].rotate_left(29);
        c.g[V0][0] = fakes::mix(h ^ 0x3691_b000);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_invalid_dcache(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_invalid_dcache),
                ssx3_ee::s15::f_004247d8__generated,
            );
        }
        c.g[V0][0] = 0x5555;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_memset(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_memset),
                ssx3_ee::s14::f_003e6448__generated,
            );
        }
        c.g[V0][0] = 0x6666;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_spr_download(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_spr_download),
                ssx3_ee::s12::f_0038f738__generated,
            );
        }
        c.g[V0][0] = 0x7777;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_reset_depth_fog(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_reset_depth_fog),
                ssx3_ee::s12::f_0036aba0__generated,
            );
        }
        c.g[V0][0] = 0x1111_0000_0000_0001;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_reset_color_filter(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_reset_color_filter),
                ssx3_ee::s12::f_00390458__generated,
            );
        }
        c.g[V0][0] = 0x2222_0000_0000_0002;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_reset_bloom(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_reset_bloom),
                ssx3_ee::s12::f_0036c740__generated,
            );
        }
        c.g[V0][0] = 0x3333_0000_0000_0003;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_vfx_tube_update_color_table(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_vfx_tube_update_color_table),
                ssx3_ee::s12::f_003725b0__generated,
            );
        }
        c.g[V0][0] = 0xdead_beef_0000_1234;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_on_vblank_start(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_on_vblank_start),
                ssx3_ee::s12::f_003825f8__generated,
            );
        }
        c.g[V0][0] = 0x7777_7777_7777_7777;
        c.pc = c.g[RA][0] as u32;
    }

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_0037D968),
                fake_update_view_matrices,
                prev_cell(fake_update_view_matrices),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_0037DEE0),
                fake_project_point,
                prev_cell(fake_project_point),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_003691B0),
                fake_tex_man_set_tex_function,
                prev_cell(fake_tex_man_set_tex_function),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_004247D8),
                fake_invalid_dcache,
                prev_cell(fake_invalid_dcache),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003E6448),
                fake_memset,
                prev_cell(fake_memset),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_0038F738),
                fake_spr_download,
                prev_cell(fake_spr_download),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_0036ABA0),
                fake_reset_depth_fog,
                prev_cell(fake_reset_depth_fog),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_00390458),
                fake_reset_color_filter,
                prev_cell(fake_reset_color_filter),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_0036C740),
                fake_reset_bloom,
                prev_cell(fake_reset_bloom),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_003725B0),
                fake_vfx_tube_update_color_table,
                prev_cell(fake_vfx_tube_update_color_table),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_003825F8),
                fake_on_vblank_start,
                prev_cell(fake_on_vblank_start),
            );
        });
        c.bus.write32(GATE, MAGIC);
    }

    // --- PS2GraphicsMan_v92. ------------------------------------------------------------------
    // Branches: clip matrices valid (no UpdateViewMatrices call) and stale (call); both
    // UpdateViewMatrices and ProjectPoint calls with whole gm/p lanes; half conversion positive
    // widths (including high-bit widths that halve via the logical shift) and odd/edge sizes;
    // x/y subtraction and truncation to positive and negative results; z negative (depth 0),
    // non-negative below/at/above the 24-bit clamp; full 16-byte copy to aligned-down out pointer
    // including the callee's w word; whole 64-bit result pointer returned. The stale negative
    // branch of half_to_float is unreachable because `u32 >> 1` is non-negative.

    fn old_v92(c: &mut Cpu) {
        ssx3_ee::s12::f_0037dd20__generated(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    fn new_v92(c: &mut Cpu) {
        a_ps2_graphics_man_v92(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    #[test]
    fn ps2_graphics_man_v92_boundary() {
        fakes::boundary(old_v92, new_v92, 120, &|c, seed| {
            let mut r = prepare(c, seed, 0x0037_dd20);
            arm(c);
            let gm = BASE + 0x1000;
            let out = BASE + (seed % 5);
            let p = BASE + 0x9000;
            fill(c, &mut r, BASE, 0x40 / 4);
            c.bus.write32(V92_CTRL, (seed / 5) % 6);
            put32(c, gm + GM_CLIP_VALID, if seed % 3 == 0 { 0 } else { 1 });
            let widths = [0u32, 1, 0x200, 0x1ff, 0x8000_0000, 0xffff_ffff, 0x7fff_ffff];
            let heights = [0u32, 1, 0x1c0, 0x1ff, 0x8000_0000, 0xffff_ffff, 0x4000_0000];
            let w = widths[(seed as usize / 3) % widths.len()] ^ (r.next_u32() & 0x1f);
            let h = heights[(seed as usize / 7) % heights.len()] ^ (r.next_u32() & 0x1f);
            put32(c, gm + GM_WIDTH, w);
            put32(c, gm + GM_HEIGHT, h);
            c.g[A0][0] = high_bits(&mut r, seed) | out as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 2) | gm as u64;
            c.g[A2][0] = high_bits(&mut r, seed / 3) | p as u64;
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- PS2GraphicsMan_SetTexFunction. -------------------------------------------------------
    // Branches: straight line; texMan pointer loaded from g+0x18f4 (normal and sign-extended
    // bit-31 pointer), whole tex/fn lanes (zero, sign-extended and arbitrary 64-bit), and whole
    // 64-bit callee result returned.

    fn old_set_tex(c: &mut Cpu) {
        ssx3_ee::s12::f_0037cbc8__generated(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    fn new_set_tex(c: &mut Cpu) {
        a_ps2_graphics_man_set_tex_function(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    #[test]
    fn ps2_graphics_man_set_tex_function_boundary() {
        fakes::boundary(old_set_tex, new_set_tex, 48, &|c, seed| {
            let mut r = prepare(c, seed, 0x0037_cbc8);
            arm(c);
            let g = BASE + 0x1000;
            let tex_man = match seed % 3 {
                0 => BASE + 0x2000,
                1 => 0x8000_0000 | (BASE + 0x2000),
                _ => r.next_u32(),
            };
            put32(c, g + TEX_MAN_PTR, tex_man);
            put32(c, g + TEX_MAN_PTR - 4, r.next_u32());
            let tex = match seed % 5 {
                0 => 0,
                1 => 1,
                2 => 0xffff_ffff_0000_0001,
                3 => full64(&mut r),
                _ => (seed as u64 % 8) | 0x1234_0000_0000_0000,
            };
            let fn_ = match seed % 4 {
                0 => 0,
                1 => 0x1234_5678,
                2 => 0xdead_beef_1234_5678,
                _ => full64(&mut r),
            };
            c.g[A0][0] = high_bits(&mut r, seed) | g as u64;
            c.g[A1][0] = tex;
            c.g[A2][0] = fn_;
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- __fixunssfdi. ------------------------------------------------------------------------
    // Branches reached over the seeds: negative input (cmp < 0, returns 0); non-negative zero,
    // fractional, small and above 2^32 (hi >= 0, `__floatdidf` direct); above 2^63 and huge
    // (hi < 0, halve-convert-double through `__adddf3`); rest non-negative (`__fixunsdfsi` add
    // path); -0/+0, denormal, exponent-255 inf/NaN and edge bit patterns. The rest-negative
    // subtraction arm is unreachable for any float: the truncated high word never exceeds d.

    fn old_fix(c: &mut Cpu) {
        ssx3_ee::s15::f_00411340__generated(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    fn new_fix(c: &mut Cpu) {
        a_fixunssfdi(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    #[test]
    fn fixunssfdi_boundary() {
        fakes::boundary(old_fix, new_fix, 128, &|c, seed| {
            let mut r = prepare(c, seed, 0x0041_1340);
            let x: u32 = match seed % 16 {
                0 => r.next_u32() | 0x8000_0000,
                1 => 0,
                2 => 0x8000_0000,
                3 => (1000.0f32).to_bits(),
                4 => (12345.75f32).to_bits(),
                5 => (4.3e9f32).to_bits(),
                6 => (9.3e18f32).to_bits(),
                7 => (1.7e19f32).to_bits(),
                8 => (3.0e38f32).to_bits(),
                9 => 0x0000_0001,
                10 => 0x7f80_0000,
                11 => 0x7fc0_0000,
                12 => (-1.5f32).to_bits(),
                13 => (1.0f32).to_bits(),
                14 => r.edge_f32(),
                _ => r.next_u32(),
            };
            c.f[12] = x;
        });
    }

    // --- DeferMan_ResetFrame. -----------------------------------------------------------------
    // Branches: straight-line plus the bounded scratchpad values (normal, bit-31, -1 and random);
    // the two InvalidDCache calls with sign-extended buffer/end pointers, EA_MemSet with the
    // gp+0x2a94 whole pointer and 0x400 size, both SprStream_Download calls, the 20-byte unaligned
    // template copy (aligned record, random template bytes), item count/scratch resets and the
    // four trailing fields. Live DeferMan fields and the template are seeded at their real
    // addresses.

    fn old_defer(c: &mut Cpu) {
        ssx3_ee::s12::f_00362cc8__generated(c);
    }

    fn new_defer(c: &mut Cpu) {
        a_defer_man_reset_frame(c);
    }

    #[test]
    fn defer_man_reset_frame_boundary() {
        fakes::boundary(old_defer, new_defer, 32, &|c, seed| {
            let mut r = prepare(c, seed, 0x0036_2cc8);
            arm(c);
            put32(c, LIVE_DEFER, r.next_u32());
            put32(c, LIVE_DEFER + 0x51480, r.next_u32());
            put32(c, LIVE_DEFER + 0x57484, r.next_u32());
            put32(c, LIVE_DEFER + 0x57494, r.next_u32());
            put32(c, LIVE_DEFER + 0x67ca4, r.next_u32());
            for i in 0..5u32 {
                put32(c, LIVE_DEFER + 0x69ca8 + 4 * i, r.next_u32());
                put32(c, DEFER_TEMPLATE + 4 * i, r.next_u32());
            }
            for off in [0x69cc0u32, 0x69cc4, 0x69cc8, 0x6aed0] {
                put32(c, LIVE_DEFER + off, r.next_u32());
            }
            let spr_word = match seed % 4 {
                0 => 0x7000_0000,
                1 => 0x8000_0000,
                2 => 0xffff_ffff,
                _ => r.next_u32(),
            };
            put32(c, GAME_GP.wrapping_add(GP_SPR_FREE), spr_word);
            c.g[A0][0] = high_bits(&mut r, seed) | LIVE_DEFER as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- DynamicEmitter_Render. ---------------------------------------------------------------
    // Branches: active flag zero; no particles; frame tex id negative and non-negative; full
    // push/copy/draw/pop path with kinds 0..7, positive/negative/zero frame floats, base indices,
    // blend low/high bits, aligned and byte-misaligned render-state top, and draw deltas positive,
    // negative, zero and i16::MIN. The draw call is a synthetic FAKE target and logs all lanes
    // (receiver, whole emitter, state word at +0x1f4, masked blend).

    fn old_emitter_render(c: &mut Cpu) {
        ssx3_ee::s12::f_00371380__generated(c);
    }

    fn new_emitter_render(c: &mut Cpu) {
        a_dynamic_emitter_render(c);
    }

    #[test]
    fn dynamic_emitter_render_boundary() {
        fakes::boundary(old_emitter_render, new_emitter_render, 120, &|c, seed| {
            let mut r = prepare(c, seed, 0x0037_1380);
            let em = BASE + 0x1000;
            let ctx = BASE + 0x4000;
            let vt = BASE + 0x6000;
            let top_base = BASE + 0x8000;
            fill(c, &mut r, em, 0x220 / 4);
            fill(c, &mut r, ctx, 0x1100 / 4);
            fill(c, &mut r, vt, 0x2b0 / 4);
            fill(c, &mut r, top_base, 0x100 / 4);
            put32(c, em + EM_ACTIVE, if seed % 6 == 0 { 0 } else { 1 });
            put32(c, em + EM_PARTICLES, if seed % 6 == 1 { 0 } else { 1 });
            let base = 4 + (seed % 4);
            let frame_bits = match (seed / 2) % 5 {
                0 => 0.0f32.to_bits(),
                1 => (1.5f32).to_bits(),
                2 => (-2.9f32).to_bits(),
                3 => (0.9f32).to_bits(),
                _ => (-0.9f32).to_bits(),
            };
            put32(c, em + EM_TEX_BASE, base);
            put32(c, em + EM_KIND, r.next_u32() % 8);
            put32(c, em + EM_FRAME, frame_bits);
            let index = base.wrapping_add(FpuF32(frame_bits).to_i32() as u32);
            let tex = if seed % 7 == 0 {
                r.next_u32() | 0x8000_0000
            } else {
                r.next_u32() & 0x7fff_ffff
            };
            put32(
                c,
                ctx.wrapping_add(PT_TEX_IDS)
                    .wrapping_add(index.wrapping_shl(2)),
                tex,
            );
            let top = top_base + (seed % 8);
            put32(c, ctx + PT_RS_TOP, top);
            put32(c, ctx + PT_VTABLE, vt);
            let delta: i16 = match seed % 5 {
                0 => 0,
                1 => 0x20,
                2 => -0x20,
                3 => i16::MIN,
                _ => (r.next_u32() as i16) & !3,
            };
            put16(c, vt + PT_VT_DRAW, delta as u16);
            put32(c, vt + PT_VT_DRAW + 4, fakes::FAKE);
            c.g[A0][0] = high_bits(&mut r, seed) | em as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- Dma_SendGifNormal. -------------------------------------------------------------------
    // Branches: all flag combinations (wait before bit 2, wait after bit 1, other bits);
    // normal memory addresses at/below/above 0x6fffffff and the scratchpad tag path with high
    // words; QWC low word and CHCR/MODE/MADR writes; VIF1 prefix copy. The busy poll inside the
    // wait helper is unreachable in the test hardware model (a CHCR start completes at once);
    // it is implemented as a bounded scanline wait with a fatal halt.

    #[test]
    fn dma_send_gif_normal_boundary() {
        fakes::boundary_mapped(
            ssx3_ee::s12::f_00371940__generated,
            a_dma_send_gif_normal,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0037_1940);
                let lows = [0u32, 0x1000, 0x6fff_ffff, 0x7000_0000, 0xffff_ffff, BASE];
                let high = match seed % 3 {
                    0 => 0,
                    1 => 0xdead_beef_0000_0000,
                    _ => high_bits(&mut r, seed),
                };
                let madr = high | lows[(seed as usize / 2) % lows.len()] as u64;
                let flags = ((r.next_u32() & 0xffff_fff8) | (seed % 8) as u32) as u64;
                c.g[A0][0] = madr;
                c.g[A1][0] = (r.next_u32() as u64) << 32 | (seed as u64 * 0x101);
                c.g[A2][0] = flags;
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- BezierPatchCache_TessUVs. ------------------------------------------------------------
    // Branches: n <= 0 (0, -1, 0x80000000: skip all writes); n = 1..4 (outer row loop, inner cell
    // loop with repeated `p += d`, row-edge accumulation); lod 0..3; corner UVs simple fractions
    // and edge float patterns; aligned and byte-misaligned output pointers. The event back-edge
    // checks are not due at 60 Hz.

    #[test]
    fn bezier_patch_cache_tess_uvs_boundary() {
        fakes::boundary_mapped(
            ssx3_ee::s12::f_00374298__generated,
            a_bezier_patch_cache_tess_uvs,
            96,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0037_4298);
                let patch = BASE + 0x1000;
                let src = BASE + 0x2000;
                let out_base = BASE + 0x4000;
                fill(c, &mut r, patch, 0x200 / 4);
                fill(c, &mut r, src, 0x40 / 4);
                fill(c, &mut r, out_base, 0xc0 / 4);
                let n: u32 = match seed % 9 {
                    0 => 0,
                    1 => 0xffff_ffff,
                    2 => 0x8000_0000,
                    3 => 1,
                    4 => 2,
                    5 => 3,
                    6 => 4,
                    7 => 1,
                    _ => ((seed / 9) % 5) as u32,
                };
                let lod = (seed / 7) % 4;
                put32(
                    c,
                    patch
                        .wrapping_add(PATCH_TESS_LEVELS)
                        .wrapping_add(lod.wrapping_shl(2)),
                    n,
                );
                for k in 0..4u32 {
                    for j in 0..2u32 {
                        let w = if seed % 3 == 0 {
                            ((seed + k + j) as f32 * 0.25).to_bits()
                        } else {
                            r.edge_f32()
                        };
                        put32(c, src + SRC_CORNER_UV + 8 * k + 4 * j, w);
                    }
                }
                let out = out_base + (seed % 8);
                c.g[A0][0] = high_bits(&mut r, seed) | patch as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | src as u64;
                c.g[A2][0] = high_bits(&mut r, seed / 3) | out as u64;
                c.g[A3][0] = (full64(&mut r) & 0xffff_ffff_0000_0000) | lod as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- BezierPatchCache_ReleaseUnused. ------------------------------------------------------
    // Branches: three levels; count <= 0 (0 and -1) skip vs 1..8 entries; per entry flags with
    // bit 4 (clear 4 only), else bit 8 (clear 8 only), else flags other bits (release) and flags
    // zero (no changes); release with slot -1 and slot >= 0 (slot list append/count and slot -1
    // store); free-list append/count with both list and count pointers re-read; owner slot at
    // owner+0x1a6+2*level set to -1. Event back edges are not due at 60 Hz.

    #[test]
    fn bezier_patch_cache_release_unused_boundary() {
        fakes::boundary_mapped(
            ssx3_ee::s12::f_00374b38__generated,
            a_bezier_patch_cache_release_unused,
            160,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0037_4b38);
                let cache = BASE + 0x1000;
                let owners = BASE + 0x2000;
                let entries_base = BASE + 0x4000;
                let free_lists = BASE + 0x8000;
                let slot_lists = BASE + 0xa000;
                fill(c, &mut r, cache, 0x200 / 4);
                fill(c, &mut r, owners, 0x2000 / 4);
                fill(c, &mut r, entries_base, 0x400 / 4);
                fill(c, &mut r, free_lists, 0x100 / 4);
                fill(c, &mut r, slot_lists, 0x100 / 4);
                for level in 0..3u32 {
                    let count: u32 = match (seed + level) % 7 {
                        0 => 0,
                        1 => 0xffff_ffff,
                        2 => 1,
                        3 => 2,
                        4 => 5,
                        5 => 8,
                        _ => r.next_u32() % 9,
                    };
                    let entries = entries_base + 0x100 * level;
                    let free = free_lists + 0x40 * level;
                    let slots = slot_lists + 0x40 * level;
                    put32(c, cache + level * 4, count);
                    put32(c, cache + 0x18 + level * 4, entries);
                    put32(c, cache + 0x30 + level * 4, free);
                    put32(c, cache + 0x3c + level * 4, r.next_u32() % 4);
                    put32(c, cache + 0x1cc + level * 4, slots);
                    put32(c, cache + 0x1d8 + level * 4, r.next_u32() % 4);
                    for j in 0..8u32 {
                        let e = entries + 0xc * j;
                        let flags = match (seed + level + j) % 7 {
                            0 => 0,
                            1 => 4,
                            2 => 8,
                            3 => 12,
                            4 => r.next_u32() & !0xc,
                            5 => r.next_u32(),
                            _ => 0x10,
                        };
                        put32(c, e, owners + (r.next_u32() % 16) * 0x200);
                        put32(c, e + 4, flags);
                        let slot = if (seed + j) % 3 == 0 {
                            0xffff_ffff
                        } else {
                            r.next_u32() % 0x80
                        };
                        put32(c, e + 8, slot);
                    }
                }
                c.g[A0][0] = high_bits(&mut r, seed) | cache as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- VfxTube_UpdateColorTable. ------------------------------------------------------------
    // Branches: all three channels equal (skip, including denormal-vs-zero and -0-vs-+0 PS2
    // equality cases) and first/second/third channel differing (short-circuit paths); update path
    // writes all 0x106 vertices (r/g/b words) and stores the converted floats at gp+0x1140..;
    // high-bit and negative integer words converted to float. Event back edge not due at 60 Hz.

    #[test]
    fn vfx_tube_update_color_table_boundary() {
        fakes::boundary_mapped(
            ssx3_ee::s12::f_003725b0__generated,
            a_vfx_tube_update_color_table,
            80,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0037_25b0);
                fill(c, &mut r, TUBE_VERTS, TUBE_VERTS_COUNT * 12);
                let mode = seed % 9;
                let want_int: [i32; 3] = match mode {
                    4 | 5 => [0, 0, 0],
                    _ => [17 + (seed as i32), -3 - (seed as i32), 200 - (seed as i32)],
                };
                let want = [
                    FpuF32::from_i32(want_int[0]).0,
                    FpuF32::from_i32(want_int[1]).0,
                    FpuF32::from_i32(want_int[2]).0,
                ];
                let mut last = want;
                match mode {
                    1 => last[0] ^= 1,
                    2 => last[1] ^= 1,
                    3 => last[2] ^= 1,
                    4 => last = [1, 1, 1],
                    5 => last = [0x8000_0000, 0x8000_0000, 0x8000_0000],
                    6 => last = [want[0], want[1], want[2]],
                    7 => {
                        last = [r.next_u32(), r.next_u32(), r.next_u32()];
                    }
                    _ => {}
                }
                if mode == 8 {
                    last[1] ^= 0x0080_0000;
                }
                for i in 0..3u32 {
                    put32(
                        c,
                        GAME_GP.wrapping_add(TUBE_COLOR_INT + 4 * i),
                        want_int[i as usize] as u32,
                    );
                    put32(
                        c,
                        GAME_GP.wrapping_add(TUBE_COLOR_LAST + 4 * i),
                        last[i as usize],
                    );
                }
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- BezierPatchCache_TessUV2. ------------------------------------------------------------
    // Branches: n <= 0 (0, -1, 0x80000000: skip all writes); n = 1..4 (outer row loop with
    // repeated pos.x += step.x, inner cell loop with cur.y += step.y); lod 0..3; origin/size
    // simple fractions and edge float patterns; aligned and misaligned output pointers. Event
    // back edges not due at 60 Hz.

    #[test]
    fn bezier_patch_cache_tess_uv2_boundary() {
        fakes::boundary_mapped(
            ssx3_ee::s12::f_00374440__generated,
            a_bezier_patch_cache_tess_uv2,
            96,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0037_4440);
                let patch = BASE + 0x1000;
                let rect = BASE + 0x2000;
                let out_base = BASE + 0x4000;
                fill(c, &mut r, patch, 0x200 / 4);
                fill(c, &mut r, rect, 0x20 / 4);
                fill(c, &mut r, out_base, 0xc0 / 4);
                let n: u32 = match seed % 9 {
                    0 => 0,
                    1 => 0xffff_ffff,
                    2 => 0x8000_0000,
                    3 => 1,
                    4 => 2,
                    5 => 3,
                    6 => 4,
                    7 => 1,
                    _ => ((seed / 9) % 5) as u32,
                };
                let lod = (seed / 7) % 4;
                put32(
                    c,
                    patch
                        .wrapping_add(PATCH_TESS_LEVELS)
                        .wrapping_add(lod.wrapping_shl(2)),
                    n,
                );
                for i in 0..4u32 {
                    let w = if seed % 3 == 0 {
                        ((seed as f32) * 0.25 + i as f32 * 0.5).to_bits()
                    } else {
                        r.edge_f32()
                    };
                    put32(c, rect + 0x10 + 4 * i, w);
                }
                let out = out_base + (seed % 8);
                c.g[A0][0] = high_bits(&mut r, seed) | patch as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | rect as u64;
                c.g[A2][0] = high_bits(&mut r, seed / 3) | out as u64;
                c.g[A3][0] = (full64(&mut r) & 0xffff_ffff_0000_0000) | lod as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- BezierPatchCache_MarkUsed2. ----------------------------------------------------------
    // Branches: count <= 0 (0, negative, 0x80000000) skip vs positive counts 1..4 and a positive
    // upper half with low word 3 (whole signed check, then low-word decrement loop); patch short
    // negative (-1, -32768) skip vs non-negative records; record flags OR mask; bit values 0, 31,
    // 32 and -1 (mask wraps by &31). Event back edge not due at 60 Hz.

    #[test]
    fn bezier_patch_cache_mark_used2_boundary() {
        fakes::boundary_mapped(
            ssx3_ee::s12::f_00374ae0__generated,
            a_bezier_patch_cache_mark_used2,
            96,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0037_4ae0);
                let cache = BASE + 0x1000;
                let items = BASE + 0x2000;
                let list = BASE + 0x3000;
                fill(c, &mut r, items, 0x80 / 4);
                fill(c, &mut r, list, 0x80 / 4);
                let lod = seed % 4;
                put32(c, cache + 0x18 + lod * 4, list);
                let count: u64 = match seed % 8 {
                    0 => 0,
                    1 => sx(0xffff_ffff),
                    2 => sx(0x8000_0000),
                    3 => 1,
                    4 => 2,
                    5 => 3,
                    6 => 4,
                    _ => 0x0000_0001_0000_0003u64,
                };
                for i in 0..6u32 {
                    let idx: i32 = match (seed + i) % 5 {
                        0 => -1,
                        1 => -32768,
                        2 => 0,
                        3 => 1 + (r.next_u32() % 5) as i32,
                        _ => (r.next_u32() % 7) as i32,
                    };
                    put16(c, items + 0x14 * i + 0xc, idx as i16 as u16);
                }
                let bit = match seed % 6 {
                    0 => 0,
                    1 => 31,
                    2 => 32,
                    3 => 0xffff_ffff,
                    _ => r.next_u32(),
                };
                c.g[A0][0] = high_bits(&mut r, seed) | cache as u64;
                c.g[A1][0] = count;
                c.g[A2][0] = high_bits(&mut r, seed / 2) | items as u64;
                c.g[A3][0] = high_bits(&mut r, seed / 3) | lod as u64;
                c.g[T0][0] = ((r.next_u32() as u64) << 32) | bit as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- PS2GraphicsMan_v115. -----------------------------------------------------------------
    // Straight-line: the three reset calls with whole 64-bit self and view lanes, and the last
    // callee's whole v0 left in v0.

    fn old_v115(c: &mut Cpu) {
        ssx3_ee::s12::f_00386640__generated(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    fn new_v115(c: &mut Cpu) {
        a_ps2_graphics_man_reset_view_effects(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    #[test]
    fn ps2_graphics_man_reset_view_effects_boundary() {
        fakes::boundary(old_v115, new_v115, 32, &|c, seed| {
            let mut r = prepare(c, seed, 0x0038_6640);
            arm(c);
            c.g[A0][0] = high_bits(&mut r, seed) | (0x1234_0000 + (seed % 8) * 0x100) as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- VfxTube_Update. ----------------------------------------------------------------------
    // Straight-line tail wrapper: calls the colour-table update and returns its whole 64-bit v0.

    fn old_vfx_update(c: &mut Cpu) {
        ssx3_ee::s12::f_00372500__generated(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    fn new_vfx_update(c: &mut Cpu) {
        a_vfx_tube_update(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    #[test]
    fn vfx_tube_update_boundary() {
        fakes::boundary(old_vfx_update, new_vfx_update, 32, &|c, seed| {
            let mut r = prepare(c, seed, 0x0037_2500);
            arm(c);
            c.g[A0][0] = full64(&mut r);
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- Renderer_VBlankStartIntc. ------------------------------------------------------------
    // Branches: cause exactly 2 (whole 64-bit compare) calls OnVBlankStart with the whole man
    // lane, runs `ei` and returns 1; non-2 causes (0, 1, 3, and 2 with a nonzero upper word) take
    // the fatal assertion path and halt without returning to the wrapper. Result word is the
    // returned v0, or a sentinel written when the machine halted on the assertion.

    const HALTED: u64 = 0xdead_0bad_0000_0000;

    fn old_vblank(c: &mut Cpu) {
        let ra = c.g[RA][0] as u32;
        ssx3_ee::s12::f_003825c0__generated(c);
        if c.pc == ra {
            c.bus.write64(RESULT, c.g[V0][0]);
        } else {
            c.bus.write64(RESULT, HALTED);
        }
    }

    fn new_vblank(c: &mut Cpu) {
        let ra = c.g[RA][0] as u32;
        a_renderer_vblank_start_intc(c);
        if c.pc == ra {
            c.bus.write64(RESULT, c.g[V0][0]);
        } else {
            c.bus.write64(RESULT, HALTED);
        }
    }

    #[test]
    fn renderer_vblank_start_intc_boundary() {
        fakes::boundary(old_vblank, new_vblank, 64, &|c, seed| {
            let mut r = prepare(c, seed, 0x0038_25c0);
            fakes::may_not_return(); // the assertion
            arm(c);
            let cause: u64 = if seed % 4 != 0 {
                2
            } else {
                match (seed / 4) % 5 {
                    0 => 0,
                    1 => 1,
                    2 => 3,
                    3 => 0x0000_0001_0000_0002,
                    _ => 0xffff_ffff_0000_0002,
                }
            };
            let man = match seed % 5 {
                0 => 0,
                1 => 0x0000_0000_0000_0000,
                _ => high_bits(&mut r, seed) | (BASE + 0x1000) as u64,
            };
            c.g[A0][0] = cause;
            c.g[A1][0] = man;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    /// The channel idles with the second event, or never: the time to the event between two
    /// polls, `pc` put back after an event, the halt after sixty frames.
    #[test]
    fn wait_gif_idle_stops_at_each_event() {
        use crate::waits::testing::{LINE, NEVER, watch};
        use ssx3_ps2::platform::machine_of;
        fn set_busy(c: &mut Cpu, busy: bool) {
            machine_of(&mut c.bus.plat).hw.ch[2].chcr = (busy as u32) << 8;
        }
        let mut c = crate::difftest::fresh();
        c.pc = 0x1234;
        set_busy(&mut c, true);
        let idle = |c: &mut Cpu, n: usize| set_busy(c, n < 2);
        let w = watch(&mut c, 40_000, idle, |c| {
            assert!(wait_gif_idle(c, 0x5678).is_ok())
        });
        assert_eq!(w.events, [(40_000, 0x5678), (80_000, 0x5678)]);
        assert_eq!((w.halts.len(), w.end), (0, (80_000, 0x1234)));
        set_busy(&mut c, true);
        let w = watch(&mut c, NEVER, idle, |c| {
            assert!(wait_gif_idle(c, 0x5678).is_err())
        });
        assert_eq!(w.halts.len(), 1);
        assert_eq!((w.halts[0].0, w.halts[0].1), (263 * 60 * LINE, 0x5678));
    }
}
