//! `flagset_2` (object), native (`docs/plans/single-loop.md`, cluster n22, list
//! `list-n22-object-flagset-2`): `Fence_Save` and `AnimObject_BuildMatrices` from
//! `src/object/flagset.cpp`.
//!
//! The fence, stream, anim-object, model and skeleton layouts stay in guest RAM where the
//! remaining register-level code still reads them, through the named offsets below. Calls into
//! code that is still register-level stay `call_full` calls by address with whole 64-bit argument
//! lanes (same-unit calls included), so the call logs match the generated bodies'.
//!
//! Held out of `TYPED` under Rule 4 (private guest-stack scratch written by a legacy callee and
//! passed on to another callee; the old register-level body stays in `ssx3-game`):
//!
//! - `Fence_Render` (0x0034d778): its `0xd0`-byte frame holds the renderer's view-data buffer at
//!   `frame+0x20` (the `0x40` bytes up to the saved `ra` at `frame+0x60`). The renderer virtual
//!   slot 43 (`vt+0x158`/`0x15c`) is called with the hidden sret pointer `a0 = frame+0x20` and
//!   writes that buffer; the cull slot 93 (`vt+0x2e8`/`0x2ec`) then receives the same pointer in
//!   `a3` (with the typed-fillable box vectors at `frame+0` and `frame+0x10` in `a1`/`a2`).
//!   Frontier: the callee-written `0x40`-byte buffer at `frame+0x20..0x60`, passed between calls.
//!
//! Floats: `AnimObject_BuildMatrices` scales each bone matrix's translation row with FPU `mul_s`
//! on [`FpuF32`] (including the `w * 1.0f` lane) and multiplies the matrices with the VU0
//! `mula`/`madda`/`madda`/`madd` order on [`VuF32`]. Not reproduced on purpose: cycle charges,
//! guest stack frames and saved registers, the old VU0/FPU register leftovers, stale argument
//! lanes for callees that ignore them, and event back-edge delivery timing (native code charges
//! no cycles, so the 60 Hz boundary fixtures never make an event due). Kernel services: none.

use crate::abi::arg64;
use crate::call::{call_ptr, Unwound, JOB_RA};
use crate::events::{deliver_event_here, event_due};
use crate::ps2f::{FpuF32, VuF32};
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;
type V4 = [VuF32; 4];

// --- Guest functions still called by address. --------------------------------------------------

/// `WorldObj_Save(self, stream)` (0x34fe90).
const WORLD_OBJ_SAVE: u32 = 0x0034_fe90;
/// `AnimObject_GetNodeIntersectMatrix(self, index)` (0x34e320).
const ANIM_OBJECT_GET_NODE_INTERSECT_MATRIX: u32 = 0x0034_e320;

// --- Guest data and offsets. -------------------------------------------------------------------

/// Stream v-table slot 1 (`Write`): signed halfword delta at `+8`, method at `+0xc`.
const STREAM_WRITE_SLOT: u32 = 0x08;
/// `Fence` fields saved by `Fence_Save`: `0x24` bytes at `+0x1c`.
const FENCE_SAVE_OFFSET: u32 = 0x1c;
const FENCE_SAVE_LEN: u32 = 0x24;

/// `AnimObject`, model and skeleton layouts.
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

/// Loop back-edge of `AnimObject_BuildMatrices` (event resume point).
const BUILD_MATRICES_BACK_EDGE: u32 = 0x0034_dda8;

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

/// The rows `rows` weighted by the four lanes of `v`, lane by lane: the old VU0 `mula` /
/// `madda` / `madda` / `madd` sequence.
fn row_combine(rows: [V4; 4], v: V4) -> V4 {
    std::array::from_fn(|l| {
        let acc = rows[0][l] * v[0];
        let acc = VuF32::madd(acc, rows[1][l], v[1]);
        let acc = VuF32::madd(acc, rows[2][l], v[2]);
        VuF32::madd(acc, rows[3][l], v[3])
    })
}

