//! `splinemodifier_3` (object system), native (`docs/plans/single-loop.md`, cluster n22, list
//! `list-n22-object-splinemodifier-3`): the multi-spline modifier's description constructor,
//! array allocation and instance cloning.
//!
//! The modifier and its descriptor/model/instance records stay in guest RAM at their original
//! layouts and are reached through the named offsets below. Calls into code that is still
//! register-level stay `call_full` calls by address with whole 64-bit argument lanes (same-unit
//! calls included), so the call logs match the generated bodies'.
//!
//! Held out of `TYPED` under Rule 4 (private guest-stack scratch written by a legacy callee, read
//! back by the caller and passed on to another callee; the old register-level bodies stay in
//! `ssx3-game`):
//!
//! - `RailModifier_ctor` (0x0035b708): its `0xc0`-byte frame is handed to `nash_Nash_findkey`
//!   (0x00328f28) as the output pointer (`a0 = frame+0`, `a1 = self+0x10`) for the whole-rail
//!   insertion; the callee writes the 16-byte key record at `frame+0..frame+0x10`, the old body
//!   reads `frame+4`, `frame+8` and `frame+0xc` to pick the octant root (`nash + 0x50/0x28/0x14`)
//!   and passes the same `frame+0` as `a3` to `nash_Octant_addnode` (0x00328c20). In the segment
//!   loop the bounds are built at `frame+0..frame+0x20` and the key output moves to
//!   `frame+0x20..frame+0x30` (`a0 = frame+0x20`, `a1 = frame+0`), read back at `frame+0x24`,
//!   `frame+0x28`, `frame+0x2c` to pick the root and passed as `a3` to `nash_Cell_remnode`
//!   (0x003284b8), followed by the node-empty walk (8 children and 3 list words) and
//!   `operator_delete` (0x00317e50). Frontier: the callee-written key records at
//!   `frame+0..frame+0x10` and `frame+0x20..frame+0x30`.
//! - `MultiSplineModifier_InsertNodeInstances` (0x0035a5f8): its `0xe0`-byte frame holds the
//!   16-byte key output at `frame+0x30..frame+0x40` passed to `nash_Nash_findkey` (0x00328f28)
//!   with `a0 = frame+0x30`, `a1 = boxes[i]+0x30`; the old body reads back `frame+0x34`,
//!   `frame+0x38`, `frame+0x3c` to choose the root from `nash` and passes `frame+0x30` as `a3`
//!   to `nash_Octant_addnode` (0x00328c20). (The `frame+0` bound box written by
//!   `WorldObj_GetBoundBox` at 0x00350570 is never read back; the held frontier is the key
//!   record.)
//! - `RailModifier_v01` (0x0035bd70): its `0xd0`-byte frame holds the 16-byte key record at
//!   `frame+0..frame+0x10`. First `nash_Nash_findkey` (`a0 = frame+0`, `a1 = self+0x10`) writes
//!   it; the caller reads `frame+4/8/c` to pick the root and passes `frame+0` as `a3` to
//!   `nash_Cell_remnode` (0x003284b8) with `t0 = root`; after the node-empty walk the segment
//!   loop rebuilds the bounds at `frame+0x10..frame+0x30`, calls `nash_Nash_findkey` again
//!   (`a0 = frame+0`, `a1 = frame+0x10`), reads `frame+4/8/c` for the root and passes
//!   `frame+0` as `a3` to `nash_Octant_addnode` (0x00328c20). Frontier: the callee-written key
//!   record at `frame+0..frame+0x10`.
//!
//! Floats: `MultiSplineModifier_ctor` converts `desc+0x10` with the `gp - 0x2a2c` scale using
//! [`FpuF32`] `mul_s`; its speed sign, `desc+0x14` zero test and start-offset clamps use the
//! [`FpuF32`] comparison order (`key` order for `c.le.s`/`c.eq.s`/`c.lt.s`). The colour quad is
//! read into locals before its four stores, preserving the old stack-staged read-before-write
//! order. `MultiSplineModifier_AllocArrays` and `MultiSplineModifier_CloneInstances` perform no
//! floating point. Not reproduced on purpose: cycle charges, guest stack frames and saved
//! registers, stale argument registers for callees that ignore them, incidental GPR/FPU
//! leftovers on void paths, and event back-edge delivery timing (native code charges no cycles,
//! so the 60 Hz boundary fixtures never make an event due). Kernel services: none.

