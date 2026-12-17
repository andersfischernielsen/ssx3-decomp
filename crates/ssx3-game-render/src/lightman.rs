//! `lightman` (renderer), native (`docs/plans/single-loop.md`, cluster n25, list
//! `list-n25-render-lightman-1`): the light-manager vtable wrappers, the plant sway matrix
//! selector, the scratchpad SprStream layout/download/wait helpers, the T8 block swizzle, the
//! colour-filter reset, the screen-tint animation, the VU0 microcode uploads and the font
//! destructor/loader.

use crate::abi::{arg, arg64, farg, set_ret};
use crate::call::{call_ptr, Unwound, JOB_RA};
use crate::events::{back_edge_unwinds, deliver_event_here, event_due};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const LIGHT_MAN_EMPTY_HOOK_A: u32 = 0x0038_dc50;
const LIGHT_MAN_EMPTY_HOOK_B: u32 = 0x0038_dc58;
const LIGHT_MAN_EMPTY_HOOK_C: u32 = 0x0038_dc60;
const LIGHT_MAN_EMPTY_HOOK_D: u32 = 0x0038_dc68;
const DMA_FROM_SCRATCHPAD: u32 = 0x0037_1dd8;
const DMA_WAIT_FROM_SCRATCHPAD: u32 = 0x0038_f768;
const DMA_WAIT_TO_SCRATCHPAD: u32 = 0x0038_f7b0;
const RAND_NEXT_MAIN: u32 = 0x0031_77f0;
const VFX_SCREEN_TINT_TRIGGER_FLASH: u32 = 0x0039_0ec8;
const FONT_FREE: u32 = 0x0039_19e8;
const OPERATOR_DELETE: u32 = 0x0031_7e50;
const SPRINTF: u32 = 0x0041_7828;
const FILE_LOAD: u32 = 0x003e_18c8;
const FONT_PARSE_GLYPHS: u32 = 0x0039_1788;
const MEM_FREE: u32 = 0x0031_7e98;

// --- Guest layouts and constants. --------------------------------------------------------------

/// A gcc 2.9x vtable slot: signed delta halfword at +0, function pointer at +4.
const VTABLE_SLOT_DELTA: u32 = 0x10;
const VTABLE_SLOT_FUNC: u32 = 0x14;

/// `VfxPlants_GetSwayMatrix`: position scale at `gp+0x1368`, eight 0x40-byte matrices at
/// `0x0050_4d80`.
const GP_PLANT_POSITION_SCALE: u32 = 0x1368;
const PLANT_SWAY_MATRICES: u32 = 0x0050_4d80;
const PLANT_SWAY_MATRIX_SIZE: u32 = 0x40;

/// `SprStream` layout.
const STREAM_MODE: u32 = 0x00;
const STREAM_COUNT: u32 = 0x04;
const STREAM_NEXT_BEGIN: u32 = 0x08;
const STREAM_NEXT_END: u32 = 0x0c;
const STREAM_STRIDE: u32 = 0x10;
const STREAM_SIZES: u32 = 0x2c;
const GP_STREAM_CURSOR: u32 = 0x2a94;
/// The two target tables the original dispatch jumps through.
const SPR_STREAM_TABLE1: u32 = 0x0049_2ef0;
const SPR_STREAM_TABLE2: u32 = 0x0049_2f10;
const SPR_STREAM_ENTRY: u32 = 0x0038_f300;
const SPR_STREAM_END: u32 = 0x0038_f460;
const SPR_STREAM_LOOP_HEAD: u32 = 0x0038_f3e8;
const SPR_TABLE1_344: u32 = 0x0038_f344;
const SPR_TABLE1_34C: u32 = 0x0038_f34c;
const SPR_TABLE1_354: u32 = 0x0038_f354;
const SPR_TABLE1_35C: u32 = 0x0038_f35c;
const SPR_TABLE1_364: u32 = 0x0038_f364;
const SPR_TABLE1_36C: u32 = 0x0038_f36c;
const SPR_TABLE2_3A0: u32 = 0x0038_f3a0;
const SPR_TABLE2_3A8: u32 = 0x0038_f3a8;
const SPR_TABLE2_3B0: u32 = 0x0038_f3b0;
const SPR_TABLE2_3B8: u32 = 0x0038_f3b8;
const SPR_TABLE2_3C0: u32 = 0x0038_f3c0;
const SPR_TABLE2_3C8: u32 = 0x0038_f3c8;
const SPR_BUFFER_BASE: u32 = 0x7000_0000;

/// DMA channel control registers polled by the two wait helpers.
const D_CHCR_FROM_SCRATCHPAD: u32 = 0x1000_d000;
const D_CHCR_TO_SCRATCHPAD: u32 = 0x1000_d400;
const DMA_BUSY: u32 = 0x100;
const DMA_WAIT_FROM_HEAD: u32 = 0x0038_f788;
const DMA_WAIT_TO_HEAD: u32 = 0x0038_f7d0;

/// `TexMan_SwizzleT8Block`'s 128-word swizzle table and geometry.
const TEX_T8_TABLE: u32 = 0x0044_bde0;
const TEX_T8_ROWS: u32 = 4;
const TEX_T8_ROW_BYTES: u32 = 0x40;

/// `PS2GraphicsMan_ResetColorFilter`: six default floats at `gp+0x14f4`, records at
/// `man + idx*0x18 + 0x6ca4`.
const GP_COLOR_FILTER: u32 = 0x14f4;
const COLOR_FILTER_BASE: u32 = 0x6ca4;
const COLOR_FILTER_STRIDE: u32 = 0x18;

/// Screen-tint global fields (`gp`-relative).
const TINT_ENABLED: u32 = 0x151c;
const TINT_COOLDOWN: u32 = 0x15c4;
const TINT_TIMER: u32 = 0x15a8;
const TINT_TRIGGER: u32 = 0x1520;
const TINT_CHANCE: u32 = 0x1524;
const TINT_D0: u32 = 0x1528;
const TINT_D1: u32 = 0x152c;
const TINT_D2: u32 = 0x1530;
const TINT_D3: u32 = 0x1534;
const TINT_LEVEL: u32 = 0x15ac;
const TINT_COL0: u32 = 0x15b0;
const TINT_COL1: u32 = 0x15b4;
const TINT_COL2: u32 = 0x15b8;
const TINT_SEGMENT: u32 = 0x15bc;
const TINT_COL_RED0: u32 = 0x14f4;
const TINT_COL_RED1: u32 = 0x14f8;
const TINT_COL_RED2: u32 = 0x14fc;
const TINT_FLASH_BRIGHTNESS: u32 = 0x15c0;
/// GP-relative flash duration coefficients (read through `gp - offset`).
const GP_TINT_DUR_K0: u32 = 0x26a4;
const GP_TINT_DUR_K1: u32 = 0x26a0;
const GP_TINT_DUR_K2: u32 = 0x269c;
/// GP-relative thunder delay scale (`gp - 0x2698`).
const GP_TINT_THUNDER_SCALE: u32 = 0x2698;
/// Segment peak colour words and the first-segment level scale.
const TINT_PEAK0_SCALE: u32 = 0x1538;
const TINT_PEAK2_RED: u32 = 0x153c;
const TINT_PEAK4_SCALE: u32 = 0x1540;
const TINT_PEAK0_RED: u32 = 0x1544;
const TINT_PEAK0_GREEN: u32 = 0x1548;
const TINT_PEAK0_BLUE: u32 = 0x154c;
const TINT_PEAK2_GREEN: u32 = 0x1550;
const TINT_PEAK2_BLUE: u32 = 0x1554;
const TINT_PEAK2_EXTRA: u32 = 0x1558;
const TINT_PEAK4_RED: u32 = 0x155c;
const TINT_PEAK4_GREEN: u32 = 0x1560;
const TINT_PEAK4_BLUE: u32 = 0x1564;
const SEGMENT_LABEL: u32 = 5;

/// VU0 microcode upload VIF0 DMA registers and chains.
const VIF0_CHCR: u32 = 0x1000_8000;
const VIF0_QWC: u32 = 0x1000_8020;
const VIF0_TADR: u32 = 0x1000_8030;
const VU0_CHAIN_A: u32 = 0x0043_bd00;
const VU0_CHAIN_B: u32 = 0x0043_cca0;
const VU0_HEAD_A_FIRST: u32 = 0x0039_12d0;
const VU0_HEAD_A_SECOND: u32 = 0x0039_1330;
const VU0_HEAD_B_FIRST: u32 = 0x0039_1388;
const VU0_HEAD_B_SECOND: u32 = 0x0039_13e8;

/// `Font_Load` writes its name into the font object at +0x64.
const FONT_NAME_BUFFER: u32 = 0x64;

/// One scanline of the NTSC frame and the wait-round bound (about a second).
const HSYNC_CYCLES: u64 = 294_912_000 * 1001 / 60_000 / 263;
const MAX_WAIT_ROUNDS: u32 = 0x4000;

// --- Helpers. ----------------------------------------------------------------------------------

/// Call `target` with whole 64-bit lanes in `a0`..`a3`, `t0`..`t3`; return its whole `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    for (r, v) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(regs) {
        c.g[r][0] = v;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

/// Let a polling round advance to the next event (at most one scanline) and deliver events
/// due at `head`; halt after about a second of rounds.
fn wait_round(c: &mut Cpu, round: &mut u32, head: u32, what: &str) -> bool {
    *round += 1;
    if *round > MAX_WAIT_ROUNDS {
        (c.hooks.fatal)(c, head, what);
        return false;
    }
    let step = c.next_event.saturating_sub(c.cycles).clamp(1, HSYNC_CYCLES);
    c.cycles += step;
    if c.cycles >= c.next_event {
        deliver_event_here(c, head);
    }
    true
}

/// Poll a DMA channel's `CHCR` busy bit, letting time pass between polls.
fn wait_dma_idle(c: &mut Cpu, chcr: u32, head: u32, what: &str) -> bool {
    let mut rounds = 0u32;
    while ((c.lw(chcr) as u32) & DMA_BUSY) != 0 {
        if !wait_round(c, &mut rounds, head, what) {
            return false;
        }
    }
    true
}

/// Read a 32-bit word through the CPU load path (sign-extended, as `lw` leaves it).
#[inline]
fn lw64(c: &mut Cpu, a: u32) -> u64 {
    c.lw(a)
}

// --- Light manager vtable wrappers (v09..v12). ------------------------------------------------

