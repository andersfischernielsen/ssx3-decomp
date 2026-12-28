//! `splinemodifier_3` (object system), native (`docs/plans/single-loop.md`, cluster n22, list
//! `list-n22-object-splinemodifier-3`): the multi-spline modifier's description constructor,
//! array allocation and instance cloning.
//!
//! A descriptor may overlap the modifier. Release it before construction so the descriptor
//! sees each store in order. The first update adopts it. The constructor adopts the cursor
//! ([`SplineCursor`] at `+0x48`) once `SplineModifier_InitPath` has put it on its path, and
//! `MultiSplineModifier_AllocArrays` adopts each node's path vectors (`MultiNodePath`) and box
//! (`obj_node::BoundBox` at `+0x30`, list O4-2) once the node array is allocated;
//! `MultiSplineModifier_InsertNodeInstances` writes the boxes typed and [`guest_box`] reads a
//! typed box where one lives. The colour and the instances stay guest.
//!
//! `MultiSplineModifier_InsertNodeInstances`'s `0x20`-byte bound-box frame is lent to
//! `WorldObj_GetBoundBox` and never read back (accepted bridge). The shared helpers
//! ([`rail_remove_segments`], ...) are `pub(crate)` for `splinemodifier_4`.
//!
//! Floats: `MultiSplineModifier_ctor` converts `desc+0x10` with the `gp - 0x2a2c` scale using
//! [`FpuF32`] `mul_s`; its speed sign, `desc+0x14` zero test and start-offset clamps use the
//! [`FpuF32`] comparison order (`key` order for `c.le.s`/`c.eq.s`/`c.lt.s`). The colour quad is
//! read into locals before its four stores, preserving the old stack-staged read-before-write
//! order. `MultiSplineModifier_AllocArrays` and `MultiSplineModifier_CloneInstances` perform no
//! floating point. Not reproduced on purpose: cycle charges, guest stack frames and saved
//! registers, stale argument registers for callees that ignore them, incidental GPR/FPU
//! leftovers on void paths, and the cloning loop's event back-edge (native code charges no
//! cycles, so no event becomes due inside it). Kernel services: none.

use crate::abi::{arg, arg64};
use crate::call::{JOB_RA, Unwound, call_ptr, gcall, gvcall};
use crate::multiparticle::rail_ref_part;
use crate::ps2f::{FpuF32, VuF32, floats};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::obj_node::{
    NODE_BOX_AT, adopt_box, adopt_mod_link, read_box, with_box, with_mod_link,
};
use ssx3_game_base::world_tables::table_word;
use ssx3_game_intersect::nash::{self, List};
use ssx3_game_intersect::transform_modifiers::{
    MULTI_CURSOR_AT, MULTI_NODE_SIZE, MultiSplineModifier, SplineCursor, adopt_cursor,
    adopt_node_path, read_cursor, with_cursor,
};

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
const WORLD_GET_NASH: u32 = 0x002d_1be0;
const WORLD_OBJ_GET_BOUND_BOX: u32 = 0x0035_0570;
const RAIL_MODIFIER_BUILD_NODES: u32 = 0x0035_c0e8;
const RAIL_MODIFIER_UPDATE_BOUNDS: u32 = 0x0035_c040;
const RAIL_MODIFIER_LIST_UNLINK: u32 = 0x0035_b6d0;
/// `SpatialHash_Insert(root, kind, item, key)`, `SpatialHash_Remove(table, kind, item, key,
/// root)` and `__builtin_delete(ptr)`, still register-level.
pub(crate) const BUILTIN_DELETE: u32 = 0x0031_7e50;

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

/// `MultiSplineModifier` fields (`desc` fields are the matching source words): the vtable, the
/// radius (lent to `WorldObj_GetBoundBox`) and `Colour` (`+0x20`, read by the native renderer).
const MS_VTABLE: u32 = 0x00;
const MS_RADIUS: u32 = 0x18;
const MS_COLOUR: u32 = 0x20;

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
const ELEMENT_BYTES: u32 = MULTI_NODE_SIZE;