use crate::abi::{arg, arg64};
use crate::call::{call_ptr, Unwound, JOB_RA};
use crate::events::{deliver_event_here, event_due};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const SPLINE_MODIFIER_INIT_PATH: u32 = 0x0034_51c0;
const MULTI_SPLINE_SET_SPEED: u32 = 0x0035_a550;
const MULTI_SPLINE_ALLOC_ARRAYS: u32 = 0x0035_a328;
const MULTI_SPLINE_ALLOC_NODE_INSTANCES: u32 = 0x0035_a3f0;
const MULTI_SPLINE_CLONE_INSTANCES: u32 = 0x0035_a458;
const MULTI_SPLINE_UPDATE_NODES: u32 = 0x0035_ac20;
const MULTI_SPLINE_INSERT_NODE_INSTANCES: u32 = 0x0035_a5f8;
const OPERATOR_NEW_ARRAY: u32 = 0x0031_7e30;
const GET_INSTANCE_MAN: u32 = 0x002d_1ce0;
const INSTANCES_MAN_COPY_INSTANCE: u32 = 0x0035_1270;
const EA_MEM_COPY: u32 = 0x003e_6574;

// --- Guest data, constants and field offsets. -------------------------------------------------

/// `D_0048F168`: the `MultiSplineModifier` vtable.
const MULTI_SPLINE_VTABLE: u32 = 0x0048_f168;
/// `gp - 0x2a2c`: the descriptor angle/speed conversion scale.
const GP_DESC_SCALE: u32 = 0x2a2c;
/// Allocation tag names passed to `operator new[]`.
const ALLOC_TAG_NODES: u32 = 0x0048_ea30;
const ALLOC_TAG_SEGS: u32 = 0x0048_ea40;
const ALLOC_TAG_INDICES: u32 = 0x0048_ea50;
const ALLOC_FLAGS_POOL: u64 = 0x2000_0000;
const ALLOC_FLAGS_SEGS: u64 = 0xffff_ffff_a000_0000;

/// `MultiSplineModifier` fields (`desc` fields are the matching source words).
const MS_VTABLE: u32 = 0x00;
const MS_COUNT: u32 = 0x04;
const MS_FIELD_08: u32 = 0x08;
const MS_RATE_SCALE: u32 = 0x0c;
const MS_POS: u32 = 0x10;
const MS_RADIUS: u32 = 0x18;
const MS_DRAW_PATH: u32 = 0x1c;
const MS_QUAD: u32 = 0x20;
const MS_REFS: u32 = 0x34;
const MS_NODES: u32 = 0x38;
const MS_DATA: u32 = 0x3c;
const MS_MODEL: u32 = 0x40;
const MS_INSTS: u32 = 0x44;
const MS_SPLINE_ID: u32 = 0x48;
const MS_SPLINE_4C: u32 = 0x4c;
const MS_SPLINE_50: u32 = 0x50;
const MS_SPLINE_LENGTH: u32 = 0x54;

/// `MultiSplineModifier` descriptor (`tAddMultiSplineData`) fields.
const DESC_SPLINE_ID: u32 = 0x04;
const DESC_FIELD_08: u32 = 0x08;
const DESC_SPEED: u32 = 0x0c;
const DESC_SCALE: u32 = 0x10;
const DESC_OFFSET: u32 = 0x14;
const DESC_QUAD: u32 = 0x18;
const DESC_DRAW_PATH: u32 = 0x28;
const DESC_COUNT: u32 = 0x2c;

/// Instance/model record fields used by the constructor and allocator.
const INSTANCE_MODEL: u32 = 0x80;
const MODEL_COUNT: u32 = 0x04;
const MODEL_FLAGS: u32 = 0x08;
const INSTANCE_FLAGS: u32 = 0x08;
const INSTANCE_KEEP: u32 = 0x78;
const INSTANCE_BYTES: u32 = 0xa0;
const ELEMENT_BYTES: u32 = 0x60;

/// Cloning loop back-edge resume point (event delivery uses the old loop head).
const CLONE_INSTANCES_LOOP_HEAD: u32 = 0x0035_a4c8;
/// Flag masks applied to every cloned instance: clear 0x40/dirty-flag, clear 0x100, set 0x20.
const FLAG_CLEAR_40: u32 = 0xffff_ffbf;
const FLAG_SET_20: u32 = 0x20;
const FLAG_CLEAR_100: u32 = 0xffff_feff;
const FLAG_FOCUS: u32 = 0x100;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.bus.read32(a)
}

#[inline]
fn rdf(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(rd32(c, a))
}