/// `void LightMan_v09(void* obj, u32 a, u32 colour, float intensity)` (0x0038dee8): call the
/// object's virtual method 2 with `(this + delta, a)`, then the ambient-light hook with the
/// result, colour and intensity.
pub fn light_man_v09(c: &mut Cpu, obj: u64, a: u64, colour: u64, intensity: FpuF32) -> R<()> {
    let this = obj as u32;
    let vt = lw64(c, this) as u32;
    let delta = c.lh(vt.wrapping_add(VTABLE_SLOT_DELTA)) as u32;
    let target = lw64(c, vt.wrapping_add(VTABLE_SLOT_FUNC)) as u32;
    let receiver = sx(this.wrapping_add(delta)) as u64;
    c.f[12] = intensity.0;
    let result = call_full(c, target, [receiver, a, 0, 0, 0, 0, 0, 0])?;
    c.f[12] = intensity.0;
    let _ = call_full(
        c,
        LIGHT_MAN_EMPTY_HOOK_A,
        [result, colour, 0, 0, 0, 0, 0, 0],
    )?;
    Ok(())
}

/// `void LightMan_v10(void* obj, u32 a, u32 colour, u32 dir, float intensity)` (0x0038df38):
/// call virtual method 2 with `(this + delta, a)`, then the directional-light hook with the
/// result, colour, direction and intensity.
pub fn light_man_v10(
    c: &mut Cpu,
    obj: u64,
    a: u64,
    colour: u64,
    dir: u64,
    intensity: FpuF32,
) -> R<()> {
    let this = obj as u32;
    let vt = lw64(c, this) as u32;
    let delta = c.lh(vt.wrapping_add(VTABLE_SLOT_DELTA)) as u32;
    let target = lw64(c, vt.wrapping_add(VTABLE_SLOT_FUNC)) as u32;
    let receiver = sx(this.wrapping_add(delta)) as u64;
    c.f[12] = intensity.0;
    let result = call_full(c, target, [receiver, a, 0, 0, 0, 0, 0, 0])?;
    c.f[12] = intensity.0;
    let _ = call_full(
        c,
        LIGHT_MAN_EMPTY_HOOK_B,
        [result, colour, dir, 0, 0, 0, 0, 0],
    )?;
    Ok(())
}

/// `void LightMan_v11(void* obj, u32 a, u32 b, u32 pos, u32 decay, float intensity)`
/// (0x0038df98): call virtual method 2 with `(this + delta, a)`, then the point-light hook with
/// the result, colour, position, decay and intensity.
pub fn light_man_v11(
    c: &mut Cpu,
    obj: u64,
    a: u64,
    b: u64,
    pos: u64,
    decay: u64,
    intensity: FpuF32,
) -> R<()> {
    let this = obj as u32;
    let vt = lw64(c, this) as u32;
    let delta = c.lh(vt.wrapping_add(VTABLE_SLOT_DELTA)) as u32;
    let target = lw64(c, vt.wrapping_add(VTABLE_SLOT_FUNC)) as u32;
    let receiver = sx(this.wrapping_add(delta)) as u64;
    c.f[12] = intensity.0;
    let result = call_full(c, target, [receiver, a, 0, 0, 0, 0, 0, 0])?;
    c.f[12] = intensity.0;
    let _ = call_full(
        c,
        LIGHT_MAN_EMPTY_HOOK_C,
        [result, b, pos, decay, 0, 0, 0, 0],
    )?;
    Ok(())
}

/// `void LightMan_v12(void* obj, u32 a, u32 b, u32 c, u32 d, float x, float y, u32 e, float z)`
/// (0x0038e008): call virtual method 2 with `(this + delta, a)`, then the spot-light hook with
/// the result, `b, c, d, x, y, e, z`.
pub fn light_man_v12(
    c: &mut Cpu,
    obj: u64,
    a: u64,
    b: u64,
    c_: u64,
    d: u64,
    e: u64,
    x: FpuF32,
    y: FpuF32,
    z: FpuF32,
) -> R<()> {
    let this = obj as u32;
    let vt = lw64(c, this) as u32;
    let delta = c.lh(vt.wrapping_add(VTABLE_SLOT_DELTA)) as u32;
    let target = lw64(c, vt.wrapping_add(VTABLE_SLOT_FUNC)) as u32;
    let receiver = sx(this.wrapping_add(delta)) as u64;
    c.f[12] = x.0;
    c.f[13] = y.0;
    c.f[14] = z.0;
    let result = call_full(c, target, [receiver, a, 0, 0, 0, 0, 0, 0])?;
    c.f[12] = x.0;
    c.f[13] = y.0;
    c.f[14] = z.0;
    let _ = call_full(c, LIGHT_MAN_EMPTY_HOOK_D, [result, b, c_, d, e, 0, 0, 0])?;
    Ok(())
}

// --- VfxPlants_GetSwayMatrix (0x0038f2a8). -----------------------------------------------------

/// `Matrix* VfxPlants_GetSwayMatrix(const Vec2* pos)` (0x0038f2a8): pick one of the eight plant
/// sway matrices from the scaled distance to the origin.
pub fn vfx_plants_get_sway_matrix(c: &mut Cpu, pos: u64) -> u32 {
    let p = pos as u32;
    let gp = c.g[GP][0] as u32;
    let y = FpuF32(c.bus.read32(p.wrapping_add(4)));
    let x = FpuF32(c.bus.read32(p));
    let y2 = y * y;
    let scale = FpuF32(c.bus.read32(gp.wrapping_add(GP_PLANT_POSITION_SCALE)));
    let x2 = x * x;
    let dist2 = x2 + y2;
    let dist = dist2.sqrt();
    let scaled = scale * dist;
    let i = scaled.to_i32();
    let mut v1 = if i > -1 {
        i as u32
    } else {
        i.wrapping_add(7) as u32
    };
    v1 = ((v1 as i32) >> 3) as u32;
    v1 = v1.wrapping_shl(3);
    let rem = i.wrapping_sub(v1 as i32) as u32;
    let index = rem.wrapping_mul(PLANT_SWAY_MATRIX_SIZE);
    sx(PLANT_SWAY_MATRICES.wrapping_add(index)) as u32
}

// --- SprStream_SetMode (0x0038f300). ----------------------------------------------------------

/// The `0x38f3e8` buffer-fill loop of `SprStream_SetMode`: writes
/// `0x70000000 + (i * stride << 4)` and clears the per-entry words until `i == count`. The old
/// registers are published before an unwinding event so the loop can resume at `0x38f3e8`.
fn spr_stream_buffer_loop(
    c: &mut Cpu,
    self_full: u64,
    base: u64,
    a0: &mut u64,
    v1: &mut u32,
) -> R<()> {
    loop {
        let this = self_full as u32;
        let stride = lw64(c, this.wrapping_add(STREAM_STRIDE)) as u32;
        c.sw((*v1).wrapping_sub(0xc), 0);
        let product = sx(stride.wrapping_mul(*a0 as u32));
        c.sw(*v1, 0);
        let next = sx((*a0 as u32).wrapping_add(1));
        let val = sx((product as u32).wrapping_shl(4).wrapping_add(base as u32));
        c.sw((*v1).wrapping_sub(0x18), val);
        let more = (next as i64) < (lw64(c, this.wrapping_add(STREAM_COUNT)) as i64);
        let next_v1 = sx((*v1).wrapping_add(4));
        *a0 = next;
        *v1 = next_v1 as u32;
        if !more {
            return Ok(());
        }
        if event_due(c) {
            c.g[A0][0] = *a0;
            c.g[A1][0] = base;
            c.g[A2][0] = self_full;
            c.g[V1][0] = sx(*v1);
            if back_edge_unwinds(c, SPR_STREAM_LOOP_HEAD) {
                return Err(Unwound);
            }
        }
    }
}

/// The post-loop tail of `SprStream_SetMode`: publish the current scratchpad buffer pointer and
/// flush the DMA channels.
fn spr_stream_finish(c: &mut Cpu, self_full: u64) -> R<()> {
    let this = self_full as u32;
    let gp = c.g[GP][0] as u32;
    let count = lw64(c, this.wrapping_add(STREAM_COUNT));
    let stride = lw64(c, this.wrapping_add(STREAM_STRIDE));
    let product = sx((stride as u32).wrapping_mul(count as u32));
    if (product as i64) < 1024 {
        let shifted = sx((product as u32).wrapping_shl(4));
        let addr = sx((shifted as u32).wrapping_add(SPR_BUFFER_BASE));
        c.sw(gp.wrapping_add(GP_STREAM_CURSOR), addr);
    } else {
        c.sw(gp.wrapping_add(GP_STREAM_CURSOR), 0);
    }
    let _ = call_full(c, DMA_WAIT_FROM_SCRATCHPAD, [0; 8])?;
    let _ = call_full(c, DMA_WAIT_TO_SCRATCHPAD, [0; 8])?;
    Ok(())
}

fn spr_stream_set_mode_inner(c: &mut Cpu, self_full: u64, mode_full: u64) -> R<()> {
    let this = self_full as u32;
    if lw64(c, this.wrapping_add(STREAM_MODE)) == mode_full {
        return Ok(());
    }
    c.sw(this.wrapping_add(STREAM_MODE), mode_full);
    let m1 = sx((mode_full as u32).wrapping_sub(1));
    if m1 < 7 {
        let index = m1 as u32;
        let target = lw64(c, SPR_STREAM_TABLE1.wrapping_add(index.wrapping_shl(2))) as u32;
        let value = match target {
            SPR_TABLE1_344 => 1u32,
            SPR_TABLE1_34C | SPR_TABLE1_354 | SPR_TABLE1_35C | SPR_TABLE1_364 => 2,
            SPR_TABLE1_36C => 3,
            _ => {
                for r in [A0, A1, A2, A3] {
                    c.g[r][0] = 0;
                }
                c.jump_out(target, SPR_STREAM_ENTRY, SPR_STREAM_END);
                return Err(Unwound);
            }
        };
        c.sw(this.wrapping_add(STREAM_COUNT), value as u64);
    }
    c.sw(this.wrapping_add(STREAM_NEXT_BEGIN), 0);
    let stride_range = m1 < 7;
    c.sw(this.wrapping_add(STREAM_NEXT_END), 0);
    if stride_range {
        let index = m1 as u32;
        let target = lw64(c, SPR_STREAM_TABLE2.wrapping_add(index.wrapping_shl(2))) as u32;
        let stride = match target {
            SPR_TABLE2_3A0 => 0x400u32,
            SPR_TABLE2_3A8 => 0x200,
            SPR_TABLE2_3B0 => 0x1c0,
            SPR_TABLE2_3B8 => 0x180,
            SPR_TABLE2_3C0 => 0x140,
            SPR_TABLE2_3C8 => 0x100,
            _ => {
                for r in [A0, A1, A2, A3] {
                    c.g[r][0] = 0;
                }
                c.jump_out(target, SPR_STREAM_ENTRY, SPR_STREAM_END);
                return Err(Unwound);
            }
        };
        c.sw(this.wrapping_add(STREAM_STRIDE), stride as u64);
    }
    if (lw64(c, this.wrapping_add(STREAM_COUNT)) as i64) > 0 {
        let mut a0 = 0u64;
        let mut v1 = sx(this.wrapping_add(STREAM_SIZES)) as u32;
        spr_stream_buffer_loop(c, self_full, SPR_BUFFER_BASE as u64, &mut a0, &mut v1)?;
    }
    spr_stream_finish(c, self_full)
}

