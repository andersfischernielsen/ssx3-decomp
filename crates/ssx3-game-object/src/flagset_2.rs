//! `flagset_2` (object), native (`docs/plans/single-loop.md`, cluster n22, list
//! `list-n22-object-flagset-2`): `Fence_Save` and `AnimObject_BuildMatrices` from
//! `src/object/flagset.cpp`.
//!
//! The fence, stream, anim-object, model and skeleton layouts stay in guest RAM where the
//! remaining register-level code still reads them, through the named offsets below. Calls into
//! code that is still register-level stay `call_full` calls by address with whole 64-bit argument
//! lanes (same-unit calls included), so the call logs match the generated bodies'.
//!
//! `Fence_Render` (0x0034d778) is typed here: it lends (`scratch::lend`) `0x60` bytes for the
//! culling box at `+0`/`+0x10` and the hidden `0x40`-byte matrix the renderer's virtual slot 43
//! writes at `+0x20`, which is passed on in `a3` to the cull slot 93 (typed code never reads it
//! back). The render-state push and the fence model load check are the group renderer's helpers in
//! `flagset`.
//!
//! Floats: `AnimObject_BuildMatrices` scales each bone matrix's translation row with FPU `mul_s`
//! on [`FpuF32`] (including the `w * 1.0f` lane) and multiplies the matrices with the VU0
//! `mula`/`madda`/`madda`/`madd` order on [`VuF32`]. Not reproduced on purpose: cycle charges,
//! guest stack frames and saved registers, the old VU0/FPU register leftovers, stale argument
//! lanes for callees that ignore them, and the old loop's event back-edge (native code charges no
//! cycles). Kernel services: none.

use crate::abi::arg64;
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::flagset::copy_render_state;
use crate::ps2f::{FpuF32, VuF32, combine_rows};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::obj_node::node_instance;
use ssx3_game_base::scratch::lend;
use ssx3_game_base::world::{current_cache, instance_loaded};
use ssx3_game_intersect::object_transform_access::node_intersect_matrix;

type R<T> = Result<T, Unwound>;
type V4 = [VuF32; 4];

// --- Guest functions still called by address. --------------------------------------------------

/// `WorldObj_Save(self, stream)` (0x34fe90).
const WORLD_OBJ_SAVE: u32 = 0x0034_fe90;
/// `AnimObject_GetNodeIntersectMatrix(self, index)` (0x34e320): its value core
/// `node_intersect_matrix` is called directly; the tests drop the old body's call.
#[cfg(test)]
const ANIM_OBJECT_GET_NODE_INTERSECT_MATRIX: u32 = 0x0034_e320;

// --- Guest data and offsets. -------------------------------------------------------------------

/// Stream v-table slot 1 (`Write`): signed halfword delta at `+8`, method at `+0xc`.
const STREAM_WRITE_SLOT: u32 = 0x08;
/// `Fence` fields saved by `Fence_Save`: `0x24` bytes at `+0x1c`.
const FENCE_SAVE_OFFSET: u32 = 0x1c;
const FENCE_SAVE_LEN: u32 = 0x24;

/// `AnimObject` (the `cAnimNode`): its node at `+0x14` (the instance word at `+0x18` of the
/// node is the model), and the model and skeleton layouts.
const ANIM_OBJECT_NODE: u32 = 0x14;
#[cfg(test)]
const ANIM_OBJECT_MODEL: u32 = 0x2c;
const MODEL_SKELETON: u32 = 0x80;
const MODEL_SCALE: u32 = 0x84;
const SKELETON_BONE_COUNT: u32 = 0x04;
const SKELETON_BONES: u32 = 0x08;

/// One skeleton bone (`0x10` bytes) and the parent sentinel.
const BONE_PARENT: u32 = 0x00;
const BONE_ANIMATED: u32 = 0x08;
const BONE_MATRIX: u32 = 0x0c;
const BONE_STRIDE: u32 = 0x10;
const NO_PARENT: u64 = u64::MAX;

/// A matrix row is `0x10` bytes and a matrix `0x40` bytes.
const MATRIX_ROW: u32 = 0x10;
const MATRIX_BYTES: u32 = 0x40;