#[inline]
fn gp_minus(c: &Cpu, off: u32) -> u32 {
    (c.g[GP][0] as u32).wrapping_sub(off)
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

// --- MultiSplineModifier_ctor (0x00359f88). ----------------------------------------------------

/// `MultiSplineModifier* MultiSplineModifier_ctor(MultiSplineModifier* self, const Desc* desc,
/// Instance* model)` (0x359f88): install the vtable, copy the descriptor fields, convert the
/// rate scale with `mul_s`, let the legacy path initializer fill the spline follow state, set
/// the speed and start offset (`desc+0x14` override and `[0, length]` clamp), copy the colour
/// quad and the draw-path flag, run the arrays/instances setup chain and set the focus count
/// from `model->flags & 0x100`; returns the whole incoming `self`.
pub fn multi_spline_modifier_ctor(c: &mut Cpu, this_full: u64, desc: u32, model: u32) -> R<u64> {
    let this = this_full as u32;
    // Defaults, in the old store order (a descriptor or model may alias `self`).
    c.sw(this.wrapping_add(MS_MODEL), model as u64);
    c.sw(this.wrapping_add(MS_VTABLE), MULTI_SPLINE_VTABLE as u64);
    c.sw(this.wrapping_add(MS_SPLINE_ID), 0xffff_ffff);
    c.sw(this.wrapping_add(MS_SPLINE_50), 0);
    c.sw(this.wrapping_add(MS_SPLINE_4C), 0);
    c.sw(this.wrapping_add(MS_SPLINE_LENGTH), 0);
    c.sw(this.wrapping_add(MS_RADIUS), 0);

    let scale = rdf(c, gp_minus(c, GP_DESC_SCALE));
    let count = rd32(c, desc.wrapping_add(DESC_COUNT));
    c.sw(this.wrapping_add(MS_COUNT), count as u64);
    let field_08 = rd32(c, desc.wrapping_add(DESC_FIELD_08));
    c.sw(this.wrapping_add(MS_FIELD_08), field_08 as u64);
    let factor = rdf(c, desc.wrapping_add(DESC_SCALE));
    let rate_scale = factor * scale;
    c.sw(this.wrapping_add(MS_RATE_SCALE), rate_scale.0 as u64);

    let spline_id = rd32(c, desc.wrapping_add(DESC_SPLINE_ID));
    call_full(
        c,
        SPLINE_MODIFIER_INIT_PATH,
        [
            sx(this.wrapping_add(MS_SPLINE_ID)),
            sx(spline_id),
            0,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;

    // `SetSpeed` takes the speed in f12.
    c.f[12] = rd32(c, desc.wrapping_add(DESC_SPEED));
    call_full(c, MULTI_SPLINE_SET_SPEED, [this_full, 0, 0, 0, 0, 0, 0, 0])?;

    // Start offset: 0 for a non-negative speed, else the follow length (reload `desc+0xc`
    // after the call, as the old body does).
    let speed = rdf(c, desc.wrapping_add(DESC_SPEED));
    if FpuF32::ZERO.le(speed) {
        c.sw(this.wrapping_add(MS_POS), 0);
    } else {
        let length = rd32(c, this.wrapping_add(MS_SPLINE_LENGTH));
        c.sw(this.wrapping_add(MS_POS), length as u64);
    }

    let draw_path = (rd32(c, desc.wrapping_add(DESC_DRAW_PATH)) != 0) as u32;
    c.sw(this.wrapping_add(MS_DRAW_PATH), draw_path as u64);

    // The colour quad is staged through locals before its four stores (read-before-write).
    let q0 = rd32(c, desc.wrapping_add(DESC_QUAD));
    let q1 = rd32(c, desc.wrapping_add(DESC_QUAD + 4));
    let q2 = rd32(c, desc.wrapping_add(DESC_QUAD + 8));
    let q3 = rd32(c, desc.wrapping_add(DESC_QUAD + 0xc));
    c.sw(this.wrapping_add(MS_QUAD), q0 as u64);
    c.sw(this.wrapping_add(MS_QUAD + 4), q1 as u64);
    c.sw(this.wrapping_add(MS_QUAD + 8), q2 as u64);
    c.sw(this.wrapping_add(MS_QUAD + 0xc), q3 as u64);

    let offset_override = rdf(c, desc.wrapping_add(DESC_OFFSET));
    if !offset_override.eq_s(FpuF32::ZERO) {
        c.sw(this.wrapping_add(MS_POS), offset_override.0 as u64);
    }

    let offset = rdf(c, this.wrapping_add(MS_POS));
    let length = rdf(c, this.wrapping_add(MS_SPLINE_LENGTH));
    if offset.lt(FpuF32::ZERO) || length.lt(offset) {
        c.sw(this.wrapping_add(MS_POS), 0);
    }

    call_full(
        c,
        MULTI_SPLINE_ALLOC_ARRAYS,
        [this_full, 0, 0, 0, 0, 0, 0, 0],
    )?;
    call_full(
        c,
        MULTI_SPLINE_ALLOC_NODE_INSTANCES,
        [this_full, 0, 0, 0, 0, 0, 0, 0],
    )?;
    call_full(
        c,
        MULTI_SPLINE_CLONE_INSTANCES,
        [this_full, 0, 0, 0, 0, 0, 0, 0],
    )?;
    call_full(
        c,
        MULTI_SPLINE_UPDATE_NODES,
        [this_full, 0, 0, 0, 0, 0, 0, 0],
    )?;
    call_full(
        c,
        MULTI_SPLINE_INSERT_NODE_INSTANCES,
        [this_full, 0, 0, 0, 0, 0, 0, 0],
    )?;

    let model_now = rd32(c, this.wrapping_add(MS_MODEL));
    let model_flags = rd32(c, model_now.wrapping_add(MODEL_FLAGS));
    let refs = ((model_flags & FLAG_FOCUS) != 0) as u32;
    c.sw(this.wrapping_add(MS_REFS), refs as u64);
    Ok(this_full)
}

// --- MultiSplineModifier_AllocArrays (0x0035a328). ---------------------------------------------

/// `void MultiSplineModifier_AllocArrays(MultiSplineModifier* self)` (0x35a328): allocate the
/// node-array (`self+0x38`, `0x40` bytes times the model's element count at
/// `self->model+0x80 -> +4`, pool flags `0x20000000`), the data array (`self+0x3c`, `0x60` bytes
/// times `self+4`, flags `0xa0000000` sign-extended) and the instance-pointer array (`self+0x44`,
/// 4 bytes times `self+4`) with `operator new[]`; a zero element count becomes the `new[]`
/// `-1` size sentinel before the call, which the next size calculation overwrites.
pub fn multi_spline_modifier_alloc_arrays(c: &mut Cpu, this: u32) -> R<()> {
    let owner = rd32(c, this.wrapping_add(MS_MODEL));
    let model = rd32(c, owner.wrapping_add(INSTANCE_MODEL));
    let node_count = rd32(c, model.wrapping_add(MODEL_COUNT));
    let nodes_size = sx(node_count.wrapping_shl(6)) as u64;
    let nodes = call_full(
        c,
        OPERATOR_NEW_ARRAY,
        [
            nodes_size,
            ALLOC_TAG_NODES as u64,
            ALLOC_FLAGS_POOL,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;
    c.sw(this.wrapping_add(MS_NODES), nodes);

    let count = rd32(c, this.wrapping_add(MS_COUNT));
    let segs_size = sx(count.wrapping_mul(ELEMENT_BYTES)) as u64;
    let data = call_full(
        c,
        OPERATOR_NEW_ARRAY,
        [
            segs_size,
            ALLOC_TAG_SEGS as u64,
            ALLOC_FLAGS_SEGS,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;
    c.sw(this.wrapping_add(MS_DATA), data);

    let count = rd32(c, this.wrapping_add(MS_COUNT));
    let insts_size = sx(count.wrapping_shl(2)) as u64;
    let insts = call_full(
        c,
        OPERATOR_NEW_ARRAY,
        [
            insts_size,
            ALLOC_TAG_INDICES as u64,
            ALLOC_FLAGS_POOL,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;
    c.sw(this.wrapping_add(MS_INSTS), insts);
    Ok(())
}

// --- MultiSplineModifier_CloneInstances (0x0035a458). ------------------------------------------

/// `void MultiSplineModifier_CloneInstances(MultiSplineModifier* self)` (0x35a458): copy the
/// first node instance from `self+0x40` (`EA_MemCopy` 0xa0 bytes), keep its `+0x78` word, then
/// for every further element `1..self+4` copy that instance with
/// `InstancesMan_CopyInstance(man, insts[i], self+0x40)` and rewrite its flags at `+8`:
/// `(flags & ~0x40) | 0x20`, then clear `0x100`.
pub fn multi_spline_modifier_clone_instances(c: &mut Cpu, this: u32) -> R<()> {
    let insts_ptr = c.lw(this.wrapping_add(MS_INSTS));
    let tmpl = c.lw(this.wrapping_add(MS_MODEL));
    let first = c.lw(insts_ptr as u32);
    let keep = c.lw((first as u32).wrapping_add(INSTANCE_KEEP));

    call_full(
        c,
        EA_MEM_COPY,
        [first, tmpl, INSTANCE_BYTES as u64, 0, 0, 0, 0, 0],
    )?;

    let insts_ptr = rd32(c, this.wrapping_add(MS_INSTS));
    let first_now = rd32(c, insts_ptr);
    c.sw(first_now.wrapping_add(INSTANCE_KEEP), keep);

    if (rd32(c, this.wrapping_add(MS_COUNT)) as i32) <= 1 {
        return Ok(());
    }

    let mut i: i32 = 1;
    loop {
        let offset = (i as u32) << 2;
        let man = call_full(c, GET_INSTANCE_MAN, [0; 8])?;
        let insts = rd32(c, this.wrapping_add(MS_INSTS));
        let tmpl = c.lw(this.wrapping_add(MS_MODEL));
        i = i.wrapping_add(1);
        let inst = c.lw(insts.wrapping_add(offset));
        call_full(
            c,
            INSTANCES_MAN_COPY_INSTANCE,
            [man, inst, tmpl, 0, 0, 0, 0, 0],
        )?;

        let insts = rd32(c, this.wrapping_add(MS_INSTS));
        let inst_ptr = rd32(c, insts.wrapping_add(offset));
        let flags = rd32(c, inst_ptr.wrapping_add(INSTANCE_FLAGS));
        let flags = (flags & FLAG_CLEAR_40) | FLAG_SET_20;
        c.sw(inst_ptr.wrapping_add(INSTANCE_FLAGS), flags as u64);

        let insts = rd32(c, this.wrapping_add(MS_INSTS));
        let inst_ptr = rd32(c, insts.wrapping_add(offset));
        let flags = rd32(c, inst_ptr.wrapping_add(INSTANCE_FLAGS));
        let flags = flags & FLAG_CLEAR_100;
        c.sw(inst_ptr.wrapping_add(INSTANCE_FLAGS), flags as u64);

        let count = rd32(c, this.wrapping_add(MS_COUNT)) as i32;
        if !((i as i64) < (count as i64)) {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, CLONE_INSTANCES_LOOP_HEAD);
        }
    }
    Ok(())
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

fn a_multi_spline_modifier_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = multi_spline_modifier_ctor(c, arg64(c, 0), arg(c, 1), arg(c, 2));
    done_u64(c, ra, r);
}

fn a_multi_spline_modifier_alloc_arrays(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = multi_spline_modifier_alloc_arrays(c, arg(c, 0));
    done_void(c, ra, r);
}

fn a_multi_spline_modifier_clone_instances(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = multi_spline_modifier_clone_instances(c, arg(c, 0));
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0035_9f88,
        a_multi_spline_modifier_ctor,
        "MultiSplineModifier_ctor",
    ),
    (
        0x0035_a328,
        a_multi_spline_modifier_alloc_arrays,
        "MultiSplineModifier_AllocArrays",
    ),
    (
        0x0035_a458,
        a_multi_spline_modifier_clone_instances,
        "MultiSplineModifier_CloneInstances",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{fill, Rng, DATA, GAME_GP};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n22/gates.tsv` row `splinemodifier_3`).
    const GATE: u32 = DATA + 0x2e60;
    const MAGIC: u32 = 0x5e22_0037;

    /// This module's fixture range: `DATA + 0xd0000 .. DATA + 0xd4000`.
    const F: u32 = DATA + 0xd_0000;
    const RESULT: u32 = F;
    const CFG: u32 = F + 0x100;
    const CFG_SIZE: u32 = 0x200;

    // Fake configuration words (relative to CFG).
    const CFG_CNT_NEW: u32 = 0x00;
    const CFG_CNT_MAN: u32 = 0x04;
    const CFG_ALLOC_RES: u32 = 0x10;
    const CFG_MAN_RES: u32 = 0x50;
    const CFG_JOURNAL: u32 = 0x100;
    const CFG_INIT_LEN: u32 = 0x180;
    const CFG_J_SET_SPEED_A0: u32 = 0x188;
    const CFG_J_INSERT_A0: u32 = 0x190;

    // Fixture objects.
    const SELF: u32 = F + 0x1000;
    const DESC: u32 = F + 0x2000;
    const MODEL: u32 = F + 0x3000;
    const INSTANCE_BASE: u32 = F + 0x4000;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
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

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write64(RESULT, 0);
        for i in 0..(CFG_SIZE / 4) {
            c.bus.write32(CFG + 4 * i, 0);
        }
        arm(c);
        r
    }

    // --- Gated fake callees. -------------------------------------------------------------------

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident |$c:ident| $body:expr;)*) => {
            $(
                fn $name($c: &mut Cpu) {
                    if $c.bus.read32(GATE) != MAGIC {
                        return fall_back($c, prev_cell($name), ssx3_ee::$shard::$gen);
                    }
                    $body
                }
            )*

            fn arm(c: &mut Cpu) {
                $(
                    hook(
                        std::ptr::addr_of_mut!(ssx3_ee::$shard::$slot),
                        $name,
                        prev_cell($name),
                    );
                )*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_spline_init_path s11 OVERRIDE_003451C0 f_003451c0__generated |c| {
            let dst = c.g[A0][0] as u32;
            let len = c.bus.read32(CFG + CFG_INIT_LEN);
            c.bus.write32(dst.wrapping_add(0x0c), len);
            c.g[V0][0] = 0;
            c.pc = c.g[RA][0] as u32;
        };
        fake_multi_spline_set_speed s11 OVERRIDE_0035A550 f_0035a550__generated |c| {
            let v = c.g[A0][0];
            c.bus.write64(CFG + CFG_J_SET_SPEED_A0, v);
            c.g[V0][0] = 0;
            c.pc = c.g[RA][0] as u32;
        };
        fake_multi_spline_alloc_arrays s11 OVERRIDE_0035A328 f_0035a328__generated |c| {
            c.g[V0][0] = 0;
            c.pc = c.g[RA][0] as u32;
        };
        fake_multi_spline_alloc_node_instances s11 OVERRIDE_0035A3F0 f_0035a3f0__generated |c| {
            c.g[V0][0] = 0;
            c.pc = c.g[RA][0] as u32;
        };
        fake_multi_spline_clone_instances s11 OVERRIDE_0035A458 f_0035a458__generated |c| {
            c.g[V0][0] = 0;
            c.pc = c.g[RA][0] as u32;
        };
        fake_multi_spline_update_nodes s11 OVERRIDE_0035AC20 f_0035ac20__generated |c| {
            c.g[V0][0] = 0;
            c.pc = c.g[RA][0] as u32;
        };
        fake_multi_spline_insert_node_instances s11 OVERRIDE_0035A5F8 f_0035a5f8__generated |c| {
            let v = c.g[A0][0];
            c.bus.write64(CFG + CFG_J_INSERT_A0, v);
            c.g[V0][0] = 0;
            c.pc = c.g[RA][0] as u32;
        };
        fake_operator_new_array s10 OVERRIDE_00317E30 f_00317e30__generated |c| {
            let idx = c.bus.read32(CFG + CFG_CNT_NEW);
            c.bus.write32(CFG + CFG_CNT_NEW, idx.wrapping_add(1));
            let slot = CFG + CFG_JOURNAL + 0x20 * (idx & 3);
            c.bus.write64(slot, c.g[A0][0]);
            c.bus.write64(slot + 8, c.g[A1][0]);
            c.bus.write64(slot + 16, c.g[A2][0]);
            c.bus.write64(slot + 24, c.g[A3][0]);
            c.g[V0][0] = c.bus.read64(CFG + CFG_ALLOC_RES + 8 * (idx & 7));
            c.pc = c.g[RA][0] as u32;
        };
        fake_get_instance_man s09 OVERRIDE_002D1CE0 f_002d1ce0__generated |c| {
            let idx = c.bus.read32(CFG + CFG_CNT_MAN);
            c.bus.write32(CFG + CFG_CNT_MAN, idx.wrapping_add(1));
            c.g[V0][0] = c.bus.read64(CFG + CFG_MAN_RES + 8 * (idx & 7));
            c.pc = c.g[RA][0] as u32;
        };
        fake_instances_man_copy_instance s11 OVERRIDE_00351270 f_00351270__generated |c| {
            c.bus.write64(CFG + CFG_JOURNAL, c.g[A0][0]);
            c.bus.write64(CFG + CFG_JOURNAL + 8, c.g[A1][0]);
            c.bus.write64(CFG + CFG_JOURNAL + 16, c.g[A2][0]);
            let dst = c.g[A1][0] as u32;
            c.bus.write32(dst.wrapping_add(0x08), 0x0000_0141);
            c.g[V0][0] = 0;
            c.pc = c.g[RA][0] as u32;
        };
        fake_ea_mem_copy s14 OVERRIDE_003E6574 f_003e6574__generated |c| {
            let dst = c.g[A0][0] as u32;
            c.bus.write32(dst.wrapping_add(0x78), 0xfeed_face);
            c.g[V0][0] = 0;
            c.pc = c.g[RA][0] as u32;
        };
    }

    // --- Wrappers that also record the old body's live `v0` for pointer-returning functions. ---

    fn old_multi_spline_modifier_ctor(c: &mut Cpu) {
        ssx3_ee::s11::f_00359f88__generated(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn new_multi_spline_modifier_ctor(c: &mut Cpu) {
        a_multi_spline_modifier_ctor(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn old_alloc_arrays(c: &mut Cpu) {
        ssx3_ee::s11::f_0035a328__generated(c);
    }

    fn new_alloc_arrays(c: &mut Cpu) {
        a_multi_spline_modifier_alloc_arrays(c);
    }

    fn old_clone_instances(c: &mut Cpu) {
        ssx3_ee::s11::f_0035a458__generated(c);
    }

    fn new_clone_instances(c: &mut Cpu) {
        a_multi_spline_modifier_clone_instances(c);
    }

    // --- MultiSplineModifier_ctor. -------------------------------------------------------------
    // Branches: speed >= 0 (store 0) and speed < 0 (reload follow length after SetSpeed); draw
    // path flag zero / non-zero (including high-bit set); colour quad copied from desc+0x18;
    // desc+0x14 zero / non-zero override; clamp offset < 0 and length < offset and unclamped;
    // focus flag model+8 & 0x100 clear / set; descriptor alias with self+0x10 exercises the
    // read-before-write order of the defaults, quad copy and later descriptor reads. Every
    // callee (InitPath, SetSpeed, AllocArrays, AllocNodeInstances, CloneInstances, UpdateNodes,
    // InsertNodeInstances) is faked; the fake journals the whole-64-bit `a0` lanes.

    #[test]
    fn multi_spline_modifier_ctor_boundary() {
        const ENTRY: u32 = 0x0035_9f88;
        fakes::boundary(
            old_multi_spline_modifier_ctor,
            new_multi_spline_modifier_ctor,
            96,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                fill(c, &mut r, SELF, 0x100 / 4);
                fill(c, &mut r, MODEL, 0x100 / 4);
                let desc = if seed % 7 == 6 { SELF + 0x10 } else { DESC };
                fill(c, &mut r, desc, 0x100 / 4);

                let scale = match seed % 4 {
                    0 => 0x3c8e_fa35, // 0.017453292f
                    1 => 0,
                    2 => 0xbf80_0000, // -1.0
                    _ => r.edge_f32(),
                };
                put32(c, GAME_GP.wrapping_sub(GP_DESC_SCALE), scale);
                put32(c, desc.wrapping_add(DESC_COUNT), r.next_u32());
                put32(c, desc.wrapping_add(DESC_FIELD_08), r.next_u32());
                put32(c, desc.wrapping_add(DESC_SPLINE_ID), r.next_u32());
                put32(c, desc.wrapping_add(DESC_SCALE), r.edge_f32());
                put32(
                    c,
                    desc.wrapping_add(DESC_DRAW_PATH),
                    match seed % 5 {
                        0 => 0,
                        1 => 1,
                        2 => 0x8000_0000,
                        3 => r.next_u32() | 1,
                        _ => r.next_u32(),
                    },
                );
                for i in 0..4u32 {
                    put32(c, desc.wrapping_add(DESC_QUAD + 4 * i), r.next_u32());
                }

                let (speed, offset, init_len) = match seed % 8 {
                    0 => (1.0f32.to_bits(), 0, 10.0f32.to_bits()),
                    1 => ((-1.0f32).to_bits(), 0, 10.0f32.to_bits()),
                    2 => (1.0f32.to_bits(), (-1.0f32).to_bits(), 10.0f32.to_bits()),
                    3 => (1.0f32.to_bits(), 5.0f32.to_bits(), 2.0f32.to_bits()),
                    4 => ((-1.0f32).to_bits(), 2.0f32.to_bits(), 10.0f32.to_bits()),
                    5 => (0.0f32.to_bits(), 0, 0),
                    6 => (0x8000_0000, 0, (-5.0f32).to_bits()),
                    _ => (r.edge_f32(), r.edge_f32(), r.edge_f32()),
                };
                put32(c, desc.wrapping_add(DESC_SPEED), speed);
                put32(c, desc.wrapping_add(DESC_OFFSET), offset);
                put32(c, CFG + CFG_INIT_LEN, init_len);

                put32(
                    c,
                    MODEL.wrapping_add(MODEL_FLAGS),
                    if seed % 2 == 0 {
                        r.next_u32() & !0x100
                    } else {
                        r.next_u32() | 0x100
                    },
                );
                c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | desc as u64;
                c.g[A2][0] = high_bits(&mut r, seed / 3) | MODEL as u64;
                c.g[A3][0] = full64(&mut r);
            },
        );
    }

    // --- MultiSplineModifier_AllocArrays. -----------------------------------------------------
    // Branches: zero and non-zero model element count at model+4 (zero new[] sentinel path);
    // zero and non-zero self count at self+4; sizes exercise the 32-bit multiply/shifts including
    // sign-extension with negative/large counts. `operator new[]` is faked and journals all four
    // whole 64-bit register lanes of every call.

    #[test]
    fn multi_spline_modifier_alloc_arrays_boundary() {
        const ENTRY: u32 = 0x0035_a328;
        fakes::boundary(old_alloc_arrays, new_alloc_arrays, 64, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY);
            let this = F + 0x1000;
            let instance = F + 0x2000;
            let model = F + 0x2100;
            fill(c, &mut r, this, 0x100 / 4);
            fill(c, &mut r, instance, 0x100 / 4);
            fill(c, &mut r, model, 0x100 / 4);
            put32(c, this.wrapping_add(MS_MODEL), instance);
            put32(c, instance.wrapping_add(INSTANCE_MODEL), model);
            put32(
                c,
                model.wrapping_add(MODEL_COUNT),
                match seed % 6 {
                    0 => 0,
                    1 => 1,
                    2 => 2,
                    3 => 0x4000_0000,
                    4 => 0xffff_ffff,
                    _ => r.next_u32() % 8,
                },
            );
            put32(
                c,
                this.wrapping_add(MS_COUNT),
                match (seed / 3) % 6 {
                    0 => 0,
                    1 => 1,
                    2 => 3,
                    3 => 0x4000_0000,
                    4 => 0xffff_ffff,
                    _ => r.next_u32() % 6,
                },
            );
            for n in 0..8u32 {
                let p = high_bits(&mut r, seed + n) | (F + 0x4000 + 0x100 * n) as u64;
                put64(c, CFG + CFG_ALLOC_RES + 8 * n, p);
            }
            c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- MultiSplineModifier_CloneInstances. --------------------------------------------------
    // Branches: count <= 1 (no loop; negative, 0 and 1) and 2..4 (loop iterations); first
    // instance's `+0x78` saved before MemCopy (the fake writes a sentinel there) and restored
    // after it; each cloned instance's flags rewritten twice after CopyInstance (the fake
    // writes 0x141 there, so the caller's (flags & ~0x40) | 0x20 then & ~0x100 must produce
    // 0x21); GetInstanceMan returns non-canonical 64-bit values that CopyInstance journals whole.
    // The event back-edge branch is not reached: native code charges no cycles and the 60 Hz
    // fixture never makes an event due.

    #[test]
    fn multi_spline_modifier_clone_instances_boundary() {
        const ENTRY: u32 = 0x0035_a458;
        fakes::boundary(old_clone_instances, new_clone_instances, 80, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY);
            let this = F + 0x1000;
            let insts = F + 0x2000;
            let tmpl = F + 0x2100;
            fill(c, &mut r, this, 0x100 / 4);
            fill(c, &mut r, insts, 0x40 / 4);
            fill(c, &mut r, tmpl, 0x100 / 4);
            for i in 0..5u32 {
                let inst = INSTANCE_BASE + 0x100 * i;
                fill(c, &mut r, inst, 0x100 / 4);
                put32(c, insts + 4 * i, inst);
            }
            put32(c, this.wrapping_add(MS_INSTS), insts);
            put32(c, this.wrapping_add(MS_MODEL), tmpl);
            put32(
                c,
                this.wrapping_add(MS_COUNT),
                match seed % 8 {
                    0 => (-1i32) as u32,
                    1 => 0,
                    2 => 1,
                    3 => 2,
                    4 => 3,
                    5 => 4,
                    6 => r.next_u32() % 5,
                    _ => 2,
                },
            );
            for n in 0..8u32 {
                let p = high_bits(&mut r, seed + n) | (F + 0x5000 + 0x100 * n) as u64;
                put64(c, CFG + CFG_MAN_RES + 8 * n, p);
            }
            c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }
}
