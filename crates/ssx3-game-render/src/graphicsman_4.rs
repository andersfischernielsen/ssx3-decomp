//! `graphicsman_4` (renderer), native (`docs/plans/single-loop.md`, cluster n25, list
//! `list-n25-render-graphicsman-4`): the emitter descriptor initialisers/curve writers, the
//! emitter constructors, the blended-matrix history, the deferred-delete flush, indexed triangle
//! drawing, Morton spreading and the empty graphics hook.
//!
//! The emitter descriptor (`ParticleEmitter`), the static emitter's and the dynamic emitter's own
//! words are typed (`ssx3_game_base::emitter`; the two constructors adopt them); their vtable
//! pointers and bound boxes stay guest bytes. The graphics manager's vtable pointer and the
//! deferred-delete globals stay in guest RAM at their real layouts, reached through the named
//! field offsets below. `velocity_curve` is the value core of `Emitter_SetDescVelocityCurve`
//! (`[a, b, c, d]` and `t`).
//! Calls into code that is still register-level stay `call_full` calls by address with whole
//! 64-bit argument lanes (same-unit callees included), so the call logs match the generated
//! bodies'. `Emitter_Setup`'s velocity quad is lent guest memory (`scratch::lend`) for the single
//! `Emitter_InitDescriptor` call; `GraphicsMan_DrawIndexedTriangles` builds its three 0x30-byte
//! vertices in lent guest memory for the virtual `RenderTriStrip` calls (never read back by the
//! caller).
//!
//! Floats: the emitter descriptor arithmetic (`Emitter_InitDescriptor`, `Emitter_Setup`,
//! `Emitter_RandomizeDescSeeds`) uses [`FpuF32`] in the old operation order; the VU0 vector
//! curve and velocity scaling in `Emitter_SetDescVelocityCurve` and `Emitter_InitDescriptor` uses
//! [`VuF32`] lane by lane (including the VU `1/scale` divide into Q). The vertex colour/position
//! arithmetic in `GraphicsMan_DrawIndexedTriangles` uses [`FpuF32`] (`add.s`, `mul.s`,
//! `cvt.w.s`). VU0 register/ACC/Q leftovers are not reproduced: `Emitter_BuildDescriptor` and
//! `Emitter_ComputeDescBounds` overwrite the VF registers they use before reading them, and no
//! caller of `Emitter_SetDescVelocityCurve` reads its VU scratch.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers (apart from
//! the lent velocity/vertex scratch), incidental `v0` leftovers of void bodies whose callers ignore
//! them (`Emitter_InitDescriptor`, `Emitter_SetDescVelocityCurve`, `Emitter_Setup`,
//! `PS2GraphicsMan_AllocBlendedMatrixHistory`, `DeferredDelete_FlushAll`,
//! `GraphicsMan_DrawIndexedTriangles`), stale argument registers for callees that ignore them,
//! event back-edge delivery timing (native code charges no cycles; the 60 Hz boundary fixtures
//! never make an event due), and LO/HI leftovers of the two `mult` computations in
//! `PS2GraphicsMan_AllocBlendedMatrixHistory`. Kernel services: none.

use crate::abi::arg;
use crate::call::Unwound;
use crate::ps2f::{FpuF32, VuF32};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::emitter::{
    DynEmitter, PARTICLE_IN_DYNAMIC, PARTICLE_IN_STATIC, StaticEmitter, read_particle_emitter,
    with_dyn_emitter, with_particle_emitter, with_static_emitter,
};
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};
use ssx3_game_base::scratch::lend;

type R<T> = Result<T, Unwound>;
type V4 = [VuF32; 4];

// --- Guest functions still called by address. --------------------------------------------------

/// `Rand_NextMain()` (0x003177f0).
const RAND_NEXT_MAIN: u32 = 0x0031_77f0;
/// `Emitter_InitDescriptor(desc, w, h, x, y, scale, velocity)` (0x0036cbf8).
const EMITTER_INIT_DESCRIPTOR: u32 = 0x0036_cbf8;
/// `Emitter_BuildDescriptor(emitter, matrix, def, bounds, time)` (0x00370058).
const EMITTER_BUILD_DESCRIPTOR: u32 = 0x0037_0058;
/// `func_002F7A68(ptr)` (0x002f7a68): returns its first argument.
const BASE_CTOR_2F7A68: u32 = 0x002f_7a68;
/// `memset(ptr, 0, 0x10)` (0x00416210): the old `DynamicEmitter_ctor`'s call (a typed clear now).
#[cfg(test)]
const MEMSET_416210: u32 = 0x0041_6210;
/// `operator_new__FUi(size, tag, flags, align)` (0x00317e30).
const OPERATOR_NEW_NAMED: u32 = 0x0031_7e30;
/// `PS2GraphicsMan_MatchBlendedMatrix(entry, m, 10, 20, 20)` (0x00369a78).
const MATCH_BLENDED_MATRIX: u32 = 0x0036_9a78;
/// `DeferredDelete_AdvanceFrame()` (0x0036a1e8).
const DEFERRED_DELETE_ADVANCE_FRAME: u32 = 0x0036_a1e8;

// --- Guest layouts and constants. --------------------------------------------------------------

/// The default GS state quadword copied into every descriptor.
const EMD_DEFAULT_GS_STATE: u32 = 0x004f_f120;

// `ParticleEmitter` offsets the tests aim aliases at.
#[cfg(test)]
const EMD_SCALE: u32 = 0x4c;
/// Emitter desc -> lifetime (`ParticleEmitter::damp`).
#[cfg(test)]
const EMITTER_LIFETIME: u32 = 0x4c;
/// Emitter desc -> curve base `a - 1.5 * (c + d)` (`c0`).
#[cfg(test)]
const EMITTER_CURVE_BASE: u32 = 0xf0;
/// Emitter desc -> curve control points `c` and `d` (`cr0`, `cr1`).
#[cfg(test)]
const EMITTER_CURVE_C: u32 = 0x100;
/// Emitter desc -> linear velocity rate `(b - a) / (t * lifetime)` (`ct`).
#[cfg(test)]
const EMITTER_CURVE_RATE: u32 = 0x120;

/// Emitter definition fields read by `Emitter_Setup`.
const DEF_WIDTH: u32 = 0x00;
const DEF_HEIGHT: u32 = 0x04;
const DEF_START: u32 = 0x08;
const DEF_SCALE: u32 = 0x0c;
const DEF_FADE_IN: u32 = 0x14;
const DEF_FADE: u32 = 0x1c;
const DEF_Y: u32 = 0x20;
const DEF_VEL_X: u32 = 0x78;
const DEF_VEL_Y: u32 = 0x7c;
const DEF_VEL_Z: u32 = 0x80;
const DEF_TEX_A: u32 = 0xc4;
const DEF_TEX_B: u32 = 0xc8;
const DEF_MODE_A: u32 = 0xd0;
const DEF_MODE_B: u32 = 0xd4;

/// The static emitter's bound box (the out-pointer of `BuildDescriptor`; guest bytes).
const EMITTER_BOUNDS: u32 = 0x160;
const EMITTER_VTABLE: u32 = 0x18c;
const EMITTER_CTOR_VTABLE: u32 = 0x0049_3160;

const DYNAMIC_EMITTER_VTABLE: u32 = 0x1f8;
#[cfg(test)]
const DYNAMIC_EMITTER_BLOCK_LEN: u32 = 0x10;
const DYNAMIC_EMITTER_CTOR_VTABLE: u32 = 0x0049_3118;

/// `PS2GraphicsMan+0xf48`: the blended-matrix history (0x200 entries of 0xc bytes:
/// `{u32 count; Weight* weights; u32}`, then their weights); `+0xf4c`: entries in use.
const PS2GM_BLEND_HISTORY: u32 = 0xf48;
const PS2GM_BLEND_COUNT: u32 = 0xf4c;
const BLEND_ALLOC_SIZE: u32 = 0x3000;
const BLEND_ALLOC_TAG: u32 = 0x0049_2638;
const BLEND_ENTRY_SIZE: u32 = 0x0c;
const BLEND_ENTRY_COUNT: u32 = 0x00;
const BLEND_ENTRY_WEIGHTS: u32 = 0x04;
const BLEND_WEIGHTS_OFFSET: u32 = 0x1800;
const BLEND_ENTRY_COUNT_MAX: u32 = 0x200;
const BLEND_MATCH_TOL_A: u32 = 0x0a;
const BLEND_MATCH_TOL_B: u32 = 0x14;
const BLEND_MATCH_TOL_C: u32 = 0x14;

/// `gp + 0x2a98`: the deferred-delete bucket index; the four bucket heads at `0x0053_ab40`.
#[cfg(test)]
const DD_INDEX: u32 = 0x2a98;
#[cfg(test)]
const DD_BUCKETS: u32 = 0x0054_0000 - 0x54c0;
#[cfg(test)]
const DD_BUCKET_SLOTS: u32 = 4;
const DD_CALLS: u32 = 4;

