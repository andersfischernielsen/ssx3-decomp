//! `particle_11` (renderer), native (`docs/plans/single-loop.md`, cluster n25, list
//! `list-n25-render-particle-11`): the texture upload and filter helpers, the dynamic emitter's
//! setup/save/allocation/free/reset helpers, the grid-mesh destructors, the bezier cache's patch
//! tessellation entry and the GS buffer-size calculation.
//!
//! Emitters, renderer tables, grid-mesh objects, bezier caches and the global templates stay in
//! guest RAM at their original layouts, reached through the named offsets below. Calls into code
//! that is still register-level (including same-unit calls) stay whole-register calls by address,
//! so the call logs match the generated bodies'; the vtable calls use the same slot deltas.
//!
//! Floats: `DynamicEmitter_Setup` runs its span/count and curve arithmetic on [`FpuF32`] in the
//! old `mul.s`/`add.s`/`cvt` order, and `PS2GraphicsMan_v46` computes its LOD ratio with the old
//! `cvt.s.w`/`mul.s`/`div.s` order before the soft-float double chain; `ps2_graphics_man_v46`
//! reads the old `.rodata` double constant at 0x0049_2db0 at the original point.
//!
//! `DynamicEmitter_Setup` builds its direction vector in a private `0x70`-byte stack frame and
//! lends it to the single `Emitter_InitDescriptor` call (accepted Rule 4 bridge; the old frame
//! size is kept). `DynamicEmitter_Save` packs its 0x14-byte record in the old `0x30`-byte frame and
//! lends it to the stream's write method.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers (apart from
//! the direction/record buffers), the stale argument registers for callees that ignore them, the
//! incidental `v0` of void paths, and event back-edge delivery timing (native code charges no
//! cycles; the 60 Hz boundary fixtures never make an event due). Kernel services: none.

use crate::abi::{arg, arg64, farg, ret};
use crate::call::{call_ptr, Unwound, JOB_RA};
use crate::events::{deliver_event_here, event_due};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const RAND_NEXT_MAIN: u32 = 0x0031_77f0;
const EMITTER_INIT_DESCRIPTOR: u32 = 0x0036_cbf8;
const EMITTER_BUILD_DESCRIPTOR: u32 = 0x0037_0058;
const PS2_GRAPHICS_MAN_SET_TEXTURE_FILTER: u32 = 0x0037_d090;
const TEX_MAN_SET_TEX1_FILTER: u32 = 0x0036_9130;
const OPERATOR_NEW_NAMED: u32 = 0x0031_7e30;
const EA_MEM_FREE: u32 = 0x0031_7e98;
const BUILTIN_DELETE: u32 = 0x0031_7e50;
const GRID_MESH_BASE_DTOR: u32 = 0x0038_5260;
const BEZIER_TESS_POSITIONS: u32 = 0x0037_4180;
const BEZIER_TESS_UVS: u32 = 0x0037_4298;
const BEZIER_TESS_UV2: u32 = 0x0037_4440;
const BEZIER_TESS_POSITIONS_ALT: u32 = 0x0037_4518;

// Soft-float helpers of `PS2GraphicsMan_v46`'s LOD bias chain.
const __EXTENDSFDF2: u32 = 0x0041_3af8;
const LOG_D: u32 = 0x0040_d610;
const __MULDF3: u32 = 0x0041_1fd8;
const __SUBDF3: u32 = 0x0041_1f70;
const DTOI: u32 = 0x0041_2608;

// --- Guest data, layouts and constants. --------------------------------------------------------

/// `PS2GraphicsMan_v46` texture header fields (`D_004FF1A0`-independent, in the texture).
const TEX_DIM_A: u32 = 0x04;
const TEX_DIM_B: u32 = 0x06;
const TEX_LOD_SCALE: u32 = 0x08;
const TEX_FLAGS: u32 = 0x0c;
const TEX_DATA: u32 = 0x10;
const TEXTURE_FLAG_OFFSET_DATA: u32 = 0x1000;
const TEXTURE_FLAG_ALT_PALETTE: u32 = 0x2000;
const TEXTURE_FLAG_MIP_MASK: u32 = 0xf000_0000;
const TEXTURE_LOD_INV_SCALE: u32 = 0x3880_0000;
const TEXTURE_LOD_240: u32 = 0x4370_0000;
const LOD_SCALE_CONSTANT: u32 = 0x0049_2db0;

/// `PS2GraphicsMan` renderer method table.
const GM_RENDERER: u32 = 0x10d8;
const RENDERER_UPLOAD_DELTA: u32 = 0x178;
const RENDERER_UPLOAD_FN: u32 = 0x17c;

/// `DynamicEmitter` / emitter descriptor fields.
const EMITTER_START: u32 = 0x0;
const EMITTER_RATE_A: u32 = 0x4;
const EMITTER_RATE_B: u32 = 0x8;
const EMITTER_BURST: u32 = 0xc;
const EMITTER_BURST_DELAY: u32 = 0x10;
const EMITTER_BURST_SPACING: u32 = 0x14;
const EMITTER_SYSTEM: u32 = 0x20;
const EMITTER_ACTIVE: u32 = 0x170;
const EMITTER_COUNT: u32 = 0x178;
const EMITTER_LIVE: u32 = 0x17c;
const EMITTER_PARAMS: u32 = 0x180;
const EMITTER_PARTICLES: u32 = 0x1a0;
const EMITTER_STATES: u32 = 0x1a4;
const EMITTER_BOUNDS: u32 = 0x1b0;
const EMITTER_LAYERED: u32 = 0x1e0;
const EMITTER_GS_STATE: u32 = 0x1e4;
const EMITTER_VTABLE: u32 = 0x1f8;
const EMITTER_SAVE_RATE: u32 = 0x28;
const EMITTER_SAVE_COUNT_A: u32 = 0x170;
const EMITTER_SAVE_COUNT_B: u32 = 0x174;
const EMITTER_SAVE_STATE: u32 = 0x17c;

const DEF_PER_EMIT: u32 = 0x0;
const DEF_KIND: u32 = 0x4;
const DEF_START: u32 = 0x8;
const DEF_LIFE: u32 = 0xc;
const DEF_FADE_IN: u32 = 0x14;
const DEF_FADE: u32 = 0x1c;
const DEF_SIZE: u32 = 0x20;
const DEF_DIR: u32 = 0x78;
const DEF_RATE_A: u32 = 0xc4;
const DEF_RATE_B: u32 = 0xc8;
const DEF_BURST: u32 = 0xd0;
const DEF_BURST_SPACING: u32 = 0xd4;

/// The zero bounds quadword (`D_004FF120`), its use in `DynamicEmitter_Setup` and
/// `DynamicEmitter_ResetParticles`; the descriptor template (`D_004FF1A0`) and GS template
/// (`D_00501420`).
const ZERO_BOUNDS: u32 = 0x004f_f120;
const DESCRIPTOR_TEMPLATE: u32 = 0x004f_f1a0;
const GS_TEMPLATE: u32 = 0x0050_1420;

const EMITTER_RESET_HEAD: u32 = 0x0037_0d80;

/// Emitter vtable reset slots called when the particle count changes.
const VTABLE_RESET_SLOTS: [u32; 3] = [0x8, 0x28, 0x10];

/// Array-new tags of the particle and state arrays.
const EMITTER_PARTICLE_TAG: u64 = 0x0049_2650;
const EMITTER_STATE_TAG: u64 = 0x0049_2670;

/// `DynamicEmitter_Save` stream virtual: slot 2 `Write(this, src, size)` at `vt+8`/`+0xc`,
/// record size.
const STREAM_WRITE_SLOT: u32 = 0x8;
const EMITTER_SAVE_RECORD_SIZE: u32 = 0x14;

/// `PS2GraphicsMan_SetTextureFilter` field.
const PS2GM_TEX_FUNCTION: u32 = 0x18f4;

/// Grid-mesh vtables and the `cPS2GridMesh` DMA-chain pointer.
const GRID_MESH_BASE_VTABLE: u32 = 0x0049_3938;
const CPS2_GRID_MESH_VTABLE: u32 = 0x0049_3208;
const CPS2_GRID_MESH_CHAIN: u32 = 0x19c;
const VTABLE_FIELD: u32 = 0x4;

/// `BezierPatchCache` fields: per level (0-2) free-slot stacks, counts, slabs, entries, normal
/// stacks/counts and the patch's slot indices.
const TPP_FREE: u32 = 0x30;
const TPP_FREE_COUNT: u32 = 0x3c;
const TPP_POS: [u32; 3] = [0x48, 0x4c, 0x50];
const TPP_UV: [u32; 3] = [0x54, 0x58, 0x5c];
const TPP_UV2: [u32; 3] = [0x60, 0x64, 0x68];
const TPP_ENTRIES: u32 = 0x18;
const TPP_NRM_FREE: u32 = 0x1cc;
const TPP_NRM_COUNT: u32 = 0x1d8;
const TPP_NRM: [u32; 3] = [0x1b4, 0x1b8, 0x1bc];
const TPP_PATCH_SLOT: u32 = 0x1a6;
const TPP_ENTRY_STRIDE: u32 = 0xc;
const TPP_ENTRY_FLAGS: u32 = 0x4;
const TPP_ENTRY_NSLOT: u32 = 0x8;

const GS_PSM_CASES: u64 = 0x3b;
const GS_POS_SHIFT_5: u32 = 5;
const GS_POS_SHIFT_6: u32 = 6;
const GS_PSM_CT32: u32 = 0x00;
const GS_PSM_CT24: u32 = 0x01;
const GS_PSM_CT16: u32 = 0x02;
const GS_PSM_CT16S: u32 = 0x0a;
const GS_PSM_Z32: u64 = 0x30;
const GS_PSM_Z24: u64 = 0x31;
const GS_PSM_Z16: u64 = 0x32;
const GS_PSM_Z16S: u64 = 0x3a;
const Z32_LOW: u32 = GS_PSM_Z32 as u32;
const Z24_LOW: u32 = GS_PSM_Z24 as u32;
const Z16_LOW: u32 = GS_PSM_Z16 as u32;
const Z16S_LOW: u32 = GS_PSM_Z16S as u32;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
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