/// The VU0 matrix product `mul_scaled(a, b)`: `result[k] = row_combine(a, b[k])`.
fn vu_mul(a: [V4; 4], b: [V4; 4]) -> [V4; 4] {
    std::array::from_fn(|k| row_combine(a, b[k]))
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
/// `root` when it has none) and its animation matrix (from `AnimObject_GetNodeIntersectMatrix`
/// for animated bones, the bone's own matrix otherwise), with the model scale applied to the
/// translation row. Returns the live `v0` the old body leaves (the negative count when the
/// skeleton is empty, otherwise zero).
pub fn anim_object_build_matrices(
    c: &mut Cpu,
    self_full: u64,
    root_full: u64,
    out_full: u64,
) -> R<u64> {
    let this = self_full as u32;
    let root = root_full as u32;
    let out = out_full as u32;
    let model = c.lw(this.wrapping_add(ANIM_OBJECT_MODEL)) as u32;
    let skel = c.lw(model.wrapping_add(MODEL_SKELETON)) as u32;
    let scale = FpuF32(c.lw(model.wrapping_add(MODEL_SCALE)) as u32);
    let mut bone = c.lw(skel.wrapping_add(SKELETON_BONES)) as u32;
    let count = c.lw(skel.wrapping_add(SKELETON_BONE_COUNT));

    if (count as i64) <= 0 {
        return Ok(count);
    }

    let self_arg = sx(this);
    let mut counter: u32 = 0;
    let mut index: u32 = 0;
    loop {
        let animated = c.lw(bone.wrapping_add(BONE_ANIMATED));
        let parent = c.lw(bone.wrapping_add(BONE_PARENT));
        let dest = out.wrapping_add(index.wrapping_mul(MATRIX_BYTES));

        let matrix_ptr = if animated == 0 {
            c.lw(bone.wrapping_add(BONE_MATRIX)) as u32
        } else {
            let a1 = sx(counter);
            counter = counter.wrapping_add(1);
            call_full(
                c,
                ANIM_OBJECT_GET_NODE_INTERSECT_MATRIX,
                [self_arg, a1, 0, 0, 0, 0, 0, 0],
            )? as u32
        };

        let part = rows_at(c, matrix_ptr);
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
        if event_due(c) {
            deliver_event_here(c, BUILD_MATRICES_BACK_EDGE);
        }
    }
    Ok(0)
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

fn a_anim_object_build_matrices(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = anim_object_build_matrices(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0034_d960, a_fence_save, "Fence_Save"),
    (
        0x0034_dd18,
        a_anim_object_build_matrices,
        "AnimObject_BuildMatrices",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{fill, Rng, DATA};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, V0};
    use ssx3_ee_rt::cpu::sx;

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
    const CFG_ANIM_MAT_BASE: u32 = 0x10;
    const CFG_ANIM_MUT_ADDR: u32 = 0x18;
    const CFG_ANIM_MUT_VAL: u32 = 0x1c;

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

    fn fake_get_node_intersect_matrix(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_get_node_intersect_matrix),
                ssx3_ee::s11::f_0034e320__generated,
            );
        }
        let k = c.g[A1][0] as u32;
        let base = c.bus.read32(CFG + CFG_ANIM_MAT_BASE);
        let ptr = base.wrapping_add((k % 4) * MATRIX_BYTES);
        let target = c.bus.read32(CFG + CFG_ANIM_MUT_ADDR);
        if target != 0 {
            let value = c.bus.read32(CFG + CFG_ANIM_MUT_VAL);
            c.bus.write32(target, value);
        }
        c.g[V0][0] = sx(ptr);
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
            hook(
                addr_of_mut!(ssx3_ee::s11::OVERRIDE_0034E320),
                fake_get_node_intersect_matrix,
                prev_cell(fake_get_node_intersect_matrix),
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
    // index; multiple iterations; all four combinations in the loop; the fake's whole 64-bit
    // `a0`/`a1` arguments and per-call counter; still-bone part matrices aliasing the output
    // array; the skeleton count re-read every iteration (the fake shrinks it from 4 to 1 or
    // grows it from 2 to 4 on dedicated seeds); FPU scale edge/random/normal patterns. Event
    // delivery at the loop back-edge is not reached by the 60 Hz fixtures.

    #[test]
    fn anim_object_build_matrices_boundary() {
        const ENTRY: u32 = 0x0034_dd18;
        fakes::boundary(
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

                fill(c, &mut r, this, 0x80 / 4);
                fill(c, &mut r, model, 0x100 / 4);
                fill(c, &mut r, skel, 0x20 / 4);
                fill(c, &mut r, bones, 0x80 / 4);
                fill_floats(c, &mut r, parts, 0x300 / 4, (seed / 3) % 3);
                fill_floats(c, &mut r, out, 0x200 / 4, (seed / 3) % 3);
                fill_floats(c, &mut r, root, 0x40 / 4, (seed / 3) % 3);

                let scale = match seed % 3 {
                    0 => r.edge_f32(),
                    1 => r.next_u32(),
                    _ => (0.5f32 + (r.next_u32() % 100) as f32 / 100.0).to_bits(),
                };
                put32(c, model + MODEL_SKELETON, skel);
                put32(c, model + MODEL_SCALE, scale);
                put32(c, this + ANIM_OBJECT_MODEL, model);

                let mutation = match seed % 8 {
                    5 => Some(4u32),
                    6 => Some(1u32),
                    _ => None,
                };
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
                    let pattern = if mutation.is_some() && i == 0 {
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

                put32(c, CFG + CFG_ANIM_MAT_BASE, parts + 0x200);
                if let Some(new_count) = mutation {
                    put32(c, CFG + CFG_ANIM_MUT_ADDR, skel + SKELETON_BONE_COUNT);
                    put32(c, CFG + CFG_ANIM_MUT_VAL, new_count);
                } else {
                    put32(c, CFG + CFG_ANIM_MUT_ADDR, 0);
                    put32(c, CFG + CFG_ANIM_MUT_VAL, 0);
                }

                c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | root as u64;
                c.g[A2][0] = high_bits(&mut r, seed / 3) | out as u64;
                c.g[A3][0] = full64(&mut r);
            },
        );
    }
}