/// `GraphicsMan_DrawIndexedTriangles` manager sub-object vtable pointer at `+0x10d8`.
const DRAW_VTABLE_PTR: u32 = 0x10d8;
const DRAW_SLOT_DELTA: u32 = 0x238;
const DRAW_SLOT_FN: u32 = 0x23c;
const DRAW_TRI_VERTS: u64 = 3;
const DRAW_VERTEX_SIZE: u32 = 0x30;
const DRAW_VERTEX_S: u32 = 0x00;
const DRAW_VERTEX_T: u32 = 0x04;
const DRAW_VERTEX_Q: u32 = 0x08;
const DRAW_VERTEX_C0: u32 = 0x10;
const DRAW_VERTEX_C1: u32 = 0x14;
const DRAW_VERTEX_C2: u32 = 0x18;
const DRAW_VERTEX_C3: u32 = 0x1c;
const DRAW_VERTEX_POS: u32 = 0x20;
const DRAW_POS_STRIDE: u32 = 0x0c;
const DRAW_UV_STRIDE: u32 = 0x08;
const DRAW_COLOUR_STRIDE: u32 = 0x10;
const DRAW_INDEX_STEP: u32 = 3;
const DRAW_VERTICES: u32 = 3;
/// The three corners lent to `RenderTriStrip`.
const DRAW_VERTICES_BYTES: u32 = DRAW_VERTEX_SIZE * DRAW_VERTICES;
/// The velocity quad lent to `Emitter_InitDescriptor`.
const SETUP_VELOCITY_BYTES: u32 = 0x10;

// --- Helpers. ----------------------------------------------------------------------------------

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return its
/// whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    Ok(icall(c, target, &Args::whole(&regs))?.v0)
}

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.bus.read32(a)
}

#[inline]
fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.bus.write32(a, v);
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

#[inline]
fn vadd(a: V4, b: V4) -> V4 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2], a[3] + b[3]]
}

#[inline]
fn vsub(a: V4, b: V4) -> V4 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2], a[3] - b[3]]
}

#[inline]
fn vscale(a: V4, s: VuF32) -> V4 {
    [a[0] * s, a[1] * s, a[2] * s, a[3] * s]
}

/// An unaligned 32-bit load as `lwl a+3; lwr a` performs it (two aligned reads in that order).
fn read_u32_unaligned(c: &mut Cpu, a: u32) -> u32 {
    let s = a & 3;
    let hi_word = c.bus.read32(a.wrapping_add(3) & !3);
    let lo_word = c.bus.read32(a & !3);
    if s == 0 {
        lo_word
    } else {
        (lo_word >> (s * 8)) | (hi_word << ((4 - s) * 8))
    }
}

/// An unaligned 32-bit store as `swl a+3; swr a` performs it (two read-modify-writes, at `a+3`
/// then `a`).
fn write_u32_unaligned(c: &mut Cpu, a: u32, v: u32) {
    const SWL_MASK: [u32; 4] = [0xffff_ff00, 0xffff_0000, 0xff00_0000, 0];
    const SWL_SHIFT: [u32; 4] = [24, 16, 8, 0];
    const SWR_MASK: [u32; 4] = [0, 0x0000_00ff, 0x0000_ffff, 0x00ff_ffff];
    const SWR_SHIFT: [u32; 4] = [0, 8, 16, 24];
    let hi_a = a.wrapping_add(3);
    let s = (hi_a & 3) as usize;
    let mem = c.bus.read32(hi_a & !3);
    let w = (mem & SWL_MASK[s]) | (v >> SWL_SHIFT[s]);
    c.bus.write32(hi_a & !3, w);
    let s = (a & 3) as usize;
    let mem = c.bus.read32(a & !3);
    let w = (mem & SWR_MASK[s]) | (v << SWR_SHIFT[s]);
    c.bus.write32(a & !3, w);
}

// --- Typed quad helpers. -----------------------------------------------------------------------

/// A VU quad as the typed descriptor's floats (bits unchanged).
fn f4(v: V4) -> [f32; 4] {
    v.map(|x| f32::from_bits(x.0))
}

/// The typed descriptor's floats as a VU quad (bits unchanged).
fn v4(q: [f32; 4]) -> V4 {
    q.map(|x| VuF32(x.to_bits()))
}

/// Where a setter reads one of its vectors: through a pointer (the adapter, read at the moment
/// the old body read it: the pointer may alias the descriptor) or as a value (the core).
#[derive(Clone, Copy)]
enum Quad {
    At(u32),
    Val(V4),
}

fn fetch(c: &mut Cpu, q: Quad) -> V4 {
    match q {
        Quad::Val(v) => v,
        Quad::At(a) => c.peek_span(a, 16, |c| rdq(c, a)),
    }
}

// --- Emitter_RandomizeDescSeeds (0x0036ccb8). --------------------------------------------------

/// `void Emitter_RandomizeDescSeeds(EmitterDesc* self)` (0x36ccb8): fill the descriptor's nine
/// seed floats (`+0x38..+0x48`, `+0x50..+0x5c`) with random values in `[1, 2)`:
/// `((r & 0x7fffff) | 1.0f)` then `(x - 1) + 1` as the original FPU computes it. Returns the
/// masked float bits the old body leaves in `v0` from the last random draw. The nine draws are
/// made first, then the typed seeds are stored together.
pub fn emitter_randomize_desc_seeds(c: &mut Cpu, desc_full: u64) -> R<u64> {
    let desc = desc_full as u32;
    let one = FpuF32(0x3f80_0000);
    let mut seeds = [0u32; 9];
    let mut last = 0u64;
    for seed in &mut seeds {
        let rand = call_full(c, RAND_NEXT_MAIN, [0; 8])? as u32;
        let bits = (rand & 0x007f_ffff) | 0x3f80_0000;
        let x = FpuF32(bits);
        let v = (x - one) + one;
        *seed = v.0;
        last = bits as u64;
    }
    with_particle_emitter(c, desc, |p| {
        for (k, v) in seeds.into_iter().enumerate() {
            *p.seed_mut(k) = v;
        }
    });
    Ok(last)
}

// --- Emitter_InitDescriptor (0x0036cbf8). ------------------------------------------------------

/// `void Emitter_InitDescriptor(Desc* d, int width, int height, float x, float y, float scale,
/// const Vec4* velocity)` (0x36cbf8): set up a particle system's descriptor: raw grid size, the
/// per-column u step (`x * scale / width`), the v span (`y * scale`), `1 / height`, the scale, the
/// velocity divided twice by the scale through the VU0 Q reciprocal, the default GS state and a
/// `(1, 1, 0, 0)` uv scale. The velocity is read after the first three stores, as the old body
/// did (it may alias the descriptor).
pub fn emitter_init_descriptor(
    c: &mut Cpu,
    desc: u32,
    width: u32,
    height: u32,
    velocity: u32,
    x: FpuF32,
    y: FpuF32,
    scale: FpuF32,
) {
    let width_f = FpuF32::from_i32(width as i32);
    let x_scale = x * scale;
    let v_span = y * scale;
    let u_step = x_scale.div(width_f);
    with_particle_emitter(c, desc, |p| {
        p.num_blur = height as i32;
        p.num_particles = width as i32;
        p.time_step = f32::from_bits(u_step.0);
    });

    // velocity / scale / scale through VU0 vdiv/vmul (Q = 1.0 / scale).
    let q = VuF32::div(VuF32::ONE, VuF32(scale.0));
    let vel = fetch(c, Quad::At(velocity));
    let v1 = vscale(vel, q);
    // The old body copies the intermediate quad through stack slots; the values are unchanged.
    let v2 = vscale(v1, q);

    let inv_height = FpuF32::ONE.div(FpuF32::from_i32(height as i32));
    let gs = rdq(c, EMD_DEFAULT_GS_STATE);
    with_particle_emitter(c, desc, |p| {
        p.blur_step = f32::from_bits(v_span.0);
        p.force = f4(v2);
        p.damp = f32::from_bits(scale.0);
        p.blur_alpha = f32::from_bits(inv_height.0);
        p.lower_uv = [1.0, 1.0, 0.0, 0.0];
        p.upper_uv = f4(gs);
    });
}

// --- Emitter_SetDescVelocityCurve (0x0036d318). ------------------------------------------------

/// The velocity curve of the descriptor at `d`: base `a - 1.5 * (c + d)`, control points `c`/`d`,
/// and rate `(b - a) / (t * lifetime)` through the VU0 reciprocal. `v` is `[a, b, c, d]`.
/// (`t` is the old body's `f12`: the value core takes it as a fourth argument.)
pub fn velocity_curve(c: &mut Cpu, d: u32, v: &[[f32; 4]; 4], t: f32) {
    let [a, b, cp, dp] = v.map(|q| Quad::Val(v4(q)));
    velocity_curve_from(c, d, a, b, cp, dp, FpuF32(t.to_bits()));
}