/// `RailModifier` fields: vtable (`+8`), the bounds box (`+0x10` minimum, `+0x20` maximum), the
/// rail reference id (`+0x30`), the descriptor value (`+0x34`), the model (`+0x40`) and the
/// spatial-hash entry (`+0x44`); `desc+4` / `desc+8` are the id and the value.
const RAIL_VTABLE_FIELD: u32 = 0x08;
const RAIL_BOX: u32 = 0x10;
const RAIL_REF: u32 = 0x30;
const RAIL_VALUE: u32 = 0x34;
const RAIL_MODEL: u32 = 0x40;
const RAIL_ENTRY: u32 = 0x44;
const RAIL_DESC_ID: u32 = 0x04;
const RAIL_DESC_VALUE: u32 = 0x08;
/// `D_004911D0` (the `RailModifier` vtable) and `0x491200` (the `RailLink` vtable).
pub(crate) const RAIL_MODIFIER_VTABLE: u32 = 0x0049_11d0;
const RAIL_LINK_VTABLE: u32 = 0x0049_1200;
/// The model's object (`model+0xc`); its vtable slot 44 (`+0x160`) answers whether the model has
/// a bound box; the model's own box words (`+0x60` minimum, `+0x6c` maximum).
const MODEL_OBJECT: u32 = 0x0c;
const OBJECT_VTABLE: u32 = 0x0c;
const SLOT_HAS_BOUND_BOX: u32 = 44;
const MODEL_BOX_MIN: u32 = 0x60;
const MODEL_BOX_MAX: u32 = 0x6c;
/// The model's box is grown by this on each side (`w` stays).
const MODEL_BOX_MARGIN: u32 = 0x42c8_0000;
/// A rail track (`tSplineRecord`): segment count (`+0x20`) and first segment (`+0x24`); a
/// segment: next (`+0x64`), minimum corner (`+0x6c`), maximum corner (`+0x78`).
pub(crate) const TRACK_COUNT: u32 = 0x20;
pub(crate) const TRACK_FIRST: u32 = 0x24;
pub(crate) const SEG_NEXT: u32 = 0x64;
pub(crate) const SEG_BOX_MIN: u32 = 0x6c;
pub(crate) const SEG_BOX_MAX: u32 = 0x78;
/// Stream virtual slots (`{ i16 delta; i16; u32 fn }`): `read` (`+0x10`) and `readReplayInstance`
/// (`+0x18`).
pub(crate) const STREAM_SLOT_READ: u32 = 0x10;
pub(crate) const STREAM_SLOT_INSTANCE: u32 = 0x18;
const INSTANCE_POS: u32 = 0x40;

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
pub(crate) fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    for (r, v) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(regs) {
        c.g[r][0] = v;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

// --- MultiSplineModifier_ctor (0x00359f88). ----------------------------------------------------

/// `MultiSplineModifier* MultiSplineModifier_ctor(MultiSplineModifier* self, const Desc* desc,
/// Instance* model)` (0x359f88): install the vtable, copy the descriptor fields, convert the
/// rate scale with `mul_s`, let the path initializer put the cursor on its path, set
/// the speed and start offset (`desc+0x14` override and `[0, length]` clamp), copy the colour
/// quad and the draw-path flag, run the arrays/instances setup chain and set the focus count
/// from `model->flags & 0x100`; returns the whole incoming `self`. The cursor (`+0x48`) is
/// adopted right after the path initializer.
pub fn multi_spline_modifier_ctor(c: &mut Cpu, this_full: u64, desc: u32, model: u32) -> R<u64> {
    let this = this_full as u32;
    c.release_object(this);
    // Defaults, in the old store order (a descriptor or model may alias `self`).
    c.with_view(this, |m: &mut MultiSplineModifier| m.instance = model);
    c.sw(this.wrapping_add(MS_VTABLE), MULTI_SPLINE_VTABLE as u64);
    let cursor = this.wrapping_add(MULTI_CURSOR_AT);
    with_cursor(c, cursor, SplineCursor::reset);
    c.with_view(this, |m: &mut MultiSplineModifier| m.radius = 0.0);

    let scale = rdf(c, gp_minus(c, GP_DESC_SCALE));
    let count = rd32(c, desc.wrapping_add(DESC_COUNT));
    c.with_view(this, |m: &mut MultiSplineModifier| m.count = count as i32);
    let field_08 = rd32(c, desc.wrapping_add(DESC_FIELD_08));
    c.with_view(this, |m: &mut MultiSplineModifier| m.mode = field_08);
    let factor = rdf(c, desc.wrapping_add(DESC_SCALE));
    let rate_scale = factor * scale;
    c.with_view(this, |m: &mut MultiSplineModifier| {
        m.spin = f32::from_bits(rate_scale.0)
    });

    let spline_id = rd32(c, desc.wrapping_add(DESC_SPLINE_ID));
    call_full(
        c,
        SPLINE_MODIFIER_INIT_PATH,
        [sx(cursor), sx(spline_id), 0, 0, 0, 0, 0, 0],
    )?;
    // The cursor is on its path: typed from here on.
    adopt_cursor(c, cursor);

    // `SetSpeed` takes the speed in f12.
    c.f[12] = rd32(c, desc.wrapping_add(DESC_SPEED));
    call_full(c, MULTI_SPLINE_SET_SPEED, [this_full, 0, 0, 0, 0, 0, 0, 0])?;

    // Start offset: 0 for a non-negative speed, else the follow length (reload `desc+0xc`
    // after the call, as the old body does).
    let speed = rdf(c, desc.wrapping_add(DESC_SPEED));
    if FpuF32::ZERO.le(speed) {
        c.with_view(this, |m: &mut MultiSplineModifier| m.distance = 0.0);
    } else {
        let length = read_cursor(c, cursor, SplineCursor::length);
        c.with_view(this, |m: &mut MultiSplineModifier| {
            m.distance = f32::from_bits(length.0)
        });
    }

    let draw_path = (rd32(c, desc.wrapping_add(DESC_DRAW_PATH)) != 0) as u32;
    c.with_view(this, |m: &mut MultiSplineModifier| m.draw_path = draw_path);

    // The colour quad is staged through locals before its four stores (read-before-write).
    let q0 = rd32(c, desc.wrapping_add(DESC_QUAD));
    let q1 = rd32(c, desc.wrapping_add(DESC_QUAD + 4));
    let q2 = rd32(c, desc.wrapping_add(DESC_QUAD + 8));
    let q3 = rd32(c, desc.wrapping_add(DESC_QUAD + 0xc));
    c.sw(this.wrapping_add(MS_COLOUR), q0 as u64);
    c.sw(this.wrapping_add(MS_COLOUR + 4), q1 as u64);
    c.sw(this.wrapping_add(MS_COLOUR + 8), q2 as u64);
    c.sw(this.wrapping_add(MS_COLOUR + 0xc), q3 as u64);

    let offset_override = rdf(c, desc.wrapping_add(DESC_OFFSET));
    if !offset_override.eq_s(FpuF32::ZERO) {
        c.with_view(this, |m: &mut MultiSplineModifier| {
            m.distance = f32::from_bits(offset_override.0)
        });
    }

    let offset = FpuF32(
        c.read_object(this, |m: &MultiSplineModifier| m.distance)
            .to_bits(),
    );
    let length = read_cursor(c, cursor, SplineCursor::length);
    if offset.lt(FpuF32::ZERO) || length.lt(offset) {
        c.with_view(this, |m: &mut MultiSplineModifier| m.distance = 0.0);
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

    let model_now = c.read_object(this, |m: &MultiSplineModifier| m.instance);
    let model_flags = rd32(c, model_now.wrapping_add(MODEL_FLAGS));
    let refs = ((model_flags & FLAG_FOCUS) != 0) as u32;
    c.with_view(this, |m: &mut MultiSplineModifier| m.focus_count = refs);
    Ok(this_full)
}

// --- MultiSplineModifier_AllocArrays (0x0035a328). ---------------------------------------------

/// `void MultiSplineModifier_AllocArrays(MultiSplineModifier* self)` (0x35a328): allocate the
/// node-array (`self+0x38`, `0x40` bytes times the model's element count at
/// `self->model+0x80 -> +4`, pool flags `0x20000000`), the data array (`self+0x3c`, `0x60` bytes
/// times `self+4`, flags `0xa0000000` sign-extended) and the instance-pointer array (`self+0x44`,
/// 4 bytes times `self+4`) with `operator new[]`; a zero element count becomes the `new[]`
/// `-1` size sentinel before the call, which the next size calculation overwrites. Then each
/// node's path vectors (`MultiNodePath`, the first 0x30 bytes of each 0x60-byte node) and box
/// (`BoundBox` at `+0x30`) are adopted: nothing writes them raw after the allocation.
pub fn multi_spline_modifier_alloc_arrays(c: &mut Cpu, this: u32) -> R<()> {
    let owner = c.read_object(this, |m: &MultiSplineModifier| m.instance);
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
    c.with_view(this, |m: &mut MultiSplineModifier| {
        m.anim_mats = nodes as u32
    });

    let num_models = c.read_object(this, |m: &MultiSplineModifier| m.count) as u32;
    let segs_size = sx(num_models.wrapping_mul(ELEMENT_BYTES)) as u64;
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
    c.with_view(this, |m: &mut MultiSplineModifier| m.nodes = data as u32);

    let count = c.read_object(this, |m: &MultiSplineModifier| m.count) as u32;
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
    c.with_view(this, |m: &mut MultiSplineModifier| {
        m.node_instances = insts as u32
    });
    adopt_node_paths(c, data as u32, num_models);
    Ok(())
}

/// Adopt the path vectors and the box (`+0x30`, a `tBoundBox`) of the `count` nodes of the array
/// at `nodes`: the nodes `new[]` was asked for (`count * 0x60` bytes). A null array, a count of
/// zero or less, or one whose byte size does not fit the signed 32-bit size the allocation took
/// (it got another size) adopts none: those nodes stay guest words.
fn adopt_node_paths(c: &mut Cpu, nodes: u32, count: u32) {
    let count = count as i32;
    if nodes == 0 || count <= 0 || count > i32::MAX / ELEMENT_BYTES as i32 {
        return;
    }
    for i in 0..count as u32 {
        let node = nodes.wrapping_add(i * ELEMENT_BYTES);
        adopt_node_path(c, node);
        adopt_box(c, node.wrapping_add(NODE_BOX_AT));
    }
}

// --- MultiSplineModifier_CloneInstances (0x0035a458). ------------------------------------------

/// `void MultiSplineModifier_CloneInstances(MultiSplineModifier* self)` (0x35a458): copy the
/// first node instance from `self+0x40` (`EA_MemCopy` 0xa0 bytes), keep its `+0x78` word, then
/// for every further element `1..self+4` copy that instance with
/// `InstancesMan_CopyInstance(man, insts[i], self+0x40)` and rewrite its flags at `+8`:
/// `(flags & ~0x40) | 0x20`, then clear `0x100`.
pub fn multi_spline_modifier_clone_instances(c: &mut Cpu, this: u32) -> R<()> {
    let (insts_ptr, tmpl) = c.read_object(this, |m: &MultiSplineModifier| {
        (m.node_instances, sx(m.instance))
    });
    let first = table_word(c, insts_ptr) as i32 as i64 as u64;
    let keep = c.lw((first as u32).wrapping_add(INSTANCE_KEEP));

    call_full(
        c,
        EA_MEM_COPY,
        [first, tmpl, INSTANCE_BYTES as u64, 0, 0, 0, 0, 0],
    )?;

    let insts_ptr = c.read_object(this, |m: &MultiSplineModifier| m.node_instances);
    let first_now = table_word(c, insts_ptr);
    c.sw(first_now.wrapping_add(INSTANCE_KEEP), keep);

    if c.read_object(this, |m: &MultiSplineModifier| m.count) <= 1 {
        return Ok(());
    }

    let mut i: i32 = 1;
    loop {
        let offset = (i as u32) << 2;
        let man = call_full(c, GET_INSTANCE_MAN, [0; 8])?;
        let (insts, tmpl) = c.read_object(this, |m: &MultiSplineModifier| {
            (m.node_instances, sx(m.instance))
        });
        i = i.wrapping_add(1);
        let inst = table_word(c, insts.wrapping_add(offset)) as i32 as i64 as u64;
        call_full(
            c,
            INSTANCES_MAN_COPY_INSTANCE,
            [man, inst, tmpl, 0, 0, 0, 0, 0],
        )?;

        let insts = c.read_object(this, |m: &MultiSplineModifier| m.node_instances);
        let inst_ptr = table_word(c, insts.wrapping_add(offset));
        let flags = rd32(c, inst_ptr.wrapping_add(INSTANCE_FLAGS));
        let flags = (flags & FLAG_CLEAR_40) | FLAG_SET_20;
        c.sw(inst_ptr.wrapping_add(INSTANCE_FLAGS), flags as u64);

        let insts = c.read_object(this, |m: &MultiSplineModifier| m.node_instances);
        let inst_ptr = table_word(c, insts.wrapping_add(offset));
        let flags = rd32(c, inst_ptr.wrapping_add(INSTANCE_FLAGS));
        let flags = flags & FLAG_CLEAR_100;
        c.sw(inst_ptr.wrapping_add(INSTANCE_FLAGS), flags as u64);

        let count = c.read_object(this, |m: &MultiSplineModifier| m.count);
        if !((i as i64) < (count as i64)) {
            break;
        }
    }
    Ok(())
}

// --- Shared spatial-hash helpers (native since n47). -------------------------------------------

#[inline]
fn rdq(c: &mut Cpu, a: u32) -> [VuF32; 4] {
    let q = c.bus.read128(a);
    [
        VuF32(q as u32),
        VuF32((q >> 32) as u32),
        VuF32((q >> 64) as u32),
        VuF32((q >> 96) as u32),
    ]
}

#[inline]
fn wrq(c: &mut Cpu, a: u32, v: [VuF32; 4]) {
    let q = (v[0].0 as u128)
        | ((v[1].0 as u128) << 32)
        | ((v[2].0 as u128) << 64)
        | ((v[3].0 as u128) << 96);
    c.bus.write128(a, q);
}

/// Run `f` in a scratch frame of `bytes` bytes below `sp` (a buffer typed code fills or lends to
/// one register-level call); `sp` is restored when `f` completes normally and left lowered when
/// it unwinds (the old prologue/epilogue).
pub(crate) fn with_frame<T>(
    c: &mut Cpu,
    bytes: u32,
    f: impl FnOnce(&mut Cpu, u32) -> R<T>,
) -> R<T> {
    let stack = c.g[SP][0];
    let base = (stack as u32).wrapping_sub(bytes);
    c.g[SP][0] = sx(base);
    let r = f(c, base);
    if r.is_ok() {
        c.g[SP][0] = stack;
    }
    r
}

/// `stream->slot(a1, a2)`: the stream's virtual method at vtable offset `slot`, `this` adjusted
/// by the entry's delta; its whole 64-bit `v0`.
pub(crate) fn stream_call(c: &mut Cpu, stream: u32, slot: u32, a1: u64, a2: u64) -> R<u64> {
    let vt = c.lw(stream) as u32;
    let delta = c.lh(vt.wrapping_add(slot)) as u32;
    let f = c.lw(vt.wrapping_add(slot + 4)) as u32;
    call_full(
        c,
        f,
        [sx(stream.wrapping_add(delta)), a1, a2, 0, 0, 0, 0, 0],
    )
}

/// The corners (x, y, z bits) of the box at `at`: minimum, then maximum 0x10 behind it. A
/// `tBoundBox` keyed at `at` (a multi-spline node's box) is read typed; any other box (a rail
/// modifier's) is read from its guest bytes.
pub(crate) fn guest_box(c: &mut Cpu, at: u32) -> ([u32; 3], [u32; 3]) {
    read_box(c, at, |b| {
        let xyz = |v: &[f32; 4]| [v[0].to_bits(), v[1].to_bits(), v[2].to_bits()];
        (xyz(&b.min), xyz(&b.max))
    })
}

/// The corners of a rail segment's box (`seg+0x6c`, `seg+0x78`) as float bits.
fn segment_box(c: &mut Cpu, seg: u32) -> ([u32; 3], [u32; 3]) {
    let min = [0, 4, 8].map(|o| rd32(c, seg.wrapping_add(SEG_BOX_MIN + o)));
    let max = [0, 4, 8].map(|o| rd32(c, seg.wrapping_add(SEG_BOX_MAX + o)));
    (min, max)
}

/// Visit every segment of the rail track `id` names (`rail_ref_part`: the world's two-level
/// reference table): `f(seg)` for each, the count re-read after every segment as the old loops
/// do, the next segment read after `f`. A track with no segments (or a missing one, read as the
/// null page) visits none.
pub(crate) fn rail_for_each_segment(
    c: &mut Cpu,
    id: u32,
    mut f: impl FnMut(&mut Cpu, u32) -> R<()>,
) -> R<()> {
    let track = rail_ref_part(c, id)?;
    let count = c.lw(track.wrapping_add(TRACK_COUNT)) as i64;
    let mut seg = rd32(c, track.wrapping_add(TRACK_FIRST));
    if count <= 0 {
        return Ok(());
    }
    let mut done: i32 = 0;
    loop {
        f(c, seg)?;
        done = done.wrapping_add(1);
        let count = c.lw(track.wrapping_add(TRACK_COUNT)) as i64;
        seg = rd32(c, seg.wrapping_add(SEG_NEXT));
        if !((done as i64) < count) {
            return Ok(());
        }
    }
}

/// Take every segment of the rail track out of the world's spatial hash.
pub(crate) fn rail_remove_segments(c: &mut Cpu, id: u32) -> R<()> {
    rail_for_each_segment(c, id, |c, seg| {
        let (min, max) = segment_box(c, seg);
        let hash = gcall(c, WORLD_GET_NASH, [0u32; 0])?;
        nash::remove(c, hash, List::Others, sx(seg), min, max)
    })
}

/// Put every segment of the rail track into the world's spatial hash.
fn rail_insert_segments(c: &mut Cpu, id: u32) -> R<()> {
    rail_for_each_segment(c, id, |c, seg| {
        let (min, max) = segment_box(c, seg);
        let hash = gcall(c, WORLD_GET_NASH, [0u32; 0])?;
        nash::insert(c, hash, List::Others, sx(seg), min, max)
    })
}

/// Hash the rail's own box (`self+0x10`) under its entry node (`self+0x44`).
pub(crate) fn rail_insert_entry(c: &mut Cpu, this: u32) -> R<()> {
    let hash = gcall(c, WORLD_GET_NASH, [0u32; 0])?;
    let item = rd32(c, this.wrapping_add(RAIL_ENTRY));
    let (min, max) = guest_box(c, this.wrapping_add(RAIL_BOX));
    nash::insert(c, hash, List::Others, sx(item), min, max)
}

// --- RailModifier_ctor (0x0035b708). -----------------------------------------------------------

/// The model's box (`model+0x60` minimum, `+0x6c` maximum, `w = 1`) grown by 100 on each side
/// (`w` unchanged), stored as the modifier's box (`+0x10` minimum, `+0x20` maximum).
fn rail_model_box(c: &mut Cpu, this: u32) {
    let model = rd32(c, this.wrapping_add(RAIL_MODEL));
    let corner = |c: &mut Cpu, at: u32| {
        [
            VuF32(rd32(c, at)),
            VuF32(rd32(c, at.wrapping_add(4))),
            VuF32(rd32(c, at.wrapping_add(8))),
            VuF32::ONE,
        ]
    };
    let min = corner(c, model.wrapping_add(MODEL_BOX_MIN));
    let max = corner(c, model.wrapping_add(MODEL_BOX_MAX));
    let m = VuF32(MODEL_BOX_MARGIN);
    let ext = [m, m, m, VuF32::ZERO];
    wrq(
        c,
        this.wrapping_add(RAIL_BOX),
        std::array::from_fn(|l| min[l] - ext[l]),
    );
    wrq(
        c,
        this.wrapping_add(RAIL_BOX + 0x10),
        std::array::from_fn(|l| max[l] + ext[l]),
    );
}

/// `RailModifier* RailModifier_ctor(RailModifier* self, RailDesc* desc, Model* model)` (0x35b708):
/// set the vtable, the rail reference id and value from `desc` and the model; unless the model's
/// object says it has a bound box (vtable slot 44) take the model's box grown by 100; build the
/// rail nodes and bounds, hash the rail's own box under its entry node, then take every segment
/// of its rail track out of the hash. Returns the whole incoming `self`.
pub fn rail_modifier_ctor(c: &mut Cpu, this_full: u64, desc_full: u64, model_full: u64) -> R<u64> {
    let this = this_full as u32;
    let desc = desc_full as u32;
    let model = model_full as u32;
    c.sw(this.wrapping_add(RAIL_REF), 0xffff_ffff);
    c.sw(
        this.wrapping_add(RAIL_VTABLE_FIELD),
        RAIL_MODIFIER_VTABLE as u64,
    );
    // The `cRailLink` base: a typed `ModLink` from here on (the vtable word stays guest).
    adopt_mod_link(c, this);
    with_mod_link(c, this, |l| {
        l.next = 0;
        l.prev = 0;
    });
    c.sw(this.wrapping_add(RAIL_MODEL), model_full);
    let id = c.lw(desc.wrapping_add(RAIL_DESC_ID));
    c.sw(this.wrapping_add(RAIL_REF), id);
    let value = c.lw(desc.wrapping_add(RAIL_DESC_VALUE));
    c.sw(this.wrapping_add(RAIL_VALUE), value);
    let object = rd32(c, model.wrapping_add(MODEL_OBJECT));
    let has_box = gvcall(c, object, OBJECT_VTABLE, SLOT_HAS_BOUND_BOX, &[])?;
    if has_box == 0 {
        rail_model_box(c, this);
    }
    call_full(
        c,
        RAIL_MODIFIER_BUILD_NODES,
        [this_full, 0, 0, 0, 0, 0, 0, 0],
    )?;
    call_full(
        c,
        RAIL_MODIFIER_UPDATE_BOUNDS,
        [this_full, 0, 0, 0, 0, 0, 0, 0],
    )?;
    rail_insert_entry(c, this)?;
    let id = rd32(c, this.wrapping_add(RAIL_REF));
    rail_remove_segments(c, id)?;
    Ok(this_full)
}

// --- MultiSplineModifier_InsertNodeInstances (0x0035a5f8). --------------------------------------

/// `void MultiSplineModifier_InsertNodeInstances(MultiSplineModifier* self)` (0x35a5f8): fetch the
/// model object's bound box (`WorldObj_GetBoundBox(obj, buf, &self->radius)`, the box itself is
/// not read back; the call also fills the radius at `+0x18`), then for every element `1..count`
/// build its box around the instance position (`insts[i]+0x40`) with `+-radius` in the node
/// array (`+0x3c`, stride 0x60: minimum `+0x30`, maximum `+0x40`) and hash the instance in
/// (`SpatialHash_Insert(root, 0, item, key)`).
pub fn multi_spline_modifier_insert_node_instances(c: &mut Cpu, this: u32) -> R<()> {
    let model = c.read_object(this, |m: &MultiSplineModifier| m.instance);
    let object = rd32(c, model.wrapping_add(MODEL_OBJECT));
    let radius = this.wrapping_add(MS_RADIUS);
    with_frame(c, 0x20, |c, buf| {
        c.lend_span(radius, 4, |c| {
            gcall(c, WORLD_OBJ_GET_BOUND_BOX, [object, buf, radius])
        })
        .map(|_| ())
    })?;
    if c.read_object(this, |m: &MultiSplineModifier| m.count) <= 1 {
        return Ok(());
    }
    let mut i: i32 = 1;
    loop {
        let (r, insts, nodes) = c.read_object(this, |m: &MultiSplineModifier| {
            (VuF32(m.radius.to_bits()), m.node_instances, m.nodes)
        });
        let ext = [r, r, r, VuF32::ZERO];
        let off = (i as u32) << 2;
        let node_off = (i as u32).wrapping_mul(ELEMENT_BYTES);
        i = i.wrapping_add(1);
        // The node's box: a `tBoundBox` keyed at `node + 0x30` (adopted by `AllocArrays`).
        let bx = nodes.wrapping_add(node_off).wrapping_add(NODE_BOX_AT);
        // box.min = instance position - extent
        let inst = table_word(c, insts.wrapping_add(off));
        let pos = rdq(c, inst.wrapping_add(INSTANCE_POS));
        let min: [VuF32; 4] = std::array::from_fn(|l| pos[l] - ext[l]);
        with_box(c, bx, |b| b.min = floats(min));
        // box.max = instance position + extent (instance and position reloaded)
        let inst = table_word(c, insts.wrapping_add(off));
        let pos = rdq(c, inst.wrapping_add(INSTANCE_POS));
        let max: [VuF32; 4] = std::array::from_fn(|l| pos[l] + ext[l]);
        with_box(c, bx, |b| b.max = floats(max));
        // Hash the instance under the key of the box.
        let item = table_word(c, insts.wrapping_add(off));
        let hash = gcall(c, WORLD_GET_NASH, [0u32; 0])?;
        let nodes = c.read_object(this, |m: &MultiSplineModifier| m.nodes);
        let (min, max) = guest_box(c, nodes.wrapping_add(node_off).wrapping_add(NODE_BOX_AT));
        nash::insert(c, hash, List::Instances, sx(item), min, max)?;
        if i >= c.read_object(this, |m: &MultiSplineModifier| m.count) {
            return Ok(());
        }
    }
}

// --- RailModifier_v01 (0x0035bd70). ------------------------------------------------------------

/// `void RailModifier::~RailModifier(RailModifier* self, int flags)` (0x35bd70): set the rail
/// vtable, take the entry node out of the hash (counting the removal, freeing an octant table
/// left empty), free the node, put every segment of the rail track back into the hash, restore
/// the `RailLink` vtable, unlink the modifier and, with `flags & 1`, free it.
pub fn rail_modifier_v01(c: &mut Cpu, this_full: u64, flags_full: u64) -> R<()> {
    let this = this_full as u32;
    c.sw(
        this.wrapping_add(RAIL_VTABLE_FIELD),
        RAIL_MODIFIER_VTABLE as u64,
    );
    let hash = gcall(c, WORLD_GET_NASH, [0u32; 0])?;
    let node = rd32(c, this.wrapping_add(RAIL_ENTRY));
    let (min, max) = guest_box(c, this.wrapping_add(RAIL_BOX));
    nash::remove(c, hash, List::Others, sx(node), min, max)?;
    let node = rd32(c, this.wrapping_add(RAIL_ENTRY));
    gcall(c, BUILTIN_DELETE, [node])?;
    let id = rd32(c, this.wrapping_add(RAIL_REF));
    rail_insert_segments(c, id)?;
    c.sw(
        this.wrapping_add(RAIL_VTABLE_FIELD),
        RAIL_LINK_VTABLE as u64,
    );
    call_full(
        c,
        RAIL_MODIFIER_LIST_UNLINK,
        [this_full, 0, 0, 0, 0, 0, 0, 0],
    )?;
    if flags_full & 1 != 0 {
        call_full(c, BUILTIN_DELETE, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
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

fn a_rail_modifier_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = rail_modifier_ctor(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_multi_spline_modifier_insert_node_instances(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = multi_spline_modifier_insert_node_instances(c, arg(c, 0));
    done_void(c, ra, r);
}

fn a_rail_modifier_v01(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = rail_modifier_v01(c, arg64(c, 0), arg64(c, 1));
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
    (0x0035_b708, a_rail_modifier_ctor, "RailModifier_ctor"),
    (
        0x0035_a5f8,
        a_multi_spline_modifier_insert_node_instances,
        "MultiSplineModifier_InsertNodeInstances",
    ),
    (0x0035_bd70, a_rail_modifier_v01, "RailModifier_v01"),
];

/// Shared test fixture for the spatial-hash users (`splinemodifier_3`, `splinemodifier_4`): the
/// world's hash cell with its eight octant roots and tables, the world's two-level rail
/// reference table, a rail track with segments, the gated fake bodies for the world getters and
/// the register-level hash calls (they log what they are lent), and the box builders.
#[cfg(test)]
pub(crate) mod nash_fx {
    use crate::difftest::{DATA, GAME_GP, Rng};
    use ssx3_ee_rt::Cpu;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, V0};
    use ssx3_game_intersect::transform_modifiers::MultiSplineModifier;

    /// Private range for the shared fixture: `DATA + 0x30_0000 .. DATA + 0x30_4000`.
    pub(crate) const NX: u32 = DATA + 0x30_0000;
    /// The hash cell (`World_GetNash()`): eight roots, update counter at `+0xa0`.
    pub(crate) const CELL: u32 = NX;
    /// `World_GetInstance()` answers `HOLDER`; `[HOLDER]` is the manager, `[manager+8]` the sets.
    pub(crate) const HOLDER: u32 = NX + 0x400;
    pub(crate) const MANAGER: u32 = NX + 0x420;
    pub(crate) const SETS: u32 = NX + 0x440;
    pub(crate) const SET: u32 = NX + 0x500;
    pub(crate) const REFS: u32 = NX + 0x600;
    /// The hash-call log: count at `LOG`, `0x30`-byte records from `LOG + 0x10`.
    pub(crate) const LOG: u32 = NX + 0x800;
    /// The modifier whose nodes are at `OTHER_NODES` once `World_GetNash()` was asked, or 0.
    const MOVED: u32 = NX + 0xc00;
    pub(crate) const OTHER_NODES: u32 = NX + 0x3400;
    /// The eight octant tables (`0x100` apart).
    pub(crate) const TABLES: u32 = NX + 0x1000;
    /// A rail track and its (up to four) segments.
    pub(crate) const TRACK: u32 = NX + 0x2000;
    pub(crate) const SEGS: u32 = NX + 0x2100;
    /// A hash entry node the fixtures hand out.
    pub(crate) const ENTRY: u32 = NX + 0x3000;

    pub(crate) fn answer(c: &mut Cpu, v: u64) {
        c.g[V0][0] = v;
        c.pc = c.g[RA][0] as u32;
    }

    pub(crate) fn fake_nash(c: &mut Cpu) {
        let moved = c.bus.read32(MOVED);
        if moved != 0 {
            c.with_view(moved, |m: &mut MultiSplineModifier| m.nodes = OTHER_NODES);
        }
        answer(c, CELL as u64);
    }

    pub(crate) fn fake_world_instance(c: &mut Cpu) {
        answer(c, HOLDER as u64);
    }

    /// `SpatialHash_Insert` / `SpatialHash_Remove`: log the key words the lent buffer holds, the
    /// other arguments and (for a removal) `t0`.
    pub(crate) fn fake_hash(c: &mut Cpu, remove: bool) {
        let n = c.bus.read32(LOG);
        c.bus.write32(LOG, n.wrapping_add(1));
        let at = LOG + 0x10 + 0x30 * (n & 0xf);
        let key = c.g[A3][0] as u32;
        c.bus.write32(at, remove as u32);
        for i in 0..4 {
            let v = c.bus.read32(key.wrapping_add(4 * i));
            c.bus.write32(at + 4 + 4 * i, v);
        }
        let (a0, a1, a2) = (c.g[A0][0] as u32, c.g[A1][0] as u32, c.g[A2][0] as u32);
        c.bus.write32(at + 0x14, a0);
        c.bus.write32(at + 0x18, a1);
        c.bus.write32(at + 0x1c, a2);
        if remove {
            let t0 = c.g[T0][0];
            c.bus.write64(at + 0x20, t0);
        }
        answer(c, 0);
    }

    /// The `SpatialKey_FromAABB` scale and margin `gp` floats.
    pub(crate) fn key_globals(c: &mut Cpu, seed: u32) {
        let factor = [0.714_285_7f32, 1.0, 0.5, 2.0][(seed % 4) as usize];
        let margin = [0.2f32, 0.05, 0.5][((seed / 4) % 3) as usize];
        c.bus.write32(GAME_GP - 0x2df8, factor.to_bits());
        c.bus.write32(GAME_GP - 0x2df4, margin.to_bits());
    }

    /// A box that has a key: per axis a centre whose sign follows the seed, and a half extent.
    /// Minimum corner words at `min_at`, maximum at `max_at`; `w` words (`+0xc`) are `1.0` when
    /// asked (quad layout).
    pub(crate) fn put_box(c: &mut Cpu, r: &mut Rng, seed: u32, min_at: u32, max_at: u32, w: bool) {
        let span = [10.0f32, 3000.0, 40000.0][((seed / 12) % 3) as usize];
        for ax in 0..3u32 {
            let sign = if (seed >> ax) & 1 == 0 { 1.0f32 } else { -1.0 };
            let centre = sign * (span * 0.25 + f32::from_bits(r.f32(span * 0.25)).abs());
            let half = 0.5 + f32::from_bits(r.f32(span * 0.1)).abs();
            c.bus.write32(min_at + 4 * ax, (centre - half).to_bits());
            c.bus.write32(max_at + 4 * ax, (centre + half).to_bits());
        }
        if w {
            c.bus.write32(min_at + 0xc, 1.0f32.to_bits());
            c.bus.write32(max_at + 0xc, 1.0f32.to_bits());
        }
    }

    /// Let the call that asks for the hash move the nodes of `modifier`, for some seeds.
    pub(crate) fn move_nodes(c: &mut Cpu, r: &mut Rng, seed: u32, modifier: u32) {
        for i in 0..4 {
            let node = OTHER_NODES + 0x60 * i;
            put_box(c, r, seed + 3 * i, node + 0x30, node + 0x40, true);
        }
        if (seed / 8) % 2 == 1 {
            c.bus.write32(MOVED, modifier);
        }
    }

    /// The hash cell: update counter, eight roots (root `k`: bit 2 = x negative `0x50`, bit 1 = y
    /// `0x28`, bit 0 = z `0x14`) each with a table that is empty or holds one live word (a
    /// child, the last child or a list word), and the key globals.
    pub(crate) fn world(c: &mut Cpu, r: &mut Rng, seed: u32) {
        key_globals(c, seed);
        for w in 0..0x2c {
            c.bus.write32(CELL + 4 * w, 0);
        }
        c.bus.write32(CELL + 0xa0, r.next_u32());
        for k in 0..8u32 {
            let root = CELL + (k >> 2) * 0x50 + ((k >> 1) & 1) * 0x28 + (k & 1) * 0x14;
            let table = TABLES + 0x100 * k;
            c.bus.write32(root + 0x10, table);
            for w in 0..12u32 {
                c.bus.write32(table + 4 * w, 0);
            }
            let at = match (seed + k) % 6 {
                0 => None,
                1 => Some(0),
                2 => Some(7),
                3 => Some(8),
                4 => Some(10),
                _ => Some(9),
            };
            if let Some(w) = at {
                c.bus.write32(table + 4 * w, 0x1000 + w);
            }
        }
        c.bus.write32(LOG, 0);
        c.bus.write32(MOVED, 0);
    }

    /// The world's rail reference table and a track with `0..=4` segments; returns the reference
    /// id (set index in the low byte, entry index above it). The set or the entry is sometimes
    /// absent (the track is then the null page, whose count word is zero).
    pub(crate) fn rail_track(c: &mut Cpu, r: &mut Rng, seed: u32) -> u32 {
        let set_idx = 1 + seed % 2;
        let entry_idx = 2 + (seed / 2) % 2;
        c.bus.write32(HOLDER, MANAGER);
        c.bus.write32(MANAGER + 8, SETS);
        for i in 0..4u32 {
            c.bus.write32(SETS + 4 * i, 0);
        }
        if (seed / 4) % 5 != 0 {
            c.bus.write32(SETS + 4 * set_idx, SET);
        }
        c.bus.write32(SET + 0x44, REFS);
        for i in 0..4u32 {
            c.bus.write32(REFS + 4 * i, 0);
        }
        if (seed / 20) % 6 != 0 {
            c.bus
                .write32(REFS + 4 * entry_idx, ((TRACK >> 2) << 8) | 0x55);
        }
        let count = [3u32, 0, 1, 2, 4, 3][((seed / 3) % 6) as usize];
        c.bus.write32(TRACK + 0x20, count);
        c.bus.write32(TRACK + 0x24, SEGS);
        for j in 0..4u32 {
            let seg = SEGS + 0x100 * j;
            c.bus.write32(seg + 0x64, SEGS + 0x100 * ((j + 1) % 4));
            put_box(
                c,
                r,
                seed.wrapping_add(7 * j),
                seg + 0x6c,
                seg + 0x78,
                false,
            );
        }
        (entry_idx << 8) | set_idx
    }
}

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, fill};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, V0};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_game_intersect::object_call_helpers::make_cursor_live;

    const MS_COUNT: u32 = 0x04;
    const MS_MODEL: u32 = 0x40;
    const MS_INSTS: u32 = 0x44;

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
    const CFG_RADIUS: u32 = 0x1c0;
    const CFG_HAS_BOX: u32 = 0x1c8;

    // Fixture objects (the n47 native bodies use `F + 0x6000 ..` and `nash_fx`).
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
            // The live cursor on the typed side, the block on the generated one.
            c.with_view(dst, |f: &mut SplineCursor| f.length = f32::from_bits(len));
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
        fake_world_get_nash s09 OVERRIDE_002D1BE0 f_002d1be0__generated |c| nash_fx::fake_nash(c);
        fake_world_get_instance s09 OVERRIDE_002D1BD8 f_002d1bd8__generated |c| {
            nash_fx::fake_world_instance(c)
        };
        fake_spatial_key s10 OVERRIDE_00328F28 f_00328f28__generated |c| {
            fakes::fold(c, ssx3_ee::s10::f_00328f28__generated)
        };
        fake_hash_insert s10 OVERRIDE_00328C20 f_00328c20__generated |c| {
            nash_fx::fake_hash(c, false)
        };
        fake_hash_remove s10 OVERRIDE_003284B8 f_003284b8__generated |c| {
            nash_fx::fake_hash(c, true)
        };
        fake_builtin_delete s10 OVERRIDE_00317E50 f_00317e50__generated |c| {
            nash_fx::answer(c, 0)
        };
        fake_rail_build_nodes s11 OVERRIDE_0035C0E8 f_0035c0e8__generated |c| {
            nash_fx::answer(c, 0)
        };
        fake_rail_update_bounds s11 OVERRIDE_0035C040 f_0035c040__generated |c| {
            nash_fx::answer(c, 0)
        };
        fake_rail_list_unlink s11 OVERRIDE_0035B6D0 f_0035b6d0__generated |c| {
            nash_fx::answer(c, 0)
        };
        fake_world_obj_get_bound_box s11 OVERRIDE_00350570 f_00350570__generated |c| {
            let at = c.g[A2][0] as u32;
            let radius = c.bus.read32(CFG + CFG_RADIUS);
            c.bus.write32(at, radius);
            nash_fx::answer(c, 0)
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
        c.release_object(SELF + MULTI_CURSOR_AT);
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
                if r.next_u32() % 2 == 0 {
                    make_cursor_live(c, SELF + MULTI_CURSOR_AT);
                }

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
                crate::difftest::adopt_stale::<MultiSplineModifier>(c, SELF);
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
            crate::difftest::adopt_stale::<MultiSplineModifier>(c, this);
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    /// The allocation adopts the path vectors and the box of each node it asked for, and none
    /// when the byte size overflowed the signed 32-bit size `new[]` took.
    #[test]
    fn alloc_arrays_adopts_each_node_path() {
        use ssx3_game_intersect::transform_modifiers::MultiNodePath;
        for (count, adopted) in [(3u32, 3u32), (0, 0), (0x4000_0000, 0), (0xffff_ffff, 0)] {
            let mut c = crate::difftest::fresh();
            let mut r = prepare(&mut c, 0, 0x0035_a328);
            let this = F + 0x1000;
            let instance = F + 0x2000;
            let model = F + 0x2100;
            fill(&mut c, &mut r, this, 0x100 / 4);
            put32(&mut c, this.wrapping_add(MS_MODEL), instance);
            put32(&mut c, instance.wrapping_add(INSTANCE_MODEL), model);
            put32(&mut c, model.wrapping_add(MODEL_COUNT), 1);
            put32(&mut c, this.wrapping_add(MS_COUNT), count);
            for n in 0..8u32 {
                put64(
                    &mut c,
                    CFG + CFG_ALLOC_RES + 8 * n,
                    (F + 0x4000 + 0x400 * n) as u64,
                );
            }
            multi_spline_modifier_alloc_arrays(&mut c, this).unwrap();
            let nodes = F + 0x4400;
            for i in 0..4u32 {
                let live = c
                    .live_object::<MultiNodePath>(nodes + ELEMENT_BYTES * i)
                    .is_some();
                assert_eq!(live, i < adopted, "count {count:#x}, node {i}");
                let boxed = c
                    .live_object::<ssx3_game_base::obj_node::BoundBox>(
                        nodes + ELEMENT_BYTES * i + NODE_BOX_AT,
                    )
                    .is_some();
                assert_eq!(boxed, i < adopted, "count {count:#x}, node {i} box");
            }
        }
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
            crate::difftest::adopt_stale::<MultiSplineModifier>(c, this);
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }
    // --- n47: the spatial-hash users. ----------------------------------------------------------

    const R_SELF: u32 = F + 0x6000;
    const R_DESC: u32 = F + 0x6200;
    const R_MODEL: u32 = F + 0x6400;
    const R_OBJ: u32 = F + 0x6600;
    const R_OVT: u32 = F + 0x6800;
    const R_NODES: u32 = F + 0x7000;
    const R_INSTS: u32 = F + 0x7400;
    const R_INST: u32 = F + 0x7500;
    /// The model object's `hasBoundBox` virtual (vtable slot 44); the map forces its answer.
    const HAS_BOX_FN: u32 = fakes::FAKE + 0x70;

    fn has_box_map(c: &mut Cpu, r: &[u64; 7]) -> fakes::Map {
        if r[0] as u32 == HAS_BOX_FN {
            return fakes::Map::AsWith(*r, c.bus.read64(CFG + CFG_HAS_BOX));
        }
        fakes::kernel_map(c, r)
    }

    fn old_rail_modifier_ctor(c: &mut Cpu) {
        ssx3_ee::s11::f_0035b708__generated(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn new_rail_modifier_ctor(c: &mut Cpu) {
        a_rail_modifier_ctor(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    /// `RailModifier_ctor` against the generated body. Fakes: the world getters, the rail node and
    /// bounds builders, `hasBoundBox` (forced to 0 / non-zero), the hash calls (log), the real
    /// `SpatialKey_FromAABB` (folded on the old side) and `__builtin_delete`.
    /// Branches: model has a bound box (the rail's own box stays) and has none (the model's box
    /// grown by 100); virtual `this` delta sign; all eight octants for the entry and for the
    /// segments; tables empty (freed, root cleared) or holding one live word (a child, the last
    /// child, a list word); tracks of 0..4 segments, a missing set, a missing entry; the
    /// descriptor id and value copied; whole incoming lanes of `self`.
    #[test]
    fn rail_modifier_ctor_boundary() {
        const ENTRY: u32 = 0x0035_b708;
        fakes::boundary_mapped(
            old_rail_modifier_ctor,
            new_rail_modifier_ctor,
            192,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                nash_fx::world(c, &mut r, seed);
                let id = nash_fx::rail_track(c, &mut r, seed);
                fill(c, &mut r, R_SELF, 0x80 / 4);
                fill(c, &mut r, R_DESC, 0x10 / 4);
                put32(c, R_DESC + 4, id);
                fill(c, &mut r, R_MODEL, 0x80 / 4);
                nash_fx::put_box(c, &mut r, seed / 5, R_SELF + 0x10, R_SELF + 0x20, true);
                nash_fx::put_box(c, &mut r, seed / 5, R_MODEL + 0x60, R_MODEL + 0x6c, false);
                put32(c, R_SELF + 0x44, nash_fx::ENTRY);
                put32(c, R_MODEL + 0x0c, R_OBJ);
                fill(c, &mut r, R_OBJ, 0x20 / 4);
                put32(c, R_OBJ + 0x0c, R_OVT);
                let delta: i16 = [0, 4, -4, 0x7ffc][(seed % 4) as usize];
                c.bus.write16(R_OVT + 0x160, delta as u16);
                put32(c, R_OVT + 0x164, HAS_BOX_FN);
                put64(
                    c,
                    CFG + CFG_HAS_BOX,
                    [0u64, 1, 5][((seed / 3) % 3) as usize],
                );
                c.g[A0][0] = high_bits(&mut r, seed) | R_SELF as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | R_DESC as u64;
                c.g[A2][0] = high_bits(&mut r, seed / 4) | R_MODEL as u64;
                c.g[A3][0] = full64(&mut r);
            },
            has_box_map,
            &[],
        );
    }

    fn old_insert_node_instances(c: &mut Cpu) {
        ssx3_ee::s11::f_0035a5f8__generated(c);
    }

    fn new_insert_node_instances(c: &mut Cpu) {
        a_multi_spline_modifier_insert_node_instances(c);
    }

    /// `MultiSplineModifier_InsertNodeInstances` against the generated body. The bound-box call
    /// (`WorldObj_GetBoundBox`) is a fake that writes the radius through its `a2`.
    /// Branches: count -1, 0, 1 (loop skipped), 2..4; element boxes around instance positions in
    /// all eight octants; positive radii; tables empty or live; whole lanes of `self`.
    #[test]
    fn multi_spline_modifier_insert_node_instances_boundary() {
        const ENTRY: u32 = 0x0035_a5f8;
        fakes::boundary(
            old_insert_node_instances,
            new_insert_node_instances,
            128,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                nash_fx::world(c, &mut r, seed);
                fill(c, &mut r, R_SELF, 0x80 / 4);
                fill(c, &mut r, R_NODES, (4 * ELEMENT_BYTES) / 4);
                fill(c, &mut r, R_INSTS, 0x20 / 4);
                let span = [10.0f32, 3000.0, 40000.0][((seed / 12) % 3) as usize];
                for i in 0..4u32 {
                    let inst = R_INST + 0x100 * i;
                    fill(c, &mut r, inst, 0x80 / 4);
                    put32(c, R_INSTS + 4 * i, inst);
                    for ax in 0..3u32 {
                        let sign = if ((seed + i) >> ax) & 1 == 0 {
                            1.0f32
                        } else {
                            -1.0
                        };
                        let v = sign * (span * 0.25 + f32::from_bits(r.f32(span * 0.25)).abs());
                        put32(c, inst + 0x40 + 4 * ax, v.to_bits());
                    }
                    put32(c, inst + 0x4c, 1.0f32.to_bits());
                }
                let radius = 0.5 + f32::from_bits(r.f32(span * 0.05)).abs();
                put32(c, CFG + CFG_RADIUS, radius.to_bits());
                let count = match seed % 8 {
                    0 => -1i32,
                    1 => 0,
                    2 => 1,
                    3 => 2,
                    4 => 3,
                    5 => 4,
                    6 => 4,
                    _ => 3,
                };
                put32(c, R_SELF + 4, count as u32);
                put32(c, R_SELF + 0x40, R_MODEL);
                put32(c, R_SELF + 0x3c, R_NODES);
                put32(c, R_SELF + 0x44, R_INSTS);
                fill(c, &mut r, R_MODEL, 0x20 / 4);
                put32(c, R_MODEL + 0x0c, R_OBJ);
                c.g[A0][0] = high_bits(&mut r, seed) | R_SELF as u64;
                nash_fx::move_nodes(c, &mut r, seed, R_SELF);
                crate::difftest::adopt_stale::<MultiSplineModifier>(c, R_SELF);
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
                // The node boxes (as `AllocArrays` adopts them), in both node arrays the modifier
                // can point at: typed on half the seeds.
                if seed % 2 == 1 {
                    for n in 0..4 {
                        for nodes in [R_NODES, nash_fx::OTHER_NODES] {
                            crate::difftest::adopt_stale::<ssx3_game_base::obj_node::BoundBox>(
                                c,
                                nodes + n * ELEMENT_BYTES + NODE_BOX_AT,
                            );
                        }
                    }
                }
            },
        );
    }

    fn old_rail_modifier_v01(c: &mut Cpu) {
        ssx3_ee::s11::f_0035bd70__generated(c);
    }

    fn new_rail_modifier_v01(c: &mut Cpu) {
        a_rail_modifier_v01(c);
    }

    /// `RailModifier_v01` (the destructor) against the generated body.
    /// Branches: the entry node's key in all eight octants, its table freed when empty and kept
    /// when it holds a word; the segments' re-insertion for tracks of 0..4 segments, a missing
    /// set and a missing entry; `flags & 1` clear and set (including whole-lane flags whose low
    /// bit is set only in the high word: not set).
    #[test]
    fn rail_modifier_v01_boundary() {
        const ENTRY: u32 = 0x0035_bd70;
        fakes::boundary(
            old_rail_modifier_v01,
            new_rail_modifier_v01,
            192,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                nash_fx::world(c, &mut r, seed);
                let id = nash_fx::rail_track(c, &mut r, seed);
                fill(c, &mut r, R_SELF, 0x80 / 4);
                nash_fx::put_box(c, &mut r, seed / 5, R_SELF + 0x10, R_SELF + 0x20, true);
                put32(c, R_SELF + 0x30, id);
                put32(c, R_SELF + 0x44, nash_fx::ENTRY);
                c.g[A0][0] = high_bits(&mut r, seed) | R_SELF as u64;
                c.g[A1][0] =
                    [0u64, 1, 2, 3, 0x1_0000_0000, 0xffff_ffff_ffff_ffff][(seed % 6) as usize];
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
        );
    }
}