/// `void SprStream_SetMode(SprStream* self, int mode)` (0x0038f300): set the ring-buffer mode,
/// element count/stride and the buffer addresses, then flush the scratchpad DMA.
pub fn spr_stream_set_mode(c: &mut Cpu, self_full: u64, mode_full: u64) -> R<()> {
    let entry_sp = c.g[SP][0];
    let frame = sx((entry_sp as u32).wrapping_sub(0x10));
    c.g[SP][0] = frame;
    c.sd(frame as u32, c.g[RA][0]);
    let r = spr_stream_set_mode_inner(c, self_full, mode_full);
    if r.is_ok() {
        let ra = c.ld(frame as u32);
        c.g[RA][0] = ra;
        c.g[SP][0] = sx((frame as u32).wrapping_add(0x10));
    }
    r
}

fn spr_stream_set_mode_resume(c: &mut Cpu) -> R<()> {
    let frame = c.g[SP][0] as u32;
    let self_full = c.g[A2][0];
    let base = c.g[A1][0];
    let mut a0 = c.g[A0][0];
    let mut v1 = c.g[V1][0] as u32;
    let r = spr_stream_buffer_loop(c, self_full, base, &mut a0, &mut v1)
        .and_then(|_| spr_stream_finish(c, self_full));
    if r.is_ok() {
        let ra = c.ld(frame);
        c.g[RA][0] = ra;
        c.g[SP][0] = sx(frame.wrapping_add(0x10));
    }
    r
}

// --- SprStream_Download (0x0038f738). ---------------------------------------------------------

/// `void SprStream_Download(u32 madr, int size, int flags)` (0x0038f738): send `size >> 4`
/// qwords from the scratchpad to `madr` through the DMA manager (`gp+0x2a94`).
pub fn spr_stream_download(c: &mut Cpu, madr_full: u64, size: u32, flags_full: u64) -> R<()> {
    let gp = c.g[GP][0] as u32;
    let dma = lw64(c, gp.wrapping_add(GP_STREAM_CURSOR)) as u64;
    let qwords = sx(((size as i32) >> 4) as u32) as u64;
    let _ = call_full(
        c,
        DMA_FROM_SCRATCHPAD,
        [dma, madr_full, qwords, flags_full, 0, 0, 0, 0],
    )?;
    Ok(())
}

// --- DMA scratchpad waits (0x0038f768 / 0x0038f7b0). ------------------------------------------

/// `void Dma_WaitFromScratchpad(void)` (0x0038f768): wait until DMA channel 8 (FROM_SPR) is
/// idle.
pub fn dma_wait_from_scratchpad(c: &mut Cpu) -> R<()> {
    if wait_dma_idle(
        c,
        D_CHCR_FROM_SCRATCHPAD,
        DMA_WAIT_FROM_HEAD,
        "Dma_WaitFromScratchpad: channel 8 never idles",
    ) {
        Ok(())
    } else {
        Err(Unwound)
    }
}

/// `void Dma_WaitToScratchpad(void)` (0x0038f7b0): wait until DMA channel 9 (TO_SPR) is idle.
pub fn dma_wait_to_scratchpad(c: &mut Cpu) -> R<()> {
    if wait_dma_idle(
        c,
        D_CHCR_TO_SCRATCHPAD,
        DMA_WAIT_TO_HEAD,
        "Dma_WaitToScratchpad: channel 9 never idles",
    ) {
        Ok(())
    } else {
        Err(Unwound)
    }
}

// --- TexMan_SwizzleT8Block (0x0038f930). -------------------------------------------------------

/// `int TexMan_SwizzleT8Block(void* unused, u8* src, u8* dst)` (0x0038f930): reorder a 16x16 T8
/// block through the swizzle table at `0x0044bde0`.
pub fn tex_man_swizzle_t8_block(c: &mut Cpu, _unused: u64, src: u32, dst: u32) -> u32 {
    let mut n = 0u32;
    for i in 0..TEX_T8_ROWS {
        let row = src.wrapping_add(i.wrapping_mul(TEX_T8_ROW_BYTES));
        let parity = (i & 1) << 6;
        for j in 0..16u32 {
            for column in 0..4u32 {
                let table_index = parity + j * 4 + column;
                let offset = lw64(c, TEX_T8_TABLE.wrapping_add(table_index.wrapping_shl(2))) as u32;
                let byte = c.lbu(row.wrapping_add(offset));
                c.sb(dst.wrapping_add(n), byte);
                n = n.wrapping_add(1);
                if column != 3 && event_due(c) {
                    deliver_event_here(c, 0x0038_f968);
                }
            }
            if j != 15 && event_due(c) {
                deliver_event_here(c, 0x0038_f958);
            }
        }
        if i != 3 && event_due(c) {
            deliver_event_here(c, 0x0038_f940);
        }
    }
    0
}

// --- PS2GraphicsMan_ResetColorFilter (0x00390458). --------------------------------------------

/// `void PS2GraphicsMan_ResetColorFilter(PS2GraphicsMan* man, int index)` (0x00390458): write
/// the six default colour-filter floats from `gp+0x14f4` into record `index`.
pub fn ps2_graphics_man_reset_color_filter(c: &mut Cpu, man: u64, index: u64) {
    let gp = c.g[GP][0] as u32;
    let scaled = sx((index as u32).wrapping_mul(COLOR_FILTER_STRIDE));
    let record = sx((scaled as u32).wrapping_add(COLOR_FILTER_BASE));
    let dst = sx((man as u32).wrapping_add(record as u32)) as u32;
    for i in 0..6u32 {
        let v = c
            .bus
            .read32(gp.wrapping_add(GP_COLOR_FILTER).wrapping_add(i * 4));
        c.bus.write32(dst.wrapping_add(i * 4), v);
    }
}

// --- VfxScreenTint_Update (0x00390c60). -------------------------------------------------------