/// The body of the setter, reading each vector where the old body read it (the final `c`/`d`
/// reads happen after the base and rate stores, as the original's aliasing order requires).
fn velocity_curve_from(c: &mut Cpu, desc: u32, a: Quad, b: Quad, cp: Quad, dp: Quad, t: FpuF32) {
    let one_half = VuF32(0x3fc0_0000);
    // sum = c + d; scaled = sum * 1.5; base = a - scaled.
    let cp_val = fetch(c, cp);
    let dp_val = fetch(c, dp);
    let sum = vadd(cp_val, dp_val);
    let scaled = vscale(sum, one_half);
    let a_for_base = fetch(c, a);
    let base = vsub(a_for_base, scaled);
    with_particle_emitter(c, desc, |p| p.c0 = f4(base));

    // delta = b - a; rate = delta / (t * lifetime).
    let b_val = fetch(c, b);
    let a_val = fetch(c, a);
    let delta = vsub(b_val, a_val);
    let lifetime = FpuF32(read_particle_emitter(c, desc, |p| p.damp.to_bits()));
    let denom = t * lifetime;
    let q = VuF32::div(VuF32::ONE, VuF32(denom.0));
    let rate = vscale(delta, q);
    with_particle_emitter(c, desc, |p| p.ct = f4(rate));

    // Control points, re-read after the two descriptor stores above.
    let cp_now = fetch(c, cp);
    with_particle_emitter(c, desc, |p| p.cr0 = f4(cp_now));
    let dp_now = fetch(c, dp);
    with_particle_emitter(c, desc, |p| p.cr1 = f4(dp_now));
}

/// `void Emitter_SetDescVelocityCurve(desc, a, b, c, d, t)` (0x36d318), the pointer ABI: the
/// vectors are read through `a`, `b`, `cp`, `dp`.
pub fn emitter_set_desc_velocity_curve(
    c: &mut Cpu,
    desc: u32,
    a: u32,
    b: u32,
    cp: u32,
    dp: u32,
    t: FpuF32,
) {
    velocity_curve_from(
        c,
        desc,
        Quad::At(a),
        Quad::At(b),
        Quad::At(cp),
        Quad::At(dp),
        t,
    );
}

// --- Emitter_Setup (0x003705e0). ---------------------------------------------------------------

/// `void Emitter_Setup(Emitter* self, Matrix* m, EmitterDef* def)` (0x3705e0): copy the
/// definition's GS state (`+0xd0`, `+0xd4`) and texture ids (`+0xc4`, `+0xc8`); the start time
/// `self+0` is `def->start` (`+8`) when negative, else `start + fade_in + fade / 2` (`+0x14`,
/// `+0x1c`); then initialise the particle descriptor at `self+0x10` (grid `+0`/`+4`, span = the
/// non-negative start or `fade_in + fade / 2`, scale `+0x20`, life `+0xc`, velocity `+0x78..`)
/// and build it for time `-1` with bounds at `self+0x160`. The `self` words are the typed
/// [`StaticEmitter`]'s (one store); the definition is read first. `InitDescriptor` and
/// `BuildDescriptor` stay calls by address: the velocity quad is lent guest memory for the
/// pointer ABI of `InitDescriptor`.
pub fn emitter_setup(c: &mut Cpu, self_full: u64, matrix_full: u64, def_full: u64) -> R<()> {
    let this = self_full as u32;
    let def = def_full as u32;

    let mode_a = rd32(c, def.wrapping_add(DEF_MODE_A));
    let mode_b = rd32(c, def.wrapping_add(DEF_MODE_B));
    let tex_a = rd32(c, def.wrapping_add(DEF_TEX_A));
    let tex_b = rd32(c, def.wrapping_add(DEF_TEX_B));

    let half = FpuF32(0x3f00_0000);
    let start = FpuF32(rd32(c, def.wrapping_add(DEF_START)));
    let span = if start.lt(FpuF32::ZERO) {
        start
    } else {
        let fade_in = FpuF32(rd32(c, def.wrapping_add(DEF_FADE_IN)));
        let fade = FpuF32(rd32(c, def.wrapping_add(DEF_FADE)));
        (start + fade_in) + fade * half
    };
    with_static_emitter(c, this, |s| {
        s.num_flip_textures = mode_a as i32;
        s.flip_texture_rate = f32::from_bits(mode_b);
        s.texture_id = tex_a as i32;
        s.blend_mode = tex_b;
        s.duration = f32::from_bits(span.0);
    });

    let start2 = FpuF32(rd32(c, def.wrapping_add(DEF_START)));
    let x_arg = if FpuF32::ZERO.le(start2) {
        start2
    } else {
        let fade_in = FpuF32(rd32(c, def.wrapping_add(DEF_FADE_IN)));
        let fade = FpuF32(rd32(c, def.wrapping_add(DEF_FADE)));
        fade_in + fade * half
    };

    let width_full = c.lw(def.wrapping_add(DEF_WIDTH));
    let height_full = c.lw(def.wrapping_add(DEF_HEIGHT));
    let scale = FpuF32(rd32(c, def.wrapping_add(DEF_SCALE)));
    let y_arg = FpuF32(rd32(c, def.wrapping_add(DEF_Y)));
    let velocity = [
        rd32(c, def.wrapping_add(DEF_VEL_X)),
        rd32(c, def.wrapping_add(DEF_VEL_Y)),
        rd32(c, def.wrapping_add(DEF_VEL_Z)),
        0,
    ];
    let desc = this.wrapping_add(PARTICLE_IN_STATIC);
    lend(c, SETUP_VELOCITY_BYTES, |c, frame| -> R<()> {
        for (i, v) in velocity.into_iter().enumerate() {
            wr32(c, frame.wrapping_add(4 * i as u32), v);
        }
        c.f[12] = x_arg.0;
        c.f[13] = y_arg.0;
        c.f[14] = scale.0;
        call_full(
            c,
            EMITTER_INIT_DESCRIPTOR,
            [
                sx(desc) as u64,
                width_full,
                height_full,
                sx(frame) as u64,
                0,
                0,
                0,
                0,
            ],
        )?;
        Ok(())
    })?;
    // The old register-level InitDescriptor leaves f13 = y * scale; keep that lane for the
    // register-level BuildDescriptor call (and for the call log).
    let v_span = y_arg * scale;
    c.f[12] = 0xbf80_0000; // -1.0f
    c.f[13] = v_span.0;
    let bounds = this.wrapping_add(EMITTER_BOUNDS);
    call_full(
        c,
        EMITTER_BUILD_DESCRIPTOR,
        [
            sx(desc) as u64,
            matrix_full,
            def_full,
            sx(bounds) as u64,
            0,
            0,
            0,
            0,
        ],
    )?;
    Ok(())
}

// --- Morton_Spread8 (0x0036a3b0). -------------------------------------------------------------

/// `uint Morton_Spread8(uint x)` (0x36a3b0): spread the low 8 bits of `x` into every other bit.
pub fn morton_spread8(x: u32) -> u32 {
    let v = x & 0xff;
    let v = (v | (v << 4)) & 0x0f0f;
    let v = (v | (v << 2)) & 0x3333;
    (v | (v << 1)) & 0x5555
}

// --- Emitter_ctor (0x00370018). ---------------------------------------------------------------

/// `Emitter* Emitter_ctor(Emitter* self)` (0x370018): adopt the typed [`StaticEmitter`], install
/// the vtable (raw: it stays guest), construct the emitter base at `+0x10` and clear the two
/// state words; returns whole incoming `self`.
pub fn emitter_ctor(c: &mut Cpu, this_full: u64) -> R<u64> {
    let this = this_full as u32;
    c.object::<StaticEmitter>(this);
    c.sw(
        this.wrapping_add(EMITTER_VTABLE),
        EMITTER_CTOR_VTABLE as u64,
    );
    let base = this.wrapping_add(PARTICLE_IN_STATIC);
    call_full(c, BASE_CTOR_2F7A68, [sx(base) as u64, 0, 0, 0, 0, 0, 0, 0])?;
    with_static_emitter(c, this, |s| {
        s.initialized = 0;
        s.current_flip_texture = 0.0;
    });
    Ok(this_full)
}

// --- DynamicEmitter_ctor (0x00370b60). --------------------------------------------------------