// --- 0x0037c8c0 PS2GraphicsMan_v46. -------------------------------------------------------------

/// `int PS2GraphicsMan_v46(PS2GraphicsMan* self, Texture* tex, a2, a3, t0, t1)`
/// (0x0037c8c0): upload a texture through the renderer's virtual method at `vt+0x178/+0x17c`
/// with the decoded palette/texel data, then for mipmapped textures with a non-zero LOD scale
/// run the soft-float bias chain and call `PS2GraphicsMan_SetTextureFilter(self, handle, 5, 1,
/// 0, bias)`. Returns the upload handle whole 64-bit.
pub fn ps2_graphics_man_v46(
    c: &mut Cpu,
    this: u32,
    tex: u32,
    a2: u64,
    a3: u64,
    t0: u64,
    t1: u64,
) -> R<u64> {
    let format = c.lbu(tex) as u32;
    let mut fmt = 0u32;
    let mut cls = 0u32;
    let mut pal = 0u32;
    let flags: u32;
    let data_offset;
    match format {
        1 | 2 => {
            let word = rd32(c, tex);
            let (base_fmt, alt_fmt) = if format == 1 {
                (0x0b, 0x0c)
            } else {
                (0x09, 0x0a)
            };
            fmt = base_fmt;
            cls = 1;
            let tex_flags = rd32(c, tex.wrapping_add(TEX_FLAGS));
            flags = tex_flags;
            if tex_flags & TEXTURE_FLAG_ALT_PALETTE != 0 {
                fmt = alt_fmt;
            }
            let offset = ((word as i32) >> 8) as u32;
            let palette = if offset == 0 {
                0
            } else {
                tex.wrapping_add(offset)
            };
            let palette_flags = rd32(c, palette.wrapping_add(TEX_FLAGS));
            if palette_flags & TEXTURE_FLAG_OFFSET_DATA != 0 {
                let rel = rd32(c, palette.wrapping_add(TEX_DATA));
                pal = palette.wrapping_add(rel);
            } else {
                pal = palette.wrapping_add(TEX_DATA);
            }
            data_offset = flags & TEXTURE_FLAG_OFFSET_DATA;
        }
        3 => {
            fmt = 2;
            flags = rd32(c, tex.wrapping_add(TEX_FLAGS));
            data_offset = flags & TEXTURE_FLAG_OFFSET_DATA;
        }
        5 => {
            fmt = 0;
            flags = rd32(c, tex.wrapping_add(TEX_FLAGS));
            data_offset = flags & TEXTURE_FLAG_OFFSET_DATA;
        }
        _ => {
            flags = rd32(c, tex.wrapping_add(TEX_FLAGS));
            data_offset = flags & TEXTURE_FLAG_OFFSET_DATA;
        }
    }
    let data = if data_offset != 0 {
        let rel = rd32(c, tex.wrapping_add(TEX_DATA));
        tex.wrapping_add(rel)
    } else {
        tex.wrapping_add(TEX_DATA)
    };
    let dim_a = c.lh(tex.wrapping_add(TEX_DIM_A));
    let dim_b = c.lh(tex.wrapping_add(TEX_DIM_B));
    let renderer = rd32(c, this.wrapping_add(GM_RENDERER));
    let delta = c.lh(renderer.wrapping_add(RENDERER_UPLOAD_DELTA));
    let upload = rd32(c, renderer.wrapping_add(RENDERER_UPLOAD_FN));
    let receiver = sx(this.wrapping_add(delta as u32));
    with_frame(c, 0x60, |c, frame| -> R<u64> {
        c.sw(frame, pal as u64);
        c.sw(frame.wrapping_add(0x08), a3);
        c.sw(frame.wrapping_add(0x10), t0);
        c.sw(frame.wrapping_add(0x18), t1);
        let handle = call_full(
            c,
            upload,
            [
                receiver,
                sx(data),
                a2,
                dim_a,
                dim_b,
                sx(flags >> 28),
                sx(fmt),
                sx(cls),
            ],
        )?;
        let mips = rd32(c, tex.wrapping_add(TEX_FLAGS)) & TEXTURE_FLAG_MIP_MASK;
        if mips != 0 {
            let scale = c.lh(tex.wrapping_add(TEX_LOD_SCALE)) as i16;
            if scale != 0 {
                let step = FpuF32::from_i32(scale as i32);
                let unit = FpuF32(TEXTURE_LOD_INV_SCALE);
                let distance = FpuF32(TEXTURE_LOD_240);
                c.f[0] = unit.0;
                c.f[1] = distance.0;
                c.f[12] = distance.div(step * unit).0;
                let d = call_full(c, __EXTENDSFDF2, [0; 8])?;
                let logv = call_full(c, LOG_D, [d, 0, 0, 0, 0, 0, 0, 0])?;
                let inv_ln2 = c.ld(LOD_SCALE_CONSTANT);
                let m = call_full(c, __MULDF3, [logv, inv_ln2, 0, 0, 0, 0, 0, 0])?;
                let neg = call_full(c, __SUBDF3, [0, m, 0, 0, 0, 0, 0, 0])?;
                let scaled = call_full(c, __MULDF3, [neg, 0x8060u64 << 47, 0, 0, 0, 0, 0, 0])?;
                let bias = call_full(c, DTOI, [scaled, 0, 0, 0, 0, 0, 0, 0])? as i64;
                let k = if bias < -2047 {
                    -2047i64
                } else if bias > -135 {
                    -135i64
                } else {
                    bias
                };
                let _ = call_full(
                    c,
                    PS2_GRAPHICS_MAN_SET_TEXTURE_FILTER,
                    [sx(this), handle, 5, 1, 0, k as u64, 0, 0],
                )?;
            }
        }
        Ok(handle)
    })
}

// --- 0x00370dc8 DynamicEmitter_Setup. ----------------------------------------------------------

fn dynamic_emitter_ceil(frames: FpuF32) -> FpuF32 {
    let mut up = FpuF32::from_i32(frames.to_i32());
    if up.lt(frames) {
        up = up + FpuF32::ONE;
    }
    up
}

