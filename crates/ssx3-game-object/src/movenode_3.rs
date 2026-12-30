//! `movenode_3` (object system), native (`docs/plans/single-loop.md`, cluster n22, list
//! `list-n22-object-movenode-3`): the move-node saves and modifier-block maintenance, the
//! modifier/particle/rail/halo installer entry points and the multi-particle manager loops.
//!
//! The move node, streams and vtables stay in guest RAM at their original addresses and layouts
//! and are reached through named field offsets below; the shared words of a `ModObj`, its modifier
//! block (`mod_state`) and the position modifier (`transform_modifiers`) are typed. Calls
//! into code that is still register-level stay `call_full` calls by address with whole 64-bit
//! argument lanes (same-unit calls included) so the call logs match the generated twins'. Object
//! v-table methods use the slot's signed halfword `this` adjustment and whole `v0`.
//!
//! Floats: there is no float arithmetic in this unit. `ModObj_v48` forwards the bound-box radius
//! bits unchanged in `f12` (the old `lwc1 12`), `ModObj_v49` copies box words bitwise (including
//! the `1.0f` fourth lane) and `PositionModifier_ctor_2` / `ModObj_TakeOverObject` copy quads.
//! The latter two publish the copied matrix rows into VF1..VF4 (`ps2f::vu0_scratch`), the VU0
//! register leftovers of the old `lqc2` sequence.
//!
//! Typed state (area `ob`, list O4-1): `PositionModifier_ctor_2` adopts the modifier's box
//! (`+0x10`, `obj_node::BoundBox`), `PositionModifier_Save` streams it through a window and
//! `ModObj_v49` reads the old box `GetTransformBounds` answers with `read_box`.
//!
//! Guest memory lent to callees (`scratch::lend`): `ModObj_Save` and `MultiParticleMan_Save`
//! lend the four-byte word handed to a stream `Write` slot; `ModObj_v49` lends the new/old box
//! pair (built in Rust) to the modifier-block / spatial-hash calls; `ModObj_v48` lends the
//! box/radius buffer `WorldObj_GetBoundBox` fills to the box setter and reads the radius back;
//! `ModObj_TakeOverObject` keeps its copy of the source matrix in Rust and lends it to
//! `ModObj_AddPositionModifierFromMatrix`.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, event
//! back-edge delivery timing (native code charges no cycles, so the 60 Hz boundary fixtures never
//! make an event due), stale argument registers for callees that ignore them, FPU scratch
//! registers (`f0`..`f2` of `ModObj_v49`) and the dead stack copy in `PositionModifier_ctor_2`.
//! Kernel services: none. No function is held out of `TYPED`.

use crate::call::Unwound;
use crate::events::{deliver_event_here, event_due};
use crate::multiparticle_state::{MANAGER_SLOTS, MultiParticleMan};
use crate::ps2f::{Vec4, VuF32, vu0_scratch};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};
use ssx3_game_base::obj_node::{
    BLOCK_EFFECTS, MODIFIER_BOX_AT, adopt_box, node_instance, read_box,
};
use ssx3_game_base::scratch::lend;
use ssx3_game_intersect::mod_state::{ModPart, ModifierBlock, block_of, transform_of};
use ssx3_game_intersect::transform_modifiers::PositionModifier;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const WORLD_OBJ_SAVE: u32 = 0x0034_fe90;
const MODIFIER_BLOCK_SAVE: u32 = 0x0035_3448;
const MULTIPARTICLE_UPDATE: u32 = 0x0035_8120;
const MULTIPARTICLE_EMIT: u32 = 0x0035_8260;
const MULTIPARTICLE_SAVE: u32 = 0x0035_8380;
const MODIFIER_BLOCK_GET_BOUNDS: u32 = 0x0035_2b88;
const MODIFIER_BLOCK_SET_BOUNDS: u32 = 0x0035_2bc0;
const MODIFIER_BLOCK_SET_RADIUS: u32 = 0x0035_2c38;
const MODOBJ_CREATE_BLOCK: u32 = 0x0035_5468;
const MODIFIER_BLOCK_FREE_UV: u32 = 0x0035_3118;
const MODIFIER_BLOCK_CTOR: u32 = 0x0035_2aa8;
const MEM_ALLOC: u32 = 0x0031_7d70;
const UV_SCROLL_CTOR: u32 = 0x0035_f6e8;
const MODOBJ_SET_UV_SCROLL: u32 = 0x0035_5550;
const MODOBJ_TAKE_PARTICLE_MODIFIERS: u32 = 0x0035_6020;
const MODOBJ_ADD_POSITION_FROM_MATRIX: u32 = 0x0035_5918;
const MODIFIER_LIST_PUSH_FRONT: u32 = 0x0034_5700;
const MODOBJ_CTOR: u32 = 0x0035_5280;
const PARTICLE_MODIFIER_CTOR: u32 = 0x0034_58c0;
const MODOBJ_LINK_PARTICLE_MODIFIER: u32 = 0x0035_5658;
const MULTISPLINE_RELEASE: u32 = 0x0035_aae0;
const OPERATOR_DELETE: u32 = 0x0031_7e50;
const DYNAMIC_PARTICLE_MODIFIER_CTOR: u32 = 0x0034_5c90;
const MODOBJ_SET_TRANSFORM_MODIFIER: u32 = 0x0035_54b0;
const MODIFIER_BLOCK_FREE_TRANSFORM: u32 = 0x0035_30d0;
const WORLD_OBJ_GET_BOUND_BOX: u32 = 0x0035_0570;
const SPLINE_MODIFIER_CTOR: u32 = 0x0035_9460;
const POSITION_MODIFIER_CTOR_2: u32 = 0x0035_6f10;
const MODIFIER_BLOCK_TAKE_PARTICLE_LIST: u32 = 0x0035_3398;
const MODOBJ_SET_RAIL_MODIFIER: u32 = 0x0035_56a8;
const RAIL_MODIFIER_CTOR: u32 = 0x0035_b708;
const MODIFIER_BLOCK_HAS_RAIL: u32 = 0x0035_3418;
const HALO_MODIFIER_CTOR: u32 = 0x0034_6120;
const MODOBJ_SAVE: u32 = 0x0035_6b30;
const MODOBJ_TAKE_OVER_OBJECT: u32 = 0x0035_5f10;
const MODOBJ_ADD_PARTICLE_MODIFIER: u32 = 0x0035_5cb0;
const WORLD_GET_NASH: u32 = 0x002d_1be0;
const SPATIAL_HASH_UPDATE: u32 = 0x0032_91e0;

// --- Guest data, constants and field offsets. --------------------------------------------------

/// Move-node / modifier layout.
const MODOBJ_VTABLE: u32 = 0x0c;
#[cfg(test)]
const MODOBJ_NODE: u32 = 0x18;
const MODOBJ_FIELD_20: u32 = 0x20;
const MODOBJ_FIELD_24: u32 = 0x24;
const MODOBJ_FLAG_28: u32 = 0x28;

/// Stream layout and vtable slot 1 (`Write(this, src, size)`).
const VT_WRITE: u32 = 0x08;

/// Implementation-side vtable slot offsets.
const VT_DESTROY: u32 = 0x08;
const VT_HAS_EFFECTS: u32 = 0x80;
const VT_WORLD_MATRIX: u32 = 0xc0;
const VT_QUERY: u32 = 0xd0;
const VT_REFRESH: u32 = 0x180;
const VT_PREPARE: u32 = 0x188;
const VT_NOTIFY: u32 = 0x190;

/// Instance/node fields.
const NODE_FLAGS: u32 = 0x08;
const NODE_BOUNDS_MIN: u32 = 0x60;
const NODE_BOUNDS_MAX: u32 = 0x6c;
const NODE_MODEL_80: u32 = 0x80;
const MODEL_PART_COUNT: u32 = 0x04;

/// Modifier block layout.
#[cfg(test)]
const MODIFIER_BLOCK_IMPL: u32 = 0x00;

/// Rail descriptor field.
const RAIL_DESC_ID: u32 = 0x04;

/// Object / particle vtables.
const OBJECT_VTABLE: u32 = 0x0049_0e80;
const PARTICLE_VTABLE: u32 = 0x0048_ee60;
const POSITION_VTABLE: u32 = 0x0048_f5f0;

/// Allocation pool tags and flags.
const ALLOC_FLAGS: u64 = 0x2000_0000;
const BLOCK_ALLOC_SIZE: u64 = 0x28;
const BLOCK_ALLOC_TAG: u64 = 0x0048_e9d8;
const UV_SCROLL_SIZE: u64 = 0x50;
const UV_SCROLL_TAG: u64 = 0x0048_e940;
const PARTICLE_MODIFIER_SIZE: u64 = 0x1f0;
const PARTICLE_MODIFIER_TAG: u64 = 0x0048_e978;
const DYNAMIC_PARTICLE_SIZE: u64 = 0x270;
const DYNAMIC_PARTICLE_TAG: u64 = 0x0048_e990;
const SPLINE_MODIFIER_SIZE: u64 = 0xf0;
const SPLINE_MODIFIER_TAG: u64 = 0x0048_e8d0;
const POSITION_MODIFIER_SIZE: u64 = 0x90;
const POSITION_MODIFIER_TAG: u64 = 0x0048_e8f0;
const RAIL_MODIFIER_SIZE: u64 = 0x90;
const RAIL_MODIFIER_TAG: u64 = 0x0048_e9b8;
const HALO_MODIFIER_SIZE: u64 = 0x40;
const HALO_MODIFIER_TAG: u64 = 0x0048_e9a8;

/// The matrix of a position modifier.
const POSITION_MODIFIER_MATRIX: u32 = 0x50;

/// `ModObj` list / constructor types.
const MODOBJ_TYPE_OBJECT: u64 = 0x11;
const MODOBJ_TYPE_PARTICLE: u64 = 0x0d;

/// Loop back-edge heads of the two manager walks and the manager save.
const UPDATE_LOOP_HEAD: u32 = 0x0035_7c18;
const EMIT_LOOP_HEAD: u32 = 0x0035_7c70;
const SAVE_LOOP_HEAD: u32 = 0x0035_7cc8;

// --- Helpers. ----------------------------------------------------------------------------------

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return its
/// whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    Ok(icall(c, target, &Args::whole(&regs))?.v0)
}

/// The instance record of the move node at `this` (`NodePart::instance`), as the sign-extended
/// word a `lw` gives.
fn move_node_instance(c: &mut Cpu, this: u32) -> u64 {
    sx(node_instance(c, this))
}

fn publish_vf_row(c: &mut Cpu, reg: usize, row: [VuF32; 4]) {
    vu0_scratch::set_vf(
        c,
        reg,
        0b1111,
        Vec4 {
            x: row[0],
            y: row[1],
            z: row[2],
            w: row[3],
        },
    );
}

fn row_of(q: u128) -> [VuF32; 4] {
    [
        VuF32(q as u32),
        VuF32((q >> 32) as u32),
        VuF32((q >> 64) as u32),
        VuF32((q >> 96) as u32),
    ]
}

// --- ModObj_Save (0x356b30). -------------------------------------------------------------------

/// `void ModObj_Save(ModObj* self, Stream* stream)` (0x356b30): save the world object, write the
/// words at `+0x20`, `+0x24`, `+0x28` and a "has modifier block" flag (4 bytes each) through the
/// stream's `Write` slot, then let the modifier block save itself.
pub fn mod_obj_save(c: &mut Cpu, this: u64, stream: u64) -> R<()> {
    let this_lo = this as u32;
    let stream_lo = stream as u32;
    call_full(c, WORLD_OBJ_SAVE, [this, stream, 0, 0, 0, 0, 0, 0])?;
    // The stream copies the three words out of the object: they are written back first.
    c.peek_span(this_lo.wrapping_add(MODOBJ_FIELD_20), 12, |c| -> R<()> {
        for off in [MODOBJ_FIELD_20, MODOBJ_FIELD_24, MODOBJ_FLAG_28] {
            let vt_full = c.lw(stream_lo);
            let vt = vt_full as u32;
            let delta = c.lh(vt.wrapping_add(VT_WRITE)) as u32;
            let target = c.lw(vt.wrapping_add(VT_WRITE + 4)) as u32;
            call_full(
                c,
                target,
                [
                    sx(stream_lo.wrapping_add(delta)),
                    sx(this_lo.wrapping_add(off)),
                    4,
                    0,
                    0,
                    0,
                    0,
                    0,
                ],
            )?;
        }
        Ok(())
    })?;
    let vt_full = c.lw(stream_lo);
    let vt = vt_full as u32;
    let has = (block_of(c, this_lo) != 0) as u32;
    let delta = c.lh(vt.wrapping_add(VT_WRITE)) as u32;
    let target = c.lw(vt.wrapping_add(VT_WRITE + 4)) as u32;
    lend(c, 4, |c, word| {
        c.bus.write32(word, has);
        call_full(
            c,
            target,
            [
                sx(stream_lo.wrapping_add(delta)),
                sx(word),
                4,
                vt_full,
                0,
                0,
                0,
                0,
            ],
        )
    })?;
    let block = block_of(c, this_lo);
    if block != 0 {
        call_full(c, MODIFIER_BLOCK_SAVE, [block, stream, 0, 0, 0, 0, 0, 0])?;
    }
    Ok(())
}

// --- MultiParticleMan_Update / MultiParticleMan_EmitAll. --------------------------------------

/// `void MultiParticleMan_Update(MultiParticle** slots)` (0x357bf8): update each of the four
/// multi-particle systems that is present.
pub fn multi_particle_man_update(c: &mut Cpu, slots: u64) -> R<()> {
    // The slots, taken once: the updates cannot refill them.
    let list = c.read_object::<MultiParticleMan, _>(slots as u32, |m| m.slots);
    for (i, &current) in list.iter().enumerate() {
        if current != 0 {
            call_full(c, MULTIPARTICLE_UPDATE, [sx(current), 0, 0, 0, 0, 0, 0, 0])?;
        }
        if i + 1 < list.len() && event_due(c) {
            deliver_event_here(c, UPDATE_LOOP_HEAD);
        }
    }
    Ok(())
}

/// `void MultiParticleMan_EmitAll(MultiParticle** slots)` (0x357c50): emit every one of the
/// manager's four multi-particle effects that is set.
pub fn multi_particle_man_emit_all(c: &mut Cpu, slots: u64) -> R<()> {
    // The slots, taken once: the emits cannot refill them.
    let list = c.read_object::<MultiParticleMan, _>(slots as u32, |m| m.slots);
    for (i, &current) in list.iter().enumerate() {
        if current != 0 {
            call_full(c, MULTIPARTICLE_EMIT, [sx(current), 0, 0, 0, 0, 0, 0, 0])?;
        }
        if i + 1 < list.len() && event_due(c) {
            deliver_event_here(c, EMIT_LOOP_HEAD);
        }
    }
    Ok(())
}

// --- ModObj_v49 (0x3567e0). --------------------------------------------------------------------

/// `void ModObj_v49(ModObj* self)` (0x3567e0): refresh the modifier's bounds after its move
/// node moved. Without a block implementation nothing happens; otherwise the old box
/// (`GetTransformBounds`, read through `read_box`: typed when it is a modifier's box) is kept, a
/// new box is built from the node's world bounds (w = 1), set
/// on the block (`SetTransformBounds`) and the world's spatial hash updated from old to new.
pub fn mod_obj_v49(c: &mut Cpu, this: u64) -> R<()> {
    let this_lo = this as u32;
    let block = block_of(c, this_lo);
    let impl_word = if block != 0 {
        transform_of(c, block as u32)
    } else {
        0
    };
    if impl_word == 0 {
        return Ok(());
    }
    let old_ptr = call_full(c, MODIFIER_BLOCK_GET_BOUNDS, [block, 0, 0, 0, 0, 0, 0, 0])?;
    let node = move_node_instance(c, this_lo);
    // The old box: the modifier's typed `tBoundBox` (or guest bytes: no typed box there).
    // `lq` ignores the low four address bits.
    let at = old_ptr as u32 & !0xf;
    let (old0, old1) = read_box(c, at, |b| {
        (
            Vec4::from_f32s(b.min).to_bits(),
            Vec4::from_f32s(b.max).to_bits(),
        )
    });
    let block2 = block_of(c, this_lo);
    let node_lo = node as u32;
    let min = [
        c.bus.read32(node_lo.wrapping_add(NODE_BOUNDS_MIN)),
        c.bus.read32(node_lo.wrapping_add(NODE_BOUNDS_MIN + 4)),
        c.bus.read32(node_lo.wrapping_add(NODE_BOUNDS_MIN + 8)),
        0x3f80_0000,
    ];
    let max = [
        c.bus.read32(node_lo.wrapping_add(NODE_BOUNDS_MAX)),
        c.bus.read32(node_lo.wrapping_add(NODE_BOUNDS_MAX + 4)),
        c.bus.read32(node_lo.wrapping_add(NODE_BOUNDS_MAX + 8)),
        0x3f80_0000,
    ];
    // The new box at `+0`, the old one at `+0x20`.
    lend(c, 0x40, |c, boxes| {
        for (i, word) in min.iter().enumerate() {
            c.bus.write32(boxes.wrapping_add(4 * i as u32), *word);
        }
        for (i, word) in max.iter().enumerate() {
            c.bus
                .write32(boxes.wrapping_add(0x10).wrapping_add(4 * i as u32), *word);
        }
        c.bus.write128(boxes.wrapping_add(0x20), old0);
        c.bus.write128(boxes.wrapping_add(0x30), old1);
        call_full(
            c,
            MODIFIER_BLOCK_SET_BOUNDS,
            [block2, sx(boxes), 0, 0, 0, 0, 0, 0],
        )?;
        let node2 = move_node_instance(c, this_lo);
        let nash = call_full(c, WORLD_GET_NASH, [0; 8])?;
        call_full(
            c,
            SPATIAL_HASH_UPDATE,
            [
                nash,
                0,
                node2,
                sx(boxes),
                sx(boxes.wrapping_add(0x20)),
                0,
                0,
                0,
            ],
        )?;
        Ok(())
    })
}