/// `void VfxScreenTint_Update(void)` (0x00390c60): animate the screen tint's cooldown, random
/// flash start, four flash segments and thunder countdown. The flash timer and the thunder
/// countdown are 60 Hz timelines (`ssx3_game_base::tick`), exact at 60.
pub fn vfx_screen_tint_update(c: &mut Cpu) -> R<()> {
    let gp = c.g[GP][0] as u32;
    if lw64(c, gp.wrapping_add(TINT_ENABLED)) == 0 {
        return Ok(());
    }

    // Per-frame cooldown.
    let cooldown = lw64(c, gp.wrapping_add(TINT_COOLDOWN));
    if (cooldown as i64) > 0 {
        let next = sx((cooldown as u32).wrapping_sub(1));
        c.sw(gp.wrapping_add(TINT_COOLDOWN), next);
    }

    let timer_word = lw64(c, gp.wrapping_add(TINT_TIMER));
    let trigger_word = lw64(c, gp.wrapping_add(TINT_TRIGGER));
    if (timer_word as i64) < 0 {
        // Idle: roll `RandF() < chance^2` once per frame (rate-scaled above 60 Hz).
        let rand1 = call_full(c, RAND_NEXT_MAIN, [0; 8])? as u32;
        let rand_float = FpuF32((rand1 & 0x007f_ffff) | 0x3f80_0000);
        let chance = FpuF32(c.bus.read32(gp.wrapping_add(TINT_CHANCE)));
        let mut threshold = chance * chance;
        let hz = ssx3_game_base::tick::rate(c);
        if hz != 60 {
            let p = (threshold.to_f32() as f64).clamp(0.0, 1.0);
            threshold = FpuF32::from_f32((1.0 - (1.0 - p).powf(60.0 / hz as f64)) as f32);
        }
        let roll = rand_float - FpuF32::ONE;
        if roll.lt(threshold) {
            // Start a flash: duration = ((rand - 1) * K0 + K1) * K2.
            let rand2 = call_full(c, RAND_NEXT_MAIN, [0; 8])? as u32;
            let rand2_float = FpuF32((rand2 & 0x007f_ffff) | 0x3f80_0000);
            let k0 = FpuF32(c.bus.read32(gp.wrapping_sub(GP_TINT_DUR_K0)));
            let k1 = FpuF32(c.bus.read32(gp.wrapping_sub(GP_TINT_DUR_K1)));
            let k2 = FpuF32(c.bus.read32(gp.wrapping_sub(GP_TINT_DUR_K2)));
            let mut duration = rand2_float - FpuF32::ONE;
            duration = duration * k0;
            duration = duration + k1;
            duration = duration * k2;
            c.f[12] = duration.0;
            let _ = call_full(c, VFX_SCREEN_TINT_TRIGGER_FLASH, [0; 8])?;
        }
        return Ok(());
    }

    // Running flash: count the timer up, or clamp it to a non-negative trigger.
    let advance;
    if (trigger_word as i64) < 0 {
        advance = true;
    } else {
        let d0 = lw64(c, gp.wrapping_add(TINT_D0));
        let d1 = lw64(c, gp.wrapping_add(TINT_D1));
        let d2 = lw64(c, gp.wrapping_add(TINT_D2));
        let d3 = lw64(c, gp.wrapping_add(TINT_D3));
        let sum = sx((d0 as u32)
            .wrapping_add(d1 as u32)
            .wrapping_add(d2 as u32)
            .wrapping_add(d3 as u32));
        if !((sum as i64) < (trigger_word as i64)) {
            c.sw(gp.wrapping_add(TINT_TIMER), trigger_word);
            advance = false;
        } else {
            advance = true;
        }
    }
    if advance {
        let t = timer_word as u32;
        let key = gp.wrapping_add(TINT_TIMER);
        if ssx3_game_base::tick::frame60_due(c, key, t) {
            let next = sx(t.wrapping_add(1));
            c.sw(gp.wrapping_add(TINT_TIMER), next);
            ssx3_game_base::tick::frame60_ran(c, key, t.wrapping_add(1));
        }
    }

    // The tint level and colours for the current segment.
    let current_word = lw64(c, gp.wrapping_add(TINT_TIMER));
    let d0_w = lw64(c, gp.wrapping_add(TINT_D0));
    let past_first = (d0_w as i64) < (current_word as i64);
    let d1_w = lw64(c, gp.wrapping_add(TINT_D1));
    if !past_first {
        // First segment: ramp up `(timer / d0) * scale`.
        let timer_f = FpuF32::from_i32(current_word as u32 as i32);
        let d0_f = FpuF32::from_i32(d0_w as u32 as i32);
        let scale = FpuF32(c.bus.read32(gp.wrapping_add(TINT_PEAK0_SCALE)));
        let level = timer_f.div(d0_f) * scale;
        let c0 = c.bus.read32(gp.wrapping_add(TINT_PEAK0_RED));
        let c1 = c.bus.read32(gp.wrapping_add(TINT_PEAK0_GREEN));
        let c2 = c.bus.read32(gp.wrapping_add(TINT_PEAK0_BLUE));
        c.bus.write32(gp.wrapping_add(TINT_COL0), c0);
        c.bus.write32(gp.wrapping_add(TINT_COL1), c1);
        c.bus.write32(gp.wrapping_add(TINT_COL2), c2);
        c.sw(gp.wrapping_add(TINT_SEGMENT), SEGMENT_LABEL as u64);
        c.bus.write32(gp.wrapping_add(TINT_LEVEL), level.0);
        return Ok(());
    }

    let d2_w = lw64(c, gp.wrapping_add(TINT_D2));
    let first_two = sx((d0_w as u32).wrapping_add(d1_w as u32));
    let third = (first_two as i64) < (current_word as i64);
    if !third {
        // Second segment: its peak colours.
        let k = c.bus.read32(gp.wrapping_add(TINT_PEAK0_SCALE));
        let c0 = c.bus.read32(gp.wrapping_add(TINT_PEAK0_RED));
        let c1 = c.bus.read32(gp.wrapping_add(TINT_PEAK0_GREEN));
        let c2 = c.bus.read32(gp.wrapping_add(TINT_PEAK0_BLUE));
        c.bus.write32(gp.wrapping_add(TINT_LEVEL), k);
        c.bus.write32(gp.wrapping_add(TINT_COL0), c0);
        c.bus.write32(gp.wrapping_add(TINT_COL1), c1);
        c.bus.write32(gp.wrapping_add(TINT_COL2), c2);
        c.sw(gp.wrapping_add(TINT_SEGMENT), SEGMENT_LABEL as u64);
        return Ok(());
    }

    let first_three = sx((first_two as u32).wrapping_add(d2_w as u32));
    let tail = (first_three as i64) < (current_word as i64);
    let d3_w = lw64(c, gp.wrapping_add(TINT_D3));
    if !tail {
        // Third segment: its peak colours.
        let k = c.bus.read32(gp.wrapping_add(TINT_PEAK2_RED));
        let c0 = c.bus.read32(gp.wrapping_add(TINT_PEAK2_GREEN));
        let c1 = c.bus.read32(gp.wrapping_add(TINT_PEAK2_BLUE));
        let c2 = c.bus.read32(gp.wrapping_add(TINT_PEAK2_EXTRA));
        c.bus.write32(gp.wrapping_add(TINT_LEVEL), k);
        c.bus.write32(gp.wrapping_add(TINT_COL0), c0);
        c.bus.write32(gp.wrapping_add(TINT_COL1), c1);
        c.bus.write32(gp.wrapping_add(TINT_COL2), c2);
        c.sw(gp.wrapping_add(TINT_SEGMENT), SEGMENT_LABEL as u64);
        return Ok(());
    }

    let all_four = sx((first_three as u32).wrapping_add(d3_w as u32));
    let past_end = (all_four as i64) < (current_word as i64);
    let red0 = c.bus.read32(gp.wrapping_add(TINT_COL_RED0));
    if !past_end {
        // Fourth segment: ramp down from 1 to 0 over the D0..D3 spans.
        let d0_f = FpuF32::from_i32(d0_w as u32 as i32);
        let one = FpuF32::ONE;
        let timer_f = FpuF32::from_i32(current_word as u32 as i32);
        let k = FpuF32(c.bus.read32(gp.wrapping_add(TINT_PEAK4_SCALE)));
        let d1_f = FpuF32::from_i32(d1_w as u32 as i32);
        let c0 = c.bus.read32(gp.wrapping_add(TINT_PEAK4_RED));
        let d2_f = FpuF32::from_i32(d2_w as u32 as i32);
        let c1 = c.bus.read32(gp.wrapping_add(TINT_PEAK4_GREEN));
        let d3_f = FpuF32::from_i32(d3_w as u32 as i32);
        let c2 = c.bus.read32(gp.wrapping_add(TINT_PEAK4_BLUE));
        let mut t = timer_f - d0_f;
        c.bus.write32(gp.wrapping_add(TINT_COL0), c0);
        t = t - d1_f;
        c.bus.write32(gp.wrapping_add(TINT_COL1), c1);
        c.bus.write32(gp.wrapping_add(TINT_COL2), c2);
        c.sw(gp.wrapping_add(TINT_SEGMENT), SEGMENT_LABEL as u64);
        t = t - d2_f;
        let down = t.div(d3_f);
        let level = (one - down) * k;
        c.bus.write32(gp.wrapping_add(TINT_LEVEL), level.0);
    } else {
        // Past the flash: reset to idle and the default red colour.
        let red1 = c.bus.read32(gp.wrapping_add(TINT_COL_RED1));
        let red2 = c.bus.read32(gp.wrapping_add(TINT_COL_RED2));
        c.sw(gp.wrapping_add(TINT_TIMER), u64::MAX);
        c.bus.write32(gp.wrapping_add(TINT_COL0), red0);
        c.bus.write32(gp.wrapping_add(TINT_COL1), red1);
        c.bus.write32(gp.wrapping_add(TINT_COL2), red2);
        c.sw(gp.wrapping_add(TINT_SEGMENT), SEGMENT_LABEL as u64);
        c.sw(gp.wrapping_add(TINT_LEVEL), 0);
    }
    Ok(())
}

// --- VfxScreenTint_TriggerFlash (0x00390ec8). -------------------------------------------------

/// `void VfxScreenTint_TriggerFlash(float distance)` (0x00390ec8): when the tint is enabled,
/// start a flash and convert its thunder delay (60 Hz frames) to ticks.
pub fn vfx_screen_tint_trigger_flash(c: &mut Cpu, distance: FpuF32) {
    let gp = c.g[GP][0] as u32;
    if lw64(c, gp.wrapping_add(TINT_ENABLED)) == 0 {
        return;
    }
    let scale = FpuF32(c.bus.read32(gp.wrapping_sub(GP_TINT_THUNDER_SCALE)));
    c.sw(gp.wrapping_add(TINT_TIMER), 0);
    let scaled = distance * scale;
    c.sw(gp.wrapping_add(TINT_LEVEL), 0);
    c.bus
        .write32(gp.wrapping_add(TINT_FLASH_BRIGHTNESS), distance.0);
    let mut frames = scaled.to_i32();
    if frames > 0 {
        frames = ssx3_game_base::tick::ticks_from_frames60(c, frames as u32) as i32;
    }
    c.sw(gp.wrapping_add(TINT_COOLDOWN), frames as u32 as u64);
}

// --- VfxScreenTint_PollFlashSound (0x00390ef8). -----------------------------------------------

/// `bool VfxScreenTint_PollFlashSound(void)` (0x00390ef8): true once when the flash is active,
/// its thunder countdown has reached zero, clearing the countdown to -1.
pub fn vfx_screen_tint_poll_flash_sound(c: &mut Cpu) -> bool {
    let gp = c.g[GP][0] as u32;
    if lw64(c, gp.wrapping_add(TINT_ENABLED)) == 0 {
        return false;
    }
    if lw64(c, gp.wrapping_add(TINT_COOLDOWN)) != 0 {
        return false;
    }
    c.sw(gp.wrapping_add(TINT_COOLDOWN), 0xffff_ffff);
    true
}

// --- Vu0_UploadMicrocodeA / B (0x003912a8 / 0x00391360). --------------------------------------

/// `void Vu0_UploadMicrocodeA(void)` (0x003912a8): wait for VIF0 to stop, install the microcode
/// chain at `0x43bd00`, start it and wait until it completes. The old kernel cache flush is not
/// needed on the native machine.
pub fn vu0_upload_microcode_a(c: &mut Cpu) -> R<()> {
    if !wait_dma_idle(
        c,
        VIF0_CHCR,
        VU0_HEAD_A_FIRST,
        "Vu0_UploadMicrocodeA: VIF0 did not stop before upload",
    ) {
        return Err(Unwound);
    }
    c.sw(VIF0_TADR, VU0_CHAIN_A as u64);
    c.sw(VIF0_QWC, 0);
    c.sw(VIF0_CHCR, 0x104);
    if !wait_dma_idle(
        c,
        VIF0_CHCR,
        VU0_HEAD_A_SECOND,
        "Vu0_UploadMicrocodeA: VIF0 did not finish upload",
    ) {
        return Err(Unwound);
    }
    Ok(())
}

/// `void Vu0_UploadMicrocodeB(void)` (0x00391360): the second VU0 microcode upload, with the
/// chain at `0x43cca0`.
pub fn vu0_upload_microcode_b(c: &mut Cpu) -> R<()> {
    if !wait_dma_idle(
        c,
        VIF0_CHCR,
        VU0_HEAD_B_FIRST,
        "Vu0_UploadMicrocodeB: VIF0 did not stop before upload",
    ) {
        return Err(Unwound);
    }
    c.sw(VIF0_TADR, VU0_CHAIN_B as u64);
    c.sw(VIF0_QWC, 0);
    c.sw(VIF0_CHCR, 0x104);
    if !wait_dma_idle(
        c,
        VIF0_CHCR,
        VU0_HEAD_B_SECOND,
        "Vu0_UploadMicrocodeB: VIF0 did not finish upload",
    ) {
        return Err(Unwound);
    }
    Ok(())
}

// --- Font_dtor (0x003916c0). ------------------------------------------------------------------