/// `sGmView* DynamicEmitter_ctor(sGmView* self)` (0x370b60): adopt the typed [`DynEmitter`],
/// clear the view header, install the vtable (raw), construct the emitter base at `+0x20`, set
/// the default state words, mark both 16-bit id slots free (`-1`) and clear the draw bits (the
/// old body's `memset` of the `0x10`-byte block is a typed clear); returns whole incoming `self`.
pub fn dynamic_emitter_ctor(c: &mut Cpu, this_full: u64) -> R<u64> {
    let this = this_full as u32;
    c.object::<DynEmitter>(this);
    with_dyn_emitter(c, this, |e| {
        e.num_flip_textures = 0;
        e.current_flip_texture = 0.0;
        e.flip_texture_rate = 0.0;
    });
    c.sw(
        this.wrapping_add(DYNAMIC_EMITTER_VTABLE),
        DYNAMIC_EMITTER_CTOR_VTABLE as u64,
    );
    let base = this.wrapping_add(PARTICLE_IN_DYNAMIC);
    call_full(c, BASE_CTOR_2F7A68, [sx(base) as u64, 0, 0, 0, 0, 0, 0, 0])?;
    with_dyn_emitter(c, this, |e| {
        e.initialized = 0;
        e.enabled = 1;
        e.num_sub_emitters = -1;
        e.sub_emitter_id = 0;
        e.positions = 0;
        e.velocities = 0;
        e.enabled_count = 0;
        e.draw_ids = [0xffff; 2];
        e.draw_bits = [0; 4];
    });
    Ok(this_full)
}

// --- PS2GraphicsMan_AllocBlendedMatrixHistory (0x003698e0). -----------------------------------

/// `void PS2GraphicsMan_AllocBlendedMatrixHistory(PS2GraphicsMan* self, BlendedMatrix* m)`
/// (0x3698e0): allocate the history on first use (`0x3000` bytes, each entry pointing at its
/// 0xc-byte block of three weights), look for an entry matching `m` within the tolerances
/// `(10, 20, 20)`: on a match copy its bone ids into `m`'s weights; else append `m` (count and
/// 4-byte weights) as a new entry and bump the count.
pub fn ps2_graphics_man_alloc_blended_matrix_history(
    c: &mut Cpu,
    self_full: u64,
    m_full: u64,
) -> R<()> {
    let this = self_full as u32;
    let m = m_full as u32;

    let history = rd32(c, this.wrapping_add(PS2GM_BLEND_HISTORY));
    if history == 0 {
        let new_ptr = call_full(
            c,
            OPERATOR_NEW_NAMED,
            [
                BLEND_ALLOC_SIZE as u64,
                BLEND_ALLOC_TAG as u64,
                0x100,
                0,
                0,
                0,
                0,
                0,
            ],
        )? as u32;
        wr32(c, this.wrapping_add(PS2GM_BLEND_HISTORY), new_ptr);
        let mut weights = new_ptr.wrapping_add(BLEND_WEIGHTS_OFFSET);
        for k in 0..BLEND_ENTRY_COUNT_MAX {
            let base = rd32(c, this.wrapping_add(PS2GM_BLEND_HISTORY));
            let entry = base.wrapping_add(k.wrapping_mul(BLEND_ENTRY_SIZE));
            wr32(c, entry.wrapping_add(BLEND_ENTRY_WEIGHTS), weights);
            weights = weights.wrapping_add(BLEND_ENTRY_SIZE);
        }
    }

    let mut index = 0u32;
    let mut entry = rd32(c, this.wrapping_add(PS2GM_BLEND_HISTORY));
    let count0 = rd32(c, this.wrapping_add(PS2GM_BLEND_COUNT)) as i32 as i64;
    if count0 > 0 {
        loop {
            let matched = call_full(
                c,
                MATCH_BLENDED_MATRIX,
                [
                    sx(entry) as u64,
                    m_full,
                    BLEND_MATCH_TOL_A as u64,
                    BLEND_MATCH_TOL_B as u64,
                    BLEND_MATCH_TOL_C as u64,
                    0,
                    0,
                    0,
                ],
            )? as u32;
            if matched != 0 {
                let entry_count = rd32(c, entry) as i32 as i64;
                if entry_count > 0 {
                    let mut j = 0u32;
                    loop {
                        let entry_weights = rd32(c, entry.wrapping_add(BLEND_ENTRY_WEIGHTS));
                        let off = j.wrapping_mul(4);
                        let m_weights = rd32(c, m.wrapping_add(BLEND_ENTRY_WEIGHTS));
                        j = sx(j.wrapping_add(1)) as u32;
                        let src = entry_weights.wrapping_add(off);
                        let dst = m_weights.wrapping_add(off);
                        let bone = c.bus.read16(src);
                        c.bus.write16(dst, bone);
                        let count_now = rd32(c, entry) as i32 as i64;
                        if !((sx(j) as i64) < count_now) {
                            break;
                        }
                    }
                }
                return Ok(());
            }
            let count_now = rd32(c, this.wrapping_add(PS2GM_BLEND_COUNT)) as i32 as i64;
            index = sx(index.wrapping_add(1)) as u32;
            let more = (sx(index) as i64) < count_now;
            entry = sx(entry.wrapping_add(BLEND_ENTRY_SIZE)) as u32;
            if !more {
                break;
            }
        }
    }

    let n_blend = rd32(c, this.wrapping_add(PS2GM_BLEND_COUNT));
    let history_base = rd32(c, this.wrapping_add(PS2GM_BLEND_HISTORY));
    let entry_ptr = sx(history_base.wrapping_add(n_blend.wrapping_mul(BLEND_ENTRY_SIZE))) as u32;
    let m_count = rd32(c, m) as i32;
    wr32(c, entry_ptr.wrapping_add(BLEND_ENTRY_COUNT), m_count as u32);
    let m_count_after = rd32(c, m) as i32 as i64;
    if m_count_after > 0 {
        let mut j = 0u32;
        loop {
            let off = j.wrapping_mul(4);
            let history_now = rd32(c, this.wrapping_add(PS2GM_BLEND_HISTORY));
            j = sx(j.wrapping_add(1)) as u32;
            let n_now = rd32(c, this.wrapping_add(PS2GM_BLEND_COUNT));
            let m_weights = rd32(c, m.wrapping_add(BLEND_ENTRY_WEIGHTS));
            let src = m_weights.wrapping_add(off);
            let entry_base = history_now.wrapping_add(n_now.wrapping_mul(BLEND_ENTRY_SIZE));
            let entry_weights = rd32(c, entry_base.wrapping_add(BLEND_ENTRY_WEIGHTS));
            let dst = entry_weights.wrapping_add(off);
            let word = read_u32_unaligned(c, src);
            write_u32_unaligned(c, dst, word);
            let count_now = rd32(c, m) as i32 as i64;
            if !((sx(j) as i64) < count_now) {
                break;
            }
        }
    }
    let n_blend = rd32(c, this.wrapping_add(PS2GM_BLEND_COUNT));
    wr32(
        c,
        this.wrapping_add(PS2GM_BLEND_COUNT),
        n_blend.wrapping_add(1),
    );
    Ok(())
}

// --- DeferredDelete_FlushAll (0x0036a290). ----------------------------------------------------

/// `void DeferredDelete_FlushAll()` (0x36a290): advances the deferred-delete buckets four times,
/// deleting everything queued.
pub fn deferred_delete_flush_all(c: &mut Cpu) -> R<()> {
    for _ in 0..DD_CALLS {
        call_full(c, DEFERRED_DELETE_ADVANCE_FRAME, [0; 8])?;
    }
    Ok(())
}

// --- GraphicsMan_DrawIndexedTriangles (0x00369cf8). -------------------------------------------