/// `void DynamicEmitter_Setup(DynamicEmitter* self, EmitterDef* def, float time)`
/// (0x00370dc8): copy the burst/rates/start from the definition (a burst of 2+ particles gets a
/// random delay), compute the ring size from the lifetime at the game's tick rate, clear the
/// bounds, build the emitter descriptor through `Emitter_InitDescriptor`/`Emitter_BuildDescriptor`
/// and, when the count changed, reset the emitter through vtable slots +8/+0x28/+0x10; finally
/// mark the emitter active and install the GS state template.
pub fn dynamic_emitter_setup(c: &mut Cpu, this: u32, def: u32, time: FpuF32) -> R<u64> {
    with_frame(c, 0x70, |c, frame| -> R<u64> {
        let burst = c.lw(def.wrapping_add(DEF_BURST));
        c.sw(this.wrapping_add(EMITTER_BURST), burst);
        let spacing = c.lw(def.wrapping_add(DEF_BURST_SPACING));
        c.sw(this.wrapping_add(EMITTER_BURST_SPACING), spacing);
        if (burst as i64) < 2 {
            c.sw(this.wrapping_add(EMITTER_BURST_DELAY), 0);
        } else {
            let burst_f = FpuF32::from_i32(burst as i32);
            let _ = call_full(c, RAND_NEXT_MAIN, [0; 8])?;
            let bits = ((c.g[V0][0] as u32) & 0x007f_ffff) | 0x3f80_0000;
            let r = FpuF32(bits);
            let unit = r - FpuF32::ONE;
            let delay = burst_f * unit;
            c.sw(this.wrapping_add(EMITTER_BURST_DELAY), delay.0 as u64);
        }
        let this = this;

        let rate_a = c.lw(def.wrapping_add(DEF_RATE_A));
        c.sw(this.wrapping_add(EMITTER_RATE_A), rate_a);
        let rate_b = c.lw(def.wrapping_add(DEF_RATE_B));
        c.sw(this.wrapping_add(EMITTER_RATE_B), rate_b);
        let start = FpuF32(c.lw(def.wrapping_add(DEF_START)) as u32);
        let time_val = if start.lt(FpuF32::ZERO) {
            start
        } else {
            let fade_in = FpuF32(c.lw(def.wrapping_add(DEF_FADE_IN)) as u32);
            let fade = FpuF32(c.lw(def.wrapping_add(DEF_FADE)) as u32);
            let half = FpuF32(0x3f00_0000);
            let half_fade = fade * half;
            (start + fade_in) + half_fade
        };
        c.sw(this.wrapping_add(EMITTER_START), time_val.0 as u64);
        let start_span = FpuF32(c.lw(def.wrapping_add(DEF_START)) as u32);
        let span = if FpuF32::ZERO.le(start_span) {
            start_span
        } else {
            let fade = FpuF32(c.lw(def.wrapping_add(DEF_FADE)) as u32);
            let half = FpuF32(0x3f00_0000);
            let fade_in = FpuF32(c.lw(def.wrapping_add(DEF_FADE_IN)) as u32);
            let half_fade = fade * half;
            fade_in + half_fade
        };
        let rate = ssx3_game_base::tick::rate(c);
        let ticks_per_second = if rate == 60 {
            0x4270_0000
        } else {
            (rate as f32).to_bits()
        };
        let frames = span * FpuF32(ticks_per_second);
        let count = dynamic_emitter_ceil(frames);
        let n = count.to_i32() as u32;
        let mut changed = false;
        let old_count = rd32(c, this.wrapping_add(EMITTER_COUNT));
        if old_count != n {
            let count2 = dynamic_emitter_ceil(frames);
            let n2 = count2.to_i32() as u32;
            c.sw(this.wrapping_add(EMITTER_COUNT), n2 as u64);
            changed = true;
        }

        for off in [0u32, 0x10, 0x20] {
            let q = c.bus.read128(ZERO_BOUNDS);
            c.bus
                .write128(this.wrapping_add(EMITTER_BOUNDS).wrapping_add(off), q);
        }
        let descriptor_count = rd32(c, this.wrapping_add(EMITTER_COUNT));
        let start_life = FpuF32(c.lw(def.wrapping_add(DEF_START)) as u32);
        let life = if FpuF32::ZERO.le(start_life) {
            start_life
        } else {
            let fade = FpuF32(c.lw(def.wrapping_add(DEF_FADE)) as u32);
            let half = FpuF32(0x3f00_0000);
            let fade_in = FpuF32(c.lw(def.wrapping_add(DEF_FADE_IN)) as u32);
            let half_fade = fade * half;
            fade_in + half_fade
        };
        c.f[12] = life.0;

        let per_emit = rd32(c, def.wrapping_add(DEF_PER_EMIT));
        let total_word = crate::abi::mult(c, per_emit, descriptor_count);
        let total = sx(total_word);
        let system = sx(this.wrapping_add(EMITTER_SYSTEM));
        let dir_x = c.lw(def.wrapping_add(DEF_DIR));
        let dir_y = c.lw(def.wrapping_add(DEF_DIR + 4));
        let dir_z = c.lw(def.wrapping_add(DEF_DIR + 8));
        c.f[2] = dir_x as u32;
        c.f[0] = dir_y as u32;
        c.f[1] = dir_z as u32;
        c.f[13] = c.lw(def.wrapping_add(DEF_SIZE)) as u32;
        c.f[14] = c.lw(def.wrapping_add(DEF_LIFE)) as u32;
        c.sw(frame, dir_x);
        c.sw(frame.wrapping_add(4), dir_y);
        c.sw(frame.wrapping_add(8), dir_z);
        c.sw(frame.wrapping_add(0xc), 0);
        let kind = c.lw(def.wrapping_add(DEF_KIND));
        let _ = call_full(
            c,
            EMITTER_INIT_DESCRIPTOR,
            [system, total, kind, sx(frame), 0, 0, 0, 0],
        )?;

        c.f[12] = time.0;
        let params = sx(this.wrapping_add(EMITTER_PARAMS));
        let _ = call_full(
            c,
            EMITTER_BUILD_DESCRIPTOR,
            [system, sx(DESCRIPTOR_TEMPLATE), sx(def), params, 0, 0, 0, 0],
        )?;
        if changed {
            for slot in VTABLE_RESET_SLOTS {
                let vt = rd32(c, this.wrapping_add(EMITTER_VTABLE));
                let delta = c.lh(vt.wrapping_add(slot));
                let method = rd32(c, vt.wrapping_add(slot).wrapping_add(4));
                let receiver = sx(this.wrapping_add(delta as u32));
                let _ = call_full(c, method, [receiver, 0, 0, 0, 0, 0, 0, 0])?;
            }
        }

        c.sw(this.wrapping_add(EMITTER_ACTIVE), 1);
        let lo0 = rd32(c, GS_TEMPLATE);
        let lo1 = rd32(c, GS_TEMPLATE + 4);
        let hi0 = rd32(c, GS_TEMPLATE + 8);
        let hi1 = rd32(c, GS_TEMPLATE + 0xc);
        let last = rd32(c, GS_TEMPLATE + 0x10);
        c.sw(this.wrapping_add(EMITTER_GS_STATE), lo0 as u64);
        c.sw(this.wrapping_add(EMITTER_GS_STATE + 4), lo1 as u64);
        c.sw(this.wrapping_add(EMITTER_GS_STATE + 8), hi0 as u64);
        c.sw(this.wrapping_add(EMITTER_GS_STATE + 0xc), hi1 as u64);
        c.sw(this.wrapping_add(EMITTER_GS_STATE + 0x10), last as u64);
        let word2 = rd32(c, this.wrapping_add(EMITTER_GS_STATE + 8)) & 0xe000_03ff;
        c.sw(this.wrapping_add(EMITTER_GS_STATE + 8), word2 as u64);
        let mut word1 = rd32(c, this.wrapping_add(EMITTER_GS_STATE + 4));
        word1 = (((word1 & 0xffbf_ffff) | 0x0040_0000) & 0xffcf_ffff) & 0xffff_fffc;
        word1 |= 2;
        c.sw(this.wrapping_add(EMITTER_GS_STATE + 4), word1 as u64);
        Ok(sx(word1))
    })
}

// --- 0x003712b8 DynamicEmitter_Save. -----------------------------------------------------------

/// `void DynamicEmitter_Save(DynamicEmitter* self, Stream* stream)` (0x003712b8): pack
/// `{time, rate, countB, countA, state}` into a 0x14-byte record in the old frame and pass it to
/// the stream's write virtual (`vt+8` delta, `vt+0xc` method).
pub fn dynamic_emitter_save(c: &mut Cpu, this: u32, stream: u32) -> R<()> {
    with_frame(c, 0x30, |c, rec| -> R<()> {
        let state = c.lw(this.wrapping_add(EMITTER_SAVE_STATE));
        let time = c.lw(this);
        let rate = c.lw(this.wrapping_add(EMITTER_SAVE_RATE));
        let count_b = c.lw(this.wrapping_add(EMITTER_SAVE_COUNT_B));
        let count_a = c.lw(this.wrapping_add(EMITTER_SAVE_COUNT_A));
        c.sw(rec, time);
        c.sw(rec.wrapping_add(4), rate);
        c.sw(rec.wrapping_add(8), count_b);
        c.sw(rec.wrapping_add(0xc), count_a);
        c.sw(rec.wrapping_add(0x10), state);
        let vt = rd32(c, stream);
        let delta = c.lh(vt.wrapping_add(STREAM_WRITE_SLOT));
        let target = rd32(c, vt.wrapping_add(STREAM_WRITE_SLOT).wrapping_add(4));
        let receiver = sx(stream.wrapping_add(delta as u32));
        let _ = call_full(
            c,
            target,
            [
                receiver,
                sx(rec),
                EMITTER_SAVE_RECORD_SIZE as u64,
                0,
                0,
                0,
                0,
                0,
            ],
        )?;
        Ok(())
    })
}

// --- 0x00370c60 DynamicEmitter_AllocData. ------------------------------------------------------

