//! `graphicsman_3` (render), native (`docs/plans/single-loop.md`, cluster n25, list
//! `list-n25-render-graphicsman-3`): the static emitter destructor, update, render-at, save and
//! descriptor builder; the dynamic emitter destructor; the particle descriptor step; the
//! deferred-delete bucket advance and the bloom-parameter reset.
//!
//! Emitter descriptors, render states, the deferred-delete buckets and the bloom parameters stay
//! in guest RAM at their original layouts, reached through the named offsets below. Calls into
//! code that is still register-level (including same-unit calls) stay `call_full` calls by
//! address with whole 64-bit argument lanes, so the call logs match the generated bodies'.
//!
//! Floats: `Emitter_Update` runs its FPU compares/arithmetic on [`FpuF32`] in the original
//! order; `Emitter_UpdateDescriptor` compares through [`FpuF32`] and runs the descriptor
//! position add through [`VuF32`] (publishing VF3..VF5 at the point the old inline VU code did);
//! `Emitter_BuildDescriptor` runs its scalar curve setup/time on [`FpuF32`] and its matrix,
//! vector and colour work on [`VuF32`] in the old `mula`/`madda`/`madd`/`add`/`sub`/`mul` order,
//! publishing the final VF6/VF7/VF8/VF12/ACC leftovers the old body left for readers after the
//! last legacy callee. `Emitter_Save` and `PS2GraphicsMan_ResetBloomParams` only move raw float
//! words.
//!
//! `Emitter_Render` (0x0037_08c0): the net matrix of the graphics manager's view call (slot 43,
//! `PS2GraphicsMan_GetWorldToClipMatrix`) is the owned value `model_view::world_to_clip_matrix_value`
//! (the typed side calls it directly when the slot holds that function, and falls back to the slot
//! through a lent frame buffer otherwise); the rows are stored into the old frame's `0x40`-byte buffer
//! only to lend it to the one cull call (slot 93) that takes a pointer. The render-state push, the
//! flag edits and the pop are plain reads and writes of the manager's render-state stack.
//! `Emitter_Load` (0x0037_0af8): the 12-byte record is read by the stream's `read` virtual into the
//! old frame's buffer (the stream's own ABI: the callee fills the caller's buffer) and its words are
//! moved into the emitter at once.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames/saved registers (apart from the
//! `0x20`/`0xf0` typed-filled scratch frames handed to one call each), stale argument registers
//! for callees that ignore them, incidental `v0`/FPU/GPR leftovers of void paths, VU0 MAC/status
//! flags, and event back-edge delivery timing in loops (native code charges no cycles, so the
//! 60 Hz boundary fixtures never make an event due). Kernel services: none.

use crate::abi::{arg, arg64, farg, ret};
use crate::call::{call_ptr, Unwound, JOB_RA};
use crate::events::{deliver_event_here, event_due};
use crate::ps2f::{vu0_scratch, FpuF32, Vec4, VuF32};
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const OPERATOR_DELETE: u32 = 0x0031_7e50;
const EMITTER_UPDATE_DESCRIPTOR: u32 = 0x0036_d428;
const EMITTER_ADVANCE_DESC_TIME: u32 = 0x0036_d3e8;
const VU0_RAND_NEXT: u32 = 0x0036_d400;
const EMITTER_RENDER: u32 = 0x0037_08c0;
const DYNAMIC_EMITTER_FREE_DATA: u32 = 0x0037_0cf8;

const EMITTER_SET_DESC_CURVE_A: u32 = 0x0036_ce00;
const EMITTER_SET_DESC_CURVE_B: u32 = 0x0036_ce28;
const EMITTER_RANDOMIZE_DESC_SEEDS: u32 = 0x0036_ccb8;
const EMITTER_RESET_DESC_ACCEL: u32 = 0x0036_d008;
const EMITTER_SET_DESC_VELOCITY_CURVE: u32 = 0x0036_d318;
const EMITTER_SET_DESC_TIME: u32 = 0x0036_d3d8;
const EMITTER_COMPUTE_DESC_BOUNDS: u32 = 0x0036_d500;
/// `PS2GraphicsMan_GetWorldToClipMatrix` (graphics vtable slot 43), typed in `model_view`.
const WORLD_TO_CLIP_MATRIX: u32 = 0x0039_53b8;

/// The graphics manager (`gp + 0x2a90`) and what `Emitter_Render` reads of it: its vtable, the
/// render-state stack top and the texture id table.
const GP_GRAPHICS_MAN: u32 = 0x2a90;
const GFX_VTABLE: u32 = 0x10d8;
const GFX_TOP: u32 = 0xe84;
const GFX_TEX_IDS: u32 = 0xf50;
/// Vtable slots (`{ i16 delta; i16; u32 fn }`): 43 view matrix, 82 draw, 93 cull.
const SLOT_VIEW_MATRIX: u32 = 0x158;
const SLOT_DRAW: u32 = 0x290;
const SLOT_CULL: u32 = 0x2e8;
/// A render state (`0x14` bytes): flags A at +4, flags B at +8, the texture halfword at +0x10.
const RS_SIZE: u32 = 0x14;
const RS_FLAGS_A: u32 = 0x04;
const RS_FLAGS_B: u32 = 0x08;
const RS_TEX: u32 = 0x10;
/// `D_0044B420`: the render layer of each emitter kind.
const EMITTER_LAYERS: u32 = 0x0044_b420;
const EMITTER_BASE_TEX: u32 = 0x4;
const EMITTER_KIND: u32 = 0x8;
const EMITTER_CULL_A: u32 = 0x160;
const EMITTER_CULL_B: u32 = 0x170;
/// The stream's `read(buf, len)` virtual (`{ delta, fn }` at `vt+0x10`).
const STREAM_READ: u32 = 0x10;

// --- Guest data and object layouts. ------------------------------------------------------------

/// `Emitter` and `EmitterDesc` fields.
const EMITTER_VTABLE: u32 = 0x18c;
const EMITTER_VTABLE_VALUE: u32 = 0x0049_3160;
const EMITTER_LIFE: u32 = 0x0;
const EMITTER_STARTED: u32 = 0xc;
const EMITTER_DESC: u32 = 0x10;
const EMITTER_LIMIT: u32 = 0x180;
const EMITTER_PROGRESS: u32 = 0x184;
const EMITTER_RATE: u32 = 0x188;

const DYNAMIC_EMITTER_VTABLE: u32 = 0x1f8;
const DYNAMIC_EMITTER_VTABLE_VALUE: u32 = 0x0049_3118;

/// `cAppMan` timer frequency at `+0x10`, reached through `gp + 0x2a74`.
const GP_CLOCK: u32 = 0x2a74;
const CLOCK_TIMER_HZ: u32 = 0x10;

/// `EmitterDesc` fields used by `Emitter_UpdateDescriptor`.
const ED_COUNT: u32 = 0x00;
const ED_TIME: u32 = 0x08;
const ED_INTERVAL: u32 = 0x0c;
const ED_POS: u32 = 0xb0;
const ED_POS_STEP: u32 = 0xe0;
const ED_EVENT_HEAD: u32 = 0x0036_d468;

/// The nine per-emission random seed fields re-rolled by `Vu0_RandNext`.
const ED_RANDOM_FIELDS: [u32; 9] = [0x38, 0x3c, 0x40, 0x44, 0x48, 0x50, 0x54, 0x58, 0x5c];

/// Deferred-delete bucket index at `gp + 0x2a98` and the four bucket heads at `0x53ab40`
/// (`0x540000 - 0x54c0`).
const DD_INDEX: u32 = 0x2a98;
const DEFERRED_BUCKETS: u32 = 0x0053_ab40;
const DD_EVENT_HEAD: u32 = 0x0036_a240;

/// `PS2GraphicsMan` bloom parameter sets (`0x1c` bytes each, seven words) and defaults.
const BLOOM_PARAMS: u32 = 0x6cd4;
const BLOOM_PARAMS_SIZE: u32 = 0x1c;
const BLOOM_DEFAULTS_GP: [u32; 7] = [0x12e4, 0x12e8, 0x12ec, 0x12f0, 0x12f4, 0x1300, 0x1304];

/// `Emitter_Save`: rate, lifetime, count and the stream's write slot (`vt+8` delta, `vt+0xc`).
const EMS_RATE: u32 = 0x0;
const EMS_LIFE: u32 = 0x18;
const EMS_COUNT: u32 = 0xc;
const EMS_STREAM_WRITE: u32 = 0x8;