/// `void GraphicsMan_DrawIndexedTriangles(GraphicsMan* this, int numTris, ...)` (0x369cf8):
/// draw `numTris` indexed triangles, each as a 3-vertex strip through the manager's
/// `RenderTriStrip` (vtable `+0x238`/`+0x23c`, `(3, verts, 0)`). Each corner is the indexed
/// position plus `*offset` (w = 1), the colour halved and truncated to integers, and the texture
/// coordinate `(u, v)` from `uv`, or `(0, 0)` with an untextured vertex. The three 0x30-byte
/// corners are built in lent guest memory.
pub fn graphics_man_draw_indexed_triangles(
    c: &mut Cpu,
    this_full: u64,
    num_tris: u64,
    indices: u64,
    positions: u64,
    uv: u64,
    colours: u64,
    offset: u64,
) -> R<()> {
    let this = this_full as u32;
    let positions = positions as u32;
    let colours = colours as u32;
    let offset = offset as u32;
    let uv_lo = uv as u32;
    let textured = uv != 0;
    let mut idx = indices as u32;

    if (num_tris as i64) <= 0 {
        return Ok(());
    }
    lend(c, DRAW_VERTICES_BYTES, |c, frame| {
        let one = FpuF32(0x3f80_0000);
        let half = FpuF32(0x3f00_0000);
        for i in 0..DRAW_VERTICES {
            let q_at = frame
                .wrapping_add(DRAW_VERTEX_SIZE.wrapping_mul(i))
                .wrapping_add(DRAW_VERTEX_Q);
            wr32(c, q_at, one.0);
        }
        let mut completed: u64 = 0;
        let mut off_x = FpuF32(rd32(c, offset));
        loop {
            let off_y = FpuF32(rd32(c, offset.wrapping_add(4)));
            let off_z = FpuF32(rd32(c, offset.wrapping_add(8)));
            for corner in 0..DRAW_VERTICES {
                let k = c.bus.read8(idx.wrapping_add(corner)) as u32;
                let pos = positions.wrapping_add(k.wrapping_mul(DRAW_POS_STRIDE));
                let col = colours.wrapping_add(k.wrapping_mul(DRAW_COLOUR_STRIDE));
                let v = frame.wrapping_add(DRAW_VERTEX_SIZE.wrapping_mul(corner));

                let px = FpuF32(rd32(c, pos)) + off_x;
                let py = FpuF32(rd32(c, pos.wrapping_add(4))) + off_y;
                let pz = FpuF32(rd32(c, pos.wrapping_add(8))) + off_z;
                let a = (FpuF32(rd32(c, col)) * half).to_i32() as u32;
                let r = (FpuF32(rd32(c, col.wrapping_add(4))) * half).to_i32() as u32;
                let g = (FpuF32(rd32(c, col.wrapping_add(8))) * half).to_i32() as u32;
                let b = (FpuF32(rd32(c, col.wrapping_add(0xc))) * half).to_i32() as u32;

                wr32(c, v.wrapping_add(DRAW_VERTEX_C3), a);
                wr32(c, v.wrapping_add(DRAW_VERTEX_C0), r);
                wr32(c, v.wrapping_add(DRAW_VERTEX_C1), g);
                wr32(c, v.wrapping_add(DRAW_VERTEX_C2), b);
                wr32(c, v.wrapping_add(DRAW_VERTEX_POS), px.0);
                wr32(c, v.wrapping_add(DRAW_VERTEX_POS + 4), py.0);
                wr32(c, v.wrapping_add(DRAW_VERTEX_POS + 8), pz.0);
                wr32(c, v.wrapping_add(DRAW_VERTEX_POS + 0xc), one.0);

                if textured {
                    let uv_at = uv_lo.wrapping_add(k.wrapping_mul(DRAW_UV_STRIDE));
                    let s = rd32(c, uv_at);
                    let t = rd32(c, uv_at.wrapping_add(4));
                    wr32(c, v.wrapping_add(DRAW_VERTEX_S), s);
                    wr32(c, v.wrapping_add(DRAW_VERTEX_T), t);
                } else {
                    wr32(c, v.wrapping_add(DRAW_VERTEX_S), 0);
                    wr32(c, v.wrapping_add(DRAW_VERTEX_T), 0);
                    wr32(c, v.wrapping_add(DRAW_VERTEX_Q), one.0);
                }
            }
            let vt = c.lw(this.wrapping_add(DRAW_VTABLE_PTR)) as u32;
            let delta = c.lh(vt.wrapping_add(DRAW_SLOT_DELTA)) as u32;
            let target = c.lw(vt.wrapping_add(DRAW_SLOT_FN)) as u32;
            let a0 = sx(this.wrapping_add(delta));
            let a2 = sx(frame);
            call_full(
                c,
                target,
                [a0 as u64, DRAW_TRI_VERTS, a2 as u64, 0, 0, 0, 0, 0],
            )?;
            idx = idx.wrapping_add(DRAW_INDEX_STEP);
            completed = sx(completed.wrapping_add(1) as u32);
            if !((completed as i64) < (num_tris as i64)) {
                break;
            }
            off_x = FpuF32(rd32(c, offset));
        }
        Ok(())
    })
}

// --- GraphicsMan_EmptyHook (0x00369ff0). ------------------------------------------------------

/// `void GraphicsMan_EmptyHook(void)` (0x369ff0): a hook that does nothing.
pub fn graphics_man_empty_hook() {}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_emitter_randomize_desc_seeds(c: &mut Cpu) {
    adapt(c, e_emitter_randomize_desc_seeds)
}

fn e_emitter_randomize_desc_seeds(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(emitter_randomize_desc_seeds(c, a.d(0))?))
}

fn a_emitter_init_descriptor(c: &mut Cpu) {
    adapt(c, e_emitter_init_descriptor)
}

fn e_emitter_init_descriptor(c: &mut Cpu, a: &Args) -> Done {
    emitter_init_descriptor(c, a.w(0), a.w(1), a.w(2), a.w(3), a.f(0), a.f(1), a.f(2));
    Ok(Out::VOID)
}

fn a_emitter_set_desc_velocity_curve(c: &mut Cpu) {
    adapt(c, e_emitter_set_desc_velocity_curve)
}

fn e_emitter_set_desc_velocity_curve(c: &mut Cpu, a: &Args) -> Done {
    emitter_set_desc_velocity_curve(c, a.w(0), a.w(1), a.w(2), a.w(3), a.w(4), a.f(0));
    Ok(Out::VOID)
}

fn a_emitter_setup(c: &mut Cpu) {
    adapt(c, e_emitter_setup)
}

fn e_emitter_setup(c: &mut Cpu, a: &Args) -> Done {
    emitter_setup(c, a.d(0), a.d(1), a.d(2))?;
    Ok(Out::VOID)
}

fn a_morton_spread8(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = morton_spread8(arg(c, 0));
    c.g[V0][0] = sx(v);
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

fn a_emitter_ctor(c: &mut Cpu) {
    adapt(c, e_emitter_ctor)
}

fn e_emitter_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(emitter_ctor(c, a.d(0))?))
}

fn a_dynamic_emitter_ctor(c: &mut Cpu) {
    adapt(c, e_dynamic_emitter_ctor)
}

fn e_dynamic_emitter_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(dynamic_emitter_ctor(c, a.d(0))?))
}

fn a_ps2_graphics_man_alloc_blended_matrix_history(c: &mut Cpu) {
    adapt(c, e_ps2_graphics_man_alloc_blended_matrix_history)
}