/// `void Font_dtor(Font* font, int flags)` (0x003916c0): free the font, then the object when
/// bit 0 of `flags` is set.
pub fn font_dtor(c: &mut Cpu, font_full: u64, flags_full: u64) -> R<()> {
    let _ = call_full(c, FONT_FREE, [font_full, flags_full, 0, 0, 0, 0, 0, 0])?;
    if flags_full & 1 != 0 {
        let _ = call_full(c, OPERATOR_DELETE, [font_full, 0, 0, 0, 0, 0, 0, 0])?;
    }
    Ok(())
}

// --- Font_Load (0x00391708). ------------------------------------------------------------------

/// `void Font_Load(Font* self, const char* name, int flags)` (0x00391708): format the name into
/// `self + 0x64`, load the file with `flags ^ 0x100`, parse its glyphs and free the file image
/// when one was loaded.
pub fn font_load(c: &mut Cpu, self_full: u64, name_full: u64, flags_full: u64) -> R<()> {
    let self_lo = self_full as u32;
    let buffer = sx(self_lo.wrapping_add(FONT_NAME_BUFFER)) as u64;
    let format = sx(0x0049_2f30) as u64;
    let _ = call_full(c, SPRINTF, [buffer, format, name_full, 0, 0, 0, 0, 0])?;
    let data = call_full(
        c,
        FILE_LOAD,
        [name_full, flags_full ^ 0x100, 0, 0, 0, 0, 0, 0],
    )?;
    let _ = call_full(
        c,
        FONT_PARSE_GLYPHS,
        [self_full, data, flags_full, 0, 0, 0, 0, 0],
    )?;
    if data != 0 {
        let _ = call_full(c, MEM_FREE, [data, 0, 0, 0, 0, 0, 0, 0])?;
    }
    Ok(())
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_light_man_v09(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = light_man_v09(c, arg64(c, 0), arg64(c, 1), arg64(c, 2), farg(c, 0));
    done_void(c, ra, r);
}

fn a_light_man_v10(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = light_man_v10(
        c,
        arg64(c, 0),
        arg64(c, 1),
        arg64(c, 2),
        arg64(c, 3),
        farg(c, 0),
    );
    done_void(c, ra, r);
}

fn a_light_man_v11(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = light_man_v11(
        c,
        arg64(c, 0),
        arg64(c, 1),
        arg64(c, 2),
        arg64(c, 3),
        arg64(c, 4),
        farg(c, 0),
    );
    done_void(c, ra, r);
}

fn a_light_man_v12(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = light_man_v12(
        c,
        arg64(c, 0),
        arg64(c, 1),
        arg64(c, 2),
        arg64(c, 3),
        arg64(c, 4),
        arg64(c, 5),
        farg(c, 0),
        farg(c, 1),
        farg(c, 2),
    );
    done_void(c, ra, r);
}

fn a_vfx_plants_get_sway_matrix(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = vfx_plants_get_sway_matrix(c, arg64(c, 0));
    set_ret(c, v);
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

fn a_spr_stream_set_mode(c: &mut Cpu) {
    if c.pc == SPR_STREAM_LOOP_HEAD {
        if spr_stream_set_mode_resume(c).is_ok() {
            c.pc = c.g[RA][0] as u32;
        }
        return;
    }
    if c.pc != SPR_STREAM_ENTRY {
        c.jump_out(c.pc, SPR_STREAM_ENTRY, SPR_STREAM_END);
        return;
    }
    let r = spr_stream_set_mode(c, arg64(c, 0), arg64(c, 1));
    if r.is_ok() {
        c.pc = c.g[RA][0] as u32;
    }
}

fn a_spr_stream_download(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = spr_stream_download(c, arg64(c, 0), arg(c, 1), arg64(c, 2));
    done_void(c, ra, r);
}

fn a_dma_wait_from_scratchpad(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = dma_wait_from_scratchpad(c);
    done_void(c, ra, r);
}

fn a_dma_wait_to_scratchpad(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = dma_wait_to_scratchpad(c);
    done_void(c, ra, r);
}

fn a_tex_man_swizzle_t8_block(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = tex_man_swizzle_t8_block(c, arg64(c, 0), arg(c, 1), arg(c, 2));
    set_ret(c, v);
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

fn a_ps2_graphics_man_reset_color_filter(c: &mut Cpu) {
    ps2_graphics_man_reset_color_filter(c, arg64(c, 0), arg64(c, 1));
    c.g[V0][0] = 0x18;
    crate::abi::ret(c);
}

fn a_vfx_screen_tint_update(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = vfx_screen_tint_update(c);
    done_void(c, ra, r);
}

fn a_vfx_screen_tint_trigger_flash(c: &mut Cpu) {
    vfx_screen_tint_trigger_flash(c, farg(c, 0));
    crate::abi::ret(c);
}

fn a_vfx_screen_tint_poll_flash_sound(c: &mut Cpu) {
    let v = vfx_screen_tint_poll_flash_sound(c);
    c.g[V0][0] = v as u64;
    crate::abi::ret(c);
}

fn a_vu0_upload_microcode_a(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = vu0_upload_microcode_a(c);
    done_void(c, ra, r);
}

fn a_vu0_upload_microcode_b(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = vu0_upload_microcode_b(c);
    done_void(c, ra, r);
}

fn a_font_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = font_dtor(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_font_load(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = font_load(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0038_dee8, a_light_man_v09, "LightMan_v09"),
    (0x0038_df38, a_light_man_v10, "LightMan_v10"),
    (0x0038_df98, a_light_man_v11, "LightMan_v11"),
    (0x0038_e008, a_light_man_v12, "LightMan_v12"),
    (
        0x0038_f2a8,
        a_vfx_plants_get_sway_matrix,
        "VfxPlants_GetSwayMatrix",
    ),
    (0x0038_f300, a_spr_stream_set_mode, "SprStream_SetMode"),
    (0x0038_f738, a_spr_stream_download, "SprStream_Download"),
    (
        0x0038_f768,
        a_dma_wait_from_scratchpad,
        "Dma_WaitFromScratchpad",
    ),
    (
        0x0038_f7b0,
        a_dma_wait_to_scratchpad,
        "Dma_WaitToScratchpad",
    ),
    (
        0x0038_f930,
        a_tex_man_swizzle_t8_block,
        "TexMan_SwizzleT8Block",
    ),
    (
        0x0039_0458,
        a_ps2_graphics_man_reset_color_filter,
        "PS2GraphicsMan_ResetColorFilter",
    ),
    (
        0x0039_0c60,
        a_vfx_screen_tint_update,
        "VfxScreenTint_Update",
    ),
    (
        0x0039_0ec8,
        a_vfx_screen_tint_trigger_flash,
        "VfxScreenTint_TriggerFlash",
    ),
    (
        0x0039_0ef8,
        a_vfx_screen_tint_poll_flash_sound,
        "VfxScreenTint_PollFlashSound",
    ),
    (
        0x0039_12a8,
        a_vu0_upload_microcode_a,
        "Vu0_UploadMicrocodeA",
    ),
    (
        0x0039_1360,
        a_vu0_upload_microcode_b,
        "Vu0_UploadMicrocodeB",
    ),
    (0x0039_16c0, a_font_dtor, "Font_dtor"),
    (0x0039_1708, a_font_load, "Font_Load"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell, FAKE};
    use crate::difftest::{fill, Rng, DATA, GAME_GP};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, GP, RA, T0, T1, V0};
    use ssx3_ee_rt::cpu::sx;
    use std::ptr::addr_of_mut;

    /// This module's gate word and magic (`target/gate/native/n25/gates.tsv` row `lightman`).
    const GATE: u32 = DATA + 0x3840;
    const MAGIC: u32 = 0x5e25_0015;

    /// Private fixture window: DATA+0xc0_0000 .. DATA+0xc4_0000.
    const F: u32 = DATA + 0xc0_0000;
    const RESULT: u32 = F + 0x3_f000;
    const CTRL: u32 = F + 0x3_e000;
    const RAND_CALLS: u32 = CTRL;
    const FAKE_INDEX: u32 = CTRL + 0x40;
    const FAKE_UNWIND_AT: u32 = CTRL + 0x44;
    const RAND_SCRIPT: u32 = CTRL + 0x100;
    const FILE_CTRL: u32 = CTRL + 0x200;
    const VIRT_UNWIND: u32 = F + 0x3_d000;
    const HOOK_UNWIND: u32 = F + 0x3_d004;
    const UNWIND_PC: u32 = 0x00de_ad00;
    const STREAM_BUFFERS: u32 = 0x14;
    const STREAM_DESTS: u32 = 0x20;

    // --- Fixture helpers. ----------------------------------------------------------------------

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write32(GATE, MAGIC);
        c.bus.write32(FAKE_INDEX, 0);
        c.bus.write32(FAKE_UNWIND_AT, 0);
        r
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

    // --- Gated fakes (this module's gate). -----------------------------------------------------

    /// Log a fake call and let the fixture unwind at a chosen call index.
    fn finish_fake(c: &mut Cpu, target: u32, ra: u32) {
        fakes::fake(c, target, ra);
        let n = c.bus.read32(FAKE_INDEX);
        c.bus.write32(FAKE_INDEX, n.wrapping_add(1));
        let at = c.bus.read32(FAKE_UNWIND_AT);
        if at != 0 && n == at - 1 {
            c.pc = UNWIND_PC;
        }
    }

    fn fake_rand_next(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_rand_next),
                ssx3_ee::s10::f_003177f0__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, RAND_NEXT_MAIN, ra);
        let n = c.bus.read32(RAND_CALLS);
        let v = c.bus.read32(RAND_SCRIPT + 4 * n.min(15));
        c.bus.write32(RAND_CALLS, n.wrapping_add(1));
        c.g[V0][0] = v as u64;
    }

    fn fake_trigger_flash(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_trigger_flash),
                ssx3_ee::s12::f_00390ec8__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, VFX_SCREEN_TINT_TRIGGER_FLASH, ra);
    }

    fn fake_dma_from_scratchpad(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_dma_from_scratchpad),
                ssx3_ee::s12::f_00371dd8__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        finish_fake(c, DMA_FROM_SCRATCHPAD, ra);
    }

    fn fake_flush_cache(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_flush_cache),
                ssx3_ee::s15::f_00424020__generated,
            );
        }
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_sprintf(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_sprintf),
                ssx3_ee::s15::f_00417828__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        finish_fake(c, SPRINTF, ra);
    }

    fn fake_file_load(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_file_load),
                ssx3_ee::s14::f_003e18c8__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, FILE_LOAD, ra);
        let ctrl = c.bus.read32(FILE_CTRL);
        c.g[V0][0] = if ctrl & 1 != 0 {
            (F + 0x2_8000) as u64
        } else {
            0
        };
        let n = c.bus.read32(FAKE_INDEX);
        c.bus.write32(FAKE_INDEX, n.wrapping_add(1));
        let at = c.bus.read32(FAKE_UNWIND_AT);
        if at != 0 && n == at - 1 {
            c.pc = UNWIND_PC;
        }
    }

    fn fake_font_parse(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_font_parse),
                ssx3_ee::s12::f_00391788__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        finish_fake(c, FONT_PARSE_GLYPHS, ra);
    }

    fn fake_mem_free(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_mem_free),
                ssx3_ee::s10::f_00317e98__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        finish_fake(c, MEM_FREE, ra);
    }

    fn fake_font_free(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_font_free),
                ssx3_ee::s12::f_003919e8__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        finish_fake(c, FONT_FREE, ra);
    }

    fn fake_delete(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_delete),
                ssx3_ee::s10::f_00317e50__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        finish_fake(c, OPERATOR_DELETE, ra);
    }

    fn fake_hook_a(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_hook_a),
                ssx3_ee::s12::f_0038dc50__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, LIGHT_MAN_EMPTY_HOOK_A, ra);
        if c.bus.read32(HOOK_UNWIND) != 0 {
            c.pc = UNWIND_PC;
        }
    }

    fn fake_hook_b(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_hook_b),
                ssx3_ee::s12::f_0038dc58__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, LIGHT_MAN_EMPTY_HOOK_B, ra);
        if c.bus.read32(HOOK_UNWIND) != 0 {
            c.pc = UNWIND_PC;
        }
    }

    fn fake_hook_c(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_hook_c),
                ssx3_ee::s12::f_0038dc60__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, LIGHT_MAN_EMPTY_HOOK_C, ra);
        if c.bus.read32(HOOK_UNWIND) != 0 {
            c.pc = UNWIND_PC;
        }
    }

    fn fake_hook_d(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_hook_d),
                ssx3_ee::s12::f_0038dc68__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        c.bus.write64(CTRL + 0x48, c.g[T0][0]);
        fakes::fake(c, LIGHT_MAN_EMPTY_HOOK_D, ra);
        if c.bus.read32(HOOK_UNWIND) != 0 {
            c.pc = UNWIND_PC;
        }
    }

    fn virtual_miss(c: &mut Cpu, target: u32) {
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, target, ra);
        if target == FAKE && c.bus.read32(VIRT_UNWIND) != 0 {
            c.pc = UNWIND_PC;
        }
    }

    fn clear_dma_event(c: &mut Cpu) -> bool {
        if c.bus.read32(GATE) == MAGIC {
            let m = ssx3_ps2::platform::machine_of(&mut c.bus.plat);
            for i in [0usize, 8, 9] {
                m.hw.ch[i].chcr = 0;
            }
        }
        false
    }

    fn arm() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_003177F0),
                fake_rand_next,
                prev_cell(fake_rand_next),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_00390EC8),
                fake_trigger_flash,
                prev_cell(fake_trigger_flash),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_00371DD8),
                fake_dma_from_scratchpad,
                prev_cell(fake_dma_from_scratchpad),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_00424020),
                fake_flush_cache,
                prev_cell(fake_flush_cache),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_00417828),
                fake_sprintf,
                prev_cell(fake_sprintf),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003E18C8),
                fake_file_load,
                prev_cell(fake_file_load),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_00391788),
                fake_font_parse,
                prev_cell(fake_font_parse),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E98),
                fake_mem_free,
                prev_cell(fake_mem_free),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_003919E8),
                fake_font_free,
                prev_cell(fake_font_free),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E50),
                fake_delete,
                prev_cell(fake_delete),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_0038DC50),
                fake_hook_a,
                prev_cell(fake_hook_a),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_0038DC58),
                fake_hook_b,
                prev_cell(fake_hook_b),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_0038DC60),
                fake_hook_c,
                prev_cell(fake_hook_c),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_0038DC68),
                fake_hook_d,
                prev_cell(fake_hook_d),
            );
        });
    }

    // --- LightMan_v09..v12. --------------------------------------------------------------------

    fn setup_light_hook(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        arm();
        let mut r = prepare(c, seed, entry);
        let obj = F + 0x100;
        let vt = F + 0x1000;
        c.bus.write32(obj, vt);
        let delta = match seed % 6 {
            0 => 0i16,
            1 => 8,
            2 => -8,
            3 => 0x7ffc,
            4 => i16::MIN,
            _ => (r.next_u32() as i16) & !3,
        };
        c.bus.write16(vt + 0x10, delta as u16);
        c.bus.write32(vt + 0x14, FAKE);
        c.bus
            .write32(VIRT_UNWIND, if seed % 11 == 10 { 1 } else { 0 });
        c.bus
            .write32(HOOK_UNWIND, if seed % 13 == 12 { 1 } else { 0 });
        c.hooks.miss = virtual_miss;
        c.g[A0][0] = high_bits(&mut r, seed) | obj as u64;
        c.g[A1][0] = high_bits(&mut r, seed / 3) | (r.next_u32() | 1) as u64;
        c.g[A2][0] = high_bits(&mut r, seed / 5) | r.next_u32() as u64;
        c.g[A3][0] = high_bits(&mut r, seed / 7) | r.next_u32() as u64;
        c.g[T0][0] = high_bits(&mut r, seed / 11) | r.next_u32() as u64;
        c.g[T1][0] = high_bits(&mut r, seed / 13) | r.next_u32() as u64;
        c.f[12] = r.edge_f32();
        c.f[13] = r.edge_f32();
        c.f[14] = r.edge_f32();
        r
    }

    /// Branches reached: both virtual slot deltas (positive/negative/edge), noncanonical high
    /// halves in every forwarded lane, virtual-call unwind, hook-call unwind, and the normal
    /// two-call path. The old event machinery is not involved (leaf wrappers).
    #[test]
    fn light_man_v09_boundary() {
        fn old(c: &mut Cpu) {
            ssx3_ee::s12::f_0038dee8__generated(c);
        }
        fn new(c: &mut Cpu) {
            a_light_man_v09(c);
        }
        fakes::boundary(old, new, 60, &|c, seed| {
            setup_light_hook(c, seed, 0x0038_dee8);
        });
    }

    #[test]
    fn light_man_v10_boundary() {
        fn old(c: &mut Cpu) {
            ssx3_ee::s12::f_0038df38__generated(c);
        }
        fn new(c: &mut Cpu) {
            a_light_man_v10(c);
        }
        fakes::boundary(old, new, 60, &|c, seed| {
            setup_light_hook(c, seed, 0x0038_df38);
        });
    }

    #[test]
    fn light_man_v11_boundary() {
        fn old(c: &mut Cpu) {
            ssx3_ee::s12::f_0038df98__generated(c);
        }
        fn new(c: &mut Cpu) {
            a_light_man_v11(c);
        }
        fakes::boundary(old, new, 60, &|c, seed| {
            setup_light_hook(c, seed, 0x0038_df98);
        });
    }

    #[test]
    fn light_man_v12_boundary() {
        fn old(c: &mut Cpu) {
            ssx3_ee::s12::f_0038e008__generated(c);
        }
        fn new(c: &mut Cpu) {
            a_light_man_v12(c);
        }
        fakes::boundary(old, new, 60, &|c, seed| {
            setup_light_hook(c, seed, 0x0038_e008);
        });
    }

    // --- VfxPlants_GetSwayMatrix. --------------------------------------------------------------

    /// Branches reached: origin (i = 0), positive indices and modulo, zero/large/negative scales
    /// (i <= -1 arm), and random edge floats in both inputs and the GP scale.
    #[test]
    fn vfx_plants_get_sway_matrix_boundary() {
        fn old(c: &mut Cpu) {
            ssx3_ee::s12::f_0038f2a8__generated(c);
            let v = c.g[V0][0];
            c.bus.write64(RESULT, v);
        }
        fn new(c: &mut Cpu) {
            a_vfx_plants_get_sway_matrix(c);
            let v = c.g[V0][0];
            c.bus.write64(RESULT, v);
        }
        fakes::boundary_mapped(
            old,
            new,
            48,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x0038_f2a8, 0);
                c.pc = 0x0038_f2a8;
                c.bus.write32(GATE, MAGIC);
                let pos = F + 0x200;
                let (x, y, scale) = match seed % 8 {
                    0 => (0.0f32, 0.0f32, 1.0f32),
                    1 => (3.0, 4.0, 1.0),
                    2 => (3.0, 4.0, 0.0),
                    3 => (3.0, 4.0, 100.0),
                    4 => (0.0, 0.0, 0.0),
                    5 => (3.0, 4.0, -1.0),
                    6 => (1.0, 1.0, 7.5),
                    _ => (
                        f32::from_bits(r.edge_f32()),
                        f32::from_bits(r.edge_f32()),
                        f32::from_bits(r.edge_f32()),
                    ),
                };
                c.bus.write32(pos, x.to_bits());
                c.bus.write32(pos + 4, y.to_bits());
                c.bus
                    .write32(GAME_GP + GP_PLANT_POSITION_SCALE, scale.to_bits());
                c.g[GP][0] = GAME_GP as u64;
                c.g[A0][0] = high_bits(&mut r, seed) | pos as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- SprStream_SetMode. --------------------------------------------------------------------

    /// Branches reached: same-mode early return, out-of-range modes 0/8/-1/0x80000000, all
    /// table1 values 1/2/3, all six table2 strides plus unknown targets through `jump_out`,
    /// zero/negative/positive counts, the buffer-fill loop and both `gp+0x2a94` outcomes. Not
    /// reached at 60 Hz: the old event back edge and its typed resume path at `0x38f3e8`.
    #[test]
    fn spr_stream_set_mode_boundary() {
        fn old(c: &mut Cpu) {
            ssx3_ee::s12::f_0038f300__generated(c);
        }
        fn new(c: &mut Cpu) {
            a_spr_stream_set_mode(c);
        }
        fakes::boundary(old, new, 80, &|c, seed| {
            arm();
            let mut r = prepare(c, seed, SPR_STREAM_ENTRY);
            c.pc = SPR_STREAM_ENTRY;
            let this = F + 0x1000;
            let same = seed % 11 == 0;
            let mode_low = match seed % 11 {
                0 => 0,
                1 => 8,
                2 => 0xffff_ffff,
                3 => 0x8000_0000,
                _ => 1 + ((seed / 11) % 7) as u32,
            };
            let mode_full = if same {
                1u64
            } else {
                high_bits(&mut r, seed) | mode_low as u64
            };
            c.g[A0][0] = high_bits(&mut r, seed / 3) | this as u64;
            c.g[A1][0] = mode_full;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
            c.bus.write32(
                this + STREAM_MODE,
                if same {
                    1
                } else {
                    match seed % 5 {
                        0 => 1,
                        1 => mode_low,
                        2 => 8,
                        3 => 0xffff_ffff,
                        _ => r.next_u32(),
                    }
                },
            );
            let initial_count = match seed % 6 {
                0 => 0,
                1 => 0xffff_ffff,
                2 => 1,
                3 => 2,
                4 => 4,
                _ => (seed % 7) as u32,
            };
            c.bus.write32(this + STREAM_COUNT, initial_count);
            for off in [
                STREAM_NEXT_BEGIN,
                STREAM_NEXT_END,
                STREAM_STRIDE,
                STREAM_BUFFERS,
                STREAM_BUFFERS + 4,
                STREAM_BUFFERS + 8,
                STREAM_DESTS,
                STREAM_DESTS + 4,
                STREAM_DESTS + 8,
                STREAM_SIZES,
                STREAM_SIZES + 4,
                STREAM_SIZES + 8,
            ] {
                c.bus.write32(this + off, r.next_u32());
            }
            let mut t1 = [
                SPR_TABLE1_344,
                SPR_TABLE1_34C,
                SPR_TABLE1_354,
                SPR_TABLE1_35C,
                SPR_TABLE1_364,
                SPR_TABLE1_36C,
                SPR_TABLE1_36C,
            ];
            let mut t2 = [
                SPR_TABLE2_3A0,
                SPR_TABLE2_3A8,
                SPR_TABLE2_3B0,
                SPR_TABLE2_3B8,
                SPR_TABLE2_3C0,
                SPR_TABLE2_3C8,
                SPR_TABLE2_3C8,
            ];
            if seed % 13 == 12 {
                for v in &mut t1 {
                    *v = 0x0038_f900;
                }
            }
            if seed % 17 == 16 {
                for v in &mut t2 {
                    *v = 0x0038_f900;
                }
            }
            for (i, v) in t1.into_iter().enumerate() {
                c.bus.write32(SPR_STREAM_TABLE1 + 4 * i as u32, v);
            }
            for (i, v) in t2.into_iter().enumerate() {
                c.bus.write32(SPR_STREAM_TABLE2 + 4 * i as u32, v);
            }
            c.g[GP][0] = GAME_GP as u64;
            c.bus.write32(GAME_GP + GP_STREAM_CURSOR, r.next_u32());
        });
    }

    // --- SprStream_Download. -------------------------------------------------------------------

    /// Branches reached: the single Dma_FromScratchpad call with zero/positive/high-bit sizes
    /// (arithmetic `>> 4`), noncanonical high halves in the forwarded `madr`, `size` and `flags`
    /// lanes, and the callee returning or unwinding.
    #[test]
    fn spr_stream_download_boundary() {
        fn old(c: &mut Cpu) {
            ssx3_ee::s12::f_0038f738__generated(c);
        }
        fn new(c: &mut Cpu) {
            a_spr_stream_download(c);
        }
        fakes::boundary(old, new, 64, &|c, seed| {
            arm();
            let mut r = prepare(c, seed, 0x0038_f738);
            if seed % 3 == 0 {
                c.bus.write32(FAKE_UNWIND_AT, 1);
            }
            c.g[GP][0] = GAME_GP as u64;
            c.bus.write32(GAME_GP + GP_STREAM_CURSOR, r.next_u32());
            let size = match seed % 5 {
                0 => 0,
                1 => 16,
                2 => 0x8000_0000,
                3 => 0xffff_ffff,
                _ => r.next_u32(),
            };
            c.g[A0][0] = high_bits(&mut r, seed) | (F + 0x200) as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 3) | size as u64;
            c.g[A2][0] = high_bits(&mut r, seed / 5) | r.next_u32() as u64;
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- DMA waits. ----------------------------------------------------------------------------

    fn setup_dma_wait(c: &mut Cpu, seed: u32, entry: u32, channel: usize) {
        let _ = prepare(c, seed, entry);
        if seed % 2 == 0 {
            let m = ssx3_ps2::platform::machine_of(&mut c.bus.plat);
            m.hw.ch[channel].chcr = DMA_BUSY;
            c.next_event = c.cycles + 64;
            c.hooks.event = clear_dma_event;
        }
    }

    /// Branches reached: channel idle immediately (no loop) and channel busy at entry, polled
    /// until an event clears the busy bit. The stuck-channel fatal arm is not reachable in a
    /// boundary run (the old body would spin forever); it is halted after `MAX_WAIT_ROUNDS`.
    #[test]
    fn dma_wait_from_scratchpad_boundary() {
        fn old(c: &mut Cpu) {
            ssx3_ee::s12::f_0038f768__generated(c);
        }
        fn new(c: &mut Cpu) {
            a_dma_wait_from_scratchpad(c);
        }
        fakes::boundary_mapped(
            old,
            new,
            32,
            &|c, seed| setup_dma_wait(c, seed, 0x0038_f768, 8),
            fakes::kernel_map,
            &[],
        );
    }

    /// Branches reached: channel 9 idle immediately and busy until the event clears it; the
    /// stuck-channel fatal arm is not reachable in a boundary run.
    #[test]
    fn dma_wait_to_scratchpad_boundary() {
        fn old(c: &mut Cpu) {
            ssx3_ee::s12::f_0038f7b0__generated(c);
        }
        fn new(c: &mut Cpu) {
            a_dma_wait_to_scratchpad(c);
        }
        fakes::boundary_mapped(
            old,
            new,
            32,
            &|c, seed| setup_dma_wait(c, seed, 0x0038_f7b0, 9),
            fakes::kernel_map,
            &[],
        );
    }

    // --- TexMan_SwizzleT8Block. ----------------------------------------------------------------

    /// Branches reached: all 4 rows, 16 middle iterations, 4 column loads per row, both parity
    /// halves of the table and the final zero return. The event back edges are not reached at
    /// 60 Hz.
    #[test]
    fn tex_man_swizzle_t8_block_boundary() {
        fn old(c: &mut Cpu) {
            ssx3_ee::s12::f_0038f930__generated(c);
            let v = c.g[V0][0];
            c.bus.write64(RESULT, v);
        }
        fn new(c: &mut Cpu) {
            a_tex_man_swizzle_t8_block(c);
            let v = c.g[V0][0];
            c.bus.write64(RESULT, v);
        }
        fakes::boundary_mapped(
            old,
            new,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0038_f930);
                for i in 0..128u32 {
                    let v = match seed % 3 {
                        0 => i & 0x3f,
                        1 => (seed.wrapping_mul(7).wrapping_add(i)) & 0x3f,
                        _ => r.next_u32() & 0x3f,
                    };
                    c.bus.write32(TEX_T8_TABLE + 4 * i, v);
                }
                fill(c, &mut r, F + 0x1000, 0x100 / 4);
                fill(c, &mut r, F + 0x2000, 0x100 / 4);
                c.g[A0][0] = high_bits(&mut r, seed) | r.next_u32() as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 3) | (F + 0x1000) as u64;
                c.g[A2][0] = high_bits(&mut r, seed / 5) | (F + 0x2000) as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- PS2GraphicsMan_ResetColorFilter. ---------------------------------------------------

    /// Branches reached: six-float copy for index 0, small indices, noncanonical high halves and
    /// random GP default colours.
    #[test]
    fn ps2_graphics_man_reset_color_filter_boundary() {
        fn old(c: &mut Cpu) {
            ssx3_ee::s12::f_00390458__generated(c);
        }
        fn new(c: &mut Cpu) {
            a_ps2_graphics_man_reset_color_filter(c);
        }
        fakes::boundary_mapped(
            old,
            new,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0039_0458);
                c.g[GP][0] = GAME_GP as u64;
                for i in 0..6u32 {
                    c.bus
                        .write32(GAME_GP + GP_COLOR_FILTER + 4 * i, r.edge_f32());
                }
                let man = F + 0x10_000;
                let idx = match seed % 6 {
                    0 => 0,
                    1 => 1,
                    2 => 2,
                    3 => 4,
                    4 => 8,
                    _ => r.next_u32() % 16,
                };
                c.g[A0][0] = high_bits(&mut r, seed) | man as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 3) | idx as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- VfxScreenTint_Update. -----------------------------------------------------------------

    /// Branches reached over 360 seeds: disabled, cooldown <= 0 and > 0, idle timer with flash
    /// and no flash, both `Rand_NextMain` draws, trigger negative/zero/normal and the timer clamp,
    /// first/second/third/fourth/past-end segments including their boundary timers, and the rate
    /// helpers at 60 Hz. Not reached: callee unwinds from the two `Rand_NextMain`/TriggerFlash
    /// calls (the fakes return), the != 60 Hz rate scaling and non-60 frame clock (typed-only
    /// behaviour of the old hand body; the generated twin has no scaling and boundary tests run
    /// at 60 Hz).
    #[test]
    fn vfx_screen_tint_update_boundary() {
        fn old(c: &mut Cpu) {
            ssx3_ee::s12::f_00390c60__generated(c);
        }
        fn new(c: &mut Cpu) {
            a_vfx_screen_tint_update(c);
        }
        fakes::boundary(old, new, 360, &|c, seed| {
            arm();
            let mut r = prepare(c, seed, 0x0039_0c60);
            c.g[GP][0] = GAME_GP as u64;
            let g = GAME_GP;
            c.bus.write32(RAND_CALLS, 0);
            for i in 0..16u32 {
                c.bus.write32(RAND_SCRIPT + 4 * i, r.next_u32());
            }
            let rand0 = match seed % 4 {
                0 => 0,
                1 => 0x007f_ffff,
                2 => 0x003f_ffff,
                _ => 0x0000_0001,
            };
            c.bus.write32(RAND_SCRIPT, rand0);
            c.bus.write32(RAND_SCRIPT + 4, r.next_u32());
            c.bus
                .write32(g + TINT_ENABLED, if seed % 15 == 0 { 0 } else { 1 });
            c.bus.write32(
                g + TINT_COOLDOWN,
                match seed % 3 {
                    0 => 0,
                    1 => 0xffff_ffff,
                    _ => (seed % 20) as u32,
                },
            );
            let timer = if seed % 4 == 0 {
                0xffff_ffffu32
            } else {
                match (seed / 4) % 11 {
                    0 => 0,
                    1 => 2,
                    2 => 4,
                    3 => 5,
                    4 => 7,
                    5 => 8,
                    6 => 9,
                    7 => 11,
                    8 => 14,
                    9 => 15,
                    _ => (r.next_u32() % 20) as u32,
                }
            };
            c.bus.write32(g + TINT_TIMER, timer);
            c.bus.write32(
                g + TINT_TRIGGER,
                match (seed / 7) % 5 {
                    0 => 0xffff_ffff,
                    1 => 0,
                    2 => 20,
                    3 => 14,
                    _ => r.next_u32() & 0x3f,
                },
            );
            c.bus.write32(
                g + TINT_CHANCE,
                match seed % 6 {
                    0 => 0.0f32.to_bits(),
                    1 => 1.0f32.to_bits(),
                    2 => 0.5f32.to_bits(),
                    3 => 1.5f32.to_bits(),
                    4 => (-0.25f32).to_bits(),
                    _ => r.edge_f32(),
                },
            );
            for (off, d) in [(TINT_D0, 4u32), (TINT_D1, 3), (TINT_D2, 2), (TINT_D3, 5)] {
                c.bus.write32(g + off, d);
            }
            for off in [
                TINT_PEAK0_SCALE,
                TINT_PEAK2_RED,
                TINT_PEAK4_SCALE,
                TINT_PEAK0_RED,
                TINT_PEAK0_GREEN,
                TINT_PEAK0_BLUE,
                TINT_PEAK2_GREEN,
                TINT_PEAK2_BLUE,
                TINT_PEAK2_EXTRA,
                TINT_PEAK4_RED,
                TINT_PEAK4_GREEN,
                TINT_PEAK4_BLUE,
                TINT_COL_RED0,
                TINT_COL_RED1,
                TINT_COL_RED2,
                TINT_LEVEL,
                TINT_COL0,
                TINT_COL1,
                TINT_COL2,
                TINT_SEGMENT,
                TINT_FLASH_BRIGHTNESS,
            ] {
                c.bus.write32(g + off, r.edge_f32());
            }
            for off in [GP_TINT_DUR_K0, GP_TINT_DUR_K1, GP_TINT_DUR_K2] {
                c.bus.write32(g.wrapping_sub(off), r.edge_f32());
            }
        });
    }

    // --- VfxScreenTint_TriggerFlash. -----------------------------------------------------------

    /// Branches reached: disabled and enabled, zero/negative/high-bit scaled delays and the
    /// positive `ticks_from_frames60` path at 60 Hz. Non-60 rate scaling is typed-only; the
    /// boundary fixture runs at 60 Hz.
    #[test]
    fn vfx_screen_tint_trigger_flash_boundary() {
        fn old(c: &mut Cpu) {
            ssx3_ee::s12::f_00390ec8__generated(c);
        }
        fn new(c: &mut Cpu) {
            a_vfx_screen_tint_trigger_flash(c);
        }
        fakes::boundary_mapped(
            old,
            new,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0039_0ec8);
                c.g[GP][0] = GAME_GP as u64;
                c.bus
                    .write32(GAME_GP + TINT_ENABLED, if seed % 4 == 0 { 0 } else { 1 });
                let scale = match seed % 5 {
                    0 => 0.0f32,
                    1 => 0.001_807_228_9f32,
                    2 => -0.5,
                    3 => f32::from_bits(r.edge_f32()),
                    _ => 100.0,
                };
                c.bus
                    .write32(GAME_GP.wrapping_sub(GP_TINT_THUNDER_SCALE), scale.to_bits());
                c.f[12] = match seed % 4 {
                    0 => 0,
                    1 => 50.0f32.to_bits(),
                    2 => (-10.0f32).to_bits(),
                    _ => r.edge_f32(),
                };
                for off in [TINT_TIMER, TINT_LEVEL, TINT_FLASH_BRIGHTNESS, TINT_COOLDOWN] {
                    c.bus.write32(GAME_GP + off, r.next_u32());
                }
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- VfxScreenTint_PollFlashSound. ---------------------------------------------------------

    /// Branches reached: tint disabled (false), enabled with countdown nonzero (false), enabled
    /// with countdown zero (true, writes -1).
    #[test]
    fn vfx_screen_tint_poll_flash_sound_boundary() {
        fn old(c: &mut Cpu) {
            ssx3_ee::s12::f_00390ef8__generated(c);
            let v = c.g[V0][0];
            c.bus.write64(RESULT, v);
        }
        fn new(c: &mut Cpu) {
            a_vfx_screen_tint_poll_flash_sound(c);
            let v = c.g[V0][0];
            c.bus.write64(RESULT, v);
        }
        fakes::boundary_mapped(
            old,
            new,
            48,
            &|c, seed| {
                let _ = prepare(c, seed, 0x0039_0ef8);
                c.g[GP][0] = GAME_GP as u64;
                let (enabled, countdown) = match seed % 3 {
                    0 => (0u32, 0u32),
                    1 => (1, 1 + (seed % 17)),
                    _ => (1, 0),
                };
                c.bus.write32(GAME_GP + TINT_ENABLED, enabled);
                c.bus.write32(GAME_GP + TINT_COOLDOWN, countdown);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- Vu0_UploadMicrocodeA / B. -------------------------------------------------------------

    /// Branches reached: VIF0 idle before upload, VIF0 busy before upload cleared by a due event,
    /// the TADR/QWC/CHCR writes, and the completed second wait. The second busy wait and the
    /// stuck-channel fatal arm are not reachable (the CHCR write completes synchronously in the
    /// hardware model). The old FlushCache call is dropped by `kernel_map`.
    #[test]
    fn vu0_upload_microcode_a_boundary() {
        fn old(c: &mut Cpu) {
            ssx3_ee::s12::f_003912a8__generated(c);
        }
        fn new(c: &mut Cpu) {
            a_vu0_upload_microcode_a(c);
        }
        fakes::boundary_mapped(
            old,
            new,
            24,
            &|c, seed| {
                arm();
                let _ = prepare(c, seed, 0x0039_12a8);
                if seed % 2 == 0 {
                    let m = ssx3_ps2::platform::machine_of(&mut c.bus.plat);
                    m.hw.ch[0].chcr = DMA_BUSY;
                    c.next_event = c.cycles + 64;
                    c.hooks.event = clear_dma_event;
                }
            },
            fakes::kernel_map,
            &[],
        );
    }

    /// Branches reached: the second upload's idle/busy first wait, TADR/QWC/CHCR writes to
    /// `0x43cca0` and the completed second wait; second busy wait and stuck fatal unreachable as
    /// in upload A.
    #[test]
    fn vu0_upload_microcode_b_boundary() {
        fn old(c: &mut Cpu) {
            ssx3_ee::s12::f_00391360__generated(c);
        }
        fn new(c: &mut Cpu) {
            a_vu0_upload_microcode_b(c);
        }
        fakes::boundary_mapped(
            old,
            new,
            24,
            &|c, seed| {
                arm();
                let _ = prepare(c, seed, 0x0039_1360);
                if seed % 2 == 0 {
                    let m = ssx3_ps2::platform::machine_of(&mut c.bus.plat);
                    m.hw.ch[0].chcr = DMA_BUSY;
                    c.next_event = c.cycles + 64;
                    c.hooks.event = clear_dma_event;
                }
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- Font_dtor. ----------------------------------------------------------------------------

    /// Branches reached: flags bit 0 clear and set, zero/nonzero and noncanonical high flag
    /// lanes; both callees returning and unwinding (at Font_Free and at the delete).
    #[test]
    fn font_dtor_boundary() {
        fn old(c: &mut Cpu) {
            ssx3_ee::s12::f_003916c0__generated(c);
        }
        fn new(c: &mut Cpu) {
            a_font_dtor(c);
        }
        fakes::boundary(old, new, 40, &|c, seed| {
            arm();
            let mut r = prepare(c, seed, 0x0039_16c0);
            c.bus
                .write32(FAKE_UNWIND_AT, if seed % 2 == 0 { 1 } else { 2 });
            let obj = F + 0x2000;
            c.bus.write32(obj + 0x60, r.next_u32());
            c.bus.write32(obj + 4, r.next_u32());
            let flags = match seed % 8 {
                0 => 0u64,
                1 => 1,
                2 => 2,
                3 => 3,
                4 => 0xffff_ffff,
                5 => 0x1_0000_0000,
                6 => 0x1_0000_0001,
                _ => full64(&mut r),
            };
            c.g[A0][0] = high_bits(&mut r, seed) | obj as u64;
            c.g[A1][0] = flags;
        });
    }

    // --- Font_Load. ----------------------------------------------------------------------------

    /// Branches reached: sprintf/FILE_LOAD/Font_ParseGlyphs path, `data == 0` skipping MEM_FREE,
    /// `data != 0` freeing the image, flags with and without the 0x100 bit and high halves,
    /// noncanonical input pointers, and unwinding at each of the four callees.
    #[test]
    fn font_load_boundary() {
        fn old(c: &mut Cpu) {
            ssx3_ee::s12::f_00391708__generated(c);
        }
        fn new(c: &mut Cpu) {
            a_font_load(c);
        }
        fakes::boundary(old, new, 48, &|c, seed| {
            arm();
            let mut r = prepare(c, seed, 0x0039_1708);
            c.bus.write32(FAKE_UNWIND_AT, 1 + (seed % 4) as u32);
            let font = F + 0x10_000;
            let name = F + 0x2000;
            for i in 0..7u32 {
                c.bus.write8(name + i, b"font.x\0"[i as usize]);
            }
            for i in 0..0x20u32 {
                c.bus.write32(font + FONT_NAME_BUFFER + 4 * i, 0);
            }
            c.bus.write32(FILE_CTRL, if seed % 2 == 0 { 0 } else { 1 });
            let flags = match seed % 6 {
                0 => 0u64,
                1 => 0x100,
                2 => 1,
                3 => 0xffff_ff00,
                4 => 0x1_0000_0100,
                _ => full64(&mut r),
            };
            c.g[A0][0] = high_bits(&mut r, seed) | font as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 3) | name as u64;
            c.g[A2][0] = flags;
            c.g[A3][0] = full64(&mut r);
        });
    }
}