/// `Emitter_BuildDescriptor` parameter block (`EmitterParams`) and descriptor fields.
const BD_TIME_SIGN: u32 = 0x08;
const BD_LIFETIME: u32 = 0x0c;
const BD_CURVE_X: u32 = 0x10;
const BD_CURVE_START: u32 = 0x14;
const BD_CURVE_Z: u32 = 0x18;
const BD_CURVE_SPAN: u32 = 0x1c;
const BD_CURVE_Y: u32 = 0xcc;
const BD_POS: u32 = 0x24;
const BD_AXIS1: u32 = 0x30;
const BD_AXIS2: u32 = 0x3c;
const BD_VEL1: u32 = 0x48;
const BD_VEL2: u32 = 0x54;
const BD_VEL3: u32 = 0x60;
const BD_VEL4: u32 = 0x6c;
const BD_COLOR0: u32 = 0x84;
const BD_COLOR1: u32 = 0x94;
const BD_COLOR2: u32 = 0xa4;
const BD_COLOR3: u32 = 0xb4;

const BD_START_TIME: u32 = 0x38;
const BD_OUT_VEL1: u32 = 0x70;
const BD_OUT_VEL2: u32 = 0x80;
const BD_OUT_VEL3: u32 = 0x90;
const BD_OUT_VEL4: u32 = 0xa0;
const BD_OUT_POS: u32 = 0xb0;
const BD_OUT_AXIS1: u32 = 0xc0;
const BD_OUT_AXIS2: u32 = 0xd0;

const HALF_BITS: u32 = 0x3f00_0000;
const ONE_AND_HALF_BITS: u32 = 0x3fc0_0000;
const EIGHT_TIMES_16_BITS: u32 = 0x4300_0000;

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
fn rd_f32(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(c.bus.read32(a))
}

#[inline]
fn wr_f32(c: &mut Cpu, a: u32, v: FpuF32) {
    c.bus.write32(a, v.0);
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

/// Run `f` in a scratch frame of `bytes` bytes below `sp` (the old prologue/epilogue: restore on
/// success, leave lowered when the body unwinds).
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

type V4 = [VuF32; 4];
type M4 = [V4; 4];

fn rd_vec(c: &mut Cpu, a: u32) -> V4 {
    let q = c.bus.read128(a);
    [
        VuF32(q as u32),
        VuF32((q >> 32) as u32),
        VuF32((q >> 64) as u32),
        VuF32((q >> 96) as u32),
    ]
}

fn wr_vec(c: &mut Cpu, a: u32, v: V4) {
    let q =
        (v[0].0 as u128) | (v[1].0 as u128) << 32 | (v[2].0 as u128) << 64 | (v[3].0 as u128) << 96;
    c.bus.write128(a, q);
}

fn rd_mat(c: &mut Cpu, a: u32) -> M4 {
    [
        rd_vec(c, a),
        rd_vec(c, a.wrapping_add(0x10)),
        rd_vec(c, a.wrapping_add(0x20)),
        rd_vec(c, a.wrapping_add(0x30)),
    ]
}

fn as_vec4(v: V4) -> Vec4 {
    Vec4 {
        x: v[0],
        y: v[1],
        z: v[2],
        w: v[3],
    }
}

fn vadd(a: V4, b: V4) -> V4 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2], a[3] + b[3]]
}

fn vsub(a: V4, b: V4) -> V4 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2], a[3] - b[3]]
}

/// `vf_dest = vf_vec * vf_scalar` with the scalar broadcast from lane 0.
fn vscale(v: V4, scalar: VuF32) -> V4 {
    [v[0] * scalar, v[1] * scalar, v[2] * scalar, v[3] * scalar]
}

/// The old `mula`/`madda`/`madda`/`madd` matrix-vector product: returns the four-lane result
/// and the accumulator after the first three terms.
fn mat_vec(m: &M4, v: V4) -> (V4, V4) {
    let mut out = [VuF32::ZERO; 4];
    let mut acc = [VuF32::ZERO; 4];
    for l in 0..4 {
        let a0 = m[0][l] * v[0];
        let a1 = VuF32::madd(a0, m[1][l], v[1]);
        let a2 = VuF32::madd(a1, m[2][l], v[2]);
        acc[l] = a2;
        out[l] = VuF32::madd(a2, m[3][l], v[3]);
    }
    (out, acc)
}

// --- Emitter_dtor (0x370758). ------------------------------------------------------------------