fn e_ps2_graphics_man_alloc_blended_matrix_history(c: &mut Cpu, a: &Args) -> Done {
    ps2_graphics_man_alloc_blended_matrix_history(c, a.d(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_deferred_delete_flush_all(c: &mut Cpu) {
    adapt(c, e_deferred_delete_flush_all)
}

fn e_deferred_delete_flush_all(c: &mut Cpu, _: &Args) -> Done {
    deferred_delete_flush_all(c)?;
    Ok(Out::VOID)
}

fn a_graphics_man_draw_indexed_triangles(c: &mut Cpu) {
    adapt(c, e_graphics_man_draw_indexed_triangles)
}

fn e_graphics_man_draw_indexed_triangles(c: &mut Cpu, a: &Args) -> Done {
    graphics_man_draw_indexed_triangles(c, a.d(0), a.d(1), a.d(3), a.d(4), a.d(5), a.d(6), a.d(7))?;
    Ok(Out::VOID)
}

fn a_graphics_man_empty_hook(c: &mut Cpu) {
    let ra = c.g[RA][0];
    graphics_man_empty_hook();
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

/// The replacements of this unit: (address, adapter, name).
/// PS2GraphicsMan_AllocBlendedMatrixHistory called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_ps2_graphics_man_alloc_blended_matrix_history(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003698e0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_ps2_graphics_man_alloc_blended_matrix_history)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            0,
            0,
            0,
            0,
            0,
            0,
        ],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = ps2_graphics_man_alloc_blended_matrix_history(
            c,
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
        );
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// DeferredDelete_FlushAll called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_deferred_delete_flush_all(c: &mut Cpu) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0036a290;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_deferred_delete_flush_all)
    {
        return ssx3_game_base::call::gcall(c, AT, []);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [0, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = deferred_delete_flush_all(c);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Morton_Spread8 called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_morton_spread8(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0036a3b0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_morton_spread8)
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
        let v = morton_spread8(x0);
        c.g[V0][0] = sx(v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// GraphicsMan_EmptyHook called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_graphics_man_empty_hook(c: &mut Cpu) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00369ff0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_graphics_man_empty_hook)
    {
        return ssx3_game_base::call::gcall(c, AT, []);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [0, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        graphics_man_empty_hook();
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0036_ccb8,
        a_emitter_randomize_desc_seeds,
        "Emitter_RandomizeDescSeeds",
    ),
    (
        0x0036_cbf8,
        a_emitter_init_descriptor,
        "Emitter_InitDescriptor",
    ),
    (
        0x0036_d318,
        a_emitter_set_desc_velocity_curve,
        "Emitter_SetDescVelocityCurve",
    ),
    (0x0037_05e0, a_emitter_setup, "Emitter_Setup"),
    (0x0036_a3b0, a_morton_spread8, "Morton_Spread8"),
    (0x0037_0018, a_emitter_ctor, "Emitter_ctor"),
    (0x0037_0b60, a_dynamic_emitter_ctor, "DynamicEmitter_ctor"),
    (
        0x0036_98e0,
        a_ps2_graphics_man_alloc_blended_matrix_history,
        "PS2GraphicsMan_AllocBlendedMatrixHistory",
    ),
    (
        0x0036_a290,
        a_deferred_delete_flush_all,
        "DeferredDelete_FlushAll",
    ),
    (
        0x0036_9cf8,
        a_graphics_man_draw_indexed_triangles,
        "GraphicsMan_DrawIndexedTriangles",
    ),
    (
        0x0036_9ff0,
        a_graphics_man_empty_hook,
        "GraphicsMan_EmptyHook",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng, fill};
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, T1, T2, T3, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n25/gates.tsv` row `graphicsman_4`).
    const GATE: u32 = DATA + 0x37d0;
    const MAGIC: u32 = 0x5e25_000e;

    /// This module's fixture range: `DATA + 0xa4_0000 .. DATA + 0xa8_0000`.
    const RESULT: u32 = DATA + 0xa4_0000;
    const BASE: u32 = DATA + 0xa4_0000;

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write64(RESULT, 0);
        c.bus.write32(GATE, MAGIC);
        // Zero the stack area the old frames use so the two sides read the same untouched bytes.
        let sp = c.g[ssx3_ee_rt::cpu::reg::SP][0] as u32;
        for a in (sp.wrapping_sub(0x400)..sp).step_by(4) {
            c.bus.write32(a, 0);
        }
        r
    }

    fn full64(r: &mut Rng) -> u64 {
        ((r.next_u32() as u64) << 32) | r.next_u32() as u64
    }

    fn hi_word(r: &mut Rng, seed: u32) -> u64 {
        (match seed % 4 {
            0 => 0u64,
            1 => 0xdead_beef_0000_0000,
            2 => 0xffff_ffff_0000_0000,
            _ => full64(r) & 0xffff_ffff_0000_0000,
        }) as u64
    }

    macro_rules! pair {
        ($new:ident, $adm:ident) => {
            fn $new(c: &mut Cpu) {
                $adm(c);
                c.bus.write64(RESULT, c.g[V0][0]);
            }
        };
    }

    // --- Emitter_RandomizeDescSeeds (0x0036ccb8). ---------------------------------------------
    // Straight line, no branches; nine Rand_NextMain draws with random state at 0x4ff018 and
    // random incoming f20 (restored by the old body); the masked last result is compared via v0.

    pair!(new_randomize_desc_seeds, a_emitter_randomize_desc_seeds);

    #[test]
    fn emitter_randomize_desc_seeds_boundary() {
        const ENTRY: u32 = 0x0036_ccb8;
        const DESC: u32 = BASE + 0x1000;
        fakes::boundary(new_randomize_desc_seeds, 64, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY);
            fill(c, &mut r, DESC, 0x70 / 4);
            fill(c, &mut r, 0x004f_f018, 6);
            c.f[20] = r.edge_f32();
            c.g[A0][0] = hi_word(&mut r, seed) | DESC as u64;
        });
    }

    // --- Emitter_InitDescriptor (0x0036cbf8). -------------------------------------------------
    // Leaf, straight line: width/height raw stores (zero, negative and random), FPU u-step and
    // v-span, VU0 velocity divided twice by scale, `1/height`, default GS state quad, uv scale;
    // velocity aliasing the descriptor on some seeds exercises the early descriptor stores.

    fn new_init_descriptor(c: &mut Cpu) {
        a_emitter_init_descriptor(c);
    }

    #[test]
    fn emitter_init_descriptor_boundary() {
        const ENTRY: u32 = 0x0036_cbf8;
        const DESC: u32 = BASE + 0x2000;
        const VELOCITY: u32 = BASE + 0x2100;
        fakes::boundary_mapped(
            new_init_descriptor,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                fill(c, &mut r, DESC, 0x160 / 4);
                fill(c, &mut r, 0x004f_f120, 4);
                fill(c, &mut r, VELOCITY, 4);
                let dim = |r: &mut Rng| match seed % 5 {
                    0 => 0,
                    1 => 0x8000_0000,
                    2 => 0xffff_ffff,
                    _ => r.next_u32() % 64 + 1,
                };
                let width = dim(&mut r);
                let height = dim(&mut r);
                c.g[A0][0] = hi_word(&mut r, seed) | DESC as u64;
                c.g[A1][0] = hi_word(&mut r, seed / 2) | width as u64;
                c.g[A2][0] = hi_word(&mut r, seed / 3) | height as u64;
                c.g[A3][0] = if seed % 7 == 0 {
                    hi_word(&mut r, seed) | DESC as u64
                } else {
                    hi_word(&mut r, seed) | VELOCITY as u64
                };
                for f in [12usize, 13, 14] {
                    c.f[f] = if seed % 3 == 0 {
                        r.edge_f32()
                    } else {
                        r.f32(10.0)
                    };
                }
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- Emitter_SetDescVelocityCurve (0x0036d318). -------------------------------------------
    // Leaf: VU0 add/scale/sub base, VU0 sub and reciprocal rate (`t*lifetime` in FPU), control
    // point stores; random vectors, edge floats, zero lifetime/t; aliases where `a` points at the
    // base field and where `c`/`d` point at the base/rate fields exercise the store/read order.

    fn new_velocity_curve(c: &mut Cpu) {
        a_emitter_set_desc_velocity_curve(c);
    }

    #[test]
    fn emitter_set_desc_velocity_curve_boundary() {
        const ENTRY: u32 = 0x0036_d318;
        const DESC: u32 = BASE + 0x3000;
        const VECS: u32 = BASE + 0x3100;
        fakes::boundary_mapped(
            new_velocity_curve,
            96,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                fill(c, &mut r, DESC, 0x140 / 4);
                for i in 0..16u32 {
                    let v = if seed % 5 == 0 {
                        r.edge_f32()
                    } else {
                        r.f32(100.0)
                    };
                    c.bus.write32(VECS.wrapping_add(4 * i), v);
                }
                c.bus.write32(
                    DESC.wrapping_add(EMITTER_LIFETIME),
                    match seed % 7 {
                        0 => 0,
                        1 => r.edge_f32(),
                        _ => r.f32(10.0),
                    },
                );
                c.f[12] = if seed % 11 == 0 { 0 } else { r.f32(4.0) };
                let ptr = |id: u32| -> u32 {
                    match (seed / 8, id) {
                        (0, 0) => DESC.wrapping_add(EMITTER_CURVE_BASE),
                        (1, 2) => DESC.wrapping_add(EMITTER_CURVE_BASE),
                        (1, 3) => DESC.wrapping_add(EMITTER_CURVE_RATE),
                        (2, 3) => DESC.wrapping_add(EMITTER_CURVE_C),
                        _ => VECS.wrapping_add(0x10 * id),
                    }
                };
                c.g[A0][0] = hi_word(&mut r, seed) | DESC as u64;
                c.g[A1][0] = hi_word(&mut r, seed / 2) | ptr(0) as u64;
                c.g[A2][0] = hi_word(&mut r, seed / 3) | ptr(1) as u64;
                c.g[A3][0] = hi_word(&mut r, seed / 4) | ptr(2) as u64;
                c.g[T0][0] = hi_word(&mut r, seed / 5) | ptr(3) as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- Emitter_Setup (0x003705e0). ----------------------------------------------------------
    // Branches: start < 0 vs >= 0 (span and InitDescriptor x), start >= 0 vs < 0 for the second
    // select (0 <= start compare), grid/def floats including edge values, random descriptor
    // state and matrix; real generated InitDescriptor/BuildDescriptor run on both sides.

    #[test]
    fn emitter_setup_boundary() {
        const ENTRY: u32 = 0x0037_05e0;
        const EMITTER: u32 = BASE + 0x4000;
        const DEF: u32 = BASE + 0x5000;
        const MATRIX: u32 = BASE + 0x6000;
        const RAND_STATE: u32 = 0x0050_0000 - 0xfe8;
        fakes::boundary_mapped(
            new_setup,
            72,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                for i in 0..0x190 / 4 {
                    c.bus.write32(EMITTER + 4 * i, r.f32(50.0));
                }
                for i in 0..0xd8 / 4 {
                    c.bus.write32(DEF + 4 * i, r.f32(20.0));
                }
                fill(c, &mut r, 0x004f_f120, 4);
                c.bus.write32(DEF, r.next_u32() % 8 + 1);
                c.bus.write32(DEF + 4, r.next_u32() % 8 + 1);
                let start = match seed % 4 {
                    0 => 0.0f32.to_bits(),
                    1 => r.f32(5.0) | 0x8000_0000,
                    _ => r.f32(5.0) & 0x7fff_ffff,
                };
                c.bus.write32(DEF + DEF_START, start);
                c.bus.write32(DEF + DEF_FADE_IN, r.f32(2.0));
                c.bus.write32(DEF + DEF_FADE, r.f32(3.0));
                c.bus.write32(DEF + DEF_Y, r.f32(4.0));
                c.bus.write32(DEF + DEF_SCALE, r.f32(2.0));
                for i in 0..0x10 {
                    c.bus.write32(MATRIX + 4 * i, r.f32(4.0));
                }
                if seed % 5 != 0 {
                    c.bus.write32(DEF + DEF_SCALE, 1.5f32.to_bits());
                    c.bus
                        .write32(EMITTER + PARTICLE_IN_STATIC + EMD_SCALE, 0.25f32.to_bits());
                }
                for i in 0..6 {
                    c.bus.write32(RAND_STATE + 4 * i, r.next_u32());
                }
                let gp_base = (GAME_GP as i32 - 0x2868) as u32;
                for i in 0..24 {
                    c.bus.write32(gp_base + 4 * i, r.f32(10.0));
                }
                c.g[A0][0] = hi_word(&mut r, seed) | EMITTER as u64;
                c.g[A1][0] = hi_word(&mut r, seed / 2) | MATRIX as u64;
                c.g[A2][0] = hi_word(&mut r, seed / 3) | DEF as u64;
            },
            |c, r| {
                if r[0] == 0x0037_0058 {
                    // BuildDescriptor takes four words and time in f12.
                    fakes::Map::As([r[0], r[1], r[2], r[3], r[4], r[5], 0])
                } else {
                    fakes::kernel_map(c, r)
                }
            },
            &[],
        );
    }

    fn new_setup(c: &mut Cpu) {
        a_emitter_setup(c);
    }

    // --- Morton_Spread8 (0x0036a3b0). ---------------------------------------------------------
    // Leaf, no branches; random full 64-bit incoming a0 (only low 8 bits used); v0 compared.

    pair!(new_morton_spread8, a_morton_spread8);

    #[test]
    fn morton_spread8_boundary() {
        const ENTRY: u32 = 0x0036_a3b0;
        fakes::boundary_mapped(
            new_morton_spread8,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                c.g[A0][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- Emitter_ctor (0x00370018). -----------------------------------------------------------
    // Straight line: vtable store, base constructor call at self+0x10, two zero stores; whole
    // incoming self (including high bits) returned.

    pair!(new_emitter_ctor, a_emitter_ctor);

    #[test]
    fn emitter_ctor_boundary() {
        const ENTRY: u32 = 0x0037_0018;
        const EMITTER: u32 = BASE + 0x7000;
        fakes::boundary(new_emitter_ctor, 48, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY);
            fill(c, &mut r, EMITTER, 0x190 / 4);
            c.g[A0][0] = hi_word(&mut r, seed) | EMITTER as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- DynamicEmitter_ctor (0x00370b60). ----------------------------------------------------
    // Straight line plus the two-iteration id loop (both id halfwords set to -1) and the real
    // generated memset of the 0x10-byte block at self+0x1e4; whole incoming self returned.

    pair!(new_dynamic_emitter_ctor, a_dynamic_emitter_ctor);

    #[test]
    fn dynamic_emitter_ctor_boundary() {
        const ENTRY: u32 = 0x0037_0b60;
        const EMITTER: u32 = BASE + 0x8000;
        fakes::boundary_mapped(
            new_dynamic_emitter_ctor,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                fill(c, &mut r, EMITTER, 0x220 / 4);
                c.g[A0][0] = hi_word(&mut r, seed) | EMITTER as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            ctor_map,
            &[],
        );
    }

    /// The typed constructor clears the draw bits itself: the old body's `memset` of the block is
    /// not compared (its clear is applied here, so the RAM is compared).
    fn ctor_map(c: &mut Cpu, r: &[u64; 7]) -> fakes::Map {
        if r[0] as u32 == MEMSET_416210 {
            let dst = r[1] as u32;
            assert_eq!(r[2] as u32, 0);
            assert_eq!(r[3] as u32, DYNAMIC_EMITTER_BLOCK_LEN);
            for i in 0..DYNAMIC_EMITTER_BLOCK_LEN {
                c.bus.write8(dst.wrapping_add(i), 0);
            }
            return fakes::Map::Drop(sx(dst));
        }
        fakes::kernel_map(c, r)
    }

    // --- PS2GraphicsMan_AllocBlendedMatrixHistory (0x003698e0). -------------------------------
    // Branches: fresh allocation (history null: 512 pointer writes) vs existing history;
    // nBlend <= 0 vs > 0 scan; match found at entry i with entry count <= 0 vs 1..3 bone copies;
    // no match append with m->count <= 0 vs 1..3 4-byte copies (including unaligned weights
    // pointer aliases); nBlend increment. Gated fakes at the real operator_new and
    // MatchBlendedMatrix entries answer from fixture words and journal Match's t0 lane.

    const ALLOC_PTR: u32 = BASE + 0x3_8000;
    const ALLOC_BUF: u32 = BASE + 0x0_8000;
    const SCRIPT: u32 = BASE + 0x0_4000;
    const SCRIPT_IDX: u32 = BASE + 0x0_4100;
    const MATCH_LOG: u32 = BASE + 0x0_4200;
    const MATCH_T0: u32 = BASE + 0x0_4400;
    const SELF: u32 = BASE + 0x0_0100;
    const M: u32 = BASE + 0x0_0200;
    const HISTORY: u32 = BASE + 0x0_1000;
    const HISTORY_WEIGHTS: u32 = BASE + 0x0_2000;
    const M_WEIGHTS: u32 = BASE + 0x0_3000;

    fn fake_operator_new(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let ptr = c.bus.read32(ALLOC_PTR);
        c.g[V0][0] = sx(ptr) as u64;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_match_blended_matrix(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let idx = c.bus.read32(SCRIPT_IDX);
        let answer = c.bus.read32(SCRIPT.wrapping_add(4 * idx));
        c.bus.write32(SCRIPT_IDX, idx.wrapping_add(1));
        let log = MATCH_LOG.wrapping_add(0x20 * idx);
        let a0 = c.g[A0][0];
        let a1 = c.g[A1][0];
        let a2 = c.g[A2][0];
        let a3 = c.g[A3][0] as u32;
        let t0 = c.g[T0][0] as u32;
        c.bus.write64(log, a0);
        c.bus.write64(log + 8, a1);
        c.bus.write64(log + 0x10, a2);
        c.bus.write32(log + 0x18, a3);
        c.bus.write32(MATCH_T0.wrapping_add(4 * idx), t0);
        c.g[V0][0] = sx(answer) as u64;
        c.pc = c.g[RA][0] as u32;
    }

    fn install_alloc_fakes() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(0x0031_7e30, fake_operator_new);
            hook(0x0036_9a78, fake_match_blended_matrix);
        });
    }

    fn new_alloc_history(c: &mut Cpu) {
        a_ps2_graphics_man_alloc_blended_matrix_history(c);
    }

    #[test]
    fn ps2_graphics_man_alloc_blended_matrix_history_boundary() {
        const ENTRY: u32 = 0x0036_98e0;
        fakes::boundary(new_alloc_history, 96, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY);
            install_alloc_fakes();
            fill(c, &mut r, SELF, 0x40 / 4);
            fill(c, &mut r, M, 0x40 / 4);
            fill(c, &mut r, HISTORY, 0x100 / 4);
            fill(c, &mut r, HISTORY_WEIGHTS, 0x400 / 4);
            fill(c, &mut r, M_WEIGHTS, 0x100 / 4);
            fill(c, &mut r, ALLOC_BUF, 0x3000 / 4);
            c.bus.write32(ALLOC_PTR, ALLOC_BUF);
            for i in 0..8u32 {
                c.bus.write32(SCRIPT.wrapping_add(4 * i), 0);
            }
            c.bus.write32(SCRIPT_IDX, 0);
            c.bus.write32(MATCH_T0, 0);

            let fresh = seed % 5 == 0;
            let n_blend = if fresh { 0 } else { (seed / 5) % 5 + 1 };
            c.bus.write32(
                SELF.wrapping_add(PS2GM_BLEND_HISTORY),
                if fresh { 0 } else { HISTORY },
            );
            c.bus.write32(SELF.wrapping_add(PS2GM_BLEND_COUNT), n_blend);

            // Every existing entry has a valid weights block; one of them may carry the match.
            let match_at = if !fresh && seed % 3 != 0 && n_blend > 0 {
                let at = (seed / 7) % n_blend;
                c.bus.write32(SCRIPT.wrapping_add(4 * at), 1);
                at
            } else {
                u32::MAX
            };
            for i in 0..n_blend + 1 {
                let e = HISTORY.wrapping_add(BLEND_ENTRY_SIZE * i);
                let w = HISTORY_WEIGHTS.wrapping_add(0x40 * i);
                let count = if i == match_at {
                    if seed % 7 == 0 {
                        0
                    } else {
                        1 + seed as u32 % 3
                    }
                } else {
                    r.next_u32() % 4
                };
                c.bus.write32(e.wrapping_add(BLEND_ENTRY_COUNT), count);
                let dst_weights = if match_at == u32::MAX && seed % 9 == 0 {
                    w.wrapping_add(1)
                } else {
                    w
                };
                c.bus
                    .write32(e.wrapping_add(BLEND_ENTRY_WEIGHTS), dst_weights);
                for k in 0..3u32 {
                    c.bus.write32(w.wrapping_add(4 * k), r.next_u32() & 0xffff);
                }
            }
            let m_count = (seed / 2) % 4;
            c.bus.write32(M.wrapping_add(BLEND_ENTRY_COUNT), m_count);
            let mw = if match_at == u32::MAX && seed % 2 == 1 {
                M_WEIGHTS.wrapping_add(1)
            } else {
                M_WEIGHTS
            };
            c.bus.write32(M.wrapping_add(BLEND_ENTRY_WEIGHTS), mw);
            c.g[A0][0] = hi_word(&mut r, seed) | SELF as u64;
            c.g[A1][0] = hi_word(&mut r, seed / 2) | M as u64;
        });
    }

    // --- DeferredDelete_FlushAll (0x0036a290). ------------------------------------------------
    // Four calls to DeferredDelete_AdvanceFrame on a random bucket index -6..5 (both C remainder
    // forms) with empty buckets; the real generated AdvanceFrame runs on both sides.

    fn new_flush_all(c: &mut Cpu) {
        a_deferred_delete_flush_all(c);
    }

    #[test]
    fn deferred_delete_flush_all_boundary() {
        const ENTRY: u32 = 0x0036_a290;
        fakes::boundary(new_flush_all, 48, &|c, seed| {
            let _ = prepare(c, seed, ENTRY);
            c.g[ssx3_ee_rt::cpu::reg::GP][0] = sx(GAME_GP);
            let index = (seed % 12) as i32 - 6;
            c.bus.write32(GAME_GP.wrapping_add(DD_INDEX), index as u32);
            for k in 0..DD_BUCKET_SLOTS {
                c.bus.write32(DD_BUCKETS.wrapping_add(4 * k), 0);
            }
        });
    }

    // --- GraphicsMan_DrawIndexedTriangles (0x00369cf8). ---------------------------------------
    // Branches: uv null vs textured (whole 64-bit uv including high-bit-only pointers), numTris
    // <= 0 (zero, -1, negative high word) vs 1..4 triangles; three corners each with index
    // bytes 0..7; vtable delta edge values; virtual call target fake journals every 0x90-byte
    // vertex buffer and can unwind the call on chosen seeds.

    const DRAW_JOURNAL: u32 = BASE + 0x3_0000;
    const DRAW_JCOUNT: u32 = BASE + 0x3_1000;
    const DRAW_UNWIND: u32 = BASE + 0x3_1004;
    const DRAW_VTABLE: u32 = BASE + 0x1_0000;
    const DRAW_MANAGER: u32 = BASE + 0x2_0000;
    const DRAW_INDICES: u32 = BASE + 0x2_2000;
    const DRAW_POSITIONS: u32 = BASE + 0x2_2100;
    const DRAW_UV: u32 = BASE + 0x2_2200;
    const DRAW_COLOURS: u32 = BASE + 0x2_2300;
    const DRAW_OFFSET: u32 = BASE + 0x2_2400;

    fn fake_draw_tri_strip(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let verts = c.g[A2][0] as u32;
        let n = c.bus.read32(DRAW_JCOUNT);
        let out = DRAW_JOURNAL.wrapping_add(n.wrapping_mul(0x90));
        for i in 0..0x90u32 {
            let b = c.bus.read8(verts.wrapping_add(i));
            c.bus.write8(out.wrapping_add(i), b);
        }
        c.bus.write32(DRAW_JCOUNT, n.wrapping_add(1));
        // Mutate the offset after the first draw so the caller's reload order is compared too.
        c.bus.write32(DRAW_OFFSET, 0x3f80_0000);
        c.bus.write32(DRAW_OFFSET + 4, 0x4000_0000);
        c.bus.write32(DRAW_OFFSET + 8, 0x4040_0000);
        c.pc = if c.bus.read32(DRAW_UNWIND) != 0 {
            0xdead_0000
        } else {
            c.g[RA][0] as u32
        };
    }

    fn install_draw_fake() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(0x0037_9860, fake_draw_tri_strip);
        });
    }

    fn new_draw_tris(c: &mut Cpu) {
        a_graphics_man_draw_indexed_triangles(c);
    }

    #[test]
    fn graphics_man_draw_indexed_triangles_boundary() {
        const ENTRY: u32 = 0x0036_9cf8;
        fakes::boundary(new_draw_tris, 96, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY);
            install_draw_fake();
            fill(c, &mut r, DRAW_MANAGER, 0x10e0 / 4);
            fill(c, &mut r, DRAW_VTABLE, 0x300 / 4);
            c.bus
                .write32(DRAW_MANAGER.wrapping_add(DRAW_VTABLE_PTR), DRAW_VTABLE);
            let delta: i16 = match seed % 6 {
                0 => 0,
                1 => 4,
                2 => -4,
                3 => 0x7ffc,
                4 => i16::MIN,
                _ => (r.next_u32() as i16) & !3,
            };
            c.bus
                .write16(DRAW_VTABLE.wrapping_add(DRAW_SLOT_DELTA), delta as u16);
            c.bus
                .write32(DRAW_VTABLE.wrapping_add(DRAW_SLOT_FN), 0x0037_9860);
            for i in 0..12u32 {
                c.bus
                    .write8(DRAW_INDICES.wrapping_add(i), (r.next_u32() % 8) as u8);
            }
            for i in 0..24u32 {
                let v = if seed % 5 == 0 {
                    r.edge_f32()
                } else {
                    r.f32(100.0)
                };
                c.bus.write32(DRAW_POSITIONS.wrapping_add(4 * i), v);
            }
            for i in 0..16u32 {
                let v = if seed % 4 == 0 {
                    r.edge_f32()
                } else {
                    r.f32(3.0)
                };
                c.bus.write32(DRAW_UV.wrapping_add(4 * i), v);
            }
            for i in 0..32u32 {
                let v = if seed % 3 == 0 {
                    r.edge_f32()
                } else {
                    r.f32(4.0)
                };
                c.bus.write32(DRAW_COLOURS.wrapping_add(4 * i), v);
            }
            for i in 0..3u32 {
                let v = if seed % 4 == 1 {
                    r.edge_f32()
                } else {
                    r.f32(8.0)
                };
                c.bus.write32(DRAW_OFFSET.wrapping_add(4 * i), v);
            }
            let uv = match seed % 5 {
                0 => 0u64,
                1 => hi_word(&mut r, seed / 3) | DRAW_UV as u64,
                2 => 0xdead_beef_0000_0000u64,
                _ => hi_word(&mut r, seed / 2) | DRAW_UV as u64,
            };
            c.bus.write32(DRAW_JCOUNT, 0);
            c.bus
                .write32(DRAW_UNWIND, if seed % 11 == 10 { 1 } else { 0 });
            for i in 0..0x600u32 {
                c.bus.write8(DRAW_JOURNAL.wrapping_add(i), 0);
            }
            let num_tris = match seed % 7 {
                0 => 0u64,
                1 => 0xffff_ffff_ffff_ffff,
                2 => 0xffff_ffff_0000_0001,
                3 => 1,
                4 => 2,
                5 => 3,
                _ => 4,
            };
            c.g[A0][0] = hi_word(&mut r, seed) | DRAW_MANAGER as u64;
            c.g[A1][0] = num_tris;
            c.g[A3][0] = hi_word(&mut r, seed / 2) | DRAW_INDICES as u64;
            c.g[T0][0] = hi_word(&mut r, seed / 3) | DRAW_POSITIONS as u64;
            c.g[T1][0] = uv;
            c.g[T2][0] = hi_word(&mut r, seed / 4) | DRAW_COLOURS as u64;
            c.g[T3][0] = hi_word(&mut r, seed / 5) | DRAW_OFFSET as u64;
        });
    }

    // --- GraphicsMan_EmptyHook (0x00369ff0). --------------------------------------------------
    // Leaf, straight line: no calls, no RAM writes; the wrapper checks the return pc is RA.

    fn new_empty_hook(c: &mut Cpu) {
        a_graphics_man_empty_hook(c);
        c.bus.write32(RESULT, c.pc);
    }

    #[test]
    fn graphics_man_empty_hook_boundary() {
        const ENTRY: u32 = 0x0036_9ff0;
        fakes::boundary_mapped(
            new_empty_hook,
            16,
            &|c, seed| {
                let _ = prepare(c, seed, ENTRY);
            },
            fakes::kernel_map,
            &[],
        );
    }
}