/// `Fence` fields read by `Fence_Render`: the fence model (`+0x18`) and the draw handler (`+0x40`).
const FENCE_MODEL: u32 = 0x18;
const FENCE_HANDLER: u32 = 0x40;
/// The fence model: culling box (`+0x60`, `+0x6c`), position (`+0x10`), draw argument (`+0x94`).
const FMODEL_POS: u32 = 0x10;
const FMODEL_BOX_MIN: u32 = 0x60;
const FMODEL_BOX_MAX: u32 = 0x6c;
const FMODEL_DRAW_ARG: u32 = 0x94;
/// The render context (`gp + 0x2a90`): state-stack top `+0xe84`, virtual table `+0x10d8` (slot 43
/// `+0x158`, cull slot 93 `+0x2e8`, draw slot 96 `+0x300`); the handler's draw slot 7 is at `+0x38`.
const GP_RENDER_CTX: u32 = 0x2a90;
const CTX_STACK_TOP: u32 = 0xe84;
const CTX_VTABLE: u32 = 0x10d8;
const CTX_SLOT_MATRIX: u32 = 0x158;
const CTX_SLOT_CULL: u32 = 0x2e8;
const CTX_SLOT_DRAW: u32 = 0x300;
const HANDLER_VTABLE: u32 = 0x04;
const HANDLER_DRAW_SLOT: u32 = 0x38;
const RENDER_STATE_SIZE: u32 = 0x14;
/// The bytes `Fence_Render` lends to the cull: the box (`+0`, `+0x10`) and the view data slot 43
/// writes (`+0x20..0x60`).
const FENCE_CULL_BYTES: u32 = 0x60;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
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
fn wrq(c: &mut Cpu, a: u32, v: V4) {
    let q =
        (v[0].0 as u128) | (v[1].0 as u128) << 32 | (v[2].0 as u128) << 64 | (v[3].0 as u128) << 96;
    c.bus.write128(a, q);
}

/// The four rows of the matrix at `mat`.
fn rows_at(c: &mut Cpu, mat: u32) -> [V4; 4] {
    [
        rdq(c, mat),
        rdq(c, mat.wrapping_add(MATRIX_ROW)),
        rdq(c, mat.wrapping_add(2 * MATRIX_ROW)),
        rdq(c, mat.wrapping_add(3 * MATRIX_ROW)),
    ]
}

/// The VU0 matrix product `mul_scaled(a, b)`.
fn vu_mul(a: [V4; 4], b: [V4; 4]) -> [V4; 4] {
    b.map(|row| combine_rows(&a, row))
}

/// The bone matrix with its translation row scaled by `(scale, scale, scale, 1.0f)` through the
/// FPU `mul_s` operation (including the `w` lane times `1.0f`).
fn scale_translation(row: V4, scale: FpuF32) -> V4 {
    [
        VuF32((FpuF32(row[0].0) * scale).0),
        VuF32((FpuF32(row[1].0) * scale).0),
        VuF32((FpuF32(row[2].0) * scale).0),
        VuF32((FpuF32(row[3].0) * FpuF32::ONE).0),
    ]
}