/// `void DynamicEmitter_AllocData(DynamicEmitter* self)` (0x00370c60): allocate the particle
/// array (`count * 16` bytes, tag 0x492650) and state array (tag 0x492670) for `self->count`
/// (`+0x178`) and store them at `+0x1a0`/`+0x1a4`; the second count is reloaded after the first
/// allocation.
pub fn dynamic_emitter_alloc_data(c: &mut Cpu, this: u32) -> R<u64> {
    let count = rd32(c, this.wrapping_add(EMITTER_COUNT));
    let p = call_full(
        c,
        OPERATOR_NEW_NAMED,
        [
            sx(count.wrapping_shl(4)),
            EMITTER_PARTICLE_TAG,
            0,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;
    c.sw(this.wrapping_add(EMITTER_PARTICLES), p);
    let count2 = rd32(c, this.wrapping_add(EMITTER_COUNT));
    let s = call_full(
        c,
        OPERATOR_NEW_NAMED,
        [
            sx(count2.wrapping_shl(4)),
            EMITTER_STATE_TAG,
            0,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;
    c.sw(this.wrapping_add(EMITTER_STATES), s);
    Ok(s)
}

// --- 0x00370cf8 DynamicEmitter_FreeData. -------------------------------------------------------

/// `void DynamicEmitter_FreeData(DynamicEmitter* self, int reset)` (0x00370cf8): free the
/// particle and state arrays when present and clear their slots; when `reset` is non-zero (whole
/// lane), clear the element count and set the last index to -1.
pub fn dynamic_emitter_free_data(c: &mut Cpu, this: u32, reset: u64) -> R<u64> {
    let particles = c.lw(this.wrapping_add(EMITTER_PARTICLES));
    if particles != 0 {
        let _ = call_full(c, EA_MEM_FREE, [particles, 0, 0, 0, 0, 0, 0, 0])?;
        c.sw(this.wrapping_add(EMITTER_PARTICLES), 0);
    }
    let states = c.lw(this.wrapping_add(EMITTER_STATES));
    if states != 0 {
        let _ = call_full(c, EA_MEM_FREE, [states, 0, 0, 0, 0, 0, 0, 0])?;
        c.sw(this.wrapping_add(EMITTER_STATES), 0);
    }
    if reset != 0 {
        c.sw(this.wrapping_add(EMITTER_ACTIVE), 0);
        c.sw(this.wrapping_add(EMITTER_COUNT), 0xffff_ffff);
    }
    Ok(u64::MAX)
}

// --- 0x00370d60 DynamicEmitter_ResetParticles. -------------------------------------------------

/// `void DynamicEmitter_ResetParticles(DynamicEmitter* e)` (0x370d60): clear the live counter
/// and layered flag, writing the zero vector to each position and velocity entry when the count
/// (signed 32-bit) is positive.
pub fn dynamic_emitter_reset_particles(c: &mut Cpu, this: u32) -> u64 {
    let count_word = c.lw(this.wrapping_add(EMITTER_COUNT));
    let count = count_word as i64;
    c.sw(this.wrapping_add(EMITTER_LIVE), 0);
    if count > 0 {
        let mut i: u32 = 0;
        loop {
            let pos_base = rd32(c, this.wrapping_add(EMITTER_PARTICLES));
            let off = i.wrapping_shl(4);
            let zero = c.bus.read128(ZERO_BOUNDS);
            c.bus.write128(pos_base.wrapping_add(off), zero);
            i = i.wrapping_add(1);
            let vel_base = rd32(c, this.wrapping_add(EMITTER_STATES));
            let zero2 = c.bus.read128(ZERO_BOUNDS);
            c.bus.write128(vel_base.wrapping_add(off), zero2);
            c.sw(this.wrapping_add(EMITTER_LIVE), 0);
            let count_now = c.lw(this.wrapping_add(EMITTER_COUNT)) as i64;
            let more = (sx(i) as i64) < count_now;
            c.sw(this.wrapping_add(EMITTER_LAYERED), 0);
            if !more {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, EMITTER_RESET_HEAD);
            }
        }
        return 0;
    }
    count_word
}

// --- 0x0037d090 PS2GraphicsMan_SetTextureFilter. -----------------------------------------------

/// `void PS2GraphicsMan_SetTextureFilter(PS2GraphicsMan* self, ...)` (0x37d090): load the texture
/// manager from `self+0x18f4` and forward the remaining register arguments whole to
/// `TexMan_SetTex1Filter`; returns its whole `v0`.
pub fn ps2_graphics_man_set_texture_filter(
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
    let texman = c.lw(this.wrapping_add(PS2GM_TEX_FUNCTION));
    call_full(
        c,
        TEX_MAN_SET_TEX1_FILTER,
        [texman, a1, a2, a3, t0, t1, t2, t3],
    )
}

// --- 0x00385260 GridMeshBase_dtor. -------------------------------------------------------------

/// `void GridMeshBase_dtor(GridMeshBase* self, int flags)` (0x385260): install the base vtable
/// and, when `flags & 1`, call operator delete with the whole incoming self lane.
pub fn grid_mesh_base_dtor(c: &mut Cpu, this: u64, flags: u64) -> R<u64> {
    c.sw(
        (this as u32).wrapping_add(VTABLE_FIELD),
        GRID_MESH_BASE_VTABLE as u64,
    );
    if flags & 1 != 0 {
        return call_full(c, BUILTIN_DELETE, [this, 0, 0, 0, 0, 0, 0, 0]);
    }
    Ok(GRID_MESH_BASE_VTABLE as u64)
}

// --- 0x00385290 cPS2GridMesh_dtor. -------------------------------------------------------------

/// `void cPS2GridMesh::~cPS2GridMesh(this, flags)` (0x385290): install the cPS2 grid-mesh
/// vtable, free the DMA chain at `+0x19c` through `EA_MemFree` when present, then run the base
/// destructor with the whole incoming self/flags lanes.
pub fn cps2_grid_mesh_dtor(c: &mut Cpu, this: u64, flags: u64) -> R<()> {
    let low = this as u32;
    c.sw(low.wrapping_add(VTABLE_FIELD), CPS2_GRID_MESH_VTABLE as u64);
    let chain = c.lw(low.wrapping_add(CPS2_GRID_MESH_CHAIN));
    if chain != 0 {
        let _ = call_full(c, EA_MEM_FREE, [chain, 0, 0, 0, 0, 0, 0, 0])?;
    }
    let _ = call_full(c, GRID_MESH_BASE_DTOR, [this, flags, 0, 0, 0, 0, 0, 0])?;
    Ok(())
}

// --- 0x003747a0 BezierPatchCache_TessellatePatch. ---------------------------------------------

fn tpp_level_index(level: u64) -> Option<usize> {
    if level == 1 {
        Some(1)
    } else if (level as i64) >= 2 {
        if level == 2 {
            Some(2)
        } else {
            None
        }
    } else if level == 0 {
        Some(0)
    } else {
        None
    }
}

fn tpp_positions_dest(c: &mut Cpu, cache: u32, level: u64, slot: u32, offs: [u32; 3]) -> u32 {
    let Some(l) = tpp_level_index(level) else {
        return 0;
    };
    let (size, off) = match l {
        0 => (0xc0u32, offs[0]),
        1 => (0x1b0, offs[1]),
        _ => (0x300, offs[2]),
    };
    let slab = rd32(c, cache.wrapping_add(off));
    slab.wrapping_add(slot.wrapping_mul(size))
}

fn tpp_uv_dest(c: &mut Cpu, cache: u32, level: u64, slot: u32, offs: [u32; 3]) -> u32 {
    let Some(l) = tpp_level_index(level) else {
        return 0;
    };
    let (off, shift) = match l {
        0 => (offs[0], 7u32),
        1 => (offs[1], 0),
        _ => (offs[2], 9),
    };
    let slab = rd32(c, cache.wrapping_add(off));
    let delta = if l == 1 {
        slot.wrapping_mul(0x120)
    } else {
        slot.wrapping_shl(shift)
    };
    slab.wrapping_add(delta)
}

/// `int BezierPatchCache_TessellatePatch(BezierPatchCache* self, Patch* patch, int level,
/// int bit, int normals)` (0x3747a0): pop a free slot of `level` (-1 when none), tessellate the
/// patch's positions, UVs and second UVs into that slot's slabs, record the patch/bit/slot in the
/// level's entry, and with `normals` pop a normal slot, tessellate the alternative positions and
/// store the normal slot. Returns the whole slot lane (-1 whole when none, else sign-extended
/// 32-bit word).
pub fn bezier_patch_cache_tessellate_patch(
    c: &mut Cpu,
    cache: u32,
    patch: u32,
    level: u64,
    bit: u64,
    normals: u64,
) -> R<u64> {
    let idx_off = (level as u32).wrapping_shl(2);
    let count_addr = cache.wrapping_add(TPP_FREE_COUNT).wrapping_add(idx_off);
    let free_count = c.lw(count_addr) as i32;
    let (slot, slot_whole) = if free_count <= 0 {
        (u32::MAX, u64::MAX)
    } else {
        let new_count = (free_count.wrapping_sub(1)) as u32;
        c.sw(count_addr, new_count as u64);
        let list = rd32(c, cache.wrapping_add(TPP_FREE).wrapping_add(idx_off));
        let slot_word = rd32(c, list.wrapping_add(new_count.wrapping_shl(2)));
        (slot_word, sx(slot_word))
    };

    let pos_dest = tpp_positions_dest(c, cache, level, slot, TPP_POS);
    let uv_dest = tpp_uv_dest(c, cache, level, slot, TPP_UV);
    let uv2_dest = tpp_uv_dest(c, cache, level, slot, TPP_UV2);

    let _ = call_full(
        c,
        BEZIER_TESS_POSITIONS,
        [sx(cache), sx(patch), sx(pos_dest), level, 0, 0, 0, 0],
    )?;
    let _ = call_full(
        c,
        BEZIER_TESS_UVS,
        [sx(cache), sx(patch), sx(uv_dest), level, 0, 0, 0, 0],
    )?;
    let _ = call_full(
        c,
        BEZIER_TESS_UV2,
        [sx(cache), sx(patch), sx(uv2_dest), level, 0, 0, 0, 0],
    )?;

    let entries = rd32(c, cache.wrapping_add(TPP_ENTRIES).wrapping_add(idx_off));
    let entry = entries.wrapping_add(slot.wrapping_mul(TPP_ENTRY_STRIDE));
    c.sw(entry, patch as u64);
    let patch_slot_at = patch
        .wrapping_add(TPP_PATCH_SLOT)
        .wrapping_add((level as u32).wrapping_shl(1));
    c.sh(patch_slot_at, slot as u64);
    let flags = rd32(c, entry.wrapping_add(TPP_ENTRY_FLAGS)) | 0xc | (1u32 << ((bit as u32) & 31));
    c.sw(entry.wrapping_add(TPP_ENTRY_FLAGS), flags as u64);

    if normals != 0 {
        let nrm_count_addr = cache.wrapping_add(TPP_NRM_COUNT).wrapping_add(idx_off);
        let ncount = rd32(c, nrm_count_addr).wrapping_sub(1);
        c.sw(nrm_count_addr, sx(ncount));
        let nlist = rd32(c, cache.wrapping_add(TPP_NRM_FREE).wrapping_add(idx_off));
        let nslot_word = rd32(c, nlist.wrapping_add(ncount.wrapping_shl(2)));
        let nslot_whole = sx(nslot_word);
        let nrm_dest = tpp_positions_dest(c, cache, level, nslot_word, TPP_NRM);
        let _ = call_full(
            c,
            BEZIER_TESS_POSITIONS_ALT,
            [sx(cache), sx(patch), sx(nrm_dest), level, 0, 0, 0, 0],
        )?;
        c.sw(entry.wrapping_add(TPP_ENTRY_NSLOT), nslot_whole);
    }
    Ok(slot_whole)
}

// --- 0x0037bc40 Gs_CalcBufferSizeInPages. ------------------------------------------------------

fn gs_rows_shift(psm: u32) -> Option<u32> {
    match psm {
        GS_PSM_CT32 | GS_PSM_CT24 | Z32_LOW | Z24_LOW => Some(GS_POS_SHIFT_5),
        GS_PSM_CT16 | GS_PSM_CT16S | Z16_LOW | Z16S_LOW => Some(GS_POS_SHIFT_6),
        _ => None,
    }
}

fn gs_buffer_pages(c: &mut Cpu, psm: u64, width_blocks: u32, height: u32) -> u32 {
    if psm >= GS_PSM_CASES {
        return 0;
    }
    let Some(shift) = gs_rows_shift(psm as u32) else {
        return 0;
    };
    let mask = (1u32 << shift) - 1;
    let rows = (height.wrapping_add(mask) as i32) >> shift;
    crate::abi::mult(c, width_blocks, rows as u32)
}

/// `int Gs_CalcBufferSizeInPages(void* self, int width, int height, int framePsm, int texPsm,
/// int zPsm)` (0x37bc40): the 256-byte blocks needed for the frame, texture and depth buffers:
/// 32 per GS page, width in 64-pixel blocks, formats out of the 59-entry tables or without pages
/// giving 0. The PSM checks are the old whole-register compares (unsigned for frame/texture,
/// signed for depth); the jump tables' row shifts are embedded.
pub fn gs_calc_buffer_size_in_pages(
    c: &mut Cpu,
    width: u32,
    height: u32,
    frame_psm: u64,
    texture_psm: u64,
    depth_psm: u64,
) -> u64 {
    let width_blocks = ((width.wrapping_add(0x3f) as i32) >> 6) as u32;
    let frame = gs_buffer_pages(c, frame_psm, width_blocks, height);
    let texture = gs_buffer_pages(c, texture_psm, width_blocks, height);
    let depth = if (depth_psm as i64) < GS_PSM_Z32 as i64 {
        0
    } else if (depth_psm as i64) < 50 {
        let rows = (height.wrapping_add(0x1f) as i32) >> GS_POS_SHIFT_5;
        crate::abi::mult(c, width_blocks, rows as u32)
    } else if depth_psm == GS_PSM_Z16 || depth_psm == GS_PSM_Z16S {
        let rows = (height.wrapping_add(0x3f) as i32) >> GS_POS_SHIFT_6;
        crate::abi::mult(c, width_blocks, rows as u32)
    } else {
        0
    };
    let sum = frame.wrapping_add(texture).wrapping_add(depth);
    sx(sum.wrapping_shl(5))
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_ret(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_ps2_graphics_man_v46(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ps2_graphics_man_v46(
        c,
        arg(c, 0),
        arg(c, 1),
        arg64(c, 2),
        arg64(c, 3),
        arg64(c, 4),
        arg64(c, 5),
    );
    done_ret(c, ra, r);
}

fn a_dynamic_emitter_setup(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = dynamic_emitter_setup(c, arg(c, 0), arg(c, 1), farg(c, 0));
    done_ret(c, ra, r);
}

fn a_dynamic_emitter_save(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = dynamic_emitter_save(c, arg(c, 0), arg(c, 1));
    done_void(c, ra, r);
}

fn a_dynamic_emitter_alloc_data(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = dynamic_emitter_alloc_data(c, arg(c, 0));
    done_ret(c, ra, r);
}

fn a_dynamic_emitter_free_data(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = dynamic_emitter_free_data(c, arg(c, 0), arg64(c, 1));
    done_ret(c, ra, r);
}

fn a_dynamic_emitter_reset_particles(c: &mut Cpu) {
    let v = dynamic_emitter_reset_particles(c, arg(c, 0));
    c.g[V0][0] = v;
    ret(c);
}

fn a_ps2_graphics_man_set_texture_filter(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ps2_graphics_man_set_texture_filter(
        c,
        arg(c, 0),
        arg64(c, 1),
        arg64(c, 2),
        arg64(c, 3),
        arg64(c, 4),
        arg64(c, 5),
        arg64(c, 6),
        arg64(c, 7),
    );
    done_ret(c, ra, r);
}

fn a_grid_mesh_base_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = grid_mesh_base_dtor(c, arg64(c, 0), arg64(c, 1));
    done_ret(c, ra, r);
}

fn a_cps2_grid_mesh_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = cps2_grid_mesh_dtor(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_bezier_patch_cache_tessellate_patch(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = bezier_patch_cache_tessellate_patch(
        c,
        arg(c, 0),
        arg(c, 1),
        arg64(c, 2),
        arg64(c, 3),
        arg64(c, 4),
    );
    done_ret(c, ra, r);
}

fn a_gs_calc_buffer_size_in_pages(c: &mut Cpu) {
    let v = gs_calc_buffer_size_in_pages(
        c,
        arg(c, 1),
        arg(c, 2),
        arg64(c, 3),
        arg64(c, 4),
        arg64(c, 5),
    );
    c.g[V0][0] = v;
    ret(c);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0037_c8c0, a_ps2_graphics_man_v46, "PS2GraphicsMan_v46"),
    (0x0037_0dc8, a_dynamic_emitter_setup, "DynamicEmitter_Setup"),
    (0x0037_12b8, a_dynamic_emitter_save, "DynamicEmitter_Save"),
    (
        0x0037_0c60,
        a_dynamic_emitter_alloc_data,
        "DynamicEmitter_AllocData",
    ),
    (
        0x0037_0cf8,
        a_dynamic_emitter_free_data,
        "DynamicEmitter_FreeData",
    ),
    (
        0x0037_0d60,
        a_dynamic_emitter_reset_particles,
        "DynamicEmitter_ResetParticles",
    ),
    (
        0x0037_d090,
        a_ps2_graphics_man_set_texture_filter,
        "PS2GraphicsMan_SetTextureFilter",
    ),
    (0x0038_5260, a_grid_mesh_base_dtor, "GridMeshBase_dtor"),
    (0x0038_5290, a_cps2_grid_mesh_dtor, "cPS2GridMesh_dtor"),
    (
        0x0037_47a0,
        a_bezier_patch_cache_tessellate_patch,
        "BezierPatchCache_TessellatePatch",
    ),
    (
        0x0037_bc40,
        a_gs_calc_buffer_size_in_pages,
        "Gs_CalcBufferSizeInPages",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{elf_image, fill, Rng, DATA, GAME_GP, SP as TEST_SP};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, SP as SP_REG, T0, T1, T2, T3, V0};
    use ssx3_ee_rt::cpu::sx;
    use std::ptr::addr_of_mut;

    /// This module's gate word and magic (`target/gate/native/n25/gates.tsv` row `particle_11`).
    const GATE: u32 = DATA + 0x3940;
    const MAGIC: u32 = 0x5e25_0025;
    const UNWIND_PC: u32 = 0x00de_ad00;

    /// Private fixture range: `DATA + 0x100_0000 .. DATA + 0x104_0000`.
    const F: u32 = DATA + 0x100_0000;
    const RESULT: u32 = F + 0x3_0000;

    // Shared control page at F+0 .. F+0x100 (per-machine memory).
    const CTRL: u32 = F;
    const CFG_UPLOAD_COUNT: u32 = CTRL + 0x00;
    const CFG_UPLOAD_UNWIND: u32 = CTRL + 0x04;
    const CFG_NEW_COUNT: u32 = CTRL + 0x08;
    const CFG_NEW_UNWIND: u32 = CTRL + 0x0c;
    const CFG_NEW_MUTATE: u32 = CTRL + 0x10;
    const CFG_FREE_COUNT: u32 = CTRL + 0x14;
    const CFG_FREE_UNWIND: u32 = CTRL + 0x18;
    const CFG_DELETE_COUNT: u32 = CTRL + 0x1c;
    const CFG_DELETE_UNWIND: u32 = CTRL + 0x20;
    const CFG_SAVE_COUNT: u32 = CTRL + 0x24;
    const CFG_SAVE_UNWIND: u32 = CTRL + 0x28;
    const CFG_TESS_COUNT: u32 = CTRL + 0x2c;
    const CFG_TESS_UNWIND: u32 = CTRL + 0x30;
    const CFG_RESET_COUNT: u32 = CTRL + 0x34;
    const CFG_RESET_UNWIND: u32 = CTRL + 0x38;
    const CFG_HANDLE: u32 = CTRL + 0x40;
    const CFG_UPLOAD_JOURNAL: u32 = CTRL + 0x50;
    const CFG_SAVE_JOURNAL: u32 = CTRL + 0x80;
    const CFG_NEW_SELF: u32 = CTRL + 0xa0;
    const CFG_NEW_MUTATED: u32 = CTRL + 0xa4;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put16(c: &mut Cpu, a: u32, v: u16) {
        c.bus.write16(a, v);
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

    // --- Gated fakes at the real callee implementations. --------------------------------------

    fn fake_upload(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_upload),
                ssx3_ee::s12::f_0037c8a0__generated,
            );
        }
        let n = c.bus.read32(CFG_UPLOAD_COUNT).wrapping_add(1);
        c.bus.write32(CFG_UPLOAD_COUNT, n);
        for (i, reg) in [T0, T1, T2, T3].into_iter().enumerate() {
            c.bus
                .write64(CFG_UPLOAD_JOURNAL + 8 * i as u32, c.g[reg][0]);
        }
        let sp = c.g[SP_REG][0] as u32;
        for i in 0..4u32 {
            let at = sp.wrapping_add(8 * i);
            let v = c.bus.read32(at);
            c.bus.write32(CFG_UPLOAD_JOURNAL + 0x20 + 4 * i, v);
        }
        let handle = c.bus.read64(CFG_HANDLE);
        c.g[V0][0] = handle;
        if c.bus.read32(CFG_UPLOAD_UNWIND) == n {
            c.pc = UNWIND_PC;
        } else {
            c.pc = c.g[RA][0] as u32;
        }
    }

    fn fake_new_named(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_new_named),
                ssx3_ee::s10::f_00317e30__generated,
            );
        }
        let n = c.bus.read32(CFG_NEW_COUNT).wrapping_add(1);
        c.bus.write32(CFG_NEW_COUNT, n);
        let h = fakes::mix(c.g[A0][0] ^ c.g[A1][0].rotate_left(17) ^ ((n as u64) << 32));
        c.g[V0][0] = h;
        if n == 1 && c.bus.read32(CFG_NEW_MUTATE) != 0 {
            let this = c.bus.read32(CFG_NEW_SELF);
            let count = c.bus.read32(CFG_NEW_MUTATED);
            c.bus.write32(this.wrapping_add(EMITTER_COUNT), count);
        }
        if c.bus.read32(CFG_NEW_UNWIND) == n {
            c.pc = UNWIND_PC;
        } else {
            c.pc = c.g[RA][0] as u32;
        }
    }

    fn fake_mem_free(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_mem_free),
                ssx3_ee::s10::f_00317e98__generated,
            );
        }
        let n = c.bus.read32(CFG_FREE_COUNT).wrapping_add(1);
        c.bus.write32(CFG_FREE_COUNT, n);
        c.g[V0][0] = 0;
        if c.bus.read32(CFG_FREE_UNWIND) == n {
            c.pc = UNWIND_PC;
        } else {
            c.pc = c.g[RA][0] as u32;
        }
    }

    fn fake_delete(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_delete),
                ssx3_ee::s10::f_00317e50__generated,
            );
        }
        let n = c.bus.read32(CFG_DELETE_COUNT).wrapping_add(1);
        c.bus.write32(CFG_DELETE_COUNT, n);
        c.g[V0][0] = 0;
        if c.bus.read32(CFG_DELETE_UNWIND) == n {
            c.pc = UNWIND_PC;
        } else {
            c.pc = c.g[RA][0] as u32;
        }
    }

    fn fake_stream_write(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_stream_write),
                ssx3_ee::s07::f_0026e9d0__generated,
            );
        }
        let n = c.bus.read32(CFG_SAVE_COUNT).wrapping_add(1);
        c.bus.write32(CFG_SAVE_COUNT, n);
        let src = c.g[A1][0] as u32;
        for i in 0..5u32 {
            let v = c.bus.read32(src.wrapping_add(4 * i));
            c.bus.write32(CFG_SAVE_JOURNAL + 4 * i, v);
        }
        c.g[V0][0] = 0;
        if c.bus.read32(CFG_SAVE_UNWIND) == n {
            c.pc = UNWIND_PC;
        } else {
            c.pc = c.g[RA][0] as u32;
        }
    }

    fn fake_reset_method(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_reset_method),
                ssx3_ee::s12::f_0037cb90__generated,
            );
        }
        let n = c.bus.read32(CFG_RESET_COUNT).wrapping_add(1);
        c.bus.write32(CFG_RESET_COUNT, n);
        c.g[V0][0] = 0;
        if c.bus.read32(CFG_RESET_UNWIND) == n {
            c.pc = UNWIND_PC;
        } else {
            c.pc = c.g[RA][0] as u32;
        }
    }

    macro_rules! tess_fake {
        ($name:ident, $shard:ident, $slot:ident, $gen:ident) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c, prev_cell($name), ssx3_ee::$shard::$gen);
                }
                let n = c.bus.read32(CFG_TESS_COUNT).wrapping_add(1);
                c.bus.write32(CFG_TESS_COUNT, n);
                c.g[V0][0] = 0;
                if c.bus.read32(CFG_TESS_UNWIND) == n {
                    c.pc = UNWIND_PC;
                } else {
                    c.pc = c.g[RA][0] as u32;
                }
            }
        };
    }

    tess_fake!(
        fake_tess_positions,
        s12,
        OVERRIDE_00374180,
        f_00374180__generated
    );
    tess_fake!(fake_tess_uvs, s12, OVERRIDE_00374298, f_00374298__generated);
    tess_fake!(fake_tess_uv2, s12, OVERRIDE_00374440, f_00374440__generated);
    tess_fake!(fake_tess_alt, s12, OVERRIDE_00374518, f_00374518__generated);

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_0037C8A0),
                fake_upload,
                prev_cell(fake_upload),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_0037CB90),
                fake_reset_method,
                prev_cell(fake_reset_method),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E30),
                fake_new_named,
                prev_cell(fake_new_named),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E98),
                fake_mem_free,
                prev_cell(fake_mem_free),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E50),
                fake_delete,
                prev_cell(fake_delete),
            );
            hook(
                addr_of_mut!(ssx3_ee::s07::OVERRIDE_0026E9D0),
                fake_stream_write,
                prev_cell(fake_stream_write),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_00374180),
                fake_tess_positions,
                prev_cell(fake_tess_positions),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_00374298),
                fake_tess_uvs,
                prev_cell(fake_tess_uvs),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_00374440),
                fake_tess_uv2,
                prev_cell(fake_tess_uv2),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_00374518),
                fake_tess_alt,
                prev_cell(fake_tess_alt),
            );
        });
        c.bus.write32(GATE, MAGIC);
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.g[SP_REG][0] = sx(TEST_SP);
        for a in (TEST_SP - 0x1000..TEST_SP).step_by(4) {
            c.bus.write32(a, 0);
        }
        c.bus.write64(RESULT, 0);
        arm(c);
        r
    }

    // --- 0x0037c8c0 PS2GraphicsMan_v46. -------------------------------------------------------
    // Branches reached: formats 0..6 (1/2 paletted with zero/non-zero palette offset, alternate
    // palette flag, palette data inline/offset; 3 format 2; 5 format 0; others 0); texel data
    // inline/offset; renderer upload delta positive/negative sign-extended; upload handle whole
    // lane with high bits; upload unwinds on selected seeds; mips zero vs non-zero; LOD scale
    // zero/negative/positive; soft-float bias below -2047, inside and above -135; real
    // PS2GraphicsMan_SetTextureFilter/TexMan_SetTex1Filter descriptor write. The soft-float chain
    // and TexMan call are real generated code on both sides; the upload is the gated fake and its
    // journal checks t0..t3 and the four stack arguments.

    #[test]
    fn ps2_graphics_man_v46_boundary() {
        const GM: u32 = F + 0x1000;
        const VT: u32 = F + 0x2000;
        const TEXMAN: u32 = F + 0x3000;
        const ENTRY: u32 = F + 0x4000;
        const TEX: u32 = F + 0x8000;

        fn old_entry(c: &mut Cpu) {
            ssx3_ee::s12::f_0037c8c0__generated(c);
            c.bus.write64(RESULT, c.g[V0][0]);
        }
        fn new_entry(c: &mut Cpu) {
            a_ps2_graphics_man_v46(c);
            c.bus.write64(RESULT, c.g[V0][0]);
        }
        fakes::boundary(old_entry, new_entry, 224, &|c, seed| {
            let mut r = prepare(c, seed, 0x0037_c8c0);
            elf_image(c);
            put32(c, GM + GM_RENDERER, VT);
            let delta: u16 = match (seed / 7) % 5 {
                0 => 0,
                1 => 8,
                2 => (-8i16) as u16,
                3 => 0x7ff0,
                _ => (r.next_u32() % 8 * 4) as u16,
            };
            put16(c, VT + RENDERER_UPLOAD_DELTA, delta);
            put32(c, VT + RENDERER_UPLOAD_FN, 0x0037_c8a0);
            put32(c, GM + 0x18f4, TEXMAN);
            for k in 1..8u32 {
                put32(c, TEXMAN + 8 + 4 * k, ENTRY + 0x100 * k);
            }
            fill(c, &mut r, ENTRY, 0x200);
            fill(c, &mut r, TEX, 0x20);
            let format = seed % 7;
            let palette_off = if seed % 3 == 0 { 0 } else { 0x40 };
            put32(c, TEX, format | (palette_off << 8));
            let mut flags = r.next_u32() & 0x0fff_ffff;
            if (seed / 7) % 3 != 0 {
                flags |= (1 + r.next_u32() % 15) << 28;
            }
            put32(c, TEX + TEX_FLAGS, flags);
            put32(c, TEX + TEX_DATA, 0x20 + 4 * (r.next_u32() % 8));
            let scale: i16 = match (seed / 21) % 4 {
                0 => 0,
                1 => -(1 + (r.next_u32() % 512) as i16),
                2 => (1 + r.next_u32() % 4096) as i16,
                _ => i16::MIN,
            };
            put16(c, TEX + TEX_LOD_SCALE, scale as u16);
            put32(c, TEX + 0x40 + TEX_FLAGS, r.next_u32());
            put32(c, TEX + 0x40 + TEX_DATA, 0x20 + 4 * (r.next_u32() % 8));
            let handle = high_bits(&mut r, seed) | (1 + (seed % 7) as u64);
            put64(c, CFG_HANDLE, handle);
            put32(c, CFG_UPLOAD_COUNT, 0);
            put32(c, CFG_UPLOAD_UNWIND, if seed % 11 == 0 { 1 } else { 0 });
            c.g[A0][0] = sx(GM);
            c.g[A1][0] = sx(TEX);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
            c.g[T0][0] = full64(&mut r);
            c.g[T1][0] = full64(&mut r);
        });
    }

    // --- 0x00370dc8 DynamicEmitter_Setup. -----------------------------------------------------
    // Branches reached: burst 0..3 (less than 2 skips random delay; 2/3 draws RAND with
    // sign-extended count); start negative (time = start and span = fade_in + fade/2), zero and
    // positive (time = start + fade_in + fade/2, span = start); count changed and unchanged;
    // bounds clear; real Emitter_InitDescriptor/Emitter_BuildDescriptor with the direction vector
    // in the frame; changed flag runs vtable slots +8/+0x28/+0x10 (fake reset methods, including
    // unwind at each slot); GS state copy/masks. Not reached: real callee unwinds and rate != 60
    // (boundary is 60 Hz only; the rate branch is kept from the old hand-written body).

    #[test]
    fn dynamic_emitter_setup_boundary() {
        const SELF: u32 = F + 0x2000;
        const DEF: u32 = F + 0x3000;
        const VT: u32 = F + 0x4000;
        fakes::boundary(
            ssx3_ee::s12::f_00370dc8__generated,
            a_dynamic_emitter_setup,
            160,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0037_0dc8);
                for i in 0..0x80u32 {
                    let v = if i % 7 == 0 {
                        r.edge_f32()
                    } else {
                        r.f32(50.0)
                    };
                    put32(c, SELF + 4 * i, v);
                }
                for i in 0..0x40u32 {
                    put32(c, DEF + 4 * i, r.f32(50.0));
                }
                for slot in VTABLE_RESET_SLOTS {
                    let delta = ((r.next_u32() as i16) as i32 & !3) as u16;
                    put16(c, VT + slot, delta);
                    put32(c, VT + slot + 4, 0x0037_cb90);
                }
                put32(c, SELF + EMITTER_VTABLE, VT);
                put32(c, DEF + DEF_PER_EMIT, 1 + r.next_u32() % 4);
                put32(c, DEF + DEF_KIND, r.next_u32() % 4);
                if seed % 5 != 0 {
                    put32(c, DEF + DEF_LIFE, 1.5f32.to_bits());
                }
                put32(c, DEF + DEF_FADE_IN, r.f32(3.0));
                put32(c, DEF + DEF_FADE, r.f32(2.0));
                put32(c, DEF + DEF_BURST, seed % 4);
                put32(c, DEF + DEF_BURST_SPACING, r.f32(2.0));
                put32(c, DEF + DEF_RATE_A, r.next_u32());
                put32(c, DEF + DEF_RATE_B, r.next_u32());
                let start = match seed % 5 {
                    0 => 1.0f32.to_bits(),
                    1 => (-0.25 - (r.next_u32() % 400) as f32 / 100.0).to_bits(),
                    2 => 0.5f32.to_bits(),
                    3 => (0.25 + (r.next_u32() % 400) as f32 / 100.0).to_bits(),
                    _ => 2.0f32.to_bits(),
                };
                put32(c, DEF + DEF_START, start);
                let old = if seed % 5 == 0 {
                    60
                } else {
                    r.next_u32() % 400
                };
                put32(c, SELF + EMITTER_COUNT, old);
                fill(c, &mut r, 0x004f_f018, 6);
                let base = (GAME_GP as i32 - 0x2868) as u32;
                for i in 0..24u32 {
                    put32(c, base + 4 * i, r.f32(10.0));
                }
                fill(c, &mut r, ZERO_BOUNDS, 4);
                for i in 0..0x10u32 {
                    put32(c, DESCRIPTOR_TEMPLATE + 4 * i, r.f32(4.0));
                }
                fill(c, &mut r, GS_TEMPLATE, 5);
                put32(c, CFG_RESET_COUNT, 0);
                put32(
                    c,
                    CFG_RESET_UNWIND,
                    match seed % 13 {
                        0 => 1,
                        1 => 2,
                        2 => 3,
                        _ => 0,
                    },
                );
                c.g[A0][0] = sx(SELF);
                c.g[A1][0] = sx(DEF);
                let time = r.f32(10.0) & 0x7fff_ffff;
                c.f[12] = if seed % 2 == 0 {
                    time | 0x8000_0000
                } else {
                    time
                };
            },
        );
    }

    // --- 0x003712b8 DynamicEmitter_Save. -----------------------------------------------------
    // Straight line: the five record words (time, rate, countB, countA, state) are copied raw
    // into the old frame and lent to the stream virtual (gate fake at ReplayStream_Write journals
    // the 0x14 bytes into fixture RAM); signed delta zero/positive/negative, whole self/stream
    // pointers, stream write unwinds on selected seeds, f12/f13 forwarded untouched.

    #[test]
    fn dynamic_emitter_save_boundary() {
        const SELF: u32 = F + 0x1000;
        const STREAM: u32 = F + 0x2000;
        const VT: u32 = F + 0x3000;
        fakes::boundary(
            ssx3_ee::s12::f_003712b8__generated,
            a_dynamic_emitter_save,
            96,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0037_12b8);
                for i in 0..0x60u32 {
                    put32(c, SELF + 4 * i, r.edge_f32());
                }
                put32(c, SELF, r.edge_f32());
                put32(c, SELF + EMITTER_SAVE_RATE, r.edge_f32());
                put32(c, SELF + EMITTER_SAVE_COUNT_A, r.next_u32());
                put32(c, SELF + EMITTER_SAVE_COUNT_B, r.next_u32());
                put32(c, SELF + EMITTER_SAVE_STATE, r.next_u32());
                put32(c, STREAM, VT);
                let delta: u16 = match seed % 5 {
                    0 => 0,
                    1 => 8,
                    2 => (-8i16) as u16,
                    3 => 0x7ff0,
                    _ => (r.next_u32() % 8 * 4) as u16,
                };
                put16(c, VT + STREAM_WRITE_SLOT, delta);
                put32(c, VT + STREAM_WRITE_SLOT + 4, 0x0026_e9d0);
                put32(c, CFG_SAVE_COUNT, 0);
                put32(c, CFG_SAVE_UNWIND, if seed % 9 == 0 { 1 } else { 0 });
                c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | STREAM as u64;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
                c.f[12] = r.edge_f32();
                c.f[13] = r.edge_f32();
            },
        );
    }

    // --- 0x00370c60 DynamicEmitter_AllocData. -------------------------------------------------
    // Branches: count zero/non-zero and negative (size shift sign/zero extension), first and
    // second operator_new_named calls (gate fake journals the arguments through the trace and
    // returns a whole 64-bit pointer stored low 32), count reloaded after the first call (the fake
    // mutates self+0x178 on selected seeds), unwind at the first or second call.

    #[test]
    fn dynamic_emitter_alloc_data_boundary() {
        const SELF: u32 = F + 0x1000;
        fakes::boundary(
            ssx3_ee::s12::f_00370c60__generated,
            a_dynamic_emitter_alloc_data,
            96,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0037_0c60);
                for i in 0..0x80u32 {
                    put32(c, SELF + 4 * i, r.next_u32());
                }
                let count = match seed % 5 {
                    0 => 0u32,
                    1 => 0x8000_0000,
                    k => 1 + (k as u32 % 4),
                };
                put32(c, SELF + EMITTER_COUNT, count);
                put32(c, CFG_NEW_COUNT, 0);
                put32(
                    c,
                    CFG_NEW_UNWIND,
                    match seed % 7 {
                        0 => 1,
                        1 => 2,
                        _ => 0,
                    },
                );
                put32(c, CFG_NEW_MUTATE, (seed % 3 == 0) as u32);
                put32(c, CFG_NEW_SELF, SELF);
                put32(c, CFG_NEW_MUTATED, r.next_u32() % 8);
                c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
            },
        );
    }

    // --- 0x00370cf8 DynamicEmitter_FreeData. --------------------------------------------------
    // Branches: particle/state pointer absent or present (including high-bit words forwarded
    // sign-extended), reset whole lane zero/one/high-only non-zero, both frees in order with
    // unwind on selected calls, clear slots, reset clears count and sets last index -1.

    #[test]
    fn dynamic_emitter_free_data_boundary() {
        const SELF: u32 = F + 0x1000;
        fakes::boundary(
            ssx3_ee::s12::f_00370cf8__generated,
            a_dynamic_emitter_free_data,
            96,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0037_0cf8);
                for i in 0..0x80u32 {
                    put32(c, SELF + 4 * i, r.next_u32());
                }
                let particles = match seed % 4 {
                    0 => 0u32,
                    1 => 0x8000_0000 | (F + 0x2000),
                    _ => F + 0x2000 + 0x100 * (r.next_u32() % 8),
                };
                let states = match (seed / 4) % 4 {
                    0 => 0u32,
                    1 => 0x8000_0000 | (F + 0x3000),
                    k => F + 0x3000 + 0x100 * (k.wrapping_add(r.next_u32()) % 8),
                };
                put32(c, SELF + EMITTER_PARTICLES, particles);
                put32(c, SELF + EMITTER_STATES, states);
                put32(c, CFG_FREE_COUNT, 0);
                put32(
                    c,
                    CFG_FREE_UNWIND,
                    match seed % 9 {
                        0 => 1,
                        1 => 2,
                        _ => 0,
                    },
                );
                c.g[A0][0] = sx(SELF);
                let reset = match seed % 5 {
                    0 => 0u64,
                    1 => 1,
                    2 => 0xffff_ffff_0000_0000,
                    3 => 0x1_0000_0000,
                    _ => full64(&mut r),
                };
                c.g[A1][0] = reset;
            },
        );
    }

    // --- 0x00370d60 DynamicEmitter_ResetParticles. -------------------------------------------
    // Leaf: count zero, -1, i32::MIN (signed <= 0 skips) and positive 1..5; the zero vector is
    // re-read before each position and velocity store; live counter and layered flag cleared each
    // round; positions/states arrays in the fixture window (event check never due at 60 Hz).

    #[test]
    fn dynamic_emitter_reset_particles_boundary() {
        const SELF: u32 = F + 0x1000;
        const POS: u32 = F + 0x2000;
        const VEL: u32 = F + 0x4000;
        fn old_entry(c: &mut Cpu) {
            ssx3_ee::s12::f_00370d60__generated(c);
        }
        fn new_entry(c: &mut Cpu) {
            a_dynamic_emitter_reset_particles(c);
        }
        fakes::boundary_mapped(
            old_entry,
            new_entry,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0037_0d60);
                for i in 0..0x80u32 {
                    put32(c, SELF + 4 * i, r.next_u32());
                }
                let count = match seed % 8 {
                    0 => 0u32,
                    1 => 0xffff_ffff,
                    2 => 0x8000_0000,
                    k => 1 + ((k as u32 + seed / 8) % 5),
                };
                put32(c, SELF + EMITTER_COUNT, count);
                put32(c, SELF + EMITTER_LIVE, r.next_u32());
                put32(c, SELF + EMITTER_LAYERED, r.next_u32());
                put32(c, SELF + EMITTER_PARTICLES, POS);
                put32(c, SELF + EMITTER_STATES, VEL);
                for i in 0..4u32 {
                    put32(c, ZERO_BOUNDS + 4 * i, r.next_u32());
                }
                for i in 0..0x40u32 {
                    put32(c, POS + 4 * i, r.next_u32());
                    put32(c, VEL + 4 * i, r.next_u32());
                }
                c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- 0x0037d090 PS2GraphicsMan_SetTextureFilter. -----------------------------------------
    // Straight line: loads the texture manager from self+0x18f4 and forwards whole incoming
    // a1..t3 (high halves and sign/zero low words) to the real TexMan_SetTex1Filter, whose
    // descriptor write at +0x40 compares the low-bit uses of a1/a2/a3/t0/t1; return v0 whole.

    #[test]
    fn ps2_graphics_man_set_texture_filter_boundary() {
        const MAN: u32 = F + 0x40;
        const TABLE: u32 = F + 0x200;
        const DESC: u32 = F + 0x1000;
        fn old_entry(c: &mut Cpu) {
            ssx3_ee::s12::f_0037d090__generated(c);
            c.bus.write64(RESULT, c.g[V0][0]);
        }
        fn new_entry(c: &mut Cpu) {
            a_ps2_graphics_man_set_texture_filter(c);
            c.bus.write64(RESULT, c.g[V0][0]);
        }
        fakes::boundary(old_entry, new_entry, 96, &|c, seed| {
            let mut r = prepare(c, seed, 0x0037_d090);
            fill(c, &mut r, TABLE, 0x40);
            fill(c, &mut r, DESC, 0x80);
            for i in 0..4u32 {
                put32(c, TABLE + 8 + 4 * i, DESC + 0x20 * i);
            }
            put32(c, MAN + PS2GM_TEX_FUNCTION, TABLE);
            c.g[A0][0] = high_bits(&mut r, seed) | MAN as u64;
            let index = (seed % 4) as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 2) | index;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
            c.g[T0][0] = full64(&mut r);
            c.g[T1][0] = full64(&mut r);
            c.g[T2][0] = full64(&mut r);
            c.g[T3][0] = full64(&mut r);
            c.f[12] = r.edge_f32();
            c.f[13] = r.edge_f32();
        });
    }

    // --- 0x00385260 GridMeshBase_dtor. --------------------------------------------------------
    // Branches: flags low bit zero (no call) and one (operator delete called with the whole self
    // lane, including high halves), object vtable store at self+4, delete unwinds on selected
    // seeds.

    #[test]
    fn grid_mesh_base_dtor_boundary() {
        const OBJ: u32 = F + 0x1000;
        fakes::boundary(
            ssx3_ee::s12::f_00385260__generated,
            a_grid_mesh_base_dtor,
            96,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0038_5260);
                fill(c, &mut r, OBJ, 0x20);
                put32(c, CFG_DELETE_COUNT, 0);
                put32(c, CFG_DELETE_UNWIND, if seed % 7 == 0 { 1 } else { 0 });
                c.g[A0][0] = high_bits(&mut r, seed) | OBJ as u64;
                let flags = full64(&mut r);
                c.g[A1][0] = if seed % 3 == 0 { flags & !1 } else { flags | 1 };
            },
        );
    }

    // --- 0x00385290 cPS2GridMesh_dtor. --------------------------------------------------------
    // Branches: DMA chain absent or present (whole pointer sign-extended through EA_MemFree with
    // unwind), base destructor always called with whole self and flags lanes; base destructor's
    // own delete branch runs when flags bit0 is set (delete fake unwinds on selected seeds).

    #[test]
    fn cps2_grid_mesh_dtor_boundary() {
        const MESH: u32 = F + 0x1000;
        fakes::boundary(
            ssx3_ee::s12::f_00385290__generated,
            a_cps2_grid_mesh_dtor,
            128,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0038_5290);
                fill(c, &mut r, MESH, 0x80);
                let chain = if seed % 3 == 0 {
                    0u32
                } else if seed % 3 == 1 {
                    0x8000_0000 | (F + 0x2000)
                } else {
                    F + 0x2000 + 0x40 * (r.next_u32() % 4)
                };
                put32(c, MESH + CPS2_GRID_MESH_CHAIN, chain);
                put32(c, CFG_FREE_COUNT, 0);
                put32(
                    c,
                    CFG_FREE_UNWIND,
                    if seed % 11 == 0 && chain != 0 { 1 } else { 0 },
                );
                put32(c, CFG_DELETE_COUNT, 0);
                put32(c, CFG_DELETE_UNWIND, if seed % 13 == 0 { 1 } else { 0 });
                c.g[A0][0] = high_bits(&mut r, seed) | MESH as u64;
                let flags = full64(&mut r);
                c.g[A1][0] = if seed % 2 == 0 { flags & !1 } else { flags | 1 };
            },
        );
    }

    // --- 0x003747a0 BezierPatchCache_TessellatePatch. ----------------------------------------
    // Branches: levels -1, 0, 1, 2, 3, 1 with non-canonical high 32 bits, 0 with high bits and 3
    // with high bits (whole-register level compares vs low-word indexing); free stack empty and
    // non-empty across levels (slot -1 whole vs loaded slot word); position/UV/UV2 slab sizing
    // 0xc0/0x1b0/0x300 and 0x80/0x120/0x200; patch slot per level; flags |= 0xc | 1<<(bit&31);
    // normals zero/non-zero (whole lane) with normal slot pop and alt tessellation; tessellation
    // unwinds at calls 1..4 on selected seeds. Level/bit/patch/cache whole lanes and slab
    // destinations are compared by the call log; entries/patch/cache RAM is compared.

    #[test]
    fn bezier_patch_cache_tessellate_patch_boundary() {
        const CACHE: u32 = F + 0x1000;
        const PATCH: u32 = F + 0x2000;
        const STACKS: u32 = F + 0x3000;
        const ENTRIES: u32 = F + 0x5000;
        fn old_entry(c: &mut Cpu) {
            ssx3_ee::s12::f_003747a0__generated(c);
            c.bus.write64(RESULT, c.g[V0][0]);
        }
        fn new_entry(c: &mut Cpu) {
            a_bezier_patch_cache_tessellate_patch(c);
            c.bus.write64(RESULT, c.g[V0][0]);
        }
        fakes::boundary(old_entry, new_entry, 192, &|c, seed| {
            let mut r = prepare(c, seed, 0x0037_47a0);
            fill(c, &mut r, CACHE, 0x80);
            fill(c, &mut r, PATCH, 0x80);
            fill(c, &mut r, STACKS, 0x300);
            fill(c, &mut r, ENTRIES, 0x400);
            let level: u64 = match seed % 8 {
                0 => 0xffff_ffff_ffff_ffff,
                1 => 0,
                2 => 1,
                3 => 2,
                4 => 3,
                5 => (1u64 << 32) | 1,
                6 => 0x8000_0000_0000_0000,
                _ => (1u64 << 32) | 3,
            };
            let low = level as u32;
            for l in 0..3u32 {
                let free = STACKS + 0x100 * l;
                let nfree = STACKS + 0x400 + 0x100 * l;
                put32(c, CACHE + TPP_FREE + 4 * l, free);
                put32(c, CACHE + TPP_NRM_FREE + 4 * l, nfree);
                let n = if r.next_u32() % 4 == 0 {
                    0
                } else {
                    1 + r.next_u32() % 4
                };
                put32(c, CACHE + TPP_FREE_COUNT + 4 * l, n);
                put32(c, CACHE + TPP_NRM_COUNT + 4 * l, 1 + r.next_u32() % 4);
                for k in 0..8u32 {
                    put32(c, free + 4 * k, r.next_u32() % 6);
                    put32(c, nfree + 4 * k, r.next_u32() % 6);
                }
                put32(c, CACHE + TPP_ENTRIES + 4 * l, ENTRIES + 0x100 * l);
            }
            if low == 0xffff_ffff || low == 3 {
                let base = (4u32.wrapping_mul(low)).wrapping_add(CACHE);
                put32(c, base.wrapping_add(TPP_ENTRIES), ENTRIES + 0x400);
                put32(c, base.wrapping_add(TPP_FREE_COUNT), 0);
                put32(c, base.wrapping_add(TPP_NRM_COUNT), 1);
                put32(c, base.wrapping_add(TPP_NRM_FREE), STACKS + 0x900);
                for k in 0..8u32 {
                    put32(c, STACKS + 0x900 + 4 * k, r.next_u32() % 6);
                }
            }
            put32(c, CFG_TESS_COUNT, 0);
            put32(
                c,
                CFG_TESS_UNWIND,
                match seed % 13 {
                    0 => 1,
                    1 => 2,
                    2 => 3,
                    3 => 4,
                    _ => 0,
                },
            );
            c.g[A0][0] = high_bits(&mut r, seed) | CACHE as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 2) | PATCH as u64;
            c.g[A2][0] = level;
            c.g[A3][0] = full64(&mut r);
            c.g[T0][0] = if seed % 3 == 0 { 0 } else { full64(&mut r) | 1 };
        });
    }

    // --- 0x0037bc40 Gs_CalcBufferSizeInPages. -------------------------------------------------
    // Leaf, no calls: all 512 combinations of the frame/texture/depth sample tables (32/64-row
    // and no-page jump-table cases, unsigned out-of-range frame/texture checks, signed depth
    // compares below Z32/Z16, exact Z16/Z16S matches and other/invalid depth formats); random
    // widths/heights with junk high words and a no-rounding height class; result sign-extended
    // whole in RESULT. The tables live in the ELF image.

    #[test]
    fn gs_calc_buffer_size_in_pages_boundary() {
        const FRAME: [u64; 8] = [0x00, 0x0a, 0x31, 0x32, 0x13, 0x3b, 0x1_0000_0000, 0x3a];
        const TEXTURE: [u64; 8] = [
            0x01,
            0x02,
            0x30,
            0x3a,
            0x2f,
            0x3b,
            0xffff_ffff_ffff_fff0,
            0x00,
        ];
        const DEPTH: [u64; 8] = [0x30, 0x31, 0x32, 0x3a, 0x02, 0x33, u64::MAX, 0x1_0000_0032];
        fn old_entry(c: &mut Cpu) {
            ssx3_ee::s12::f_0037bc40__generated(c);
            c.bus.write64(RESULT, c.g[V0][0]);
        }
        fn new_entry(c: &mut Cpu) {
            a_gs_calc_buffer_size_in_pages(c);
            c.bus.write64(RESULT, c.g[V0][0]);
        }
        fakes::boundary_mapped(
            old_entry,
            new_entry,
            512,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0037_bc40);
                elf_image(c);
                c.g[A1][0] = ((r.next_u32() as u64) << 32) | (r.next_u32() % 0x900) as u64;
                let mut height = ((r.next_u32() as u64) << 32) | (r.next_u32() % 0x900) as u64;
                if seed / 256 % 2 == 1 {
                    height &= !0x3f;
                }
                c.g[A2][0] = height;
                c.g[A3][0] = FRAME[(seed % 8) as usize];
                c.g[T0][0] = TEXTURE[(seed / 8 % 8) as usize];
                c.g[T1][0] = DEPTH[(seed / 64 % 8) as usize];
            },
            fakes::kernel_map,
            &[],
        );
    }
}