// --- Object_Save / Particle_Save. --------------------------------------------------------------

/// `void Object_Save(Object* self, Stream* stream)` (0x356e98): forwards to `ModObj_Save` and
/// returns its whole `v0`.
pub fn object_save(c: &mut Cpu, this: u64, stream: u64) -> R<u64> {
    call_full(c, MODOBJ_SAVE, [this, stream, 0, 0, 0, 0, 0, 0])
}

/// `void Particle_Save(Particle* self, Stream* stream)` (0x3579a8): forwards to `ModObj_Save` and
/// returns its whole `v0`.
pub fn particle_save(c: &mut Cpu, this: u64, stream: u64) -> R<u64> {
    call_full(c, MODOBJ_SAVE, [this, stream, 0, 0, 0, 0, 0, 0])
}

// --- Object_ctor (0x356db0). -------------------------------------------------------------------

/// `Object* Object_ctor(Object* self, int list, WorldNode* node, int a3, int a4)` (0x356db0):
/// builds the `ModObj` base (process kind 0x11), installs the `Object` vtable, then adjusts the
/// node flags and returns `self`.
pub fn object_ctor(c: &mut Cpu, this: u64, list: u64, node: u64, a3: u64, a4: u64) -> R<u64> {
    let this_lo = this as u32;
    call_full(
        c,
        MODOBJ_CTOR,
        [this, list, MODOBJ_TYPE_OBJECT, node, 0, 0, 0, 0],
    )?;
    c.bus
        .write32(this_lo.wrapping_add(MODOBJ_VTABLE), OBJECT_VTABLE);
    let mut set_bit2 = a4 != 0;
    if !set_bit2 {
        let node_lo = move_node_instance(c, this_lo) as u32;
        let flags = c.lw(node_lo.wrapping_add(NODE_FLAGS)) as u32;
        set_bit2 = (flags & 3) == 3;
    }
    if set_bit2 {
        let node_lo = move_node_instance(c, this_lo) as u32;
        let flags = c.bus.read32(node_lo.wrapping_add(NODE_FLAGS));
        c.bus
            .write32(node_lo.wrapping_add(NODE_FLAGS), (flags & !2) | 4);
    }
    if a3 != 0 {
        let node_lo = move_node_instance(c, this_lo) as u32;
        let flags = c.bus.read32(node_lo.wrapping_add(NODE_FLAGS));
        c.bus
            .write32(node_lo.wrapping_add(NODE_FLAGS), (flags & !0x40) | 0x20);
    }
    Ok(this)
}

// --- ModObj_CreateModifierBlock (0x355468). ----------------------------------------------------