/// `void Emitter_dtor(Emitter* this, int flags)` (0x0037_0758): install the emitter vtable at
/// `this+0x18c` and delete `this` when the incoming `flags` bit 0 is set.
pub fn emitter_dtor(c: &mut Cpu, this_full: u64, flags: u64) -> R<()> {
    let this = this_full as u32;
    c.sw(
        this.wrapping_add(EMITTER_VTABLE),
        EMITTER_VTABLE_VALUE as u64,
    );
    if flags & 1 != 0 {
        call_full(c, OPERATOR_DELETE, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
    }
    Ok(())
}

// --- Emitter_Update (0x370788). ----------------------------------------------------------------

/// `void Emitter_Update(Emitter* this, float dt)` (0x0037_0788): run the emitter countdown.
/// Remaining life zero returns; negative life restarts the descriptor through
/// `Emitter_UpdateDescriptor`; positive life advances the clock through
/// `Emitter_AdvanceDescTime` and subtracts one frame; then advance the progress accumulator by
/// `rate * dt` (closing to zero once the converted value reaches the integer limit) and mark
/// the emitter started.
pub fn emitter_update(c: &mut Cpu, this: u32, dt: FpuF32) -> R<()> {
    let life = rd_f32(c, this.wrapping_add(EMITTER_LIFE));
    if life.eq_s(FpuF32::ZERO) {
        return Ok(());
    }

    let gp = c.g[GP][0] as u32;
    let clock = rd32(c, gp.wrapping_add(GP_CLOCK));
    let hz = rd32(c, clock.wrapping_add(CLOCK_TIMER_HZ)) as i32;
    let frame_time = FpuF32::ONE.div(FpuF32::from_i32(hz));
    let desc = sx(this.wrapping_add(EMITTER_DESC));

    let rate;
    if life.lt(FpuF32::ZERO) {
        c.f[12] = frame_time.0;
        call_full(c, EMITTER_UPDATE_DESCRIPTOR, [desc, 0, 0, 0, 0, 0, 0, 0])?;
        rate = rd_f32(c, this.wrapping_add(EMITTER_RATE));
    } else {
        c.f[12] = frame_time.0;
        call_full(c, EMITTER_ADVANCE_DESC_TIME, [desc, 0, 0, 0, 0, 0, 0, 0])?;
        let gp = c.g[GP][0] as u32;
        let clock = rd32(c, gp.wrapping_add(GP_CLOCK));
        let hz = rd32(c, clock.wrapping_add(CLOCK_TIMER_HZ)) as i32;
        let inv = FpuF32::ONE.div(FpuF32::from_i32(hz));
        let current = rd_f32(c, this.wrapping_add(EMITTER_LIFE));
        let remaining = current - inv;
        let negative = remaining.lt(FpuF32::ZERO);
        wr_f32(c, this.wrapping_add(EMITTER_LIFE), remaining);
        if negative {
            wr_f32(c, this.wrapping_add(EMITTER_LIFE), FpuF32::ZERO);
        }
        rate = rd_f32(c, this.wrapping_add(EMITTER_RATE));
    }

    let progress = rd_f32(c, this.wrapping_add(EMITTER_PROGRESS));
    let delta = rate * dt;
    let next = progress + delta;
    let converted = next.to_i32();
    let limit = rd32(c, this.wrapping_add(EMITTER_LIMIT)) as i32;
    let running = converted < limit;
    if running {
        wr_f32(c, this.wrapping_add(EMITTER_PROGRESS), next);
    } else {
        c.sw(this.wrapping_add(EMITTER_PROGRESS), 0);
    }
    c.sw(this.wrapping_add(EMITTER_STARTED), 1);
    Ok(())
}

// --- Emitter_RenderAt (0x370888). --------------------------------------------------------------

/// `void Emitter_RenderAt(Emitter* this, sMPBox* box, sMPVec4* center)` (0x0037_0888): copy the
/// box's two quadwords into the descriptor at `+0x160`/`+0x170`, copy the centre vector into
/// `+0xc0`, and render through `Emitter_Render`.
pub fn emitter_render_at(c: &mut Cpu, this_full: u64, box_full: u64, center_full: u64) -> R<()> {
    let desc = this_full as u32;
    let bbox = box_full as u32;
    let center = center_full as u32;
    let q0 = c.bus.read128(bbox);
    c.bus.write128(desc.wrapping_add(0x160), q0);
    let q1 = c.bus.read128(bbox.wrapping_add(0x10));
    c.bus.write128(desc.wrapping_add(0x170), q1);
    let q2 = c.bus.read128(center);
    c.bus.write128(desc.wrapping_add(0xc0), q2);
    call_full(c, EMITTER_RENDER, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
    Ok(())
}

// --- DynamicEmitter_dtor (0x370C08). -----------------------------------------------------------

/// `void DynamicEmitter_dtor(DynamicEmitter* this, int flags)` (0x0037_0c08): install the
/// dynamic-emitter vtable at `this+0x1f8`, purge its data through
/// `DynamicEmitter_FreeData(this, 1)` and delete `this` when `flags` bit 0 is set.
pub fn dynamic_emitter_dtor(c: &mut Cpu, this_full: u64, flags: u64) -> R<()> {
    let this = this_full as u32;
    c.sw(
        this.wrapping_add(DYNAMIC_EMITTER_VTABLE),
        DYNAMIC_EMITTER_VTABLE_VALUE as u64,
    );
    call_full(
        c,
        DYNAMIC_EMITTER_FREE_DATA,
        [this_full, 1, 0, 0, 0, 0, 0, 0],
    )?;
    if flags & 1 != 0 {
        call_full(c, OPERATOR_DELETE, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
    }
    Ok(())
}

// --- Emitter_UpdateDescriptor (0x36D428). -----------------------------------------------------

fn descriptor_emission_due(c: &mut Cpu, d: u32) -> bool {
    let count = FpuF32::from_i32(rd32(c, d.wrapping_add(ED_COUNT)) as i32);
    let interval = FpuF32(rd32(c, d.wrapping_add(ED_INTERVAL)));
    let time = FpuF32(rd32(c, d.wrapping_add(ED_TIME)));
    let due_by = count * interval;
    due_by.lt(time)
}

/// `void Emitter_UpdateDescriptor(EmitterDesc* d, float dt)` (0x0036_d428): advance the
/// descriptor's clock with `Emitter_AdvanceDescTime`, then while `count * interval < time` store
/// the time minus one interval, add the position step through VU0 and re-roll the nine random
/// seeds with `Vu0_RandNext`.
pub fn emitter_update_descriptor(c: &mut Cpu, d_full: u64, dt: FpuF32) -> R<()> {
    let d = d_full as u32;
    c.f[12] = dt.0;
    call_full(c, EMITTER_ADVANCE_DESC_TIME, [d_full, 0, 0, 0, 0, 0, 0, 0])?;
    if !descriptor_emission_due(c, d) {
        return Ok(());
    }

    let time = FpuF32(rd32(c, d.wrapping_add(ED_TIME)));
    let interval = FpuF32(rd32(c, d.wrapping_add(ED_INTERVAL)));
    let mut next_time = time - interval;
    loop {
        wr_f32(c, d.wrapping_add(ED_TIME), next_time);

        let pos = rd_vec(c, d.wrapping_add(ED_POS));
        let step = rd_vec(c, d.wrapping_add(ED_POS_STEP));
        let sum = vadd(pos, step);
        vu0_scratch::set_vf(c, 3, 0b1111, as_vec4(pos));
        vu0_scratch::set_vf(c, 4, 0b1111, as_vec4(step));
        vu0_scratch::set_vf(c, 5, 0b1111, as_vec4(sum));
        wr_vec(c, d.wrapping_add(ED_POS), sum);

        for off in ED_RANDOM_FIELDS {
            let ptr = sx(d.wrapping_add(off));
            call_full(c, VU0_RAND_NEXT, [ptr, 0, 0, 0, 0, 0, 0, 0])?;
        }

        if !descriptor_emission_due(c, d) {
            break;
        }
        let time = FpuF32(rd32(c, d.wrapping_add(ED_TIME)));
        let interval = FpuF32(rd32(c, d.wrapping_add(ED_INTERVAL)));
        next_time = time - interval;
        if event_due(c) {
            deliver_event_here(c, ED_EVENT_HEAD);
        }
    }
    Ok(())
}

// --- DeferredDelete_AdvanceFrame (0x36A1E8). ---------------------------------------------------

/// `void DeferredDelete_AdvanceFrame()` (0x0036_a1e8): advance `gp+0x2a98` to
/// `(index + 1) % 4` (C remainder), delete every node queued in that bucket through its slot-8
/// destructor with `flags = 3`, and clear the bucket head.
pub fn deferred_delete_advance_frame(c: &mut Cpu) -> R<()> {
    let gp = c.g[GP][0] as u32;
    let index = rd32(c, gp.wrapping_add(DD_INDEX)) as i32;
    let new_index = index.wrapping_add(1) % 4;
    wr32(c, gp.wrapping_add(DD_INDEX), new_index as u32);
    let mut index_word = rd32(c, gp.wrapping_add(DD_INDEX));
    let mut node = rd32(
        c,
        DEFERRED_BUCKETS.wrapping_add(new_index.wrapping_shl(2) as u32),
    );
    if node != 0 {
        loop {
            let next = rd32(c, node);
            let vt = rd32(c, node.wrapping_add(4));
            let delta = c.lh(vt.wrapping_add(8)) as u32;
            let target = rd32(c, vt.wrapping_add(0xc));
            let this = sx(node.wrapping_add(delta));
            call_full(c, target, [this, 3, 0, 0, 0, 0, 0, 0])?;
            index_word = rd32(c, gp.wrapping_add(DD_INDEX));
            if next == 0 {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, DD_EVENT_HEAD);
            }
            node = next;
        }
    }
    let bucket = DEFERRED_BUCKETS.wrapping_add(index_word.wrapping_shl(2));
    c.sw(bucket, 0);
    Ok(())
}

// --- PS2GraphicsMan_ResetBloomParams (0x36C740). ----------------------------------------------

/// `void PS2GraphicsMan_ResetBloomParams(PS2GraphicsMan* this, int idx)` (0x0036_c740): copy
/// the seven default bloom words at `gp+0x12e4..` into entry `idx` (`this + idx*0x1c + 0x6cd4`).
pub fn ps2_graphics_man_reset_bloom_params(c: &mut Cpu, this: u32, idx: u32) {
    let set = this
        .wrapping_add(idx.wrapping_mul(BLOOM_PARAMS_SIZE))
        .wrapping_add(BLOOM_PARAMS);
    let gp = c.g[GP][0] as u32;
    for (i, off) in BLOOM_DEFAULTS_GP.into_iter().enumerate() {
        let v = rd32(c, gp.wrapping_add(off));
        wr32(c, set.wrapping_add(4 * i as u32), v);
    }
}

// --- Emitter_BuildDescriptor (0x370058). -------------------------------------------------------

/// `void Emitter_BuildDescriptor(Emitter* this, Matrix* m, EmitterParams* p, Box* bounds,
/// float time)` (0x0037_0058): build the descriptor from its parameter block: set the two
/// spawn curves, start time or random seeds, reset acceleration, transform the spawn position
/// and two spread axes by `m`, transform and divide the four velocity vectors by the lifetime,
/// fold the spread/sibling vectors into the spawn position and first velocity, pass the four
/// colours scaled by 128 to `Emitter_SetDescVelocityCurve`, set the descriptor time and compute
/// the bounds.
pub fn emitter_build_descriptor(
    c: &mut Cpu,
    desc_full: u64,
    m_full: u64,
    p_full: u64,
    bounds_full: u64,
    time: FpuF32,
) -> R<()> {
    let desc = desc_full as u32;
    let m = m_full as u32;
    let p = p_full as u32;
    with_frame(c, 0xf0, |c, base| -> R<()> {
        // Curve A: the parameter curve's x, y, z.
        c.f[12] = rd32(c, p.wrapping_add(BD_CURVE_X));
        c.f[14] = rd32(c, p.wrapping_add(BD_CURVE_Z));
        c.f[13] = rd32(c, p.wrapping_add(BD_CURVE_Y));
        call_full(
            c,
            EMITTER_SET_DESC_CURVE_A,
            [desc_full, 0, 0, 0, 0, 0, 0, 0],
        )?;

        // Curve B: start -/+ half the span.
        let half = FpuF32(HALF_BITS);
        let span = rd_f32(c, p.wrapping_add(BD_CURVE_SPAN));
        let start = rd_f32(c, p.wrapping_add(BD_CURVE_START));
        let offset = span * half;
        let high = start + offset;
        let low = start - offset;
        c.f[12] = low.0;
        c.f[13] = high.0;
        call_full(
            c,
            EMITTER_SET_DESC_CURVE_B,
            [desc_full, 0, 0, 0, 0, 0, 0, 0],
        )?;

        // Start time, or random seeds for a negative time.
        if time.lt(FpuF32::ZERO) {
            call_full(
                c,
                EMITTER_RANDOMIZE_DESC_SEEDS,
                [desc_full, 0, 0, 0, 0, 0, 0, 0],
            )?;
        } else {
            wr_f32(c, desc.wrapping_add(BD_START_TIME), time);
        }

        call_full(
            c,
            EMITTER_RESET_DESC_ACCEL,
            [desc_full, 0, 0, 0, 0, 0, 0, 0],
        )?;

        // Spawn position (w = 1) through the matrix -> desc+0xb0.
        let pos_in = [
            VuF32(rd32(c, p.wrapping_add(BD_POS))),
            VuF32(rd32(c, p.wrapping_add(BD_POS + 4))),
            VuF32(rd32(c, p.wrapping_add(BD_POS + 8))),
            VuF32::ONE,
        ];
        let mat = rd_mat(c, m);
        let (pos_out, _) = mat_vec(&mat, pos_in);
        wr_vec(c, desc.wrapping_add(BD_OUT_POS), pos_out);

        // Spread axis 1 (w = 0) -> desc+0xc0.
        let axis1_in = [
            VuF32(rd32(c, p.wrapping_add(BD_AXIS1))),
            VuF32(rd32(c, p.wrapping_add(BD_AXIS1 + 4))),
            VuF32(rd32(c, p.wrapping_add(BD_AXIS1 + 8))),
            VuF32::ZERO,
        ];
        let mat = rd_mat(c, m);
        let (axis1_out, _) = mat_vec(&mat, axis1_in);
        wr_vec(c, desc.wrapping_add(BD_OUT_AXIS1), axis1_out);

        // Spread axis 2 (w = 0) -> desc+0xd0.
        let axis2_in = [
            VuF32(rd32(c, p.wrapping_add(BD_AXIS2))),
            VuF32(rd32(c, p.wrapping_add(BD_AXIS2 + 4))),
            VuF32(rd32(c, p.wrapping_add(BD_AXIS2 + 8))),
            VuF32::ZERO,
        ];
        let mat = rd_mat(c, m);
        let (axis2_out, _) = mat_vec(&mat, axis2_in);
        wr_vec(c, desc.wrapping_add(BD_OUT_AXIS2), axis2_out);

        // position -= 1.5 * (axis1 + axis2).
        let axis1 = rd_vec(c, desc.wrapping_add(BD_OUT_AXIS1));
        let axis2 = rd_vec(c, desc.wrapping_add(BD_OUT_AXIS2));
        let spread = vadd(axis1, axis2);
        let scaled = vscale(spread, VuF32(ONE_AND_HALF_BITS));
        let position = rd_vec(c, desc.wrapping_add(BD_OUT_POS));
        let centered = vsub(position, scaled);
        wr_vec(c, desc.wrapping_add(BD_OUT_POS), centered);

        // Four velocity vectors / lifetime -> desc+0x70..+0xa0.
        let vel_src = [BD_VEL1, BD_VEL2, BD_VEL3, BD_VEL4];
        let vel_dst = [BD_OUT_VEL1, BD_OUT_VEL2, BD_OUT_VEL3, BD_OUT_VEL4];
        let mut last_input = [VuF32::ZERO; 4];
        let mut last_xformed = [VuF32::ZERO; 4];
        let mut last_acc = [VuF32::ZERO; 4];
        let mut last_mat = [[VuF32::ZERO; 4]; 4];
        for i in 0..4usize {
            let src = vel_src[i];
            let dst = vel_dst[i];
            let input = [
                VuF32(rd32(c, p.wrapping_add(src))),
                VuF32(rd32(c, p.wrapping_add(src + 4))),
                VuF32(rd32(c, p.wrapping_add(src + 8))),
                VuF32::ZERO,
            ];
            let mat = rd_mat(c, m);
            let (xformed, acc) = mat_vec(&mat, input);
            let lifetime = VuF32(rd32(c, p.wrapping_add(BD_LIFETIME)));
            let q = VuF32::div(VuF32::ONE, lifetime);
            let scaled = vscale(xformed, q);
            wr_vec(c, desc.wrapping_add(dst), scaled);
            if i == 3 {
                last_input = input;
                last_xformed = xformed;
                last_acc = acc;
                last_mat = mat;
            }
        }

        // Final VU0 leftovers that survive the later callees.
        vu0_scratch::set_vf(c, 6, 0b1111, as_vec4(last_mat[2]));
        vu0_scratch::set_vf(c, 7, 0b1111, as_vec4(last_mat[3]));
        vu0_scratch::set_vf(c, 8, 0b1111, as_vec4(last_input));
        vu0_scratch::set_vf(c, 12, 0b1111, as_vec4(last_xformed));
        vu0_scratch::set_acc(c, 0b1111, as_vec4(last_acc));

        // v1 -= 1.5 * (v2 + v3 + v4).
        let v2 = rd_vec(c, desc.wrapping_add(BD_OUT_VEL2));
        let v3 = rd_vec(c, desc.wrapping_add(BD_OUT_VEL3));
        let v23 = vadd(v2, v3);
        let v4 = rd_vec(c, desc.wrapping_add(BD_OUT_VEL4));
        let v234 = vadd(v23, v4);
        let scaled = vscale(v234, VuF32(ONE_AND_HALF_BITS));
        let v1 = rd_vec(c, desc.wrapping_add(BD_OUT_VEL1));
        let v1_out = vsub(v1, scaled);
        wr_vec(c, desc.wrapping_add(BD_OUT_VEL1), v1_out);

        // The four colours (w first in the block) * 128 on the caller's frame, for
        // SetDescVelocityCurve.
        let colors = [BD_COLOR0, BD_COLOR1, BD_COLOR2, BD_COLOR3];
        let color_scratch = [0u32, 0x20, 0x40, 0x60];
        for i in 0..4usize {
            let b = colors[i];
            let raw = [
                VuF32(rd32(c, p.wrapping_add(b + 4))),
                VuF32(rd32(c, p.wrapping_add(b + 8))),
                VuF32(rd32(c, p.wrapping_add(b + 0xc))),
                VuF32(rd32(c, p.wrapping_add(b))),
            ];
            let scaled = vscale(raw, VuF32(EIGHT_TIMES_16_BITS));
            wr_vec(c, base.wrapping_add(color_scratch[i]), scaled);
        }

        // Velocity curve over start + 0.5 * span.
        let span = rd_f32(c, p.wrapping_add(BD_CURVE_SPAN));
        let start = rd_f32(c, p.wrapping_add(BD_CURVE_START));
        let curve_time = start + span * FpuF32(HALF_BITS);
        c.f[12] = curve_time.0;
        call_full(
            c,
            EMITTER_SET_DESC_VELOCITY_CURVE,
            [
                desc_full,
                sx(base),
                sx(base.wrapping_add(0x20)),
                sx(base.wrapping_add(0x40)),
                sx(base.wrapping_add(0x60)),
                0,
                0,
                0,
            ],
        )?;

        // Time: start + 0.5 * span when p+8 < 0, else 0.
        let time_sign = rd_f32(c, p.wrapping_add(BD_TIME_SIGN));
        let z = if time_sign.lt(FpuF32::ZERO) {
            let span = rd_f32(c, p.wrapping_add(BD_CURVE_SPAN));
            let start = rd_f32(c, p.wrapping_add(BD_CURVE_START));
            start + span * FpuF32(HALF_BITS)
        } else {
            FpuF32::ZERO
        };
        c.f[12] = z.0;
        call_full(c, EMITTER_SET_DESC_TIME, [desc_full, 0, 0, 0, 0, 0, 0, 0])?;
        call_full(
            c,
            EMITTER_COMPUTE_DESC_BOUNDS,
            [desc_full, bounds_full, 0, 0, 0, 0, 0, 0],
        )?;
        Ok(())
    })
}

// --- Emitter_Save (0x370AA8). ------------------------------------------------------------------

/// `void Emitter_Save(EmitterDesc* desc, cStream* stream)` (0x0037_0aa8): pack the
/// description's rate, lifetime and count into a 12-byte record in a typed scratch frame and
/// write it through the stream's write virtual (`vt+8` delta, `vt+0xc` method).
pub fn emitter_save(c: &mut Cpu, desc_full: u64, stream_full: u64) -> R<()> {
    let desc = desc_full as u32;
    let stream = stream_full as u32;
    with_frame(c, 0x20, |c, base| -> R<()> {
        let count = rd32(c, desc.wrapping_add(EMS_COUNT));
        let rate = rd32(c, desc.wrapping_add(EMS_RATE));
        let life = rd32(c, desc.wrapping_add(EMS_LIFE));
        wr32(c, base, rate);
        wr32(c, base.wrapping_add(4), life);
        wr32(c, base.wrapping_add(8), count);
        let vt = rd32(c, stream);
        let delta = c.lh(vt.wrapping_add(EMS_STREAM_WRITE)) as u32;
        let target = rd32(c, vt.wrapping_add(EMS_STREAM_WRITE + 4));
        let receiver = sx(stream.wrapping_add(delta));
        call_full(c, target, [receiver, sx(base), 0xc, 0, 0, 0, 0, 0])?;
        Ok(())
    })
}

// --- Emitter_Render (0x3708C0). ----------------------------------------------------------------

/// `void Emitter_Render(Emitter* self)` (0x0037_08c0): cull the emitter's bounds against the
/// view's net matrix (graphics slots 43 and 93); when it survives and has started, push a render
/// state (flags set from the layer of its kind, the texture
/// `texIds[base + trunc(self+0x184)]`), draw the descriptor at `self+0x10` through slot 82 and pop
/// the state.
pub fn emitter_render(c: &mut Cpu, this_full: u64) -> R<()> {
    let e = this_full as u32;
    let gp = c.g[GP][0] as u32;
    let ctx = rd32(c, gp.wrapping_add(GP_GRAPHICS_MAN));
    with_frame(c, 0xb0, |c, buf| -> R<()> {
        let vt = rd32(c, ctx.wrapping_add(GFX_VTABLE));
        let cull_delta = c.lh(vt.wrapping_add(SLOT_CULL)) as u32;
        let cull = rd32(c, vt.wrapping_add(SLOT_CULL + 4));
        let view_delta = c.lh(vt.wrapping_add(SLOT_VIEW_MATRIX)) as u32;
        let view = rd32(c, vt.wrapping_add(SLOT_VIEW_MATRIX + 4));
        let manager = sx(ctx.wrapping_add(view_delta));
        if view == WORLD_TO_CLIP_MATRIX {
            let rows = crate::model_view::world_to_clip_matrix_value(c, manager)?;
            for (i, row) in rows.iter().enumerate() {
                let q = row
                    .iter()
                    .enumerate()
                    .fold(0u128, |q, (k, w)| q | (*w as u128) << (32 * k));
                c.bus.write128(buf.wrapping_add(16 * i as u32), q);
            }
        } else {
            call_full(c, view, [sx(buf), manager, 0, 0, 0, 0, 0, 0])?;
        }
        let culled = call_full(
            c,
            cull,
            [
                sx(ctx.wrapping_add(cull_delta)),
                sx(e.wrapping_add(EMITTER_CULL_A)),
                sx(e.wrapping_add(EMITTER_CULL_B)),
                sx(buf),
                0,
                0,
                0,
                0,
            ],
        )?;
        if culled == 1 || rd32(c, e.wrapping_add(EMITTER_STARTED)) == 0 {
            return Ok(());
        }
        let kind = rd32(c, e.wrapping_add(EMITTER_KIND));
        let layer = rd32(c, EMITTER_LAYERS.wrapping_add(kind << 2));
        // Push: `top[1] = top[0]; top++`.
        let top = rd32(c, ctx.wrapping_add(GFX_TOP));
        for i in 0..RS_SIZE / 4 {
            let w = rd32(c, top.wrapping_add(4 * i));
            wr32(c, top.wrapping_add(RS_SIZE + 4 * i), w);
        }
        let state = top.wrapping_add(RS_SIZE);
        wr32(c, ctx.wrapping_add(GFX_TOP), state);
        let flags_b = rd32(c, state.wrapping_add(RS_FLAGS_B));
        wr32(c, state.wrapping_add(RS_FLAGS_B), (flags_b & !0x3e0) | 0xe0);
        let mut flags_a = rd32(c, state.wrapping_add(RS_FLAGS_A));
        flags_a = (flags_a & 0xffbf_ffff) | 0x40_0000;
        flags_a &= 0xfe7f_ffff;
        flags_a &= 0xffcf_ffff;
        flags_a = (flags_a & 0xfff0_0fff) | 0x1_4000;
        flags_a = (flags_a & !0x7c) | ((layer << 2) & 0x7c);
        wr32(c, state.wrapping_add(RS_FLAGS_A), flags_a);
        let frame = FpuF32(rd32(c, e.wrapping_add(EMITTER_PROGRESS))).to_i32() as u32;
        let slot = rd32(c, e.wrapping_add(EMITTER_BASE_TEX)).wrapping_add(frame);
        let tex = rd32(c, ctx.wrapping_add(slot << 2).wrapping_add(GFX_TEX_IDS));
        c.sh(state.wrapping_add(RS_TEX), tex as u64);
        // Draw the descriptor, then pop.
        let vt = rd32(c, ctx.wrapping_add(GFX_VTABLE));
        let draw_delta = c.lh(vt.wrapping_add(SLOT_DRAW)) as u32;
        let draw = rd32(c, vt.wrapping_add(SLOT_DRAW + 4));
        call_full(
            c,
            draw,
            [
                sx(ctx.wrapping_add(draw_delta)),
                sx(e.wrapping_add(EMITTER_DESC)),
                0,
                0,
                0,
                0,
                0,
                0,
            ],
        )?;
        let top = rd32(c, ctx.wrapping_add(GFX_TOP));
        wr32(c, ctx.wrapping_add(GFX_TOP), top.wrapping_sub(RS_SIZE));
        Ok(())
    })
}

// --- Emitter_Load (0x370AF8). ------------------------------------------------------------------

/// `void Emitter_Load(Emitter* self, cStream* stream)` (0x0037_0af8): read the 12-byte record
/// (`a`, `b`, `c`) through the stream's `read` virtual, store `a` at `self+0` and `b` at
/// `self+0x18`, compute the descriptor bounds, then store `c` at `self+0xc`.
pub fn emitter_load(c: &mut Cpu, this_full: u64, stream_full: u64) -> R<()> {
    let this = this_full as u32;
    let stream = stream_full as u32;
    with_frame(c, 0x30, |c, buf| -> R<()> {
        let vt = rd32(c, stream);
        let delta = c.lh(vt.wrapping_add(STREAM_READ)) as u32;
        let read = rd32(c, vt.wrapping_add(STREAM_READ + 4));
        call_full(
            c,
            read,
            [
                sx(stream.wrapping_add(delta)),
                sx(buf),
                0xc,
                stream_full,
                0,
                0,
                0,
                0,
            ],
        )?;
        let a = rd32(c, buf);
        let b = rd32(c, buf.wrapping_add(4));
        wr32(c, this, a);
        wr32(c, this.wrapping_add(0x18), b);
        call_full(
            c,
            EMITTER_COMPUTE_DESC_BOUNDS,
            [
                sx(this.wrapping_add(EMITTER_DESC)),
                sx(this.wrapping_add(0x160)),
                0,
                0,
                0,
                0,
                0,
                0,
            ],
        )?;
        let record_c = rd32(c, buf.wrapping_add(8));
        wr32(c, this.wrapping_add(EMITTER_STARTED), record_c);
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

fn a_emitter_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = emitter_dtor(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_emitter_update(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = emitter_update(c, arg(c, 0), farg(c, 0));
    done_void(c, ra, r);
}

fn a_emitter_render_at(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = emitter_render_at(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_void(c, ra, r);
}

fn a_dynamic_emitter_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = dynamic_emitter_dtor(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_emitter_update_descriptor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = emitter_update_descriptor(c, arg64(c, 0), farg(c, 0));
    done_void(c, ra, r);
}

fn a_deferred_delete_advance_frame(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = deferred_delete_advance_frame(c);
    done_void(c, ra, r);
}

fn a_ps2_graphics_man_reset_bloom_params(c: &mut Cpu) {
    ps2_graphics_man_reset_bloom_params(c, arg(c, 0), arg(c, 1));
    ret(c);
}

fn a_emitter_build_descriptor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = emitter_build_descriptor(
        c,
        arg64(c, 0),
        arg64(c, 1),
        arg64(c, 2),
        arg64(c, 3),
        farg(c, 0),
    );
    done_void(c, ra, r);
}

fn a_emitter_render(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = emitter_render(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_emitter_load(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = emitter_load(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_emitter_save(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = emitter_save(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0037_0758, a_emitter_dtor, "Emitter_dtor"),
    (0x0037_0788, a_emitter_update, "Emitter_Update"),
    (0x0037_0888, a_emitter_render_at, "Emitter_RenderAt"),
    (0x0037_0c08, a_dynamic_emitter_dtor, "DynamicEmitter_dtor"),
    (
        0x0036_d428,
        a_emitter_update_descriptor,
        "Emitter_UpdateDescriptor",
    ),
    (
        0x0036_a1e8,
        a_deferred_delete_advance_frame,
        "DeferredDelete_AdvanceFrame",
    ),
    (
        0x0036_c740,
        a_ps2_graphics_man_reset_bloom_params,
        "PS2GraphicsMan_ResetBloomParams",
    ),
    (
        0x0037_0058,
        a_emitter_build_descriptor,
        "Emitter_BuildDescriptor",
    ),
    (0x0037_0aa8, a_emitter_save, "Emitter_Save"),
    (0x0037_08c0, a_emitter_render, "Emitter_Render"),
    (0x0037_0af8, a_emitter_load, "Emitter_Load"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{fill, Rng, DATA, GAME_GP};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::sx;
    use ssx3_ee_rt::Cpu;

    /// This module's gate word and magic (`target/gate/native/n25/gates.tsv` row `graphicsman_3`).
    const GATE: u32 = DATA + 0x37c0;
    const MAGIC: u32 = 0x5e25_000d;

    /// This module's private fixture block: `DATA+0xa0_0000..DATA+0xa4_0000`.
    const F: u32 = DATA + 0xa0_0000;
    const JOURNAL: u32 = F + 0x3_0000;
    const RESULT: u32 = F + 0x3_0100;

    const EMITTER_DTOR: u32 = 0x0037_0758;
    const STREAM_WRITE: u32 = 0x0026_e9d0;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put16(c: &mut Cpu, a: u32, v: u16) {
        c.bus.write16(a, v);
    }

    fn put64(c: &mut Cpu, a: u32, v: u64) {
        c.bus.write64(a, v);
    }

    fn fbits(x: f32) -> u32 {
        x.to_bits()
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

    fn delta_for(seed: u32, r: &mut Rng) -> i16 {
        match seed % 6 {
            0 => 0,
            1 => 4,
            2 => -4,
            3 => 0x7ffc,
            4 => i16::MIN,
            _ => (r.next_u32() as i16) & !3,
        }
    }

    fn set_slot(c: &mut Cpu, vt: u32, off: u32, delta: i16, target: u32) {
        put16(c, vt + off, delta as u16);
        put32(c, vt + off + 4, target);
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        put64(c, RESULT, 0);
        arm(c);
        r
    }

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident |$c:ident| $body:expr;)*) => {
            $(
                fn $name($c: &mut Cpu) {
                    if $c.bus.read32(GATE) != MAGIC {
                        return fall_back($c, prev_cell($name), ssx3_ee::$shard::$gen);
                    }
                    $c.g[V0][0] = 0;
                    $body;
                    $c.pc = $c.g[RA][0] as u32;
                    for r in [A0, A1, A2, A3, T0, T1, T2, T3, V1] {
                        $c.g[r][0] = 0;
                    }
                }
            )*
            fn arm(c: &mut Cpu) {
                static ONCE: std::sync::Once = std::sync::Once::new();
                ONCE.call_once(|| {
                    $(
                        hook(
                            std::ptr::addr_of_mut!(ssx3_ee::$shard::$slot),
                            $name,
                            prev_cell($name),
                        );
                    )*
                });
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_operator_delete s10 OVERRIDE_00317E50 f_00317e50__generated |c| {};
        fake_emitter_render s12 OVERRIDE_003708C0 f_003708c0__generated |c| {};
        fake_dynamic_emitter_free_data s12 OVERRIDE_00370CF8 f_00370cf8__generated |c| {};
        fake_virtual_dtor s12 OVERRIDE_00370758 f_00370758__generated |c| {};
        fake_curve_a s12 OVERRIDE_0036CE00 f_0036ce00__generated |c| {
            c.bus.write32(JOURNAL, c.f[14]);
            c.bus.write32(JOURNAL + 4, c.f[12]);
            c.bus.write32(JOURNAL + 8, c.f[13]);
        };
        fake_curve_b s12 OVERRIDE_0036CE28 f_0036ce28__generated |c| {};
        fake_randomize_seeds s12 OVERRIDE_0036CCB8 f_0036ccb8__generated |c| {};
        fake_reset_accel s12 OVERRIDE_0036D008 f_0036d008__generated |c| {};
        fake_velocity_curve s12 OVERRIDE_0036D318 f_0036d318__generated |c| {
            let regs = [A1, A2, A3, T0];
            for (i, reg) in regs.into_iter().enumerate() {
                let p = c.g[reg][0] as u32;
                let at = JOURNAL + 4 + 16 * i as u32;
                for k in 0..4u32 {
                    let v = c.bus.read32(p.wrapping_add(4 * k));
                    c.bus.write32(at + 4 * k, v);
                }
            }
            c.bus.write32(JOURNAL + 0x44, c.g[T0][0] as u32);
            c.bus.write32(JOURNAL + 0x48, c.f[12]);
        };
        fake_set_desc_time s12 OVERRIDE_0036D3D8 f_0036d3d8__generated |c| {};
        fake_compute_bounds s12 OVERRIDE_0036D500 f_0036d500__generated |c| {};
        fake_update_view s12 OVERRIDE_0037D968 f_0037d968__generated |c| {};
        fake_stream_read s07 OVERRIDE_0026EA20 f_0026ea20__generated |c| {
            let p = c.g[A1][0] as u32;
            let n = c.g[A2][0] as u32;
            let salt = c.bus.read32(F + 0x2f00) as u64;
            for k in 0..n / 4 {
                let v = fakes::mix(salt ^ (k as u64) << 32 ^ n as u64) as u32;
                c.bus.write32(p.wrapping_add(4 * k), v);
            }
        };
        fake_stream_write s07 OVERRIDE_0026E9D0 f_0026e9d0__generated |c| {
            let p = c.g[A1][0] as u32;
            for k in 0..3u32 {
                let v = c.bus.read32(p.wrapping_add(4 * k));
                c.bus.write32(JOURNAL + 4 * k, v);
            }
        };
    }

    macro_rules! pair_void {
        ($old:ident, $new:ident, $oldf:expr, $adm:ident) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
            }
            fn $new(c: &mut Cpu) {
                $adm(c);
            }
        };
    }

    // --- Emitter_dtor. ------------------------------------------------------------------------
    // Branches: flags bit 0 clear (no call) and set (operator delete receives the whole 64-bit
    // self lane), with zero/nonzero upper self bits.

    pair_void!(
        old_emitter_dtor,
        new_emitter_dtor,
        ssx3_ee::s12::f_00370758__generated,
        a_emitter_dtor
    );

    #[test]
    fn emitter_dtor_boundary() {
        fakes::boundary(old_emitter_dtor, new_emitter_dtor, 48, &|c, seed| {
            let mut r = prepare(c, seed, EMITTER_DTOR);
            let this = F + 0x1000;
            fill(c, &mut r, this, 0x20 / 4);
            let flags = match seed % 6 {
                0 => 0,
                1 => 1,
                2 => 2,
                3 => 0xffff_ffff_ffff_fffe,
                4 => full64(&mut r) | 1,
                _ => full64(&mut r) & !1,
            };
            c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
            c.g[A1][0] = flags;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- Emitter_Update. ----------------------------------------------------------------------
    // Branches: remaining life zero (0, -0 and a denormal), negative (restart descriptor), and
    // positive with the subtraction going negative (clamped to zero) or staying positive; both
    // progress results (truncated progress+rate*dt against limits 0, 1, -1, 2^31-1, -2^31) and
    // the frame-rate divisor 1/30/60/120. Calls go to real generated AdvanceDescTime and
    // UpdateDescriptor (descriptor count/interval/time keep its emission loop false).

    pair_void!(
        old_emitter_update,
        new_emitter_update,
        ssx3_ee::s12::f_00370788__generated,
        a_emitter_update
    );

    #[test]
    fn emitter_update_boundary() {
        fakes::boundary(old_emitter_update, new_emitter_update, 192, &|c, seed| {
            let mut r = prepare(c, seed, 0x0037_0788);
            let e = F + 0x1000;
            fill(c, &mut r, e, 0x200 / 4);
            let clock = F + 0x3000;
            put32(c, GAME_GP + GP_CLOCK, clock);
            let hz = [1u32, 30, 60, 120][((seed / 5) % 4) as usize];
            put32(c, clock + CLOCK_TIMER_HZ, hz);
            let life = match seed % 8 {
                0 => 0u32,
                1 => 0x8000_0000,
                2 => 1,
                3 => 0xbf80_0000 | (r.next_u32() & 0x003f_ffff),
                4 => fbits(0.001),
                5 => fbits(1.0),
                6 => fbits(120.0),
                _ => r.edge_f32(),
            };
            put32(c, e + EMITTER_LIFE, life);
            let progress = match (seed / 3) % 4 {
                0 => 0.0f32,
                1 => 1.0,
                2 => -1.0,
                _ => f32::from_bits(r.edge_f32()),
            };
            let rate = match (seed / 7) % 3 {
                0 => 0.0f32,
                1 => 1.0,
                _ => 0.5,
            };
            let dt = match (seed / 11) % 3 {
                0 => 1.0f32,
                1 => 0.5,
                _ => 2.0,
            };
            let limit =
                [0u32, 1, 0xffff_ffff, 0x7fff_ffff, 0x8000_0000][((seed / 13) % 5) as usize];
            put32(c, e + EMITTER_PROGRESS, progress.to_bits());
            put32(c, e + EMITTER_RATE, rate.to_bits());
            put32(c, e + EMITTER_LIMIT, limit);
            put32(c, e + EMITTER_STARTED, r.next_u32());
            // Descriptor at e+0x10: count 0, interval 1, time -1, nonzero rate: after
            // AdvanceDescTime's single step the time stays negative, so UpdateDescriptor does
            // not enter its emission loop.
            put32(c, e + 0x10 + ED_COUNT, 0);
            put32(c, e + 0x10 + ED_INTERVAL, fbits(1.0));
            put32(c, e + 0x10 + ED_TIME, fbits(-1.0));
            put32(
                c,
                e + 0x10 + 0x4c,
                if seed % 4 == 0 { 0 } else { fbits(0.5) },
            );
            c.g[A0][0] = e as u64;
            c.f[12] = dt.to_bits();
            c.f[13] = r.edge_f32();
        });
    }

    // --- Emitter_RenderAt. --------------------------------------------------------------------
    // Straight line (no branches): box's two quadwords and the centre vector are copied into the
    // descriptor at +0x160/+0x170/+0xc0 before Emitter_Render receives the whole 64-bit self.

    pair_void!(
        old_emitter_render_at,
        new_emitter_render_at,
        ssx3_ee::s12::f_00370888__generated,
        a_emitter_render_at
    );

    #[test]
    fn emitter_render_at_boundary() {
        fakes::boundary(
            old_emitter_render_at,
            new_emitter_render_at,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0037_0888);
                let desc = F + 0x1000;
                let bbox = F + 0x2000;
                let center = F + 0x3000;
                fill(c, &mut r, desc, 0x200 / 4);
                fill(c, &mut r, bbox, 0x20 / 4);
                fill(c, &mut r, center, 0x10 / 4);
                c.g[A0][0] = high_bits(&mut r, seed) | desc as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | bbox as u64;
                c.g[A2][0] = high_bits(&mut r, seed / 3) | center as u64;
                c.g[A3][0] = full64(&mut r);
            },
        );
    }

    // --- DynamicEmitter_dtor. -----------------------------------------------------------------
    // Branches: flags bit 0 clear and set; the vtable word is written before FreeData(this, 1);
    // the whole 64-bit self reaches FreeData and, when set, operator delete.

    pair_void!(
        old_dynamic_emitter_dtor,
        new_dynamic_emitter_dtor,
        ssx3_ee::s12::f_00370c08__generated,
        a_dynamic_emitter_dtor
    );

    #[test]
    fn dynamic_emitter_dtor_boundary() {
        fakes::boundary(
            old_dynamic_emitter_dtor,
            new_dynamic_emitter_dtor,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0037_0c08);
                let this = F + 0x1000;
                fill(c, &mut r, this, 0x400 / 4);
                c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
                c.g[A1][0] = match seed % 6 {
                    0 => 0,
                    1 => 1,
                    2 => 2,
                    3 => 0xffff_ffff_ffff_fffe,
                    4 => full64(&mut r) | 1,
                    _ => full64(&mut r) & !1,
                };
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
        );
    }

    // --- Emitter_UpdateDescriptor. ------------------------------------------------------------
    // Branches: emission due false (loop skipped), due once and due several times (each loop
    // iteration stores time, adds the position step, re-rolls nine seeds through the real
    // Vu0_RandNext and re-checks); the real AdvanceDescTime advances time first.

    pair_void!(
        old_emitter_update_descriptor,
        new_emitter_update_descriptor,
        ssx3_ee::s12::f_0036d428__generated,
        a_emitter_update_descriptor
    );

    #[test]
    fn emitter_update_descriptor_boundary() {
        fakes::boundary(
            old_emitter_update_descriptor,
            new_emitter_update_descriptor,
            240,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0036_d428);
                let d = F + 0x2000;
                fill(c, &mut r, d, 0x100 / 4);
                let count = (r.next_u32() % 6) as i32 - 1;
                let interval = 0.25 + (r.next_u32() % 8) as f32 * 0.25;
                let behind = (seed % 9) as f32 - 3.0;
                put32(c, d + ED_COUNT, count as u32);
                put32(c, d + ED_INTERVAL, interval.to_bits());
                put32(
                    c,
                    d + ED_TIME,
                    (count as f32 * interval + behind * interval).to_bits(),
                );
                put32(c, d + 0x4c, fbits(1.0 + (r.next_u32() % 4) as f32 * 0.5));
                for k in 0..8u32 {
                    put32(c, d + ED_POS + 4 * k, r.f32(100.0));
                    put32(c, d + ED_POS_STEP + 4 * k, r.f32(10.0));
                }
                c.g[A0][0] = high_bits(&mut r, seed) | d as u64;
                c.f[12] = fbits((r.next_u32() % 4) as f32 * 0.0625);
                c.f[13] = r.edge_f32();
            },
        );
    }

    // --- DeferredDelete_AdvanceFrame. ---------------------------------------------------------
    // Branches: bucket index values -6..5 (both signed C remainder signs and zero), buckets empty
    // and with 1..3 queued nodes, signed vtable delta extremes, slot-8 destructor receiving
    // (node + delta, 3). Event delivery is not due at 60 Hz.

    pair_void!(
        old_deferred_delete_advance_frame,
        new_deferred_delete_advance_frame,
        ssx3_ee::s12::f_0036a1e8__generated,
        a_deferred_delete_advance_frame
    );

    #[test]
    fn deferred_delete_advance_frame_boundary() {
        const NODES: u32 = F + 0x8000;
        fakes::boundary(
            old_deferred_delete_advance_frame,
            new_deferred_delete_advance_frame,
            300,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0036_a1e8);
                let index = (seed % 12) as i32 - 6;
                put32(c, GAME_GP + DD_INDEX, index as u32);
                let next = (index + 1) % 4;
                for k in 0..4u32 {
                    put32(c, DEFERRED_BUCKETS + 4 * k, r.next_u32() & 0x7fff_ffff);
                }
                let n = (seed / 12) % 4;
                let mut head = 0u32;
                for i in (0..n).rev() {
                    let node = NODES + 0x40 * i;
                    put32(c, node, head);
                    let vt = F + 0x2000 + 0x40 * i;
                    fill(c, &mut r, vt, 0x20 / 4);
                    set_slot(c, vt, 0x8, delta_for(seed + i, &mut r), EMITTER_DTOR);
                    put32(c, node + 4, vt);
                    head = node;
                }
                if next >= 0 {
                    put32(c, DEFERRED_BUCKETS.wrapping_add((next * 4) as u32), head);
                }
            },
        );
    }

    // --- PS2GraphicsMan_ResetBloomParams. -----------------------------------------------------
    // Leaf (no calls): default words at gp+0x12e4.. written to entries 0..11 of a random object.

    pair_void!(
        old_ps2_graphics_man_reset_bloom_params,
        new_ps2_graphics_man_reset_bloom_params,
        ssx3_ee::s12::f_0036c740__generated,
        a_ps2_graphics_man_reset_bloom_params
    );

    #[test]
    fn ps2_graphics_man_reset_bloom_params_boundary() {
        fakes::boundary_mapped(
            old_ps2_graphics_man_reset_bloom_params,
            new_ps2_graphics_man_reset_bloom_params,
            96,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0036_c740);
                for off in BLOOM_DEFAULTS_GP {
                    put32(c, GAME_GP + off, r.edge_f32());
                }
                c.g[A0][0] = (F + 0x1000 + (r.next_u32() & 0xfff0)) as u64;
                c.g[A1][0] = (seed % 12) as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- Emitter_BuildDescriptor. -------------------------------------------------------------
    // Branches: time negative (random seeds) and non-negative (store start time); p+8 negative
    // (compute time) and non-negative (zero time); lifetime zero and nonzero; all four velocity
    // and colour blocks; the real VU math order and the four colour scratch pointers handed to
    // SetDescVelocityCurve (the fake journals their 16-byte contents, T0 and f12). Callees are
    // gated fakes at their real override slots, so only the caller's arguments and RAM are
    // compared.

    pair_void!(
        old_emitter_build_descriptor,
        new_emitter_build_descriptor,
        ssx3_ee::s12::f_00370058__generated,
        a_emitter_build_descriptor
    );

    #[test]
    fn emitter_build_descriptor_boundary() {
        const DESC: u32 = F + 0x1000;
        const PARAMS: u32 = F + 0x2000;
        const MATRIX: u32 = F + 0x3000;
        const BOUNDS: u32 = F + 0x3400;
        fakes::boundary(
            old_emitter_build_descriptor,
            new_emitter_build_descriptor,
            200,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0037_0058);
                for i in 0..0x50u32 {
                    let v = if i % 7 == 0 {
                        r.edge_f32()
                    } else {
                        r.f32(50.0)
                    };
                    put32(c, DESC + 4 * i, v);
                }
                for i in 0..0x34u32 {
                    let v = if i % 5 == 0 {
                        r.edge_f32()
                    } else {
                        r.f32(50.0)
                    };
                    put32(c, PARAMS + 4 * i, v);
                }
                for i in 0..0x10u32 {
                    let v = if i % 9 == 0 { r.edge_f32() } else { r.f32(4.0) };
                    put32(c, MATRIX + 4 * i, v);
                }
                for i in 0..8u32 {
                    put32(c, BOUNDS + 4 * i, r.f32(100.0));
                }
                put32(
                    c,
                    PARAMS + BD_LIFETIME,
                    if seed % 5 == 0 { 0 } else { fbits(1.5) },
                );
                let time = r.f32(10.0) & 0x7fff_ffff;
                c.f[12] = if seed % 2 == 0 {
                    time | 0x8000_0000
                } else {
                    time
                };
                let sign = rd32(c, PARAMS + BD_TIME_SIGN) & 0x7fff_ffff;
                put32(
                    c,
                    PARAMS + BD_TIME_SIGN,
                    if seed % 3 == 0 {
                        sign | 0x8000_0000
                    } else {
                        sign
                    },
                );
                c.g[A0][0] = high_bits(&mut r, seed) | DESC as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | MATRIX as u64;
                c.g[A2][0] = high_bits(&mut r, seed / 3) | PARAMS as u64;
                c.g[A3][0] = high_bits(&mut r, seed / 5) | BOUNDS as u64;
                c.f[13] = r.edge_f32();
                c.f[14] = r.edge_f32();
            },
        );
    }

    // --- Emitter_Save. ------------------------------------------------------------------------
    // Straight line (no branches): the 12-byte record (rate, lifetime, count) is packed into the
    // old 0x20 frame and written through the stream write virtual (real implementation slot
    // 0x26e9d0, gated fake journals the 12 bytes) with the signed delta adjustment.

    pair_void!(
        old_emitter_save,
        new_emitter_save,
        ssx3_ee::s12::f_00370aa8__generated,
        a_emitter_save
    );

    #[test]
    fn emitter_save_boundary() {
        const DESC: u32 = F + 0x1000;
        const STREAM: u32 = F + 0x1100;
        const VT: u32 = F + 0x1200;
        fakes::boundary(old_emitter_save, new_emitter_save, 96, &|c, seed| {
            let mut r = prepare(c, seed, 0x0037_0aa8);
            fill(c, &mut r, DESC, 0x20 / 4);
            fill(c, &mut r, STREAM, 0x10 / 4);
            fill(c, &mut r, VT, 0x20 / 4);
            set_slot(
                c,
                VT,
                EMS_STREAM_WRITE,
                delta_for(seed, &mut r),
                STREAM_WRITE,
            );
            put32(c, STREAM, VT);
            put32(c, DESC + EMS_RATE, r.edge_f32());
            put32(c, DESC + EMS_LIFE, r.edge_f32());
            put32(c, DESC + EMS_COUNT, r.next_u32());
            c.g[A0][0] = high_bits(&mut r, seed) | DESC as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 2) | STREAM as u64;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
            c.f[12] = r.edge_f32();
            c.f[13] = r.edge_f32();
        });
    }

    // --- Emitter_Render. ----------------------------------------------------------------------
    // Branches: the cull call answering 1 (every fifth seed: early return) and 0; the emitter not
    // started (seed % 7 == 1); the view slot holding the typed world-to-clip function (its
    // call is dropped from the old log: the typed side calls the owned core, which makes the same
    // `EnsureViewMatrices` call) with a valid and an invalid matrix cache (the update call, faked);
    // slot deltas 0/+4/-4; render states with random flag words, eight layers and eight texture
    // ids, a started emitter's progress float (edge values truncated), the push, draw and pop.
    // The view slot holding another function (the lent-buffer fallback) is not reached.

    const ER_E: u32 = F + 0x1000;
    const ER_VT: u32 = F + 0x2000;
    const ER_TOP: u32 = F + 0x2800;
    const ER_CTX: u32 = F + 0x8000;
    const ER_CULL: u32 = FAKE_CULL_TARGET;
    const FAKE_CULL_TARGET: u32 = 0x0000_4000;
    const FAKE_DRAW_TARGET: u32 = 0x0000_4010;
    const WORLD_TO_CLIP: u32 = 0x0039_53b8;
    const CULL_ANSWER: u32 = F + 0x2f10;

    fn render_map(_c: &mut Cpu, r: &[u64; 7]) -> fakes::Map {
        match r[0] as u32 {
            WORLD_TO_CLIP => fakes::Map::Drop(0),
            _ => fakes::Map::Keep,
        }
    }

    /// Calls to the fake targets: logged like any fake, the cull call answers `CULL_ANSWER`.
    fn render_miss(c: &mut Cpu, target: u32) {
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, target, ra);
        if target == ER_CULL {
            c.g[V0][0] = c.bus.read32(CULL_ANSWER) as u64;
        }
    }

    pair_void!(
        old_emitter_render,
        new_emitter_render,
        ssx3_ee::s12::f_003708c0__generated,
        a_emitter_render
    );

    #[test]
    fn emitter_render_boundary() {
        fakes::boundary_mapped(
            old_emitter_render,
            new_emitter_render,
            120,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0037_08c0);
                c.hooks.miss = render_miss;
                put32(c, GAME_GP + 0x2a90, ER_CTX);
                fill(c, &mut r, ER_E, 0x200 / 4);
                fill(c, &mut r, ER_TOP, 0x80 / 4);
                fill(c, &mut r, ER_CTX, 0x6c00 / 4);
                fill(c, &mut r, ER_VT, 0x400 / 4);
                put32(c, ER_CTX + 0x10d8, ER_VT);
                put32(c, ER_CTX + 0xe84, ER_TOP + 0x14);
                put32(c, ER_CTX + 0x6b90, (seed % 4 != 0) as u32);
                for i in 0..16u32 {
                    put32(c, ER_CTX + 0xf50 + 4 * i, r.next_u32() >> (seed % 3 * 8));
                }
                for k in 0..8u32 {
                    put32(c, 0x0044_b420 + 4 * k, r.next_u32());
                }
                let delta = |seed: u32| [0i16, 4, -4][(seed % 3) as usize];
                set_slot(c, ER_VT, 0x158, 0, WORLD_TO_CLIP);
                put16(c, ER_VT + 0x158, delta(seed / 3) as u16);
                set_slot(c, ER_VT, 0x2e8, delta(seed / 5), ER_CULL);
                set_slot(c, ER_VT, 0x290, delta(seed / 7), FAKE_DRAW_TARGET);
                put32(c, CULL_ANSWER, (seed % 5 == 0) as u32);
                put32(c, ER_E + 4, r.next_u32() % 8);
                put32(c, ER_E + 8, r.next_u32() % 8);
                put32(c, ER_E + 0xc, (seed % 7 != 1) as u32);
                let progress = fbits((seed % 9) as f32 * 0.9 - 0.5);
                put32(c, ER_E + 0x184, progress);
                c.g[A0][0] = high_bits(&mut r, seed) | ER_E as u64;
            },
            render_map,
            &[],
        );
    }

    // --- Emitter_Load. ------------------------------------------------------------------------
    // Straight line: the stream's read virtual (the gated fake of `ReplayStream_Read` fills the
    // buffer with hashed words) with deltas 0/+4/-4/0x7ffc/MIN/random, the two stores before the
    // bounds call and the third after it. The whole stream lane reaches the read call in `a3`.

    pair_void!(
        old_emitter_load,
        new_emitter_load,
        ssx3_ee::s12::f_00370af8__generated,
        a_emitter_load
    );

    #[test]
    fn emitter_load_boundary() {
        const STREAM: u32 = F + 0x1100;
        const VT: u32 = F + 0x1200;
        fakes::boundary(old_emitter_load, new_emitter_load, 96, &|c, seed| {
            let mut r = prepare(c, seed, 0x0037_0af8);
            let this = F + 0x4000;
            fill(c, &mut r, this, 0x200 / 4);
            fill(c, &mut r, STREAM, 0x10 / 4);
            fill(c, &mut r, VT, 0x20 / 4);
            set_slot(c, VT, 0x10, delta_for(seed, &mut r), 0x0026_ea20);
            put32(c, STREAM, VT);
            put32(c, F + 0x2f00, r.next_u32());
            c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 2) | STREAM as u64;
        });
    }
}