fn write_matrix(c: &mut Cpu, base: u32, rows: [V4; 4]) {
    for (k, row) in rows.into_iter().enumerate() {
        wrq(c, base.wrapping_add(MATRIX_ROW * k as u32), row);
    }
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

// --- Fence_Save (0x34d960). ---------------------------------------------------------------------

/// `void Fence_Save(Fence* self, Stream* stream)` (0x34d960): call `WorldObj_Save(self, stream)`,
/// re-read the stream's v-table, and write the `0x24` bytes at `self + 0x1c` through slot 1.
pub fn fence_save(c: &mut Cpu, self_full: u64, stream_full: u64) -> R<()> {
    call_full(
        c,
        WORLD_OBJ_SAVE,
        [self_full, stream_full, 0, 0, 0, 0, 0, 0],
    )?;
    let stream = stream_full as u32;
    let vt = rd32(c, stream);
    let delta = c.lh(vt.wrapping_add(STREAM_WRITE_SLOT)) as u32;
    let target = c.lw(vt.wrapping_add(STREAM_WRITE_SLOT + 4)) as u32;
    let a0 = sx(stream.wrapping_add(delta));
    let a1 = sx((self_full as u32).wrapping_add(FENCE_SAVE_OFFSET));
    call_full(c, target, [a0, a1, FENCE_SAVE_LEN as u64, 0, 0, 0, 0, 0])?;
    Ok(())
}

// --- AnimObject_BuildMatrices (0x34dd18). -------------------------------------------------------

/// `void AnimObject_BuildMatrices(AnimObject* self, const sFsMtx* root, sFsMtx* out)`
/// (0x34dd18): one matrix per skeleton bone, `out[i]`, from the bone's parent (`out[parent]`, or
/// `root` when it has none) and its animation matrix (for animated bones the rows of the frame's
/// intersect matrix by value from `node_intersect_matrix`, the core of
/// `AnimObject_GetNodeIntersectMatrix`; the bone's own matrix otherwise), with the model scale
/// applied to the translation row. Returns the live `v0` the old body leaves (the negative count
/// when the skeleton is empty, otherwise zero).
pub fn anim_object_build_matrices(
    c: &mut Cpu,
    self_full: u64,
    root_full: u64,
    out_full: u64,
) -> R<u64> {
    let this = self_full as u32;
    let root = root_full as u32;
    let out = out_full as u32;
    let model = node_instance(c, this.wrapping_add(ANIM_OBJECT_NODE));
    let skel = c.lw(model.wrapping_add(MODEL_SKELETON)) as u32;
    let scale = FpuF32(c.lw(model.wrapping_add(MODEL_SCALE)) as u32);
    let mut bone = c.lw(skel.wrapping_add(SKELETON_BONES)) as u32;
    let count = c.lw(skel.wrapping_add(SKELETON_BONE_COUNT));

    if (count as i64) <= 0 {
        return Ok(count);
    }

    let mut counter: u32 = 0;
    let mut index: u32 = 0;
    loop {
        let animated = c.lw(bone.wrapping_add(BONE_ANIMATED));
        let parent = c.lw(bone.wrapping_add(BONE_PARENT));
        let dest = out.wrapping_add(index.wrapping_mul(MATRIX_BYTES));

        let part = if animated == 0 {
            let matrix_ptr = c.lw(bone.wrapping_add(BONE_MATRIX)) as u32;
            rows_at(c, matrix_ptr)
        } else {
            // The frame's intersect matrix by value (the typed `FrameMatrix`, or the identity).
            let rows = node_intersect_matrix(c, this, counter);
            counter = counter.wrapping_add(1);
            rows.map(|row| row.map(VuF32))
        };
        let local = [part[0], part[1], part[2], scale_translation(part[3], scale)];
        let base = if parent == NO_PARENT {
            rows_at(c, root)
        } else {
            let parent_at = out.wrapping_add((parent as u32).wrapping_shl(6));
            rows_at(c, parent_at)
        };
        let product = vu_mul(base, local);
        write_matrix(c, dest, product);

        index = index.wrapping_add(1);
        let count_now = c.lw(skel.wrapping_add(SKELETON_BONE_COUNT)) as i64;
        let more = (sx(index) as i64) < count_now;
        bone = bone.wrapping_add(BONE_STRIDE);
        if !more {
            break;
        }
    }
    Ok(0)
}

// --- Fence_Render (0x0034d778). ----------------------------------------------------------------

#[inline]
fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// `void Fence_Render(Fence* self)` (0x0034d778): return when the fence model is not loaded;
/// cull the model's box (the camera matrix from slot 43 lent to cull slot 93; an answer of 1
/// skips the draw); otherwise push a render state with blend word `0x14`, draw the model through
/// the fence's handler (slot 7) or the context (slot 96) and pop the state. Returns the whole
/// `v0` the old body left: 0 when not loaded, 1 when culled, otherwise the popped stack top.
///
/// Not reproduced on purpose: cycle charges.
pub fn fence_render(c: &mut Cpu, this_full: u64) -> R<u64> {
    let this = this_full as u32;
    let gp = c.g[GP][0] as u32;
    let model = rd32(c, this.wrapping_add(FENCE_MODEL));
    let cache = current_cache(c);
    if !instance_loaded(c, cache, model) {
        return Ok(0);
    }
    let ctx = rd32(c, gp.wrapping_add(GP_RENDER_CTX));
    let top_at = ctx.wrapping_add(CTX_STACK_TOP);
    // The culling box (`+0`, `+0x10`) and the view data slot 43 writes (`+0x20`), lent to the
    // two virtual calls.
    let culled = lend(c, FENCE_CULL_BYTES, |c, frame| {
        let vt = rd32(c, ctx.wrapping_add(CTX_VTABLE));
        let model = rd32(c, this.wrapping_add(FENCE_MODEL));
        let cull_delta = c.lh(vt.wrapping_add(CTX_SLOT_CULL)) as u32;
        let cull_this = ctx.wrapping_add(cull_delta);
        for k in 0..3u32 {
            let lo = rd32(c, model.wrapping_add(FMODEL_BOX_MIN + 4 * k));
            wr32(c, frame.wrapping_add(4 * k), lo);
            let hi = rd32(c, model.wrapping_add(FMODEL_BOX_MAX + 4 * k));
            wr32(c, frame.wrapping_add(0x10 + 4 * k), hi);
        }
        wr32(c, frame.wrapping_add(0xc), FpuF32::ONE.0);
        wr32(c, frame.wrapping_add(0x1c), FpuF32::ONE.0);
        let matrix_vt = rd32(c, ctx.wrapping_add(CTX_VTABLE));
        let matrix_delta = c.lh(matrix_vt.wrapping_add(CTX_SLOT_MATRIX)) as u32;
        let matrix_fn = rd32(c, matrix_vt.wrapping_add(CTX_SLOT_MATRIX + 4));
        call_full(
            c,
            matrix_fn,
            [
                sx(frame.wrapping_add(0x20)),
                sx(ctx.wrapping_add(matrix_delta)),
                0,
                0,
                0,
                0,
                0,
                0,
            ],
        )?;
        let cull_fn = rd32(c, vt.wrapping_add(CTX_SLOT_CULL + 4));
        call_full(
            c,
            cull_fn,
            [
                sx(cull_this),
                sx(frame),
                sx(frame.wrapping_add(0x10)),
                sx(frame.wrapping_add(0x20)),
                0,
                0,
                0,
                0,
            ],
        )
    })?;
    if culled == 1 {
        return Ok(1);
    }

    // `*(top + 1) = *top; *++top` with the new state's blend word set to 5.
    let top = rd32(c, top_at);
    copy_render_state(c, top, top.wrapping_add(RENDER_STATE_SIZE));
    let top = rd32(c, top_at);
    wr32(c, top_at, top.wrapping_add(RENDER_STATE_SIZE));
    let word = rd32(c, top.wrapping_add(0x18));
    wr32(c, top.wrapping_add(0x18), (word & !0x7c) | 0x14);

    let model = rd32(c, this.wrapping_add(FENCE_MODEL));
    let handler = rd32(c, this.wrapping_add(FENCE_HANDLER));
    let pos = model.wrapping_add(FMODEL_POS);
    if handler != 0 {
        let handler_vt = rd32(c, handler.wrapping_add(HANDLER_VTABLE));
        let draw_arg = rd32(c, model.wrapping_add(FMODEL_DRAW_ARG));
        let delta = c.lh(handler_vt.wrapping_add(HANDLER_DRAW_SLOT)) as u32;
        let target = rd32(c, handler_vt.wrapping_add(HANDLER_DRAW_SLOT + 4));
        call_full(
            c,
            target,
            [
                sx(handler.wrapping_add(delta)),
                sx(pos),
                sx(draw_arg),
                0,
                0,
                0,
                0,
                0,
            ],
        )?;
    } else {
        let draw_vt = rd32(c, ctx.wrapping_add(CTX_VTABLE));
        let delta = c.lh(draw_vt.wrapping_add(CTX_SLOT_DRAW)) as u32;
        let target = rd32(c, draw_vt.wrapping_add(CTX_SLOT_DRAW + 4));
        call_full(
            c,
            target,
            [sx(ctx.wrapping_add(delta)), sx(model), 0, 0, 0, 0, 0, 0],
        )?;
    }
    let popped = rd32(c, top_at).wrapping_sub(RENDER_STATE_SIZE);
    wr32(c, top_at, popped);
    Ok(sx(popped))
}

// --- Adapters. ---------------------------------------------------------------------------------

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

fn a_fence_save(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = fence_save(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_fence_render(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = fence_render(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_anim_object_build_matrices(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = anim_object_build_matrices(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0034_d778, a_fence_render, "Fence_Render"),
    (0x0034_d960, a_fence_save, "Fence_Save"),
    (
        0x0034_dd18,
        a_anim_object_build_matrices,
        "AnimObject_BuildMatrices",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::hold_live;
    use crate::difftest::{DATA, GAME_GP, Rng, fill};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, V0};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_game_base::obj_node::FrameMatrix;
    use ssx3_game_base::world::World;

    /// This module's gate word and magic (`target/gate/native/n22/gates.tsv` row `flagset_2`).
    const GATE: u32 = DATA + 0x2ba0;
    const MAGIC: u32 = 0x5e22_000b;

    // This module's fixture range: DATA + 0x80000 .. 0x8f000.
    const FIX: u32 = DATA + 0x8_0000;
    const RESULT: u32 = FIX + 0x000;
    const CFG: u32 = FIX + 0x100;

    // `CFG` words for the fake callees.
    const CFG_SAVE_MUT_VT: u32 = 0x00;
    const CFG_SAVE_RET: u32 = 0x08;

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

    fn fill_floats(c: &mut Cpu, r: &mut Rng, at: u32, words: u32, mode: u32) {
        for i in 0..words {
            let v = match mode {
                0 => r.edge_f32(),
                1 => r.next_u32(),
                _ => r.f32(4.0),
            };
            c.bus.write32(at.wrapping_add(4 * i), v);
        }
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write64(RESULT, 0);
        for i in 0..0x40 / 4 {
            put32(c, CFG + 4 * i, 0);
        }
        arm(c);
        r
    }

    // --- Gated fake callees. -------------------------------------------------------------------

    fn fake_world_obj_save(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_world_obj_save),
                ssx3_ee::s11::f_0034fe90__generated,
            );
        }
        let stream = c.g[A1][0] as u32;
        let new_vt = c.bus.read32(CFG + CFG_SAVE_MUT_VT);
        if new_vt != 0 {
            c.bus.write32(stream, new_vt);
        }
        c.g[V0][0] = c.bus.read64(CFG + CFG_SAVE_RET);
        c.pc = c.g[RA][0] as u32;
    }

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            use std::ptr::addr_of_mut;
            hook(
                addr_of_mut!(ssx3_ee::s11::OVERRIDE_0034FE90),
                fake_world_obj_save,
                prev_cell(fake_world_obj_save),
            );
        });
        c.bus.write32(GATE, MAGIC);
    }

    fn old_fence_save(c: &mut Cpu) {
        ssx3_ee::s11::f_0034d960__generated(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn new_fence_save(c: &mut Cpu) {
        a_fence_save(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn old_anim_object_build_matrices(c: &mut Cpu) {
        ssx3_ee::s11::f_0034dd18__generated(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn new_anim_object_build_matrices(c: &mut Cpu) {
        a_anim_object_build_matrices(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    // --- Fence_Save. --------------------------------------------------------------------------
    // Straight line (no branches): whole 64-bit `self`/`stream` forwarded to `WorldObj_Save`;
    // the fake optionally repoints the stream's v-table so the post-call reload is exercised;
    // signed delta variants (`0`, `+4`, `-4`, `0x7ffc`, `-0x8000`, random aligned) and high bits
    // in both incoming pointers.

    #[test]
    fn fence_save_boundary() {
        const ENTRY: u32 = 0x0034_d960;
        fakes::boundary(old_fence_save, new_fence_save, 32, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY);
            let this = FIX + 0x1000;
            let stream = FIX + 0x2000;
            let vt1 = FIX + 0x3000;
            let vt2 = FIX + 0x3100;
            fill(c, &mut r, this, 0x60 / 4);
            fill(c, &mut r, stream, 0x20 / 4);
            fill(c, &mut r, vt1, 0x20 / 4);
            fill(c, &mut r, vt2, 0x20 / 4);
            put32(c, stream, vt1);
            let d1 = delta_for(seed, &mut r);
            let d2 = delta_for(seed / 3 + 1, &mut r);
            put16(c, vt1 + STREAM_WRITE_SLOT, d1 as u16);
            put32(c, vt1 + STREAM_WRITE_SLOT + 4, fakes::FAKE);
            put16(c, vt2 + STREAM_WRITE_SLOT, d2 as u16);
            put32(c, vt2 + STREAM_WRITE_SLOT + 4, fakes::FAKE);
            c.bus.write64(CFG + CFG_SAVE_RET, full64(&mut r));
            let new_vt = if seed % 3 == 0 { vt2 } else { 0 };
            put32(c, CFG + CFG_SAVE_MUT_VT, new_vt);
            c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 2) | stream as u64;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- AnimObject_BuildMatrices. ------------------------------------------------------------
    // Branches: empty skeleton count (`0`, `-1`, `-2`, leaving the count word in `v0`) and
    // positive counts; still vs animated bones, each with a root parent (`-1`) and a parent
    // index; multiple iterations; all four combinations in the loop; still-bone part matrices
    // aliasing the output array; FPU scale edge/random/normal patterns. Animated bones take the
    // frame's intersect matrix by value from `node_intersect_matrix`: the old side runs the real
    // `AnimObject_GetNodeIntersectMatrix` (its call dropped by the map), over a frame table at
    // `self + 0x48` (or none: the identity in rodata, written by the fixture) whose frames are
    // live `FrameMatrix` objects on half the seeds. The skeleton count is re-read every
    // iteration, but nothing in the loop changes it any more (the old fake that shrank or grew
    // it stood in for the getter call the typed side no longer makes).

    /// The typed side reads the frame matrices by value: the old body's call of the getter is
    /// not compared.
    fn drop_node_matrix(c: &mut Cpu, r: &[u64; 7]) -> fakes::Map {
        if r[0] as u32 == ANIM_OBJECT_GET_NODE_INTERSECT_MATRIX {
            fakes::Map::Drop(0)
        } else {
            fakes::kernel_map(c, r)
        }
    }

    /// The `cAnimNode` frame table word the getter reads at `self` and the engine's identity
    /// matrix (`t4mat_Identity`, the answer without a table).
    const ANIM_FRAMES: u32 = 0x48;
    const IDENTITY_MATRIX: u32 = 0x004f_f1a0;
    /// A mesh frame (`cMeshAnimFrame`) and its intersect matrix.
    const FRAME_SIZE: u32 = 0xd0;
    const FRAME_MATRIX: u32 = 0x90;

    #[test]
    fn anim_object_build_matrices_boundary() {
        const ENTRY: u32 = 0x0034_dd18;
        fakes::boundary_mapped(
            old_anim_object_build_matrices,
            new_anim_object_build_matrices,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                let this = FIX + 0x4000;
                let model = FIX + 0x4100;
                let skel = FIX + 0x4200;
                let bones = FIX + 0x4400;
                let out = FIX + 0x5000;
                let root = FIX + 0x6000;
                let parts = FIX + 0x7000;
                let frames = FIX + 0x9000;

                fill(c, &mut r, this, 0x80 / 4);
                fill(c, &mut r, model, 0x100 / 4);
                fill(c, &mut r, skel, 0x20 / 4);
                fill(c, &mut r, bones, 0x80 / 4);
                fill_floats(c, &mut r, parts, 0x300 / 4, (seed / 3) % 3);
                fill_floats(c, &mut r, out, 0x200 / 4, (seed / 3) % 3);
                fill_floats(c, &mut r, root, 0x40 / 4, (seed / 3) % 3);
                fill(c, &mut r, frames, 8 * FRAME_SIZE / 4);
                for k in 0..8 {
                    let at = frames + k * FRAME_SIZE + FRAME_MATRIX;
                    fill_floats(c, &mut r, at, MATRIX_BYTES / 4, (seed / 3 + k) % 3);
                }
                fill_floats(c, &mut r, IDENTITY_MATRIX, MATRIX_BYTES / 4, 2);
                let table = if seed % 7 == 4 { 0 } else { frames };
                put32(c, this + ANIM_FRAMES, table);

                let scale = match seed % 3 {
                    0 => r.edge_f32(),
                    1 => r.next_u32(),
                    _ => (0.5f32 + (r.next_u32() % 100) as f32 / 100.0).to_bits(),
                };
                put32(c, model + MODEL_SKELETON, skel);
                put32(c, model + MODEL_SCALE, scale);
                put32(c, this + ANIM_OBJECT_MODEL, model);

                let first_animated = matches!(seed % 8, 5 | 6);
                let count = if seed % 8 < 3 {
                    [0u32, 0xffff_ffff, 0xffff_fffe][(seed % 8) as usize]
                } else if seed % 8 == 5 {
                    2
                } else if seed % 8 == 6 {
                    4
                } else {
                    1 + (seed % 5)
                };
                put32(c, skel + SKELETON_BONE_COUNT, count);
                put32(c, skel + SKELETON_BONES, bones);

                for i in 0..8u32 {
                    let pattern = if first_animated && i == 0 {
                        2
                    } else {
                        (seed / 3 + i) % 4
                    };
                    let parent = match pattern {
                        0 | 2 => 0xffff_ffffu32,
                        _ => (i + seed) % 8,
                    };
                    let animated = if pattern >= 2 { 1 + (seed & 7) } else { 0 };
                    let matrix_ptr = if pattern < 2 && seed % 11 == 3 {
                        out.wrapping_add(((i * 2) % 8) * MATRIX_BYTES)
                    } else {
                        parts.wrapping_add(i * MATRIX_BYTES)
                    };
                    let b = bones + BONE_STRIDE * i;
                    put32(c, b + BONE_PARENT, parent);
                    put32(c, b + BONE_ANIMATED, animated);
                    put32(c, b + BONE_MATRIX, matrix_ptr);
                }

                c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | root as u64;
                c.g[A2][0] = high_bits(&mut r, seed / 3) | out as u64;
                c.g[A3][0] = full64(&mut r);
                if r.next_u32() % 2 == 0 {
                    for k in 0..8 {
                        crate::difftest::adopt_stale::<FrameMatrix>(c, frames + k * FRAME_SIZE);
                    }
                }
            },
            drop_node_matrix,
            &[],
        );
    }

    // --- n47: Fence_Render. --------------------------------------------------------------------

    /// Second gate for the real-address cull fake.
    const GATE2: u32 = DATA + 0x2ba8;
    const MAGIC2: u32 = 0x5e47_0002;
    const CFG2: u32 = FIX + 0x200;
    const CFG2_CULL_N: u32 = CFG2;
    const CFG2_CULL: u32 = CFG2 + 0x10;
    const CFG2_DRAW_N: u32 = CFG2 + 0x8;
    const LOG2: u32 = FIX + 0x8000;
    const JOURNAL2: u32 = FIX + 0x300;
    /// A real function address standing in for the render context's cull slot.
    const CULL_FN: u32 = 0x0034_b168;
    /// The same for the handler's draw slot.
    const DRAW_FN: u32 = 0x0034_c2e0;

    const RF_FENCE: u32 = FIX + 0x1000;
    const RF_MODEL: u32 = FIX + 0x1400;
    const RF_CTX: u32 = FIX + 0x2000;
    const RF_CVT: u32 = FIX + 0x4000;
    const RF_STATES: u32 = FIX + 0x4400;
    const RF_HOLDER: u32 = FIX + 0x4800;
    const RF_BASE: u32 = FIX + 0x5000;
    const RF_HANDLER: u32 = FIX + 0x6000;
    const RF_HVT: u32 = FIX + 0x6100;

    /// Copy `len` guest bytes (the stack buffers a typed body fills and lends to a callee) out of
    /// the stack window, where the RAM comparison can see them.
    fn copy_guest(c: &mut Cpu, src: u32, dst: u32, len: u32) {
        for i in 0..len {
            let b = c.bus.read8(src.wrapping_add(i));
            c.bus.write8(dst.wrapping_add(i), b);
        }
    }

    /// A journaled register: a pointer into the stack window below the fixture's `sp` (the two
    /// sides lay their lent buffers out differently there) is one token, as in the call log.
    fn stack_token(v: u64) -> u64 {
        let sp = crate::difftest::SP;
        crate::difftest::vectors::value_or_stack(v, &(sp.wrapping_sub(0x4000)..sp))
    }

    fn fake_cull(c: &mut Cpu) {
        if c.bus.read32(GATE2) != MAGIC2 {
            return fall_back(c, prev_cell(fake_cull), ssx3_ee::s11::f_0034b168__generated);
        }
        let n = c.bus.read32(CFG2_CULL_N);
        let answer = c.bus.read64(CFG2_CULL + 8 * (n % 8));
        c.bus.write32(CFG2_CULL_N, n + 1);
        let at = JOURNAL2 + 0x20 * (n % 8);
        for (i, r) in [A0, A1, A2, A3].into_iter().enumerate() {
            let v = stack_token(c.g[r][0]);
            c.bus.write64(at + 8 * i as u32, v);
        }
        // The box (`a1`, `a2` = `a1 + 0x10`) and the hidden matrix (`a3`).
        let (box_at, matrix_at) = (c.g[A1][0] as u32, c.g[A3][0] as u32);
        copy_guest(c, box_at, LOG2 + 0x80 * (n % 8), 0x20);
        copy_guest(c, matrix_at, LOG2 + 0x80 * (n % 8) + 0x20, 0x40);
        c.g[V0][0] = answer;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_draw(c: &mut Cpu) {
        if c.bus.read32(GATE2) != MAGIC2 {
            return fall_back(c, prev_cell(fake_draw), ssx3_ee::s11::f_0034c2e0__generated);
        }
        let n = c.bus.read32(CFG2_DRAW_N);
        c.bus.write32(CFG2_DRAW_N, n + 1);
        let at = JOURNAL2 + 0x100 + 0x20 * (n % 8);
        for (i, r) in [A0, A1, A2, A3].into_iter().enumerate() {
            let v = stack_token(c.g[r][0]);
            c.bus.write64(at + 8 * i as u32, v);
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn arm2(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            use std::ptr::addr_of_mut;
            hook(
                addr_of_mut!(ssx3_ee::s11::OVERRIDE_0034B168),
                fake_cull,
                prev_cell(fake_cull),
            );
            hook(
                addr_of_mut!(ssx3_ee::s11::OVERRIDE_0034C2E0),
                fake_draw,
                prev_cell(fake_draw),
            );
        });
        c.bus.write32(GATE2, MAGIC2);
    }

    fn old_fence_render(c: &mut Cpu) {
        ssx3_ee::s11::f_0034d778__generated(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn new_fence_render(c: &mut Cpu) {
        a_fence_render(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    // --- Fence_Render. -------------------------------------------------------------------------
    // Branches: model not loaded (load byte 0xff loaded; byte 1..3 loaded only when the table
    // state is 6 and the slot state 3: not-loaded returns 0 with no call); cull answers 1 (return
    // 1 after the matrix and cull calls), 0, 2 and 0x1_0000_0001 (drawn); handler present (slot 7
    // with the model position, the draw argument and a3 = 0) and absent (context slot 96 with the
    // model); signed deltas; the compared result is the whole v0 (0, 1 or the popped stack top).

    #[test]
    fn fence_render_boundary() {
        const ENTRY: u32 = 0x0034_d778;
        fakes::boundary(old_fence_render, new_fence_render, 120, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY);
            arm2(c);
            fill(c, &mut r, RF_STATES, 0x80 / 4);
            put32(c, GAME_GP + 0x16c8, RF_HOLDER);
            put32(c, RF_HOLDER, RF_BASE);
            hold_live::<World>(c, RF_HOLDER);
            for b in 0..4u32 {
                let state = if (seed + b) % 3 == 0 { 5 } else { 6 };
                put32(c, RF_BASE + 8 * b + 0x24, state);
            }
            for h in -1i32..=2 {
                let state = if ((seed / 3) as i32 + h).rem_euclid(2) == 0 {
                    3
                } else {
                    4
                };
                put32(c, RF_BASE.wrapping_add((0x3f0 + 0x18 * h) as u32), state);
            }
            put32(c, GAME_GP + GP_RENDER_CTX, RF_CTX);
            put32(c, RF_CTX + CTX_STACK_TOP, RF_STATES + RENDER_STATE_SIZE);
            put32(c, RF_CTX + CTX_VTABLE, RF_CVT);
            put16(c, RF_CVT + CTX_SLOT_MATRIX, delta_for(seed, &mut r) as u16);
            put32(c, RF_CVT + CTX_SLOT_MATRIX + 4, fakes::FAKE);
            put16(
                c,
                RF_CVT + CTX_SLOT_CULL,
                delta_for(seed / 2, &mut r) as u16,
            );
            put32(c, RF_CVT + CTX_SLOT_CULL + 4, CULL_FN);
            put16(
                c,
                RF_CVT + CTX_SLOT_DRAW,
                delta_for(seed / 3, &mut r) as u16,
            );
            put32(c, RF_CVT + CTX_SLOT_DRAW + 4, fakes::FAKE + 0x10);
            for k in 0..8u32 {
                let answer: u64 = [1, 0, 2, 0x1_0000_0001, 0][((seed + k) % 5) as usize];
                c.bus.write64(CFG2_CULL + 8 * k, answer);
            }

            fill(c, &mut r, RF_FENCE, 0x60 / 4);
            fill(c, &mut r, RF_MODEL, 0x100 / 4);
            put32(c, RF_FENCE + FENCE_MODEL, RF_MODEL);
            let handler = if seed % 2 == 0 { RF_HANDLER } else { 0 };
            put32(c, RF_FENCE + FENCE_HANDLER, handler);
            put32(c, RF_HANDLER + HANDLER_VTABLE, RF_HVT);
            put16(
                c,
                RF_HVT + HANDLER_DRAW_SLOT,
                delta_for(seed / 5, &mut r) as u16,
            );
            put32(c, RF_HVT + HANDLER_DRAW_SLOT + 4, DRAW_FN);
            let byte = [0xffu8, 1, 2, 3][((seed / 4) % 4) as usize];
            c.bus.write8(RF_MODEL + 0x7d, byte);
            let slot = [-1i16, 0, 1, 2][((seed / 7) % 4) as usize];
            put16(c, RF_MODEL + 0x7e, slot as u16);
            c.g[A0][0] = high_bits(&mut r, seed) | RF_FENCE as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
            // The slot-43 fake writes no view data, so the cull fake logs the stale words: the
            // old body's at its frame (`sp - 0xd0 + 0x20`), the typed side's in the buffer it
            // lends (`sp - FENCE_CULL_BYTES`, aligned, `+ 0x20`). Give both the same words.
            let sp = crate::difftest::SP;
            let old_view = sp - 0xd0 + 0x20;
            let new_view = (sp.wrapping_sub(FENCE_CULL_BYTES) & !0xf) + 0x20;
            for k in 0..0x10u32 {
                let w = c.bus.read32(old_view + 4 * k);
                c.bus.write32(new_view + 4 * k, w);
            }
        });
    }
}