/// `void ModObj::CreateModifierBlock()` (0x355468): allocate a 0x28-byte `ModifierBlock` (tag
/// `0x48e9d8`), construct it and store it at `this+0x1c`; returns the constructor's whole `v0`.
pub fn mod_obj_create_modifier_block(c: &mut Cpu, this: u64) -> R<u64> {
    let this_lo = this as u32;
    let alloc = call_full(
        c,
        MEM_ALLOC,
        [
            BLOCK_ALLOC_SIZE,
            BLOCK_ALLOC_TAG,
            ALLOC_FLAGS,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;
    let block = call_full(c, MODIFIER_BLOCK_CTOR, [alloc, 0, 0, 0, 0, 0, 0, 0])?;
    c.with_view(this_lo, |o: &mut ModPart| o.block = block as u32);
    Ok(block)
}

// --- ModObj_SetUVScrollModifier (0x355550). ----------------------------------------------------

/// `void ModObj_SetUVScrollModifier(ModObj* self, UVScrollModifier* v)` (0x355550): create the
/// modifier block when absent, else free the old UV-scroll modifier, then install `v` at the
/// block's `+0x4`; returns the block pointer left in `v0`.
pub fn mod_obj_set_uv_scroll_modifier(c: &mut Cpu, this: u64, value: u64) -> R<u64> {
    let this_lo = this as u32;
    let block = block_of(c, this_lo);
    if block != 0 {
        call_full(c, MODIFIER_BLOCK_FREE_UV, [block, 0, 0, 0, 0, 0, 0, 0])?;
    } else {
        call_full(c, MODOBJ_CREATE_BLOCK, [this, 0, 0, 0, 0, 0, 0, 0])?;
    }
    let block = block_of(c, this_lo);
    c.with_view(block as u32, |b: &mut ModifierBlock| {
        b.uv_scroll = value as u32
    });
    Ok(block)
}

// --- ModObj_AddUVScrollModifier (0x355b90). ----------------------------------------------------

/// `void ModObj_AddUVScrollModifier(cMoveNode* self, void* desc)` (0x355b90): allocate a
/// 0x50-byte UV-scroll modifier, construct it from `desc` and install it on the node.
pub fn mod_obj_add_uv_scroll_modifier(c: &mut Cpu, this: u64, desc: u64) -> R<()> {
    let alloc = call_full(
        c,
        MEM_ALLOC,
        [UV_SCROLL_SIZE, UV_SCROLL_TAG, ALLOC_FLAGS, 0, 0, 0, 0, 0],
    )?;
    let modifier = call_full(c, UV_SCROLL_CTOR, [alloc, desc, 0, 0, 0, 0, 0, 0])?;
    call_full(c, MODOBJ_SET_UV_SCROLL, [this, modifier, 0, 0, 0, 0, 0, 0])?;
    Ok(())
}

// --- ModObj_TakeOverObject (0x355f10). ---------------------------------------------------------

/// `void ModObj_TakeOverObject(ModObj* self, cMoveNode* src)` (0x355f10): move `src`'s particle
/// modifiers to `self` when present; if `src`'s world matrix is `self`'s own transform, destroy
/// `src`, else copy the matrix, destroy `src` keeping `self`'s transform flags, install the
/// position modifier, set `self+0x28` and notify `self`.
pub fn mod_obj_take_over_object(c: &mut Cpu, this: u64, src: u64) -> R<()> {
    if src == 0 {
        return Ok(());
    }
    let src_lo = src as u32;
    let self_lo = this as u32;

    let vt = c.lw(src_lo.wrapping_add(MODOBJ_VTABLE)) as u32;
    let delta = c.lh(vt.wrapping_add(VT_HAS_EFFECTS)) as u32;
    let target = c.lw(vt.wrapping_add(VT_HAS_EFFECTS + 4)) as u32;
    let effects = call_full(
        c,
        target,
        [sx(src_lo.wrapping_add(delta)), 0, 0, 0, 0, 0, 0, 0],
    )?;
    if effects != 0 {
        call_full(
            c,
            MODOBJ_TAKE_PARTICLE_MODIFIERS,
            [this, src, 0, 0, 0, 0, 0, 0],
        )?;
    }

    let vt = c.lw(src_lo.wrapping_add(MODOBJ_VTABLE)) as u32;
    let delta = c.lh(vt.wrapping_add(VT_WORLD_MATRIX)) as u32;
    let target = c.lw(vt.wrapping_add(VT_WORLD_MATRIX + 4)) as u32;
    let matrix = call_full(
        c,
        target,
        [sx(src_lo.wrapping_add(delta)), 0, 0, 0, 0, 0, 0, 0],
    )?;
    let own_node = move_node_instance(c, self_lo);
    let own = sx((own_node as u32).wrapping_add(0x10));
    if matrix == own {
        let vt = c.lw(src_lo.wrapping_add(MODOBJ_VTABLE)) as u32;
        let delta = c.lh(vt.wrapping_add(VT_DESTROY)) as u32;
        let target = c.lw(vt.wrapping_add(VT_DESTROY + 4)) as u32;
        call_full(
            c,
            target,
            [sx(src_lo.wrapping_add(delta)), 3, 0, 0, 0, 0, 0, 0],
        )?;
        return Ok(());
    }

    let matrix_lo = matrix as u32;
    let mut quads = [0u128; 4];
    for (i, q) in quads.iter_mut().enumerate() {
        *q = c.bus.read128(matrix_lo.wrapping_add(0x10 * i as u32));
    }
    for (i, q) in quads.into_iter().enumerate() {
        publish_vf_row(c, 1 + i, row_of(q));
    }

    let vt = c.lw(src_lo.wrapping_add(MODOBJ_VTABLE)) as u32;
    let delta = c.lh(vt.wrapping_add(VT_DESTROY)) as u32;
    let target = c.lw(vt.wrapping_add(VT_DESTROY + 4)) as u32;
    let node = move_node_instance(c, self_lo);
    let kept_flags = c.lw((node as u32).wrapping_add(NODE_FLAGS));
    call_full(
        c,
        target,
        [sx(src_lo.wrapping_add(delta)), 3, 0, 0, 0, 0, 0, 0],
    )?;

    let node2 = move_node_instance(c, self_lo);
    c.sw((node2 as u32).wrapping_add(NODE_FLAGS), kept_flags);
    // The copy of the source matrix, lent to the position-modifier installer.
    lend(c, 0x40, |c, copy| {
        for (i, q) in quads.into_iter().enumerate() {
            c.bus.write128(copy.wrapping_add(0x10 * i as u32), q);
        }
        call_full(
            c,
            MODOBJ_ADD_POSITION_FROM_MATRIX,
            [this, sx(copy), 0, 0, 0, 0, 0, 0],
        )
    })?;

    let self_vt = c.lw(self_lo.wrapping_add(MODOBJ_VTABLE)) as u32;
    c.with_view(self_lo, |o: &mut ModPart| o.hidden = 1);
    let delta = c.lh(self_vt.wrapping_add(VT_NOTIFY)) as u32;
    let target = c.lw(self_vt.wrapping_add(VT_NOTIFY + 4)) as u32;
    call_full(
        c,
        target,
        [sx(self_lo.wrapping_add(delta)), 0, 0, 0, 0, 0, 0, 0],
    )?;
    Ok(())
}

// --- MultiParticleMan_Save (0x357ca8). ---------------------------------------------------------

/// `void MultiParticleMan_Save(MultiParticleMan* self, Stream* stream)` (0x357ca8): for each of
/// the four slots write a "present" word through the stream's `Write` slot and, when present,
/// save the MultiParticle itself.
pub fn multi_particle_man_save(c: &mut Cpu, this: u64, stream: u64) -> R<()> {
    let stream_lo = stream as u32;
    // A slot is read again after its present word is written, as the old body did.
    for i in 0..MANAGER_SLOTS {
        let loaded = c.read_object::<MultiParticleMan, _>(this as u32, |m| m.slots[i]);
        let vt_full = c.lw(stream_lo);
        let vt = vt_full as u32;
        let delta = c.lh(vt.wrapping_add(VT_WRITE)) as u32;
        let present = (0u32 < loaded) as u32;
        let target = c.lw(vt.wrapping_add(VT_WRITE + 4)) as u32;
        let flag = lend(c, 4, |c, word| {
            c.bus.write32(word, present);
            call_full(
                c,
                target,
                [
                    sx(stream_lo.wrapping_add(delta)),
                    sx(word),
                    4,
                    vt_full,
                    0,
                    0,
                    0,
                    0,
                ],
            )?;
            Ok(c.lw(word))
        })?;
        if flag != 0 {
            let particle = c.read_object::<MultiParticleMan, _>(this as u32, |m| m.slots[i]);
            call_full(
                c,
                MULTIPARTICLE_SAVE,
                [sx(particle), stream, 0, 0, 0, 0, 0, 0],
            )?;
        }
        if i + 1 < MANAGER_SLOTS && event_due(c) {
            deliver_event_here(c, SAVE_LOOP_HEAD);
        }
    }
    Ok(())
}

// --- ModObj_LinkParticleModifier (0x355658). ---------------------------------------------------

/// `void ModObj_LinkParticleModifier(ModObj* self, Modifier* item)` (0x355658): create the
/// modifier block when absent, then push `item` onto its particle-modifier list.
pub fn mod_obj_link_particle_modifier(c: &mut Cpu, this: u64, item: u64) -> R<()> {
    let this_lo = this as u32;
    if block_of(c, this_lo) == 0 {
        call_full(c, MODOBJ_CREATE_BLOCK, [this, 0, 0, 0, 0, 0, 0, 0])?;
    }
    let block = block_of(c, this_lo);
    call_full(
        c,
        MODIFIER_LIST_PUSH_FRONT,
        [
            sx((block as u32).wrapping_add(BLOCK_EFFECTS)),
            item,
            0,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;
    Ok(())
}

// --- PositionModifier_Save (0x357000). ---------------------------------------------------------

/// `void PositionModifier_Save(PositionModifier* self, Stream* out)` (0x357000): write the
/// modifier's 0x40-byte transform block (`self+0x10`: the box and the position) through the
/// stream's `Write` slot. The stream copies the bytes out of the block: the modifier is released
/// first and the typed box is seen through a window.
pub fn position_modifier_save(c: &mut Cpu, this: u64, stream: u64) -> R<()> {
    let this_lo = this as u32;
    c.release_object(this_lo);
    let stream_lo = stream as u32;
    let vt = c.lw(stream_lo) as u32;
    let delta = c.lh(vt.wrapping_add(VT_WRITE)) as u32;
    let target = c.lw(vt.wrapping_add(VT_WRITE + 4)) as u32;
    let block = this_lo.wrapping_add(MODIFIER_BOX_AT);
    // The stream copies the typed box out of its bytes: a window over the streamed span.
    c.peek_span(block, 0x40, |c| {
        call_full(
            c,
            target,
            [
                sx(stream_lo.wrapping_add(delta)),
                sx(block),
                0x40,
                stream,
                0,
                0,
                0,
                0,
            ],
        )
    })?;
    Ok(())
}

// --- Particle_ctor_2 (0x3578a8). ---------------------------------------------------------------

/// `Particle* Particle_ctor_2(Particle* self, int list, WorldObj* object, void* data, Node* node)`
/// (0x3578a8): a modifier object of type 13 on `object` with the particle vtable; it takes over
/// the node, adds a particle modifier built from `data` and returns `self`.
pub fn particle_ctor_2(
    c: &mut Cpu,
    this: u64,
    list: u64,
    object: u64,
    data: u64,
    node: u64,
) -> R<u64> {
    let this_lo = this as u32;
    call_full(
        c,
        MODOBJ_CTOR,
        [this, list, MODOBJ_TYPE_PARTICLE, object, 0, 0, 0, 0],
    )?;
    c.bus
        .write32(this_lo.wrapping_add(MODOBJ_VTABLE), PARTICLE_VTABLE);
    call_full(c, MODOBJ_TAKE_OVER_OBJECT, [this, node, 0, 0, 0, 0, 0, 0])?;
    call_full(
        c,
        MODOBJ_ADD_PARTICLE_MODIFIER,
        [this, data, 0, 0, 0, 0, 0, 0],
    )?;
    Ok(this)
}

// --- ModObj_SetTransformModifier (0x3554b0). ---------------------------------------------------

/// `void cMoveNode::addTransformModifier(cMoveNode* self, cTransformModifier* mod)`
/// (0x3554b0): notify slot 49, create or free/reset the modifier block, store `mod` at its head,
/// notify slot 48 and flag the node's object as transformed; returns the new flags word left in
/// `v0`.
pub fn mod_obj_set_transform_modifier(c: &mut Cpu, this: u64, modifier: u64) -> R<u64> {
    let this_lo = this as u32;
    let vt = c.lw(this_lo.wrapping_add(MODOBJ_VTABLE)) as u32;
    let delta = c.lh(vt.wrapping_add(VT_PREPARE)) as u32;
    let target = c.lw(vt.wrapping_add(VT_PREPARE + 4)) as u32;
    call_full(
        c,
        target,
        [sx(this_lo.wrapping_add(delta)), 0, 0, 0, 0, 0, 0, 0],
    )?;
    let block = block_of(c, this_lo);
    if block != 0 {
        call_full(
            c,
            MODIFIER_BLOCK_FREE_TRANSFORM,
            [block, 0, 0, 0, 0, 0, 0, 0],
        )?;
    } else {
        call_full(c, MODOBJ_CREATE_BLOCK, [this, 0, 0, 0, 0, 0, 0, 0])?;
    }
    let block = block_of(c, this_lo);
    c.with_view(block as u32, |b: &mut ModifierBlock| {
        b.transform = modifier as u32
    });
    let vt = c.lw(this_lo.wrapping_add(MODOBJ_VTABLE)) as u32;
    let delta = c.lh(vt.wrapping_add(VT_REFRESH)) as u32;
    let target = c.lw(vt.wrapping_add(VT_REFRESH + 4)) as u32;
    call_full(
        c,
        target,
        [sx(this_lo.wrapping_add(delta)), 0, 0, 0, 0, 0, 0, 0],
    )?;
    let node = move_node_instance(c, this_lo);
    let flags = c.lw((node as u32).wrapping_add(NODE_FLAGS));
    let new_flags = (flags & !0x20u64) | 0x40;
    c.sw((node as u32).wrapping_add(NODE_FLAGS), new_flags);
    Ok(new_flags)
}

// --- ModObj_AddParticleModifier (0x355cb0). ----------------------------------------------------

/// `void ModObj_AddParticleModifier(cMoveNode* self, void* desc)` (0x355cb0): allocate a
/// 0x1f0-byte particle modifier, construct it with `desc` and `self->node`, and link it into the
/// node's modifier list.
pub fn mod_obj_add_particle_modifier(c: &mut Cpu, this: u64, desc: u64) -> R<()> {
    let this_lo = this as u32;
    let alloc = call_full(
        c,
        MEM_ALLOC,
        [
            PARTICLE_MODIFIER_SIZE,
            PARTICLE_MODIFIER_TAG,
            ALLOC_FLAGS,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;
    let node = move_node_instance(c, this_lo);
    let modifier = call_full(
        c,
        PARTICLE_MODIFIER_CTOR,
        [alloc, desc, node, 0, 0, 0, 0, 0],
    )?;
    call_full(
        c,
        MODOBJ_LINK_PARTICLE_MODIFIER,
        [this, modifier, 0, 0, 0, 0, 0, 0],
    )?;
    Ok(())
}

// --- ModObj_AddDynamicParticleModifier (0x355d10). --------------------------------------------

/// `void cMoveNode_addDynamicParticle(cMoveNode* self, void* desc, int index, void* a4)`
/// (0x355d10): for a valid index allocate a 0x270-byte dynamic particle modifier, construct it
/// and link it; otherwise delete `desc`.
pub fn modobj_add_dynamic_particle_modifier(
    c: &mut Cpu,
    this: u64,
    desc: u64,
    index: u64,
    a4: u64,
) -> R<()> {
    let this_lo = this as u32;
    let in_range = if (index as i64) < 0 {
        false
    } else {
        let node = move_node_instance(c, this_lo);
        let model = c.lw((node as u32).wrapping_add(NODE_MODEL_80));
        let count = c.lw((model as u32).wrapping_add(MODEL_PART_COUNT));
        (index as i64) < (count as i64)
    };
    if !in_range {
        call_full(c, OPERATOR_DELETE, [desc, 0, 0, 0, 0, 0, 0, 0])?;
    } else {
        let alloc = call_full(
            c,
            MEM_ALLOC,
            [
                DYNAMIC_PARTICLE_SIZE,
                DYNAMIC_PARTICLE_TAG,
                ALLOC_FLAGS,
                0,
                0,
                0,
                0,
                0,
            ],
        )?;
        let node = move_node_instance(c, this_lo);
        let modifier = call_full(
            c,
            DYNAMIC_PARTICLE_MODIFIER_CTOR,
            [alloc, desc, node, index, a4, 0, 0, 0],
        )?;
        call_full(
            c,
            MODOBJ_LINK_PARTICLE_MODIFIER,
            [this, modifier, 0, 0, 0, 0, 0, 0],
        )?;
    }
    Ok(())
}

// --- ModObj_v22 (0x356cc8). --------------------------------------------------------------------

/// `int cMoveNode::decFocusCount(tInstanceRecord* pInst)` (0x356cc8): if the block holds a node
/// whose virtual query (slot 26) returns 2 (whole 64-bit compare), release that node and return
/// its result; otherwise 0.
pub fn mod_obj_v22(c: &mut Cpu, this: u64, p_inst: u64) -> R<u64> {
    let this_lo = this as u32;
    let block = block_of(c, this_lo);
    if block == 0 {
        return Ok(0);
    }
    let node = transform_of(c, block as u32);
    if node == 0 {
        return Ok(0);
    }
    let vt = c.lw(node as u32) as u32;
    let delta = c.lh(vt.wrapping_add(VT_QUERY)) as u32;
    let target = c.lw(vt.wrapping_add(VT_QUERY + 4)) as u32;
    let answer = call_full(
        c,
        target,
        [sx((node as u32).wrapping_add(delta)), 0, 0, 0, 0, 0, 0, 0],
    )?;
    if answer != 2 {
        return Ok(0);
    }
    let block = block_of(c, this_lo);
    let node = transform_of(c, block as u32);
    call_full(c, MULTISPLINE_RELEASE, [node, p_inst, 0, 0, 0, 0, 0, 0])
}

// --- ModObj_AddPositionModifierFromMatrix (0x355918). -----------------------------------------

/// `void ModObj_AddPositionModifierFromMatrix(ModObj* o, const Matrix* m)` (0x355918): allocate
/// a 0x90-byte position modifier, construct it from the matrix and install it as the object's
/// transform modifier.
pub fn mod_obj_add_position_modifier_from_matrix(c: &mut Cpu, this: u64, desc: u64) -> R<()> {
    let alloc = call_full(
        c,
        MEM_ALLOC,
        [
            POSITION_MODIFIER_SIZE,
            POSITION_MODIFIER_TAG,
            ALLOC_FLAGS,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;
    let modifier = call_full(c, POSITION_MODIFIER_CTOR_2, [alloc, desc, 0, 0, 0, 0, 0, 0])?;
    call_full(
        c,
        MODOBJ_SET_TRANSFORM_MODIFIER,
        [this, modifier, 0, 0, 0, 0, 0, 0],
    )?;
    Ok(())
}

// --- ModObj_AddSplineModifier (0x355ad0). ------------------------------------------------------

/// `void ModObj_AddSplineModifier(ModObj* o, const tAddSplineData* desc)` (0x355ad0): allocate
/// a 0xf0-byte spline modifier, construct it from the descriptor and install it as the object's
/// transform modifier.
pub fn mod_obj_add_spline_modifier(c: &mut Cpu, this: u64, desc: u64) -> R<()> {
    let alloc = call_full(
        c,
        MEM_ALLOC,
        [
            SPLINE_MODIFIER_SIZE,
            SPLINE_MODIFIER_TAG,
            ALLOC_FLAGS,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;
    let modifier = call_full(c, SPLINE_MODIFIER_CTOR, [alloc, desc, 0, 0, 0, 0, 0, 0])?;
    call_full(
        c,
        MODOBJ_SET_TRANSFORM_MODIFIER,
        [this, modifier, 0, 0, 0, 0, 0, 0],
    )?;
    Ok(())
}

// --- ModObj_TakeParticleModifiers (0x356020). --------------------------------------------------

/// `void ModObj_TakeParticleModifiers(ModObj* o, ModObj* from)` (0x356020): take the particle
/// list of `from`'s modifier block into `o`'s (creating `o`'s block when it has none).
pub fn mod_obj_take_particle_modifiers(c: &mut Cpu, this: u64, other: u64) -> R<()> {
    let self_lo = this as u32;
    let other_lo = other as u32;
    if block_of(c, other_lo) == 0 {
        return Ok(());
    }
    if block_of(c, self_lo) == 0 {
        call_full(c, MODOBJ_CREATE_BLOCK, [this, 0, 0, 0, 0, 0, 0, 0])?;
    }
    let other_block = block_of(c, other_lo);
    let self_block = block_of(c, self_lo);
    call_full(
        c,
        MODIFIER_BLOCK_TAKE_PARTICLE_LIST,
        [
            self_block,
            sx((other_block as u32).wrapping_add(BLOCK_EFFECTS)),
            0,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;
    Ok(())
}

// --- ModObj_v48 (0x356780). --------------------------------------------------------------------

/// `void cMoveNode_setupOverlapSystem(void* self)` (0x356780): when the move node has an active
/// modifier block, take the node's bound box/radius and hand them to the modifier block.
pub fn mod_obj_v48(c: &mut Cpu, this: u64) -> R<()> {
    let this_lo = this as u32;
    let block = block_of(c, this_lo);
    let impl_word = if block != 0 {
        transform_of(c, block as u32)
    } else {
        0
    };
    if impl_word == 0 {
        return Ok(());
    }
    // The box (`+0`) and radius (`+0x20`) `WorldObj_GetBoundBox` fills; the box goes on to the
    // block's box setter, the radius is read back after it.
    let radius = lend(c, 0x30, |c, out| {
        let radius_ptr = sx(out.wrapping_add(0x20));
        call_full(
            c,
            WORLD_OBJ_GET_BOUND_BOX,
            [this, sx(out), radius_ptr, 0, 0, 0, 0, 0],
        )?;
        let block = block_of(c, this_lo);
        call_full(
            c,
            MODIFIER_BLOCK_SET_BOUNDS,
            [block, sx(out), 0, 0, 0, 0, 0, 0],
        )?;
        Ok(c.bus.read32(out.wrapping_add(0x20)))
    })?;
    let block = block_of(c, this_lo);
    c.f[12] = radius;
    call_full(c, MODIFIER_BLOCK_SET_RADIUS, [block, 0, 0, 0, 0, 0, 0, 0])?;
    Ok(())
}

// --- PositionModifier_ctor_2 (0x356f10). -------------------------------------------------------

/// `PositionModifier* PositionModifier_ctor_2(PositionModifier* self, const Matrix* m)`
/// (0x356f10): install the position-modifier vtable, adopt the box (`+0x10`, a `BoundBox`), copy
/// the row at `m+0x30`, copy the 4x4 matrix at `m` into `self+0x50` (publishing VF1..VF4) and set
/// `self+0x44 = 1`; returns `self`.
pub fn position_modifier_ctor_2(c: &mut Cpu, this: u64, desc: u64) -> R<u64> {
    let self_lo = this as u32;
    let src = desc as u32;
    c.bus.write32(self_lo, POSITION_VTABLE);
    // The box (`+0x10`) is typed from here on; a null `self` (a failed allocation) adopts none.
    if self_lo != 0 {
        adopt_box(c, self_lo.wrapping_add(MODIFIER_BOX_AT));
    }
    let mut quads = [0u128; 4];
    for (i, q) in quads.iter_mut().enumerate() {
        *q = c.bus.read128(src.wrapping_add(0x10 * i as u32));
    }
    for (i, q) in quads.into_iter().enumerate() {
        c.bus.write128(
            self_lo
                .wrapping_add(POSITION_MODIFIER_MATRIX)
                .wrapping_add(0x10 * i as u32),
            q,
        );
        publish_vf_row(c, 1 + i, row_of(q));
    }
    c.with_view(self_lo, |m: &mut PositionModifier| {
        m.position = Vec4::from_bits(quads[3]).to_f32s();
        m.changed = 1;
    });
    Ok(this)
}

// --- ModObj_AddRailModifier (0x355e38). --------------------------------------------------------

/// `void ModObj_AddRailModifier(ModObj* o, const tAddRailData* desc)` (0x355e38): unless the
/// block already has a rail modifier for `desc->id`, allocate a 0x90-byte rail modifier,
/// construct it from the descriptor and install it on the object.
pub fn mod_obj_add_rail_modifier_2(c: &mut Cpu, this: u64, desc: u64) -> R<()> {
    let this_lo = this as u32;
    let desc_lo = desc as u32;
    let block = block_of(c, this_lo);
    if block != 0 {
        let id = c.lw(desc_lo.wrapping_add(RAIL_DESC_ID));
        let present = call_full(c, MODIFIER_BLOCK_HAS_RAIL, [block, id, 0, 0, 0, 0, 0, 0])?;
        if present != 0 {
            return Ok(());
        }
    }
    let alloc = call_full(
        c,
        MEM_ALLOC,
        [
            RAIL_MODIFIER_SIZE,
            RAIL_MODIFIER_TAG,
            ALLOC_FLAGS,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;
    let node = move_node_instance(c, this_lo);
    let modifier = call_full(c, RAIL_MODIFIER_CTOR, [alloc, desc, node, 0, 0, 0, 0, 0])?;
    call_full(
        c,
        MODOBJ_SET_RAIL_MODIFIER,
        [this, modifier, 0, 0, 0, 0, 0, 0],
    )?;
    Ok(())
}

// --- ModObj_AddHaloModifier (0x355eb0). --------------------------------------------------------

/// `void ModObj_AddHaloModifier(ModObj* o, const tAddHaloData* desc)` (0x355eb0): allocate a
/// 0x40-byte halo modifier, construct it from the descriptor (owner `o+0x18`) and link it into
/// the object's effect modifiers.
pub fn mod_obj_add_halo_modifier(c: &mut Cpu, this: u64, desc: u64) -> R<()> {
    let this_lo = this as u32;
    let alloc = call_full(
        c,
        MEM_ALLOC,
        [
            HALO_MODIFIER_SIZE,
            HALO_MODIFIER_TAG,
            ALLOC_FLAGS,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;
    let node = move_node_instance(c, this_lo);
    let modifier = call_full(c, HALO_MODIFIER_CTOR, [alloc, desc, node, 0, 0, 0, 0, 0])?;
    call_full(
        c,
        MODOBJ_LINK_PARTICLE_MODIFIER,
        [this, modifier, 0, 0, 0, 0, 0, 0],
    )?;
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

fn a_mod_obj_save(c: &mut Cpu) {
    adapt(c, e_mod_obj_save)
}

fn e_mod_obj_save(c: &mut Cpu, a: &Args) -> Done {
    mod_obj_save(c, a.d(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_multi_particle_man_update(c: &mut Cpu) {
    adapt(c, e_multi_particle_man_update)
}

fn e_multi_particle_man_update(c: &mut Cpu, a: &Args) -> Done {
    multi_particle_man_update(c, a.d(0))?;
    Ok(Out::VOID)
}

fn a_multi_particle_man_emit_all(c: &mut Cpu) {
    adapt(c, e_multi_particle_man_emit_all)
}

fn e_multi_particle_man_emit_all(c: &mut Cpu, a: &Args) -> Done {
    multi_particle_man_emit_all(c, a.d(0))?;
    Ok(Out::VOID)
}

fn a_mod_obj_v49(c: &mut Cpu) {
    adapt(c, e_mod_obj_v49)
}

fn e_mod_obj_v49(c: &mut Cpu, a: &Args) -> Done {
    mod_obj_v49(c, a.d(0))?;
    Ok(Out::VOID)
}

fn a_object_save(c: &mut Cpu) {
    adapt(c, e_object_save)
}

fn e_object_save(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(object_save(c, a.d(0), a.d(1))?))
}

fn a_object_ctor(c: &mut Cpu) {
    adapt(c, e_object_ctor)
}

fn e_object_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(object_ctor(
        c,
        a.d(0),
        a.d(1),
        a.d(2),
        a.d(3),
        a.d(4),
    )?))
}

fn a_particle_save(c: &mut Cpu) {
    adapt(c, e_particle_save)
}

fn e_particle_save(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(particle_save(c, a.d(0), a.d(1))?))
}

fn a_mod_obj_create_modifier_block(c: &mut Cpu) {
    adapt(c, e_mod_obj_create_modifier_block)
}

fn e_mod_obj_create_modifier_block(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(mod_obj_create_modifier_block(c, a.d(0))?))
}

fn a_mod_obj_set_uv_scroll_modifier(c: &mut Cpu) {
    adapt(c, e_mod_obj_set_uv_scroll_modifier)
}

fn e_mod_obj_set_uv_scroll_modifier(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(mod_obj_set_uv_scroll_modifier(c, a.d(0), a.d(1))?))
}

fn a_mod_obj_add_uv_scroll_modifier(c: &mut Cpu) {
    adapt(c, e_mod_obj_add_uv_scroll_modifier)
}

fn e_mod_obj_add_uv_scroll_modifier(c: &mut Cpu, a: &Args) -> Done {
    mod_obj_add_uv_scroll_modifier(c, a.d(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_mod_obj_take_over_object(c: &mut Cpu) {
    adapt(c, e_mod_obj_take_over_object)
}

fn e_mod_obj_take_over_object(c: &mut Cpu, a: &Args) -> Done {
    mod_obj_take_over_object(c, a.d(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_multi_particle_man_save(c: &mut Cpu) {
    adapt(c, e_multi_particle_man_save)
}

fn e_multi_particle_man_save(c: &mut Cpu, a: &Args) -> Done {
    multi_particle_man_save(c, a.d(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_mod_obj_link_particle_modifier(c: &mut Cpu) {
    adapt(c, e_mod_obj_link_particle_modifier)
}

fn e_mod_obj_link_particle_modifier(c: &mut Cpu, a: &Args) -> Done {
    mod_obj_link_particle_modifier(c, a.d(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_position_modifier_save(c: &mut Cpu) {
    adapt(c, e_position_modifier_save)
}

fn e_position_modifier_save(c: &mut Cpu, a: &Args) -> Done {
    position_modifier_save(c, a.d(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_particle_ctor_2(c: &mut Cpu) {
    adapt(c, e_particle_ctor_2)
}

fn e_particle_ctor_2(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(particle_ctor_2(
        c,
        a.d(0),
        a.d(1),
        a.d(2),
        a.d(3),
        a.d(4),
    )?))
}

fn a_mod_obj_set_transform_modifier(c: &mut Cpu) {
    adapt(c, e_mod_obj_set_transform_modifier)
}

fn e_mod_obj_set_transform_modifier(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(mod_obj_set_transform_modifier(c, a.d(0), a.d(1))?))
}

fn a_mod_obj_add_particle_modifier(c: &mut Cpu) {
    adapt(c, e_mod_obj_add_particle_modifier)
}

fn e_mod_obj_add_particle_modifier(c: &mut Cpu, a: &Args) -> Done {
    mod_obj_add_particle_modifier(c, a.d(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_modobj_add_dynamic_particle_modifier(c: &mut Cpu) {
    adapt(c, e_modobj_add_dynamic_particle_modifier)
}

fn e_modobj_add_dynamic_particle_modifier(c: &mut Cpu, a: &Args) -> Done {
    modobj_add_dynamic_particle_modifier(c, a.d(0), a.d(1), a.d(2), a.d(3))?;
    Ok(Out::VOID)
}

fn a_mod_obj_v22(c: &mut Cpu) {
    adapt(c, e_mod_obj_v22)
}

fn e_mod_obj_v22(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(mod_obj_v22(c, a.d(0), a.d(1))?))
}

fn a_mod_obj_add_position_modifier_from_matrix(c: &mut Cpu) {
    adapt(c, e_mod_obj_add_position_modifier_from_matrix)
}

fn e_mod_obj_add_position_modifier_from_matrix(c: &mut Cpu, a: &Args) -> Done {
    mod_obj_add_position_modifier_from_matrix(c, a.d(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_mod_obj_add_spline_modifier(c: &mut Cpu) {
    adapt(c, e_mod_obj_add_spline_modifier)
}

fn e_mod_obj_add_spline_modifier(c: &mut Cpu, a: &Args) -> Done {
    mod_obj_add_spline_modifier(c, a.d(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_mod_obj_take_particle_modifiers(c: &mut Cpu) {
    adapt(c, e_mod_obj_take_particle_modifiers)
}

fn e_mod_obj_take_particle_modifiers(c: &mut Cpu, a: &Args) -> Done {
    mod_obj_take_particle_modifiers(c, a.d(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_mod_obj_v48(c: &mut Cpu) {
    adapt(c, e_mod_obj_v48)
}

fn e_mod_obj_v48(c: &mut Cpu, a: &Args) -> Done {
    mod_obj_v48(c, a.d(0))?;
    Ok(Out::VOID)
}

fn a_position_modifier_ctor_2(c: &mut Cpu) {
    adapt(c, e_position_modifier_ctor_2)
}

fn e_position_modifier_ctor_2(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(position_modifier_ctor_2(c, a.d(0), a.d(1))?))
}

fn a_mod_obj_add_rail_modifier_2(c: &mut Cpu) {
    adapt(c, e_mod_obj_add_rail_modifier_2)
}

fn e_mod_obj_add_rail_modifier_2(c: &mut Cpu, a: &Args) -> Done {
    mod_obj_add_rail_modifier_2(c, a.d(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_mod_obj_add_halo_modifier(c: &mut Cpu) {
    adapt(c, e_mod_obj_add_halo_modifier)
}

fn e_mod_obj_add_halo_modifier(c: &mut Cpu, a: &Args) -> Done {
    mod_obj_add_halo_modifier(c, a.d(0), a.d(1))?;
    Ok(Out::VOID)
}

/// The replacements of this unit: (address, adapter, name).
/// ModObj_AddUVScrollModifier called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_mod_obj_add_uv_scroll_modifier(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00355b90;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_mod_obj_add_uv_scroll_modifier)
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
        let r = mod_obj_add_uv_scroll_modifier(c, ssx3_ee_rt::cpu::sx(x0), ssx3_ee_rt::cpu::sx(x1));
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Object_ctor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_object_ctor(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
    x4: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00356db0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_object_ctor)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3, x4]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            ssx3_ee_rt::cpu::sx(x2),
            ssx3_ee_rt::cpu::sx(x3),
            ssx3_ee_rt::cpu::sx(x4),
            0,
            0,
            0,
        ],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.g[ssx3_ee_rt::cpu::reg::T0][0] = ssx3_ee_rt::cpu::sx(x4);
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = object_ctor(
            c,
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            ssx3_ee_rt::cpu::sx(x2),
            ssx3_ee_rt::cpu::sx(x3),
            ssx3_ee_rt::cpu::sx(x4),
        );
        done_u64(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// MultiParticleMan_Update called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_multi_particle_man_update(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00357bf8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_multi_particle_man_update)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [ssx3_ee_rt::cpu::sx(x0), 0, 0, 0, 0, 0, 0, 0]);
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
        let r = multi_particle_man_update(c, ssx3_ee_rt::cpu::sx(x0));
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0035_6b30, a_mod_obj_save, "ModObj_Save"),
    (
        0x0035_7bf8,
        a_multi_particle_man_update,
        "MultiParticleMan_Update",
    ),
    (
        0x0035_7c50,
        a_multi_particle_man_emit_all,
        "MultiParticleMan_EmitAll",
    ),
    (0x0035_67e0, a_mod_obj_v49, "ModObj_v49"),
    (0x0035_6e98, a_object_save, "Object_Save"),
    (0x0035_6db0, a_object_ctor, "Object_ctor"),
    (0x0035_79a8, a_particle_save, "Particle_Save"),
    (
        0x0035_5468,
        a_mod_obj_create_modifier_block,
        "ModObj_CreateModifierBlock",
    ),
    (
        0x0035_5550,
        a_mod_obj_set_uv_scroll_modifier,
        "ModObj_SetUVScrollModifier",
    ),
    (
        0x0035_5b90,
        a_mod_obj_add_uv_scroll_modifier,
        "ModObj_AddUVScrollModifier",
    ),
    (
        0x0035_5f10,
        a_mod_obj_take_over_object,
        "ModObj_TakeOverObject",
    ),
    (
        0x0035_7ca8,
        a_multi_particle_man_save,
        "MultiParticleMan_Save",
    ),
    (
        0x0035_5658,
        a_mod_obj_link_particle_modifier,
        "ModObj_LinkParticleModifier",
    ),
    (
        0x0035_7000,
        a_position_modifier_save,
        "PositionModifier_Save",
    ),
    (0x0035_78a8, a_particle_ctor_2, "Particle_ctor_2"),
    (
        0x0035_54b0,
        a_mod_obj_set_transform_modifier,
        "ModObj_SetTransformModifier",
    ),
    (
        0x0035_5cb0,
        a_mod_obj_add_particle_modifier,
        "ModObj_AddParticleModifier",
    ),
    (
        0x0035_5d10,
        a_modobj_add_dynamic_particle_modifier,
        "ModObj_AddDynamicParticleModifier",
    ),
    (0x0035_6cc8, a_mod_obj_v22, "ModObj_v22"),
    (
        0x0035_5918,
        a_mod_obj_add_position_modifier_from_matrix,
        "ModObj_AddPositionModifierFromMatrix",
    ),
    (
        0x0035_5ad0,
        a_mod_obj_add_spline_modifier,
        "ModObj_AddSplineModifier",
    ),
    (
        0x0035_6020,
        a_mod_obj_take_particle_modifiers,
        "ModObj_TakeParticleModifiers",
    ),
    (0x0035_6780, a_mod_obj_v48, "ModObj_v48"),
    (
        0x0035_6f10,
        a_position_modifier_ctor_2,
        "PositionModifier_ctor_2",
    ),
    (
        0x0035_5e38,
        a_mod_obj_add_rail_modifier_2,
        "ModObj_AddRailModifier",
    ),
    (
        0x0035_5eb0,
        a_mod_obj_add_halo_modifier,
        "ModObj_AddHaloModifier",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, FAKE, fall_back, hook};
    use crate::difftest::{DATA, Rng, adopt_stale, fill};
    use crate::difftest::{maybe_stale, store32};
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, V0};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_game_base::obj_node::BoundBox;

    /// The typed words as the guest lays them out.
    const MODOBJ_BLOCK: u32 = 0x1c;

    /// This module's gate word and magic (`target/gate/native/n22/gates.tsv` row `movenode_3`).
    const GATE: u32 = DATA + 0x2ce0;
    const MAGIC: u32 = 0x5e22_001f;

    // Fixture range: DATA + 0x3a0000 .. DATA + 0x3b0000 (plus the gate word at DATA + 0x2ce0).
    const F: u32 = DATA + 0x3a_0000;
    const CFG: u32 = F + 0x0000;
    const RESULT: u32 = F + 0x0100;
    const SELF: u32 = F + 0x0200;
    const OTHER: u32 = F + 0x0600;
    const STREAM: u32 = F + 0x0a00;
    const VT: u32 = F + 0x0c00;
    const VT2: u32 = F + 0x0e00;
    const VTS: u32 = F + 0x1000;
    const VTS2: u32 = F + 0x1200;
    const NODE: u32 = F + 0x1400;
    const NODE2: u32 = F + 0x1800;
    const BOX: u32 = F + 0x1c00;
    const MATRIX: u32 = F + 0x2000;
    const BLOCK: u32 = F + 0x2400;
    const BLOCK2: u32 = F + 0x2800;
    const MGR: u32 = F + 0x2c00;
    const JOURNAL: u32 = F + 0x4000;
    const VUOUT: u32 = F + 0x6000;

    // CFG words: fake answers and configuration.
    const C_WORLD_SAVE_RET: u32 = 0x00;
    const C_MB_SAVE_RET: u32 = 0x08;
    const C_MPU_RET: u32 = 0x10;
    const C_MPE_RET: u32 = 0x18;
    const C_MPSAVE_RET: u32 = 0x20;
    const C_GETBOUNDS_RET: u32 = 0x28;
    const C_SETBOUNDS_RET: u32 = 0x30;
    const C_SETRADIUS_RET: u32 = 0x38;
    const C_CREATE_RET: u32 = 0x40;
    const C_FREE_RET: u32 = 0x48;
    const C_CTOR_RET: u32 = 0x50;
    const C_ALLOC_RET: u32 = 0x58;
    const C_UVCTOR_RET: u32 = 0x60;
    const C_SETUV_RET: u32 = 0x68;
    const C_TAKEOVER_RET: u32 = 0x70;
    const C_ADD_PARTICLE_RET: u32 = 0x78;
    const C_ADD_POS_RET: u32 = 0x80;
    const C_PUSH_RET: u32 = 0x88;
    const C_MODOBJ_CTOR_RET: u32 = 0x90;
    const C_PARTICLE_CTOR_RET: u32 = 0x98;
    const C_LINK_RET: u32 = 0xa0;
    const C_RELEASE_RET: u32 = 0xa8;
    const C_DELETE_RET: u32 = 0xb0;
    const C_DP_CTOR_RET: u32 = 0xb8;
    const C_FREE_TRANS_RET: u32 = 0xc0;
    const C_BBOX_RET: u32 = 0xc8;
    const C_SET_TRANS_RET: u32 = 0xd0;
    const C_SPLINE_CTOR_RET: u32 = 0xd8;
    const C_POS_CTOR_RET: u32 = 0xe0;
    const C_TAKE_LIST_RET: u32 = 0xe8;
    const C_SET_RAIL_RET: u32 = 0xf0;
    const C_RAIL_CTOR_RET: u32 = 0xf8;
    const C_HAS_RAIL_RET: u32 = 0x100;
    const C_HALO_CTOR_RET: u32 = 0x108;
    const C_VTA_RET: u32 = 0x110;
    const C_VTB_RET: u32 = 0x118;
    const C_WRITE_RET: u32 = 0x120;
    const C_VTD_RET: u32 = 0x128;
    const C_CREATE_BLOCK: u32 = 0x130;
    const C_RADIUS: u32 = 0x134;
    const C_BOX_WORDS: u32 = 0x138;
    const C_W_IDX: u32 = 0x158;
    const C_TAKE_PART_RET: u32 = 0x160;
    const C_NASH_RET: u32 = 0x168;
    const C_SH_RET: u32 = 0x170;
    const C_MODSAVE_RET: u32 = 0x178;

    // Per-fake mutation pairs (addr, value).
    const C_MUT_CTOR: u32 = 0x180;
    const C_MUT_CREATE: u32 = 0x188;
    const C_MUT_FREEUV: u32 = 0x190;
    const C_MUT_VTA: u32 = 0x198;
    const C_MUT_VTB: u32 = 0x1a0;
    const C_MUT_VTD: u32 = 0x1a8;
    const C_MUT_ADDPOS: u32 = 0x1b0;
    const C_MUT_WRITE: u32 = 0x1b8;
    const C_MUT_GETBOUNDS: u32 = 0x1c0;
    const C_MUT_SETBOUNDS: u32 = 0x1c8;
    const C_MUT_BBOX: u32 = 0x1d0;
    const C_MUT_LAST_WRITE: u32 = 0x1d8;

    // Journal regions.
    const J_WORLD_SAVE: u32 = JOURNAL + 0x000;
    const J_MB_SAVE: u32 = JOURNAL + 0x010;
    const J_MPU: u32 = JOURNAL + 0x020;
    const J_MPE: u32 = JOURNAL + 0x028;
    const J_MPSAVE: u32 = JOURNAL + 0x030;
    const J_MODSAVE: u32 = JOURNAL + 0x040;
    const J_GET: u32 = JOURNAL + 0x050;
    const J_SETBOX: u32 = JOURNAL + 0x060;
    const J_SETRAD: u32 = JOURNAL + 0x090;
    const J_CREATE: u32 = JOURNAL + 0x0a0;
    const J_FREE_UV: u32 = JOURNAL + 0x0a8;
    const J_MB_CTOR: u32 = JOURNAL + 0x0b0;
    const J_ALLOC: u32 = JOURNAL + 0x0b8;
    const J_UV_CTOR: u32 = JOURNAL + 0x0d8;
    const J_SET_UV: u32 = JOURNAL + 0x0e8;
    const J_TAKE_PART: u32 = JOURNAL + 0x0f8;
    const J_ADD_POS: u32 = JOURNAL + 0x108;
    const J_PUSH: u32 = JOURNAL + 0x158;
    const J_MODOBJ_CTOR: u32 = JOURNAL + 0x168;
    const J_PARTICLE_CTOR: u32 = JOURNAL + 0x188;
    const J_LINK: u32 = JOURNAL + 0x1a0;
    const J_RELEASE: u32 = JOURNAL + 0x1b0;
    const J_DELETE: u32 = JOURNAL + 0x1c0;
    const J_DP_CTOR: u32 = JOURNAL + 0x1c8;
    const J_FREE_TRANS: u32 = JOURNAL + 0x1f0;
    const J_BBOX: u32 = JOURNAL + 0x1f8;
    const J_SET_TRANS: u32 = JOURNAL + 0x210;
    const J_SPLINE_CTOR: u32 = JOURNAL + 0x220;
    const J_POS_CTOR: u32 = JOURNAL + 0x230;
    const J_TAKE_LIST: u32 = JOURNAL + 0x240;
    const J_SET_RAIL: u32 = JOURNAL + 0x250;
    const J_RAIL_CTOR: u32 = JOURNAL + 0x260;
    const J_HAS_RAIL: u32 = JOURNAL + 0x278;
    const J_HALO_CTOR: u32 = JOURNAL + 0x288;
    const J_SPATIAL: u32 = JOURNAL + 0x2a0;
    const J_VTA: u32 = JOURNAL + 0x320;
    const J_VTB: u32 = JOURNAL + 0x328;
    const J_VTD: u32 = JOURNAL + 0x330;
    const J_TAKEOVER: u32 = JOURNAL + 0x350;
    const J_ADD_PARTICLE: u32 = JOURNAL + 0x360;
    const J_WRITE_ARGS: u32 = JOURNAL + 0x380;
    const J_WRITE_DATA: u32 = JOURNAL + 0x400;

    // Real addresses used as configurable virtual targets.
    const VIRTUAL_A: u32 = 0x0034_fe28;
    const VIRTUAL_B: u32 = 0x0035_0698;
    const VIRTUAL_D: u32 = 0x0034_fe00;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put64(c: &mut Cpu, a: u32, v: u64) {
        c.bus.write64(a, v);
    }

    fn put16(c: &mut Cpu, a: u32, v: u16) {
        c.bus.write16(a, v);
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

    /// Journal argument registers; pointers into the stack window (lent buffers, which the two
    /// sides lend at different offsets) as one token, as the boundary test records them.
    fn journal_regs(c: &mut Cpu, at: u32, regs: &[usize]) {
        let stack = crate::difftest::SP - 0x4000..crate::difftest::SP;
        for (i, &r) in regs.iter().enumerate() {
            let v = crate::difftest::vectors::value_or_stack(c.g[r][0], &stack);
            c.bus.write64(at.wrapping_add(8 * i as u32), v);
        }
    }

    /// A mutation address meaning the word at the call's `a1` (the stack flag word a `Write` gets
    /// lent, wherever the side under test lends it).
    const MUT_AT_A1: u32 = 1;

    fn mutate(c: &mut Cpu, off: u32) {
        let mut addr = c.bus.read32(CFG + off);
        if addr == MUT_AT_A1 {
            addr = c.g[A1][0] as u32;
        }
        if addr != 0 {
            let val = c.bus.read32(CFG + off + 4);
            // A slot of a live manager changes there alone: its block stays stale.
            let slot = (addr.wrapping_sub(MGR) / 4) as usize;
            match c.live_object::<MultiParticleMan>(MGR) {
                Some(manager) if slot < MANAGER_SLOTS => manager.slots[slot] = val,
                _ => store32(c, addr, val),
            }
        }
    }

    fn ret(c: &mut Cpu, v: u64) {
        c.g[V0][0] = v;
        c.pc = c.g[RA][0] as u32;
    }

    fn set_vt_slot(c: &mut Cpu, vt: u32, off: u32, delta: i16, target: u32) {
        put16(c, vt.wrapping_add(off), delta as u16);
        put32(c, vt.wrapping_add(off + 4), target);
    }

    fn store_vf(c: &mut Cpu) {
        for r in 1..=4u32 {
            let v = c.bus.plat.vf(r as usize);
            for l in 0..4u32 {
                c.bus.write32(VUOUT + 0x10 * r + 4 * l, v[l as usize]);
            }
        }
    }

    // --- Gated fake callees. -------------------------------------------------------------------

    macro_rules! gated {
        ($name:ident $shard:ident $slot:ident $gen:ident |$c:ident| $body:block) => {
            fn $name($c: &mut Cpu) {
                if $c.bus.read32(GATE) != MAGIC {
                    return fall_back($c);
                }
                $body
            }
        };
    }

    gated!(fake_world_obj_save s11 OVERRIDE_0034FE90 f_0034fe90__generated |c| {
        journal_regs(c, J_WORLD_SAVE, &[A0, A1]);
        let v = c.bus.read64(CFG + C_WORLD_SAVE_RET);
        ret(c, v);
    });

    gated!(fake_modifier_block_save s11 OVERRIDE_00353448 f_00353448__generated |c| {
        journal_regs(c, J_MB_SAVE, &[A0, A1]);
        let v = c.bus.read64(CFG + C_MB_SAVE_RET);
        ret(c, v);
    });

    gated!(fake_multi_particle_update s11 OVERRIDE_00358120 f_00358120__generated |c| {
        journal_regs(c, J_MPU, &[A0]);
        let v = c.bus.read64(CFG + C_MPU_RET);
        ret(c, v);
    });

    gated!(fake_multi_particle_emit s11 OVERRIDE_00358260 f_00358260__generated |c| {
        journal_regs(c, J_MPE, &[A0]);
        let v = c.bus.read64(CFG + C_MPE_RET);
        ret(c, v);
    });

    gated!(fake_multi_particle_save s11 OVERRIDE_00358380 f_00358380__generated |c| {
        journal_regs(c, J_MPSAVE, &[A0, A1]);
        let v = c.bus.read64(CFG + C_MPSAVE_RET);
        ret(c, v);
    });

    gated!(fake_get_bounds s11 OVERRIDE_00352B88 f_00352b88__generated |c| {
        journal_regs(c, J_GET, &[A0]);
        mutate(c, C_MUT_GETBOUNDS);
        let v = c.bus.read64(CFG + C_GETBOUNDS_RET);
        ret(c, v);
    });

    gated!(fake_set_bounds s11 OVERRIDE_00352BC0 f_00352bc0__generated |c| {
        journal_regs(c, J_SETBOX, &[A0, A1]);
        let src = c.g[A1][0] as u32;
        for i in 0..8u32 {
            let w = c.bus.read32(src.wrapping_add(4 * i));
            c.bus.write32(J_SETBOX + 0x10 + 4 * i, w);
        }
        mutate(c, C_MUT_SETBOUNDS);
        let v = c.bus.read64(CFG + C_SETBOUNDS_RET);
        ret(c, v);
    });

    gated!(fake_set_radius s11 OVERRIDE_00352C38 f_00352c38__generated |c| {
        journal_regs(c, J_SETRAD, &[A0]);
        let f = c.f[12];
        c.bus.write32(J_SETRAD + 8, f);
        let v = c.bus.read64(CFG + C_SETRADIUS_RET);
        ret(c, v);
    });

    gated!(fake_create_modifier_block s11 OVERRIDE_00355468 f_00355468__generated |c| {
        journal_regs(c, J_CREATE, &[A0]);
        let ptr = c.bus.read32(CFG + C_CREATE_BLOCK);
        let self_lo = c.g[A0][0] as u32;
        store32(c, self_lo.wrapping_add(MODOBJ_BLOCK), ptr);
        mutate(c, C_MUT_CREATE);
        let v = c.bus.read64(CFG + C_CREATE_RET);
        ret(c, v);
    });

    gated!(fake_free_uv s11 OVERRIDE_00353118 f_00353118__generated |c| {
        journal_regs(c, J_FREE_UV, &[A0]);
        mutate(c, C_MUT_FREEUV);
        let v = c.bus.read64(CFG + C_FREE_RET);
        ret(c, v);
    });

    gated!(fake_modifier_block_ctor s11 OVERRIDE_00352AA8 f_00352aa8__generated |c| {
        journal_regs(c, J_MB_CTOR, &[A0]);
        let v = c.bus.read64(CFG + C_CTOR_RET);
        ret(c, v);
    });

    gated!(fake_mem_alloc s10 OVERRIDE_00317D70 f_00317d70__generated |c| {
        journal_regs(c, J_ALLOC, &[A0, A1, A2, A3]);
        let v = c.bus.read64(CFG + C_ALLOC_RET);
        ret(c, v);
    });

    gated!(fake_uv_scroll_ctor s12 OVERRIDE_0035F6E8 f_0035f6e8__generated |c| {
        journal_regs(c, J_UV_CTOR, &[A0, A1]);
        let v = c.bus.read64(CFG + C_UVCTOR_RET);
        ret(c, v);
    });

    gated!(fake_mod_obj_set_uv_scroll_modifier s11 OVERRIDE_00355550 f_00355550__generated |c| {
        journal_regs(c, J_SET_UV, &[A0, A1]);
        let v = c.bus.read64(CFG + C_SETUV_RET);
        ret(c, v);
    });

    gated!(fake_mod_obj_take_particle_modifiers s11 OVERRIDE_00356020 f_00356020__generated |c| {
        journal_regs(c, J_TAKE_PART, &[A0, A1]);
        let v = c.bus.read64(CFG + C_TAKE_PART_RET);
        ret(c, v);
    });

    gated!(fake_add_position_modifier s11 OVERRIDE_00355918 f_00355918__generated |c| {
        journal_regs(c, J_ADD_POS, &[A0, A1]);
        let src = c.g[A1][0] as u32;
        for i in 0..16u32 {
            let w = c.bus.read32(src.wrapping_add(4 * i));
            c.bus.write32(J_ADD_POS + 0x10 + 4 * i, w);
        }
        mutate(c, C_MUT_ADDPOS);
        let v = c.bus.read64(CFG + C_ADD_POS_RET);
        ret(c, v);
    });

    gated!(fake_modifier_list_push_front s11 OVERRIDE_00345700 f_00345700__generated |c| {
        journal_regs(c, J_PUSH, &[A0, A1]);
        let v = c.bus.read64(CFG + C_PUSH_RET);
        ret(c, v);
    });

    gated!(fake_mod_obj_ctor s11 OVERRIDE_00355280 f_00355280__generated |c| {
        journal_regs(c, J_MODOBJ_CTOR, &[A0, A1, A2, A3]);
        mutate(c, C_MUT_CTOR);
        let v = c.bus.read64(CFG + C_MODOBJ_CTOR_RET);
        ret(c, v);
    });

    gated!(fake_particle_modifier_ctor s11 OVERRIDE_003458C0 f_003458c0__generated |c| {
        journal_regs(c, J_PARTICLE_CTOR, &[A0, A1, A2]);
        let v = c.bus.read64(CFG + C_PARTICLE_CTOR_RET);
        ret(c, v);
    });

    gated!(fake_mod_obj_link_particle_modifier s11 OVERRIDE_00355658 f_00355658__generated |c| {
        journal_regs(c, J_LINK, &[A0, A1]);
        let v = c.bus.read64(CFG + C_LINK_RET);
        ret(c, v);
    });

    gated!(fake_multispline_release s11 OVERRIDE_0035AAE0 f_0035aae0__generated |c| {
        journal_regs(c, J_RELEASE, &[A0, A1]);
        let v = c.bus.read64(CFG + C_RELEASE_RET);
        ret(c, v);
    });

    gated!(fake_operator_delete s10 OVERRIDE_00317E50 f_00317e50__generated |c| {
        journal_regs(c, J_DELETE, &[A0]);
        let v = c.bus.read64(CFG + C_DELETE_RET);
        ret(c, v);
    });

    gated!(fake_dynamic_particle_ctor s11 OVERRIDE_00345C90 f_00345c90__generated |c| {
        journal_regs(c, J_DP_CTOR, &[A0, A1, A2, A3, T0]);
        let v = c.bus.read64(CFG + C_DP_CTOR_RET);
        ret(c, v);
    });

    gated!(fake_free_transform s11 OVERRIDE_003530D0 f_003530d0__generated |c| {
        journal_regs(c, J_FREE_TRANS, &[A0]);
        let v = c.bus.read64(CFG + C_FREE_TRANS_RET);
        ret(c, v);
    });

    gated!(fake_world_obj_get_bound_box s11 OVERRIDE_00350570 f_00350570__generated |c| {
        journal_regs(c, J_BBOX, &[A0, A1, A2]);
        let dst = c.g[A1][0] as u32;
        for i in 0..8u32 {
            let w = c.bus.read32(CFG + C_BOX_WORDS + 4 * i);
            c.bus.write32(dst.wrapping_add(4 * i), w);
        }
        let rad = c.bus.read32(CFG + C_RADIUS);
        let rad_dst = c.g[A2][0] as u32;
        c.bus.write32(rad_dst, rad);
        mutate(c, C_MUT_BBOX);
        let v = c.bus.read64(CFG + C_BBOX_RET);
        ret(c, v);
    });

    gated!(fake_mod_obj_set_transform_modifier s11 OVERRIDE_003554B0 f_003554b0__generated |c| {
        journal_regs(c, J_SET_TRANS, &[A0, A1]);
        let v = c.bus.read64(CFG + C_SET_TRANS_RET);
        ret(c, v);
    });

    gated!(fake_spline_modifier_ctor s11 OVERRIDE_00359460 f_00359460__generated |c| {
        journal_regs(c, J_SPLINE_CTOR, &[A0, A1]);
        let v = c.bus.read64(CFG + C_SPLINE_CTOR_RET);
        ret(c, v);
    });

    gated!(fake_position_modifier_ctor_2 s11 OVERRIDE_00356F10 f_00356f10__generated |c| {
        journal_regs(c, J_POS_CTOR, &[A0, A1]);
        let v = c.bus.read64(CFG + C_POS_CTOR_RET);
        ret(c, v);
    });

    gated!(fake_mod_obj_take_over_object s11 OVERRIDE_00355F10 f_00355f10__generated |c| {
        journal_regs(c, J_TAKEOVER, &[A0, A1]);
        let v = c.bus.read64(CFG + C_TAKEOVER_RET);
        ret(c, v);
    });

    gated!(fake_mod_obj_add_particle_modifier s11 OVERRIDE_00355CB0 f_00355cb0__generated |c| {
        journal_regs(c, J_ADD_PARTICLE, &[A0, A1]);
        let v = c.bus.read64(CFG + C_ADD_PARTICLE_RET);
        ret(c, v);
    });

    gated!(fake_modifier_block_take_particle_list s11 OVERRIDE_00353398 f_00353398__generated |c| {
        journal_regs(c, J_TAKE_LIST, &[A0, A1]);
        let v = c.bus.read64(CFG + C_TAKE_LIST_RET);
        ret(c, v);
    });

    gated!(fake_mod_obj_set_rail_modifier s11 OVERRIDE_003556A8 f_003556a8__generated |c| {
        journal_regs(c, J_SET_RAIL, &[A0, A1]);
        let v = c.bus.read64(CFG + C_SET_RAIL_RET);
        ret(c, v);
    });

    gated!(fake_rail_modifier_ctor s11 OVERRIDE_0035B708 f_0035b708__generated |c| {
        journal_regs(c, J_RAIL_CTOR, &[A0, A1, A2]);
        let v = c.bus.read64(CFG + C_RAIL_CTOR_RET);
        ret(c, v);
    });

    gated!(fake_has_rail_modifier s11 OVERRIDE_00353418 f_00353418__generated |c| {
        journal_regs(c, J_HAS_RAIL, &[A0, A1]);
        let v = c.bus.read64(CFG + C_HAS_RAIL_RET);
        ret(c, v);
    });

    gated!(fake_halo_modifier_ctor s11 OVERRIDE_00346120 f_00346120__generated |c| {
        journal_regs(c, J_HALO_CTOR, &[A0, A1, A2]);
        let v = c.bus.read64(CFG + C_HALO_CTOR_RET);
        ret(c, v);
    });

    gated!(fake_spatial_hash_update s10 OVERRIDE_003291E0 f_003291e0__generated |c| {
        journal_regs(c, J_SPATIAL, &[A0, A1, A2, A3, T0]);
        let new_box = c.g[A3][0] as u32;
        let old_box = c.g[T0][0] as u32;
        for i in 0..8u32 {
            let nw = c.bus.read32(new_box.wrapping_add(4 * i));
            c.bus.write32(J_SPATIAL + 0x30 + 4 * i, nw);
            let ow = c.bus.read32(old_box.wrapping_add(4 * i));
            c.bus.write32(J_SPATIAL + 0x50 + 4 * i, ow);
        }
        let v = c.bus.read64(CFG + C_SH_RET);
        ret(c, v);
    });

    gated!(fake_world_get_nash s09 OVERRIDE_002D1BE0 f_002d1be0__generated |c| {
        let v = c.bus.read64(CFG + C_NASH_RET);
        ret(c, v);
    });

    gated!(fake_mod_obj_save s11 OVERRIDE_00356B30 f_00356b30__generated |c| {
        journal_regs(c, J_MODSAVE, &[A0, A1]);
        let v = c.bus.read64(CFG + C_MODSAVE_RET);
        ret(c, v);
    });

    gated!(fake_vt_a s11 OVERRIDE_0034FE28 f_0034fe28__generated |c| {
        journal_regs(c, J_VTA, &[A0]);
        mutate(c, C_MUT_VTA);
        let v = c.bus.read64(CFG + C_VTA_RET);
        ret(c, v);
    });

    gated!(fake_vt_b s11 OVERRIDE_00350698 f_00350698__generated |c| {
        journal_regs(c, J_VTB, &[A0]);
        mutate(c, C_MUT_VTB);
        let v = c.bus.read64(CFG + C_VTB_RET);
        ret(c, v);
    });

    gated!(fake_vt_d s11 OVERRIDE_0034FE00 f_0034fe00__generated |c| {
        journal_regs(c, J_VTD, &[A0, A1]);
        mutate(c, C_MUT_VTD);
        let v = c.bus.read64(CFG + C_VTD_RET);
        ret(c, v);
    });

    gated!(fake_vt_write s11 OVERRIDE_0034FD90 f_0034fd90__generated |c| {
        let idx = c.bus.read32(CFG + C_W_IDX);
        c.bus.write32(CFG + C_W_IDX, idx.wrapping_add(1));
        journal_regs(c, J_WRITE_ARGS + idx.wrapping_mul(0x20), &[A0, A1, A2]);
        let src = c.g[A1][0] as u32;
        // `ModObj_Save` hands its words over in a window (the part stays live);
        // `PositionModifier_Save` releases its part first.
        if (SELF..SELF + ModPart::SIZE).contains(&src) {
            assert!(
                c.live_object::<PositionModifier>(SELF).is_none(),
                "the words belong to the stream now"
            );
        }
        let n = c.g[A2][0] as u32;
        let cap = if n > 0x48 { 0x48 } else { n };
        let data_at = J_WRITE_DATA + idx.wrapping_mul(0x48);
        for i in 0..cap {
            let b = c.bus.read8(src.wrapping_add(i));
            c.bus.write8(data_at.wrapping_add(i), b);
        }
        mutate(c, C_MUT_WRITE);
        if idx == 3 {
            mutate(c, C_MUT_LAST_WRITE);
        }
        let v = c.bus.read64(CFG + C_WRITE_RET);
        ret(c, v);
    });

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            macro_rules! hook_fake {
                ($shard:ident $slot:ident $fake:ident) => {
                    hook(
                        ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)),
                        $fake,
                    );
                };
            }
            hook_fake!(s11 OVERRIDE_0034FE90 fake_world_obj_save);
            hook_fake!(s11 OVERRIDE_00353448 fake_modifier_block_save);
            hook_fake!(s11 OVERRIDE_00358120 fake_multi_particle_update);
            hook_fake!(s11 OVERRIDE_00358260 fake_multi_particle_emit);
            hook_fake!(s11 OVERRIDE_00358380 fake_multi_particle_save);
            hook_fake!(s11 OVERRIDE_00352B88 fake_get_bounds);
            hook_fake!(s11 OVERRIDE_00352BC0 fake_set_bounds);
            hook_fake!(s11 OVERRIDE_00352C38 fake_set_radius);
            hook_fake!(s11 OVERRIDE_00355468 fake_create_modifier_block);
            hook_fake!(s11 OVERRIDE_00353118 fake_free_uv);
            hook_fake!(s11 OVERRIDE_00352AA8 fake_modifier_block_ctor);
            hook_fake!(s10 OVERRIDE_00317D70 fake_mem_alloc);
            hook_fake!(s12 OVERRIDE_0035F6E8 fake_uv_scroll_ctor);
            hook_fake!(s11 OVERRIDE_00355550 fake_mod_obj_set_uv_scroll_modifier);
            hook_fake!(s11 OVERRIDE_00356020 fake_mod_obj_take_particle_modifiers);
            hook_fake!(s11 OVERRIDE_00355918 fake_add_position_modifier);
            hook_fake!(s11 OVERRIDE_00345700 fake_modifier_list_push_front);
            hook_fake!(s11 OVERRIDE_00355280 fake_mod_obj_ctor);
            hook_fake!(s11 OVERRIDE_003458C0 fake_particle_modifier_ctor);
            hook_fake!(s11 OVERRIDE_00355658 fake_mod_obj_link_particle_modifier);
            hook_fake!(s11 OVERRIDE_0035AAE0 fake_multispline_release);
            hook_fake!(s10 OVERRIDE_00317E50 fake_operator_delete);
            hook_fake!(s11 OVERRIDE_00345C90 fake_dynamic_particle_ctor);
            hook_fake!(s11 OVERRIDE_003554B0 fake_mod_obj_set_transform_modifier);
            hook_fake!(s11 OVERRIDE_003530D0 fake_free_transform);
            hook_fake!(s11 OVERRIDE_00350570 fake_world_obj_get_bound_box);
            hook_fake!(s11 OVERRIDE_00359460 fake_spline_modifier_ctor);
            hook_fake!(s11 OVERRIDE_00356F10 fake_position_modifier_ctor_2);
            hook_fake!(s11 OVERRIDE_00355F10 fake_mod_obj_take_over_object);
            hook_fake!(s11 OVERRIDE_00355CB0 fake_mod_obj_add_particle_modifier);
            hook_fake!(s11 OVERRIDE_00353398 fake_modifier_block_take_particle_list);
            hook_fake!(s11 OVERRIDE_003556A8 fake_mod_obj_set_rail_modifier);
            hook_fake!(s11 OVERRIDE_0035B708 fake_rail_modifier_ctor);
            hook_fake!(s11 OVERRIDE_00353418 fake_has_rail_modifier);
            hook_fake!(s11 OVERRIDE_00346120 fake_halo_modifier_ctor);
            hook_fake!(s10 OVERRIDE_003291E0 fake_spatial_hash_update);
            hook_fake!(s09 OVERRIDE_002D1BE0 fake_world_get_nash);
            hook_fake!(s11 OVERRIDE_00356B30 fake_mod_obj_save);
            hook_fake!(s11 OVERRIDE_0034FE28 fake_vt_a);
            hook_fake!(s11 OVERRIDE_00350698 fake_vt_b);
            hook_fake!(s11 OVERRIDE_0034FE00 fake_vt_d);
            hook_fake!(s11 OVERRIDE_0034FD90 fake_vt_write);
        });
        c.bus.write32(GATE, MAGIC);
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        for i in 0..(0x200u32 / 4) {
            c.bus.write32(CFG + 4 * i, 0);
        }
        for i in 0..(0x1000u32 / 4) {
            c.bus.write32(JOURNAL + 4 * i, 0);
        }
        for i in 0..(0x240u32 / 4) {
            c.bus.write32(VUOUT + 4 * i, 0);
        }
        c.bus.write64(RESULT, 0);
        c.bus.write64(RESULT + 8, 0);
        arm(c);
        r
    }

    macro_rules! pair_u64 {
        ($new:ident, $adm:ident) => {
            fn $new(c: &mut Cpu) {
                $adm(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
        };
    }

    macro_rules! pair_void {
        ($new:ident, $adm:ident) => {
            fn $new(c: &mut Cpu) {
                $adm(c);
            }
        };
    }

    // --- ModObj_Save. --------------------------------------------------------------------------
    // Branches: block absent and present; stream vtable reloaded for each write (some seeds make
    // the Write fake replace the stream vtable with VT2 after the first write); negative/positive
    // slot deltas; whole 64-bit this/stream lanes; four-byte words at +0x20/+0x24/+0x28 and the
    // staged flag word journaled by the Write fake; the fourth write changes the block on some
    // seeds, which is read again after it.

    pair_void!(new_mod_obj_save, a_mod_obj_save);

    #[test]
    fn mod_obj_save_boundary() {
        fakes::boundary(new_mod_obj_save, 48, &|c, seed| {
            let mut r = prepare(c, seed, 0x0035_6b30);
            fill(c, &mut r, SELF, 0x40 / 4);
            fill(c, &mut r, STREAM, 0x20 / 4);
            put32(
                c,
                SELF + MODOBJ_BLOCK,
                if seed % 2 == 0 { 0 } else { BLOCK },
            );
            put32(c, STREAM, VT);
            let deltas = [0i16, 4, -4, -8];
            set_vt_slot(c, VT, VT_WRITE, deltas[(seed % 4) as usize], 0x0034_fd90);
            set_vt_slot(c, VT2, VT_WRITE, -12, 0x0034_fd90);
            put64(c, CFG + C_WORLD_SAVE_RET, full64(&mut r));
            put64(c, CFG + C_MB_SAVE_RET, full64(&mut r));
            put64(c, CFG + C_WRITE_RET, full64(&mut r));
            if seed % 3 == 0 {
                put32(c, CFG + C_MUT_WRITE, STREAM);
                put32(c, CFG + C_MUT_WRITE + 4, VT2);
            }
            if seed / 2 % 4 != 0 {
                put32(c, CFG + C_MUT_LAST_WRITE, SELF + MODOBJ_BLOCK);
                let block = if seed / 2 % 4 == 1 { 0 } else { BLOCK2 };
                put32(c, CFG + C_MUT_LAST_WRITE + 4, block);
            }
            let hi = high_bits(&mut r, seed);
            c.g[A0][0] = hi | SELF as u64;
            c.g[A1][0] = hi ^ STREAM as u64;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
            maybe_stale::<ModPart>(c, &mut r, SELF);
        });
    }

    // --- MultiParticleMan_Update. --------------------------------------------------------------
    // Branches: each of the four slots zero and nonzero; slot pointers with sign-extended high
    // bit loaded and forwarded whole; whole manager pointer lane.

    pair_void!(new_mpm_update, a_multi_particle_man_update);

    #[test]
    fn multi_particle_man_update_boundary() {
        fakes::boundary(new_mpm_update, 32, &|c, seed| {
            let mut r = prepare(c, seed, 0x0035_7bf8);
            let slots = [0u32, NODE, 0x8000_0001, OTHER];
            for i in 0..4u32 {
                let v = match (seed as u32 + i) % 4 {
                    0 => 0,
                    1 => slots[(seed as usize + 1) % 4],
                    _ => r.next_u32() | 0x0000_0001,
                };
                put32(c, MGR + 4 * i, v);
            }
            adopt_stale::<MultiParticleMan>(c, MGR);
            put64(c, CFG + C_MPU_RET, full64(&mut r));
            c.g[A0][0] = high_bits(&mut r, seed) | MGR as u64;
        });
    }

    // --- MultiParticleMan_EmitAll. -------------------------------------------------------------
    // Branches: each of the four slots zero and nonzero; sign-extended pointers forwarded whole.

    pair_void!(new_mpm_emit, a_multi_particle_man_emit_all);

    #[test]
    fn multi_particle_man_emit_all_boundary() {
        fakes::boundary(new_mpm_emit, 32, &|c, seed| {
            let mut r = prepare(c, seed, 0x0035_7c50);
            let slots = [0u32, 0x8000_0001, NODE, OTHER];
            for i in 0..4u32 {
                let v = match (seed as u32 + i) % 3 {
                    0 => 0,
                    _ => slots[(seed as usize + i as usize) % 4],
                };
                put32(c, MGR + 4 * i, v);
            }
            adopt_stale::<MultiParticleMan>(c, MGR);
            put64(c, CFG + C_MPE_RET, full64(&mut r));
            c.g[A0][0] = high_bits(&mut r, seed) | MGR as u64;
        });
    }

    // --- ModObj_v49. ---------------------------------------------------------------------------
    // Branches: missing block (skip), block without implementation (skip), active block (get old
    // box, copy it, build new min/max boxes with w=1.0, set bounds, reload node, get nash,
    // spatial-hash update). Fakes journal the new/old box contents and args; GetBounds/SetBounds
    // fakes mutate the block/node fields on some seeds to check reloads.

    pair_void!(new_mod_obj_v49, a_mod_obj_v49);

    #[test]
    fn mod_obj_v49_boundary() {
        fakes::boundary(new_mod_obj_v49, 64, &|c, seed| {
            let mut r = prepare(c, seed, 0x0035_67e0);
            fill(c, &mut r, SELF, 0x40 / 4);
            for node in [NODE, NODE2] {
                fill(c, &mut r, node, 0x80 / 4);
                for off in 0..6u32 {
                    let base = if off < 3 {
                        NODE_BOUNDS_MIN
                    } else {
                        NODE_BOUNDS_MAX
                    };
                    let lane = if off < 3 { off } else { off - 3 };
                    put32(c, node + base + 4 * lane, r.edge_f32());
                }
            }
            fill(c, &mut r, BOX, 0x40 / 4);
            fill(c, &mut r, BLOCK, 0x20 / 4);
            fill(c, &mut r, BLOCK2, 0x20 / 4);
            let mode = seed % 3;
            put32(c, SELF + MODOBJ_BLOCK, if mode == 0 { 0 } else { BLOCK });
            if mode == 1 {
                put32(c, BLOCK + MODIFIER_BLOCK_IMPL, 0);
            } else if mode == 2 {
                put32(c, BLOCK + MODIFIER_BLOCK_IMPL, 1);
            }
            put32(c, BLOCK2 + MODIFIER_BLOCK_IMPL, 1);
            put32(c, SELF + MODOBJ_NODE, NODE);
            put64(
                c,
                CFG + C_GETBOUNDS_RET,
                (full64(&mut r) & 0xffff_ffff_0000_0000) | BOX as u64,
            );
            put64(c, CFG + C_SETBOUNDS_RET, full64(&mut r));
            put64(c, CFG + C_SH_RET, full64(&mut r));
            put64(c, CFG + C_NASH_RET, full64(&mut r));
            match seed % 5 {
                1 => {
                    put32(c, CFG + C_MUT_GETBOUNDS, SELF + MODOBJ_BLOCK);
                    put32(c, CFG + C_MUT_GETBOUNDS + 4, BLOCK2);
                }
                2 => {
                    put32(c, CFG + C_MUT_SETBOUNDS, SELF + MODOBJ_NODE);
                    put32(c, CFG + C_MUT_SETBOUNDS + 4, NODE2);
                }
                _ => {}
            }
            c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
            c.g[A1][0] = full64(&mut r);
            maybe_stale::<ModPart>(c, &mut r, SELF);
            maybe_stale::<ModifierBlock>(c, &mut r, BLOCK);
            maybe_stale::<ModifierBlock>(c, &mut r, BLOCK2);
            // The old box as a modifier's typed box: adopted on half the seeds.
            if seed % 2 == 1 {
                adopt_stale::<BoundBox>(c, BOX);
            }
        });
    }

    // --- Object_Save / Particle_Save. ----------------------------------------------------------
    // Straight line: whole self/stream lanes forwarded to ModObj_Save; its whole v0 returned.

    pair_u64!(new_object_save, a_object_save);

    #[test]
    fn object_save_boundary() {
        fakes::boundary(new_object_save, 16, &|c, seed| {
            let mut r = prepare(c, seed, 0x0035_6e98);
            put64(c, CFG + C_MODSAVE_RET, full64(&mut r));
            c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 2) ^ STREAM as u64;
        });
    }

    // --- Object_ctor. --------------------------------------------------------------------------
    // Branches: a4 (t0) nonzero (including high-only), a4 zero with node flags &3 == 3 and != 3;
    // a3 nonzero and zero; ModObj_ctor fake mutates self+0x18 on some seeds (node reloaded); whole
    // self returned.

    pair_u64!(new_object_ctor, a_object_ctor);

    #[test]
    fn object_ctor_boundary() {
        fakes::boundary(new_object_ctor, 64, &|c, seed| {
            let mut r = prepare(c, seed, 0x0035_6db0);
            fill(c, &mut r, SELF, 0x40 / 4);
            fill(c, &mut r, NODE, 0x20 / 4);
            fill(c, &mut r, NODE2, 0x20 / 4);
            put32(c, SELF + MODOBJ_NODE, NODE);
            put32(
                c,
                NODE + NODE_FLAGS,
                match seed % 4 {
                    0 => 3,
                    1 => 0x0000_0003 | (r.next_u32() & !3),
                    2 => 0x0000_0000 | (r.next_u32() & !3),
                    _ => r.next_u32(),
                },
            );
            put32(c, NODE2 + NODE_FLAGS, r.next_u32());
            put64(c, CFG + C_MODOBJ_CTOR_RET, full64(&mut r));
            if seed % 4 == 0 {
                put32(c, CFG + C_MUT_CTOR, SELF + MODOBJ_NODE);
                put32(c, CFG + C_MUT_CTOR + 4, NODE2);
            }
            let a4 = match (seed / 4) % 4 {
                0 => 0,
                1 => 1,
                2 => 0x0000_0001_0000_0000,
                _ => full64(&mut r),
            };
            let a3 = match (seed / 16) % 3 {
                0 => 0,
                1 => 0x0000_0001_0000_0000,
                _ => full64(&mut r),
            };
            let hi = high_bits(&mut r, seed);
            c.g[A0][0] = hi | SELF as u64;
            c.g[A1][0] = hi ^ full64(&mut r);
            c.g[A2][0] = hi ^ NODE as u64;
            c.g[A3][0] = a3;
            c.g[T0][0] = a4;
        });
    }

    pair_u64!(new_particle_save, a_particle_save);

    #[test]
    fn particle_save_boundary() {
        fakes::boundary(new_particle_save, 16, &|c, seed| {
            let mut r = prepare(c, seed, 0x0035_79a8);
            put64(c, CFG + C_MODSAVE_RET, full64(&mut r));
            c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 2) ^ STREAM as u64;
        });
    }

    // --- ModObj_CreateModifierBlock. -----------------------------------------------------------
    // Straight line: cMemMan_alloc(0x28, tag, flags, 0) -> ctor(alloc); stores low word at +0x1c
    // and returns the ctor's whole v0 (including its high word).

    pair_u64!(new_create_block, a_mod_obj_create_modifier_block);

    #[test]
    fn mod_obj_create_modifier_block_boundary() {
        fakes::boundary(new_create_block, 24, &|c, seed| {
            let mut r = prepare(c, seed, 0x0035_5468);
            fill(c, &mut r, SELF, 0x40 / 4);
            put64(c, CFG + C_ALLOC_RET, full64(&mut r));
            put64(c, CFG + C_CTOR_RET, full64(&mut r));
            c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
            c.g[A1][0] = full64(&mut r);
            maybe_stale::<ModPart>(c, &mut r, SELF);
        });
    }

    // --- ModObj_SetUVScrollModifier. -----------------------------------------------------------
    // Branches: existing block -> FreeUVScroll (fake mutates self+0x1c on some seeds); missing
    // block -> CreateModifierBlock (fake writes configured block, optional mutation); block is
    // reloaded after either call, value low word stored at block+4, reloaded block returned whole.

    pair_u64!(new_set_uv_scroll, a_mod_obj_set_uv_scroll_modifier);

    #[test]
    fn mod_obj_set_uv_scroll_modifier_boundary() {
        fakes::boundary(new_set_uv_scroll, 48, &|c, seed| {
            let mut r = prepare(c, seed, 0x0035_5550);
            fill(c, &mut r, SELF, 0x40 / 4);
            fill(c, &mut r, BLOCK, 0x20 / 4);
            fill(c, &mut r, BLOCK2, 0x20 / 4);
            if seed % 2 == 0 {
                put32(c, SELF + MODOBJ_BLOCK, BLOCK);
                if seed % 4 == 0 {
                    put32(c, CFG + C_MUT_FREEUV, SELF + MODOBJ_BLOCK);
                    put32(c, CFG + C_MUT_FREEUV + 4, BLOCK2);
                }
            } else {
                put32(c, SELF + MODOBJ_BLOCK, 0);
                put32(c, CFG + C_CREATE_BLOCK, BLOCK2);
            }
            put64(c, CFG + C_FREE_RET, full64(&mut r));
            put64(c, CFG + C_CREATE_RET, full64(&mut r));
            c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
            c.g[A1][0] = full64(&mut r);
            maybe_stale::<ModPart>(c, &mut r, SELF);
            maybe_stale::<ModifierBlock>(c, &mut r, BLOCK);
            maybe_stale::<ModifierBlock>(c, &mut r, BLOCK2);
        });
    }

    // --- ModObj_AddUVScrollModifier. -----------------------------------------------------------
    // Straight line: alloc(0x50, tag, flags, 0), ctor(alloc, desc), SetUVScrollModifier(self,
    // ctor result); whole lanes.

    pair_void!(new_add_uv_scroll, a_mod_obj_add_uv_scroll_modifier);

    #[test]
    fn mod_obj_add_uv_scroll_modifier_boundary() {
        fakes::boundary(new_add_uv_scroll, 24, &|c, seed| {
            let mut r = prepare(c, seed, 0x0035_5b90);
            put64(c, CFG + C_ALLOC_RET, full64(&mut r));
            put64(c, CFG + C_UVCTOR_RET, full64(&mut r));
            put64(c, CFG + C_SETUV_RET, full64(&mut r));
            c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 2) ^ OTHER as u64;
        });
    }

    // --- ModObj_TakeOverObject. ----------------------------------------------------------------
    // Branches: src null; query 0, nonzero, high-only nonzero; matrix equal to own transform
    // (exact) and noncanonical high word with equal low word (whole compare); matrix copy else
    // path; mutations of src vtable (before world matrix and before destroy), self vtable
    // (before notify) and node (during destroy, reloaded before flag restore). VF1..VF4 compared.

    fn new_take_over(c: &mut Cpu) {
        a_mod_obj_take_over_object(c);
        store_vf(c);
    }

    #[test]
    fn mod_obj_take_over_object_boundary() {
        fakes::boundary(new_take_over, 128, &|c, seed| {
            let mut r = prepare(c, seed, 0x0035_5f10);
            fill(c, &mut r, SELF, 0x80 / 4);
            fill(c, &mut r, OTHER, 0x40 / 4);
            for node in [NODE, NODE2] {
                fill(c, &mut r, node, 0x80 / 4);
                for i in 0..8u32 {
                    put32(c, node + NODE_FLAGS + 4 * i, r.next_u32());
                }
            }
            fill(c, &mut r, MATRIX, 0x40 / 4);
            fill(c, &mut r, BLOCK, 0x20 / 4);
            fill(c, &mut r, BLOCK2, 0x20 / 4);
            put32(c, SELF + MODOBJ_VTABLE, VTS);
            put32(c, SELF + MODOBJ_NODE, NODE);
            put32(c, OTHER + MODOBJ_VTABLE, VT);
            put32(c, OTHER + MODOBJ_NODE, NODE);
            let deltas = [0i16, -4, 4, 8];
            set_vt_slot(c, VT, VT_HAS_EFFECTS, deltas[seed as usize % 4], VIRTUAL_A);
            set_vt_slot(
                c,
                VT,
                VT_WORLD_MATRIX,
                deltas[(seed as usize / 2) % 4],
                VIRTUAL_B,
            );
            set_vt_slot(c, VT, VT_DESTROY, 0, VIRTUAL_D);
            set_vt_slot(c, VT2, VT_HAS_EFFECTS, -8, VIRTUAL_A);
            set_vt_slot(c, VT2, VT_WORLD_MATRIX, -12, VIRTUAL_B);
            set_vt_slot(c, VT2, VT_DESTROY, -8, VIRTUAL_D);
            set_vt_slot(c, VTS, VT_NOTIFY, 0, FAKE);
            set_vt_slot(c, VTS2, VT_NOTIFY, -8, FAKE);
            let query = match seed % 4 {
                0 => 0u64,
                1 => 1,
                2 => 0x0000_0001_0000_0000,
                _ => full64(&mut r),
            };
            put64(c, CFG + C_VTA_RET, query);
            let own = sx(NODE.wrapping_add(0x10));
            let matrix = match seed % 5 {
                0 => own,
                1 => own | 0x0000_0001_0000_0000,
                2 => MATRIX as u64,
                3 => sx(NODE.wrapping_add(0x10)),
                _ => (full64(&mut r) & 0xffff_ffff_0000_0000) | MATRIX as u64,
            };
            put64(c, CFG + C_VTB_RET, matrix);
            put64(c, CFG + C_VTD_RET, full64(&mut r));
            put64(c, CFG + C_TAKEOVER_RET, full64(&mut r));
            put64(c, CFG + C_TAKE_PART_RET, full64(&mut r));
            put64(c, CFG + C_ADD_POS_RET, full64(&mut r));
            match seed % 7 {
                1 => {
                    put32(c, CFG + C_MUT_VTA, OTHER + MODOBJ_VTABLE);
                    put32(c, CFG + C_MUT_VTA + 4, VT2);
                }
                2 => {
                    put32(c, CFG + C_MUT_VTB, OTHER + MODOBJ_VTABLE);
                    put32(c, CFG + C_MUT_VTB + 4, VT2);
                }
                3 => {
                    put32(c, CFG + C_MUT_ADDPOS, SELF + MODOBJ_VTABLE);
                    put32(c, CFG + C_MUT_ADDPOS + 4, VTS2);
                }
                4 => {
                    put32(c, CFG + C_MUT_VTD, SELF + MODOBJ_NODE);
                    put32(c, CFG + C_MUT_VTD + 4, NODE2);
                }
                _ => {}
            }
            let hi = high_bits(&mut r, seed);
            let src = if seed % 16 == 0 { 0 } else { hi | OTHER as u64 };
            c.g[A0][0] = hi | SELF as u64;
            c.g[A1][0] = src;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
            maybe_stale::<ModPart>(c, &mut r, SELF);
        });
    }

    // --- MultiParticleMan_Save. ----------------------------------------------------------------
    // Branches: each of four slots zero/nonzero; Write fake journals the flag word and args and
    // mutates on some seeds the stack flag word (0/1), the current manager slot pointer, or the
    // stream vtable (VT2) to check the reloads; MultiParticle_Save receives the reloaded pointer.

    pair_void!(new_mpm_save, a_multi_particle_man_save);

    #[test]
    fn multi_particle_man_save_boundary() {
        fakes::boundary(new_mpm_save, 64, &|c, seed| {
            let mut r = prepare(c, seed, 0x0035_7ca8);
            for i in 0..4u32 {
                put32(
                    c,
                    MGR + 4 * i,
                    match (seed + i) % 3 {
                        0 => 0,
                        1 => NODE,
                        _ => 0x8000_0001,
                    },
                );
            }
            adopt_stale::<MultiParticleMan>(c, MGR);
            put32(c, STREAM, VT);
            set_vt_slot(c, VT, VT_WRITE, 0, 0x0034_fd90);
            set_vt_slot(c, VT2, VT_WRITE, -8, 0x0034_fd90);
            put64(c, CFG + C_WRITE_RET, full64(&mut r));
            put64(c, CFG + C_MPSAVE_RET, full64(&mut r));
            match seed % 5 {
                1 => {
                    put32(c, CFG + C_MUT_WRITE, MUT_AT_A1);
                    put32(c, CFG + C_MUT_WRITE + 4, if seed % 10 == 1 { 0 } else { 1 });
                }
                2 => {
                    let slot = MGR + 4 * ((seed / 5) % 4);
                    put32(c, CFG + C_MUT_WRITE, slot);
                    put32(c, CFG + C_MUT_WRITE + 4, OTHER);
                }
                3 => {
                    put32(c, CFG + C_MUT_WRITE, STREAM);
                    put32(c, CFG + C_MUT_WRITE + 4, VT2);
                }
                _ => {}
            }
            let hi = high_bits(&mut r, seed);
            c.g[A0][0] = hi | MGR as u64;
            c.g[A1][0] = hi ^ STREAM as u64;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- ModObj_LinkParticleModifier. ----------------------------------------------------------
    // Branches: block present and absent (CreateModifierBlock fake writes configured block);
    // item low word pushed at block+0x10; whole item and self lanes.

    pair_void!(new_link_particle_modifier, a_mod_obj_link_particle_modifier);

    #[test]
    fn mod_obj_link_particle_modifier_boundary() {
        fakes::boundary(new_link_particle_modifier, 32, &|c, seed| {
            let mut r = prepare(c, seed, 0x0035_5658);
            fill(c, &mut r, SELF, 0x40 / 4);
            fill(c, &mut r, BLOCK, 0x20 / 4);
            fill(c, &mut r, BLOCK2, 0x20 / 4);
            if seed % 2 == 0 {
                put32(c, SELF + MODOBJ_BLOCK, BLOCK);
            } else {
                put32(c, SELF + MODOBJ_BLOCK, 0);
                put32(c, CFG + C_CREATE_BLOCK, BLOCK2);
            }
            put64(c, CFG + C_CREATE_RET, full64(&mut r));
            put64(c, CFG + C_PUSH_RET, full64(&mut r));
            let hi = high_bits(&mut r, seed);
            c.g[A0][0] = hi | SELF as u64;
            c.g[A1][0] = hi ^ OTHER as u64;
            maybe_stale::<ModPart>(c, &mut r, SELF);
        });
    }

    // --- PositionModifier_Save. ----------------------------------------------------------------
    // Straight line: stream Write slot with whole stream stored in a3 and sign-extended block
    // pointer a1 = self+0x10, size 0x40; journal of the 0x40 source bytes.

    pair_void!(new_position_save, a_position_modifier_save);

    #[test]
    fn position_modifier_save_boundary() {
        fakes::boundary(new_position_save, 24, &|c, seed| {
            let mut r = prepare(c, seed, 0x0035_7000);
            fill(c, &mut r, SELF, 0x80 / 4);
            put32(c, STREAM, VT);
            let deltas = [0i16, 4, -4, 12];
            set_vt_slot(c, VT, VT_WRITE, deltas[(seed % 4) as usize], 0x0034_fd90);
            put64(c, CFG + C_WRITE_RET, full64(&mut r));
            let hi = high_bits(&mut r, seed);
            c.g[A0][0] = hi | SELF as u64;
            c.g[A1][0] = hi ^ STREAM as u64;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
            maybe_stale::<PositionModifier>(c, &mut r, SELF);
            // The typed box (streamed through a window): adopted on half the seeds.
            if seed % 2 == 1 {
                adopt_stale::<BoundBox>(c, SELF + MODIFIER_BOX_AT);
            }
        });
    }

    // --- Particle_ctor_2. ----------------------------------------------------------------------
    // Straight line: ModObj_ctor(self, list, 0xd, object), vtable store, TakeOverObject(self,
    // node=t0), AddParticleModifier(self, data=a3), whole self returned.

    pair_u64!(new_particle_ctor_2, a_particle_ctor_2);

    #[test]
    fn particle_ctor_2_boundary() {
        fakes::boundary(new_particle_ctor_2, 24, &|c, seed| {
            let mut r = prepare(c, seed, 0x0035_78a8);
            fill(c, &mut r, SELF, 0x40 / 4);
            put64(c, CFG + C_MODOBJ_CTOR_RET, full64(&mut r));
            put64(c, CFG + C_TAKEOVER_RET, full64(&mut r));
            put64(c, CFG + C_ADD_PARTICLE_RET, full64(&mut r));
            let hi = high_bits(&mut r, seed);
            c.g[A0][0] = hi | SELF as u64;
            c.g[A1][0] = hi ^ OTHER as u64;
            c.g[A2][0] = hi ^ NODE as u64;
            c.g[A3][0] = hi ^ BOX as u64;
            c.g[T0][0] = hi ^ MATRIX as u64;
        });
    }

    // --- ModObj_SetTransformModifier. ----------------------------------------------------------
    // Branches: block present -> FreeTransform, block absent -> CreateModifierBlock (fake writes
    // block and may mutate self vtable/node); slot 49 and slot 48 virtual calls (synthetic FAKE,
    // signed deltas); modifier low word stored at block head; self vtable reloaded after the
    // block step; node flags cleared bit 5 / set bit 6 and whole sign-extended new flags returned.

    pair_u64!(new_set_transform_modifier, a_mod_obj_set_transform_modifier);

    #[test]
    fn mod_obj_set_transform_modifier_boundary() {
        fakes::boundary(new_set_transform_modifier, 64, &|c, seed| {
            let mut r = prepare(c, seed, 0x0035_54b0);
            fill(c, &mut r, SELF, 0x40 / 4);
            fill(c, &mut r, NODE, 0x20 / 4);
            fill(c, &mut r, NODE2, 0x20 / 4);
            fill(c, &mut r, BLOCK, 0x20 / 4);
            fill(c, &mut r, BLOCK2, 0x20 / 4);
            put32(c, SELF + MODOBJ_VTABLE, VTS);
            put32(c, SELF + MODOBJ_NODE, NODE);
            put32(c, NODE + NODE_FLAGS, r.next_u32());
            put32(c, NODE2 + NODE_FLAGS, r.next_u32());
            let deltas = [0i16, -4, 4, -8];
            set_vt_slot(c, VTS, VT_PREPARE, deltas[seed as usize % 4], FAKE);
            set_vt_slot(c, VTS, VT_REFRESH, deltas[(seed as usize / 2) % 4], FAKE);
            set_vt_slot(c, VTS2, VT_PREPARE, -16, FAKE);
            set_vt_slot(c, VTS2, VT_REFRESH, -20, FAKE);
            if seed % 2 == 0 {
                put32(c, SELF + MODOBJ_BLOCK, BLOCK);
            } else {
                put32(c, SELF + MODOBJ_BLOCK, 0);
                put32(
                    c,
                    CFG + C_CREATE_BLOCK,
                    if seed % 4 == 1 { BLOCK } else { BLOCK2 },
                );
            }
            put64(c, CFG + C_FREE_TRANS_RET, full64(&mut r));
            put64(c, CFG + C_CREATE_RET, full64(&mut r));
            match seed % 6 {
                1 => {
                    put32(c, CFG + C_MUT_CREATE, SELF + MODOBJ_VTABLE);
                    put32(c, CFG + C_MUT_CREATE + 4, VTS2);
                }
                2 => {
                    put32(c, CFG + C_MUT_CREATE, SELF + MODOBJ_NODE);
                    put32(c, CFG + C_MUT_CREATE + 4, NODE2);
                }
                _ => {}
            }
            let hi = high_bits(&mut r, seed);
            c.g[A0][0] = hi | SELF as u64;
            c.g[A1][0] = hi ^ full64(&mut r);
            maybe_stale::<ModPart>(c, &mut r, SELF);
            maybe_stale::<ModifierBlock>(c, &mut r, BLOCK);
            maybe_stale::<ModifierBlock>(c, &mut r, BLOCK2);
        });
    }

    // --- ModObj_AddParticleModifier. -----------------------------------------------------------
    // Straight line: alloc(0x1f0, tag, flags, 0), ctor(alloc, desc, node), Link(self, ctor result);
    // whole lanes.

    pair_void!(new_add_particle, a_mod_obj_add_particle_modifier);

    #[test]
    fn mod_obj_add_particle_modifier_boundary() {
        fakes::boundary(new_add_particle, 24, &|c, seed| {
            let mut r = prepare(c, seed, 0x0035_5cb0);
            fill(c, &mut r, SELF, 0x40 / 4);
            put32(
                c,
                SELF + MODOBJ_NODE,
                if seed % 3 == 0 { 0x8000_0001 } else { NODE },
            );
            put64(c, CFG + C_ALLOC_RET, full64(&mut r));
            put64(c, CFG + C_PARTICLE_CTOR_RET, full64(&mut r));
            put64(c, CFG + C_LINK_RET, full64(&mut r));
            let hi = high_bits(&mut r, seed);
            c.g[A0][0] = hi | SELF as u64;
            c.g[A1][0] = hi ^ OTHER as u64;
        });
    }

    // --- ModObj_AddDynamicParticleModifier. ----------------------------------------------------
    // Branches: negative index (whole signed 64-bit), index >= count, index < count; count
    // positive and negative (signed 64-bit compare with sign-extended loaded count); in-range
    // alloc 0x270, ctor(alloc, desc, node, index, a4) with t0 journaled, Link; out-of-range
    // operator_delete(desc).

    pair_void!(
        new_add_dynamic_particle,
        a_modobj_add_dynamic_particle_modifier
    );

    #[test]
    fn modobj_add_dynamic_particle_modifier_boundary() {
        fakes::boundary(new_add_dynamic_particle, 96, &|c, seed| {
            let mut r = prepare(c, seed, 0x0035_5d10);
            fill(c, &mut r, SELF, 0x40 / 4);
            put32(c, SELF + MODOBJ_NODE, NODE);
            put32(c, NODE + NODE_MODEL_80, NODE2);
            let count: u32 = match (seed / 6) % 5 {
                0 => 0,
                1 => 2,
                2 => 4,
                3 => 0xffff_ffff,
                _ => 0x8000_0000,
            };
            put32(c, NODE2 + MODEL_PART_COUNT, count);
            let index: u64 = match seed % 8 {
                0 => u64::MAX,
                1 => 0xffff_ffff_8000_0000,
                2 => 0,
                3 => 1,
                4 => 0x0000_0001_0000_0001,
                5 => 0x7fff_ffff_ffff_ffff,
                6 => 0xffff_ffff,
                _ => full64(&mut r),
            };
            put64(c, CFG + C_ALLOC_RET, full64(&mut r));
            put64(c, CFG + C_DP_CTOR_RET, full64(&mut r));
            put64(c, CFG + C_DELETE_RET, full64(&mut r));
            put64(c, CFG + C_LINK_RET, full64(&mut r));
            let hi = high_bits(&mut r, seed);
            c.g[A0][0] = hi | SELF as u64;
            c.g[A1][0] = hi ^ OTHER as u64;
            c.g[A2][0] = index;
            c.g[A3][0] = hi ^ BOX as u64;
        });
    }

    // --- ModObj_v22. ---------------------------------------------------------------------------
    // Branches: block null; block with node null; query answer not 2 (including noncanonical
    // high word with low 2, testing the whole 64-bit compare), and query exactly 2 -> release
    // with pInst whole lane; VTA fake mutates block/node on some seeds to check reloads.

    pair_u64!(new_mod_obj_v22, a_mod_obj_v22);

    #[test]
    fn mod_obj_v22_boundary() {
        fakes::boundary(new_mod_obj_v22, 64, &|c, seed| {
            let mut r = prepare(c, seed, 0x0035_6cc8);
            fill(c, &mut r, SELF, 0x40 / 4);
            fill(c, &mut r, BLOCK, 0x20 / 4);
            fill(c, &mut r, BLOCK2, 0x20 / 4);
            fill(c, &mut r, NODE, 0x20 / 4);
            fill(c, &mut r, NODE2, 0x20 / 4);
            put32(c, NODE + 0, VT);
            put32(c, NODE2 + 0, VT);
            set_vt_slot(
                c,
                VT,
                VT_QUERY,
                [0i16, -4, 4, 8][seed as usize % 4],
                VIRTUAL_A,
            );
            put32(
                c,
                SELF + MODOBJ_BLOCK,
                match seed % 4 {
                    0 => 0,
                    _ => BLOCK,
                },
            );
            if seed % 4 == 1 {
                put32(c, BLOCK, 0);
            } else {
                put32(c, BLOCK, NODE);
            }
            put32(c, BLOCK2, NODE2);
            let answer = match seed % 6 {
                0 => 0u64,
                1 => 1,
                2 => 0x0000_0001_0000_0002,
                3 => 0xffff_ffff_ffff_fffe,
                4 => 2,
                _ => 2 | (full64(&mut r) & 0xffff_ffff_0000_0000),
            };
            put64(c, CFG + C_VTA_RET, answer);
            put64(c, CFG + C_RELEASE_RET, full64(&mut r));
            match seed % 7 {
                1 => {
                    put32(c, CFG + C_MUT_VTA, BLOCK);
                    put32(c, CFG + C_MUT_VTA + 4, NODE2);
                }
                2 => {
                    put32(c, CFG + C_MUT_VTA, SELF + MODOBJ_BLOCK);
                    put32(c, CFG + C_MUT_VTA + 4, BLOCK2);
                }
                _ => {}
            }
            let hi = high_bits(&mut r, seed);
            c.g[A0][0] = hi | SELF as u64;
            c.g[A1][0] = hi ^ OTHER as u64;
            c.g[A2][0] = full64(&mut r);
            maybe_stale::<ModPart>(c, &mut r, SELF);
            maybe_stale::<ModifierBlock>(c, &mut r, BLOCK);
            maybe_stale::<ModifierBlock>(c, &mut r, BLOCK2);
        });
    }

    // --- ModObj_AddPositionModifierFromMatrix. -------------------------------------------------
    // Straight line: alloc(0x90, tag, flags, 0), PositionModifier_ctor_2(alloc, desc),
    // SetTransformModifier(self, ctor result); whole lanes.

    pair_void!(
        new_add_position,
        a_mod_obj_add_position_modifier_from_matrix
    );

    #[test]
    fn mod_obj_add_position_modifier_from_matrix_boundary() {
        fakes::boundary(new_add_position, 24, &|c, seed| {
            let mut r = prepare(c, seed, 0x0035_5918);
            put64(c, CFG + C_ALLOC_RET, full64(&mut r));
            put64(c, CFG + C_POS_CTOR_RET, full64(&mut r));
            put64(c, CFG + C_SET_TRANS_RET, full64(&mut r));
            let hi = high_bits(&mut r, seed);
            c.g[A0][0] = hi | SELF as u64;
            c.g[A1][0] = hi ^ OTHER as u64;
        });
    }

    // --- ModObj_AddSplineModifier. -------------------------------------------------------------
    // Straight line: alloc(0xf0, tag, flags, 0), SplineModifier_ctor(alloc, desc),
    // SetTransformModifier(self, ctor result); whole lanes.

    pair_void!(new_add_spline, a_mod_obj_add_spline_modifier);

    #[test]
    fn mod_obj_add_spline_modifier_boundary() {
        fakes::boundary(new_add_spline, 24, &|c, seed| {
            let mut r = prepare(c, seed, 0x0035_5ad0);
            put64(c, CFG + C_ALLOC_RET, full64(&mut r));
            put64(c, CFG + C_SPLINE_CTOR_RET, full64(&mut r));
            put64(c, CFG + C_SET_TRANS_RET, full64(&mut r));
            let hi = high_bits(&mut r, seed);
            c.g[A0][0] = hi | SELF as u64;
            c.g[A1][0] = hi ^ OTHER as u64;
        });
    }

    // --- ModObj_TakeParticleModifiers. ---------------------------------------------------------
    // Branches: other block null (skip); self block present and absent (CreateModifierBlock fake
    // writes block; optional mutation of other+0x1c checks it is re-read after create); both
    // block pointers passed with list at +0x10.

    pair_void!(
        new_take_particle_modifiers,
        a_mod_obj_take_particle_modifiers
    );

    #[test]
    fn mod_obj_take_particle_modifiers_boundary() {
        fakes::boundary(new_take_particle_modifiers, 48, &|c, seed| {
            let mut r = prepare(c, seed, 0x0035_6020);
            fill(c, &mut r, SELF, 0x40 / 4);
            fill(c, &mut r, OTHER, 0x40 / 4);
            fill(c, &mut r, BLOCK, 0x20 / 4);
            fill(c, &mut r, BLOCK2, 0x20 / 4);
            if seed % 4 == 0 {
                put32(c, OTHER + MODOBJ_BLOCK, 0);
            } else {
                put32(c, OTHER + MODOBJ_BLOCK, BLOCK);
            }
            if seed % 2 == 0 {
                put32(c, SELF + MODOBJ_BLOCK, BLOCK);
            } else {
                put32(c, SELF + MODOBJ_BLOCK, 0);
                put32(c, CFG + C_CREATE_BLOCK, BLOCK2);
            }
            put64(c, CFG + C_CREATE_RET, full64(&mut r));
            put64(c, CFG + C_TAKE_LIST_RET, full64(&mut r));
            if seed % 6 == 1 {
                put32(c, CFG + C_MUT_CREATE, OTHER + MODOBJ_BLOCK);
                put32(c, CFG + C_MUT_CREATE + 4, MATRIX);
            }
            let hi = high_bits(&mut r, seed);
            c.g[A0][0] = hi | SELF as u64;
            c.g[A1][0] = hi ^ OTHER as u64;
            maybe_stale::<ModPart>(c, &mut r, SELF);
            maybe_stale::<ModPart>(c, &mut r, OTHER);
        });
    }

    // --- ModObj_v48. ---------------------------------------------------------------------------
    // Branches: missing block, block without implementation (skip); active block -> get bound
    // box/radius (fake writes configured box/radius into stack buffers), SetTransformBounds
    // (box word journal), SetTransformRadius with f12 (bits journal); block reloaded before each
    // setter (mutation on some seeds).

    pair_void!(new_mod_obj_v48, a_mod_obj_v48);

    #[test]
    fn mod_obj_v48_boundary() {
        fakes::boundary(new_mod_obj_v48, 48, &|c, seed| {
            let mut r = prepare(c, seed, 0x0035_6780);
            fill(c, &mut r, SELF, 0x40 / 4);
            fill(c, &mut r, BLOCK, 0x20 / 4);
            fill(c, &mut r, BLOCK2, 0x20 / 4);
            let mode = seed % 3;
            put32(c, SELF + MODOBJ_BLOCK, if mode == 0 { 0 } else { BLOCK });
            if mode == 1 {
                put32(c, BLOCK + MODIFIER_BLOCK_IMPL, 0);
            } else if mode == 2 {
                put32(c, BLOCK + MODIFIER_BLOCK_IMPL, 1);
            }
            put32(c, BLOCK2 + MODIFIER_BLOCK_IMPL, 1);
            for i in 0..8u32 {
                put32(c, CFG + C_BOX_WORDS + 4 * i, r.next_u32());
            }
            put32(c, CFG + C_RADIUS, r.edge_f32());
            put64(c, CFG + C_BBOX_RET, full64(&mut r));
            put64(c, CFG + C_SETBOUNDS_RET, full64(&mut r));
            put64(c, CFG + C_SETRADIUS_RET, full64(&mut r));
            match seed % 5 {
                1 => {
                    put32(c, CFG + C_MUT_BBOX, SELF + MODOBJ_BLOCK);
                    put32(c, CFG + C_MUT_BBOX + 4, BLOCK2);
                }
                2 => {
                    put32(c, CFG + C_MUT_SETBOUNDS, SELF + MODOBJ_BLOCK);
                    put32(c, CFG + C_MUT_SETBOUNDS + 4, OTHER);
                }
                _ => {}
            }
            c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
            c.g[A1][0] = full64(&mut r);
            maybe_stale::<ModPart>(c, &mut r, SELF);
            maybe_stale::<ModifierBlock>(c, &mut r, BLOCK);
            maybe_stale::<ModifierBlock>(c, &mut r, BLOCK2);
        });
    }

    // --- PositionModifier_ctor_2. --------------------------------------------------------------
    // Leaf (no calls; boundary_mapped with the kernel map and no skipped ranges). No branches:
    // the vtable, the matrix at +0x50 and its last row at +0x30 (the matrix comes from the caller's
    // frame, so it never overlaps the modifier); whole self returned and VF1..VF4 published and
    // compared through VUOUT.

    fn new_position_ctor_2(c: &mut Cpu) {
        a_position_modifier_ctor_2(c);
        store_vf(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    #[test]
    fn position_modifier_ctor_2_boundary() {
        fakes::boundary_mapped(
            new_position_ctor_2,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0035_6f10);
                fill(c, &mut r, SELF, 0x120 / 4);
                fill(c, &mut r, OTHER, 0x120 / 4);
                let hi = high_bits(&mut r, seed);
                c.g[A0][0] = hi | SELF as u64;
                c.g[A1][0] = hi ^ OTHER as u64;
                maybe_stale::<PositionModifier>(c, &mut r, SELF);
            },
            fakes::kernel_map,
            &[],
        );
    }

    /// An allocation that failed: no object is made at address zero.
    #[test]
    fn a_null_position_modifier_is_not_adopted() {
        let mut c = crate::difftest::fresh();
        prepare(&mut c, 0, 0x0035_6f10);
        position_modifier_ctor_2(&mut c, 0, OTHER as u64).unwrap();
        assert_eq!(c.bus.read32(0x44), 1);
        assert!(c.live_object::<PositionModifier>(0).is_none());
    }

    // --- ModObj_AddRailModifier. ---------------------------------------------------------------
    // Branches: no block -> allocate; block with rail present (HasRail returns nonzero, including
    // high-only nonzero) -> return; block without it -> allocate. Alloc(0x90, tag, flags, 0),
    // RailModifier_ctor(alloc, desc, node) with node sign-extended loaded word, SetRailModifier.

    pair_void!(new_add_rail, a_mod_obj_add_rail_modifier_2);

    #[test]
    fn mod_obj_add_rail_modifier_boundary() {
        fakes::boundary(new_add_rail, 64, &|c, seed| {
            let mut r = prepare(c, seed, 0x0035_5e38);
            fill(c, &mut r, SELF, 0x40 / 4);
            fill(c, &mut r, OTHER, 0x40 / 4);
            fill(c, &mut r, BLOCK, 0x20 / 4);
            put32(
                c,
                SELF + MODOBJ_NODE,
                match seed % 4 {
                    0 => 0x8000_0001,
                    1 => 0xffff_fffc,
                    _ => NODE,
                },
            );
            let mode = seed % 3;
            put32(c, SELF + MODOBJ_BLOCK, if mode == 0 { 0 } else { BLOCK });
            put32(c, OTHER + RAIL_DESC_ID, r.next_u32());
            let has = match (seed / 3) % 4 {
                0 => 0u64,
                1 => 1,
                2 => 0x0000_0001_0000_0000,
                _ => full64(&mut r),
            };
            put64(c, CFG + C_HAS_RAIL_RET, has);
            put64(c, CFG + C_ALLOC_RET, full64(&mut r));
            put64(c, CFG + C_RAIL_CTOR_RET, full64(&mut r));
            put64(c, CFG + C_SET_RAIL_RET, full64(&mut r));
            let hi = high_bits(&mut r, seed);
            c.g[A0][0] = hi | SELF as u64;
            c.g[A1][0] = hi ^ OTHER as u64;
            maybe_stale::<ModPart>(c, &mut r, SELF);
        });
    }

    // --- ModObj_AddHaloModifier. ---------------------------------------------------------------
    // Straight line: alloc(0x40, tag, flags, 0), HaloModifier_ctor(alloc, desc, node),
    // LinkParticleModifier(self, ctor result); whole lanes.

    pair_void!(new_add_halo, a_mod_obj_add_halo_modifier);

    #[test]
    fn mod_obj_add_halo_modifier_boundary() {
        fakes::boundary(new_add_halo, 24, &|c, seed| {
            let mut r = prepare(c, seed, 0x0035_5eb0);
            fill(c, &mut r, SELF, 0x40 / 4);
            put32(
                c,
                SELF + MODOBJ_NODE,
                if seed % 3 == 0 { 0x8000_0001 } else { NODE },
            );
            put64(c, CFG + C_ALLOC_RET, full64(&mut r));
            put64(c, CFG + C_HALO_CTOR_RET, full64(&mut r));
            put64(c, CFG + C_LINK_RET, full64(&mut r));
            let hi = high_bits(&mut r, seed);
            c.g[A0][0] = hi | SELF as u64;
            c.g[A1][0] = hi ^ OTHER as u64;
        });
    }
}
