//! `movenode_4` (object), native (`docs/plans/single-loop.md`, cluster n22, list
//! `list-n22-object-movenode-4`): the move-node render entry, the magnet collision initializer and
//! the small modifier/particle-manager accessors and constructors.
//!
//! Move nodes, streams and vtables stay in guest RAM at their real layouts and are reached
//! through the named offsets below; the shared words of a `ModObj` and its modifier block are
//! typed (`mod_state`). Calls into code that is still register-level stay
//! `call_full` calls by address with whole 64-bit argument lanes (same-unit calls included), so
//! the call logs match the generated bodies'. The v-table delta is sign-extended and added in the
//! low 32 bits at every virtual call.
//!
//! Floats: no float arithmetic is performed here. The UV-scroll matrix of `ModObj_v05` is produced
//! by the installed typed owner `railmodifier_4::uv_scroll_modifier_get_matrix` (its PS2 float ops
//! live there); this unit only copies raw words into `f12` (render fade) and the magnet vectors.
//!
//! Rule 4 bridges (typed-owned stack scratch, written by typed code and lent read-only to one
//! legacy call each):
//! - `ModObj_v05` passes a `0x40`-byte matrix buffer (frame base, same `0x90` frame as the old body)
//!   filled by `railmodifier_4::uv_scroll_modifier_get_matrix` to the GrMan draw slot (`+0x2f8`).
//!   Because the old body obtained it through a guest call, the boundary drops the now-internal
//!   trace records for `UVScrollModifier_GetMatrix` (0x0035_fc20) and its `Math_SinCos` callee
//!   (0x0031_be50).
//! - `MagnetModifier_v21` fills the two 16-byte vector slots at `frame+0` / `frame+0x10` from the
//!   corners of the modifier's box (`this+0x20`, read typed) and lends them to the single
//!   collision-object virtual call.
//!
//! Typed state (area `ob`, list O4-1): `PositionModifier_ctor_3` and `AvaSplineModifier_ctor_2`
//! adopt the box (`+0x10`, `obj_node::BoundBox`) once their stream read has filled it.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, FPU scratch
//! registers (`f0`..`f5` of `MagnetModifier_v21`, `f0` of the field copy), VU0 register leftovers of
//! the old generated `UVScrollModifier_GetMatrix` (its installed typed owner does not publish
//! them), stale argument registers for callees that ignore them and incidental `v0` leftovers on
//! early/skip paths of void functions. Kernel services: none. No function is held out of `TYPED`.

use crate::abi::{arg64, ret};
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::multiparticle_state::{MultiParticleMan, slot_index};
use crate::ps2f::{Vec4, VuF32, vu0_scratch};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::obj_node::{
    MAGNET_BOX_AT, MODIFIER_BOX_AT, adopt_box, node_instance, read_box,
};
use ssx3_game_base::world::{current_cache, instance_loaded};
use ssx3_game_intersect::mod_state::{ModPart, block_of, tex_flip_of, uv_scroll_of};
use ssx3_game_intersect::transform_modifiers::{
    AvaSplineModifier, MagnetModifier, PositionModifier,
};

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const MEM_MAN_ALLOC: u32 = 0x0031_7d70;
const MULTI_SPLINE_MODIFIER_CTOR: u32 = 0x0035_9f88;
const MOD_OBJ_SET_TRANSFORM_MODIFIER: u32 = 0x0035_54b0;
const MULTI_PARTICLE_ADD_INSTANCE: u32 = 0x0035_81b8;
const MULTI_PARTICLE_REMOVE_INSTANCE: u32 = 0x0035_81f0;
const WORLD_GET_AVALANCHE_MATRIX: u32 = 0x002d_1cf0;

// --- Object / move-node / modifier layout. -----------------------------------------------------

const OBJ_VTABLE: u32 = 0x0c;
#[cfg(test)]
const OBJ_INSTANCE: u32 = 0x18;
const OBJ_LIGHT: u32 = 0x94;
const OBJ_V41_SLOT: u32 = 0x148;

const GRMAN_GP: u32 = 0x2a90;
const GFX_CAMERA_VT: u32 = 0x10d8;
const GFX_DRAW_SLOT: u32 = 0x2f8;

const IDENTITY_MATRIX: u32 = 0x004f_f1a0;
const POSITION_MODIFIER_VTABLE: u32 = 0x0048_f5f0;
const AVA_SPLINE_MODIFIER_VTABLE: u32 = 0x0048_f338;

const STREAM_GETTER_SLOT: u32 = 0x18;
const STREAM_WRITE_SLOT: u32 = 0x10;
const STREAM_WRITE_SIZE: u32 = 0x40;
const AVA_WRITE_SIZE: u32 = 0x30;
const AVA_DATA_FIELD: u32 = 0x40;
const POSITION_COPY_SRC: u32 = 0x10;
const POSITION_MATRIX: u32 = 0x50;

const MULTI_SPLINE_SIZE: u64 = 0x58;
const MULTI_SPLINE_TAG: u64 = 0x0048_e9e8;
const ALLOC_FLAGS: u64 = 0x2000_0000;

// MagnetModifier_intersect layout and constant quad.
const MAGNET_OBJ_VTABLE: u32 = 0x50;
const COLLISION_SLOT: u32 = 0x38;
const CONTACT_SIZE: u32 = 0x80;
const CONTACT_ROW0: u32 = 0x20;
const CONTACT_ROW1: u32 = 0x30;
const CONTACT_STATE: u32 = 0x44;
const CONTACT_48: u32 = 0x48;
const CONTACT_4C: u32 = 0x4c;
const CONTACT_50: u32 = 0x50;
const CONTACT_54: u32 = 0x54;
const CONTACT_58: u32 = 0x58;
const CONTACT_5C: u32 = 0x5c;
const CONTACT_60: u32 = 0x60;
const CONTACT_64: u32 = 0x64;
const CONTACT_68: u32 = 0x68;
const CONTACT_6C: u32 = 0x6c;
const CONTACT_70: u32 = 0x70;
const CONTACT_QUAD: u32 = 0x004f_f120;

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

/// Run `f` in a scratch frame of `bytes` bytes below `sp`; restored on normal completion.
fn with_frame<T>(c: &mut Cpu, bytes: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let old = c.g[SP][0];
    let base = (old as u32).wrapping_sub(bytes);
    c.g[SP][0] = sx(base);
    let r = f(c, base);
    if r.is_ok() {
        c.g[SP][0] = old;
    }
    r
}

/// A virtual slot `{ i16 delta; i16; u32 fn }` at `vt + off` as the low 32 bits of the signed
/// delta and the target.
#[inline]
fn slot(c: &mut Cpu, vt: u32, off: u32) -> (u32, u32) {
    (
        c.lh(vt.wrapping_add(off)) as u32,
        c.lw(vt.wrapping_add(off + 4)) as u32,
    )
}

fn publish_vf_quad(c: &mut Cpu, reg: usize, q: u128) {
    vu0_scratch::set_vf(
        c,
        reg,
        0b1111,
        Vec4 {
            x: VuF32(q as u32),
            y: VuF32((q >> 32) as u32),
            z: VuF32((q >> 64) as u32),
            w: VuF32((q >> 96) as u32),
        },
    );
}

// --- ModObj_v05 (0x00356608). ------------------------------------------------------------------

/// `void cMoveNode::renderModel(cMoveNode* self, const t4Matrix* animMats, int flags)`
/// (0x00356608): if the object's visibility group is on (group 0xff, or cache group type 6 with
/// slot state 3), draw the model through the graphics manager (camera vtable slot 95/0x2f8)
/// with the rotation modifier's UV-scroll matrix (`flags |= 2`) and the light modifier's light
/// (`light+0x24`), else the object's own light (`object+0x94`). The UV matrix is produced by the
/// installed typed `UVScrollModifier_GetMatrix` and lent to the draw call.
pub fn mod_obj_v05(c: &mut Cpu, this_full: u64, anim_mats_full: u64, flags_full: u64) -> R<()> {
    let this = this_full as u32;
    let gp = c.g[GP][0] as u32;
    let obj = sx(node_instance(c, this));
    let cache = current_cache(c);
    let visible = instance_loaded(c, cache, obj as u32);
    if !visible {
        return Ok(());
    }
    with_frame(c, 0x90, |c, _frame| {
        let mods = block_of(c, this);
        let grman = c.lw(gp.wrapping_add(GRMAN_GP));
        let mut flags = flags_full;
        let mut uv_matrix: u64 = 0;
        // Rotation modifier: its UV matrix on the stack.
        let rot = match mods {
            0 => 0,
            mods => uv_scroll_of(c, mods as u32),
        };
        if rot != 0 {
            let m_ptr = c.g[SP][0];
            uv_matrix = crate::railmodifier_4::uv_scroll_modifier_get_matrix(c, rot as u32, m_ptr);
            flags |= 2;
        }
        // Light: the light modifier's (`+0x24` of it) or the object's own.
        let mods = block_of(c, this);
        let light_ptr = match mods {
            0 => 0,
            mods => tex_flip_of(c, mods as u32),
        };
        let light = if light_ptr != 0 {
            sx((light_ptr as u32).wrapping_add(0x24))
        } else {
            let obj = sx(node_instance(c, this));
            c.lw((obj as u32).wrapping_add(OBJ_LIGHT))
        };
        let vt = c.lw((grman as u32).wrapping_add(GFX_CAMERA_VT));
        let (delta, func) = slot(c, vt as u32, GFX_DRAW_SLOT);
        let fade = c.read_object(this, |o: &ModPart| o.alpha.to_bits());
        let obj = sx(node_instance(c, this));
        let receiver = sx((grman as u32).wrapping_add(delta));
        c.f[12] = fade;
        call_full(
            c,
            func,
            [
                receiver,
                obj,
                light,
                sx(IDENTITY_MATRIX),
                anim_mats_full,
                uv_matrix,
                flags,
                0,
            ],
        )?;
        Ok(())
    })
}

// --- MagnetModifier_v21 (0x00357538). ----------------------------------------------------------

/// `int cMagnetModifier::intersect(this, obj, contacts, ctx, flags)` (0x00357538): when
/// `flags & 1`, copy the corners of the modifier's box (`this+0x20`, a typed `BoundBox`) to the stack
/// and ask `obj`'s collision object (vtable at `obj+0x50`, slot at `+0x38`) for contacts. Every
/// `0x80`-byte contact is then initialised from the `.rodata` quad at `0x4ff120`, state 1 and the
/// modifier value at `this+0xa0` in `+0x50`. Returns the collision call's whole `v0`.
pub fn magnet_modifier_v21(
    c: &mut Cpu,
    this_full: u64,
    obj_full: u64,
    contacts_full: u64,
    ctx_full: u64,
    flags_full: u64,
) -> R<u64> {
    if (flags_full & 1) == 0 {
        return Ok(0);
    }
    let this = this_full as u32;
    let obj = obj_full as u32;
    let vt = c.lw(obj.wrapping_add(MAGNET_OBJ_VTABLE)) as u32;
    let (delta, target) = slot(c, vt, COLLISION_SLOT);
    let receiver = sx(obj.wrapping_add(delta));
    with_frame(c, 0x50, |c, frame| {
        // The box's corners (`+0x20`, the typed `tBoundBox`), x, y and z of each.
        let words = read_box(c, this.wrapping_add(MAGNET_BOX_AT), |b| {
            let w = |v: &[f32; 4], i: usize| v[i].to_bits();
            [
                w(&b.min, 0),
                w(&b.min, 1),
                w(&b.min, 2),
                w(&b.max, 0),
                w(&b.max, 1),
                w(&b.max, 2),
            ]
        });
        for (i, word) in words.iter().enumerate() {
            let dst = if i < 3 {
                frame.wrapping_add(4 * i as u32)
            } else {
                frame.wrapping_add(0x10).wrapping_add(4 * (i - 3) as u32)
            };
            c.bus.write32(dst, *word);
        }
        let returned = call_full(
            c,
            target,
            [
                receiver,
                c.g[SP][0],
                sx(frame.wrapping_add(0x10)),
                contacts_full,
                ctx_full,
                0,
                0,
                0,
            ],
        )?;
        if (returned as i64) <= 0 {
            return Ok(returned);
        }
        let mut remaining = returned;
        let mut contact = contacts_full as u32;
        loop {
            c.sw(contact.wrapping_add(CONTACT_50), 0);
            remaining = sx((remaining as u32).wrapping_sub(1));
            c.sw(contact.wrapping_add(CONTACT_5C), 0xffff_ffff);
            c.sw(contact.wrapping_add(CONTACT_STATE), 2);
            c.sw(contact.wrapping_add(CONTACT_54), 0);
            c.sw(contact.wrapping_add(CONTACT_58), 0);
            c.sw(contact.wrapping_add(CONTACT_60), 0xffff_ffff);
            c.sw(contact.wrapping_add(CONTACT_64), 0xffff_ffff);
            c.sw(contact.wrapping_add(CONTACT_4C), 0xffff_ffff);
            let q = c.bus.read128(CONTACT_QUAD);
            c.bus.write128(contact.wrapping_add(CONTACT_ROW0), q);
            let q = c.bus.read128(CONTACT_QUAD);
            c.sw(contact.wrapping_add(CONTACT_68), 0);
            c.bus.write128(contact.wrapping_add(CONTACT_ROW1), q);
            c.sw(contact.wrapping_add(CONTACT_6C), 0);
            c.sw(contact.wrapping_add(CONTACT_70), 0);
            c.sw(contact.wrapping_add(CONTACT_STATE), 1);
            let instance = c.read_object(this, |m: &MagnetModifier| sx(m.instance));
            c.sw(contact.wrapping_add(CONTACT_5C), 0);
            c.sw(contact.wrapping_add(CONTACT_50), instance);
            c.sw(contact.wrapping_add(CONTACT_48), 0);
            let q = c.bus.read128(CONTACT_QUAD);
            c.bus.write128(contact.wrapping_add(CONTACT_ROW0), q);
            let q = c.bus.read128(CONTACT_QUAD);
            c.bus.write128(contact.wrapping_add(CONTACT_ROW1), q);
            if remaining == 0 {
                break;
            }
            contact = contact.wrapping_add(CONTACT_SIZE);
        }
        Ok(returned)
    })
}

// --- ModObj_AddMultiSplineModifier (0x00355b30). ------------------------------------------------

/// `void ModObj_AddMultiSplineModifier(cMoveNode* self, void* desc)` (0x00355b30): allocate a
/// 0x58-byte MultiSplineModifier, construct it from `desc` and `self+0x18`, and install it as the
/// node's transform modifier.
pub fn mod_obj_add_multi_spline_modifier(c: &mut Cpu, this_full: u64, desc_full: u64) -> R<()> {
    let alloc = call_full(
        c,
        MEM_MAN_ALLOC,
        [
            MULTI_SPLINE_SIZE,
            MULTI_SPLINE_TAG,
            ALLOC_FLAGS,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;
    let instance = sx(node_instance(c, this_full as u32));
    let modifier = call_full(
        c,
        MULTI_SPLINE_MODIFIER_CTOR,
        [alloc, desc_full, instance, 0, 0, 0, 0, 0],
    )?;
    call_full(
        c,
        MOD_OBJ_SET_TRANSFORM_MODIFIER,
        [this_full, modifier, 0, 0, 0, 0, 0, 0],
    )?;
    Ok(())
}

// --- MultiParticleMan_AddInstance / RemoveInstance (0x00357ae8 / 0x00357b10). ------------------

const MULTI_PARTICLE_MAN_ADD_INSTANCE: u32 = 0x0035_7ae8;
const MULTI_PARTICLE_MAN_REMOVE_INSTANCE: u32 = 0x0035_7b10;

/// `void MultiParticleMan_AddInstance(self, idx, arg)` (0x00357ae8): forward to
/// `MultiParticle_AddInstance(self->particles[idx], arg)`.
pub fn multi_particle_man_add_instance(
    c: &mut Cpu,
    this_full: u64,
    index_full: u64,
    arg_full: u64,
) -> R<()> {
    let index = slot_index(c, MULTI_PARTICLE_MAN_ADD_INSTANCE, index_full as u32)?;
    let slot = c.read_object::<MultiParticleMan, _>(this_full as u32, |m| m.slots[index]);
    call_full(
        c,
        MULTI_PARTICLE_ADD_INSTANCE,
        [sx(slot), arg_full, 0, 0, 0, 0, 0, 0],
    )?;
    Ok(())
}

/// `void MultiParticleMan_RemoveInstance(self, idx, key)` (0x00357b10): forward to
/// `MultiParticle_RemoveInstance(self->particles[idx], key)`.
pub fn multi_particle_man_remove_instance(
    c: &mut Cpu,
    this_full: u64,
    index_full: u64,
    key_full: u64,
) -> R<()> {
    let index = slot_index(c, MULTI_PARTICLE_MAN_REMOVE_INSTANCE, index_full as u32)?;
    let slot = c.read_object::<MultiParticleMan, _>(this_full as u32, |m| m.slots[index]);
    call_full(
        c,
        MULTI_PARTICLE_REMOVE_INSTANCE,
        [sx(slot), key_full, 0, 0, 0, 0, 0, 0],
    )?;
    Ok(())
}

// --- ModObj_SetField24FromArg (0x00355878). ----------------------------------------------------

/// `void ModObj_SetField24FromArg(ModObj* self, const Vec* v)` (0x00355878): copy the float at
/// `v+4` to `self+0x24` (leaving it in `f0` as the old `lwc1`/`swc1` pair did).
pub fn mod_obj_set_field24_from_arg(c: &mut Cpu, this_full: u64, src_full: u64) {
    let value = c.bus.read32((src_full as u32).wrapping_add(4));
    c.f[0] = value;
    c.with_view(this_full as u32, |o: &mut ModPart| {
        o.alpha = f32::from_bits(value)
    });
}

// --- ModObj_CallV41WithArg (0x00355888). -------------------------------------------------------

/// `void ModObj_CallV41WithArg(ModObj* self, const Vec* v)` (0x00355888): call the virtual slot
/// 41 (`+0x148` delta, `+0x14c` fn) of the vtable at `self+0xc` with `this = self + delta` and
/// `f12 = *(v+4)`.
pub fn mod_obj_call_v41_with_arg(c: &mut Cpu, this_full: u64, arg_full: u64) -> R<()> {
    let this = this_full as u32;
    let arg = arg_full as u32;
    let vt = c.lw(this.wrapping_add(OBJ_VTABLE)) as u32;
    let f12 = c.bus.read32(arg.wrapping_add(4));
    let (delta, target) = slot(c, vt, OBJ_V41_SLOT);
    c.f[12] = f12;
    let receiver = sx(this.wrapping_add(delta));
    call_full(c, target, [receiver, 0, 0, 0, 0, 0, 0, 0])?;
    Ok(())
}

// --- PositionModifier_ctor_3 (0x00356f68). -----------------------------------------------------

/// `PositionModifier* PositionModifier_ctor_3(self, stream)` (0x00356f68): install the position
/// vtable, ask `stream` (slot 2: delta `+0x10`, fn `+0x14`) to read 0x40 bytes into `self+0x10`,
/// adopt the box it read (`+0x10`, a `BoundBox`), copy the identity matrix at `0x4ff1a0` to `self+0x50` (publishing VF1..VF4) and set
/// `self+0x44 = 1`; returns the whole incoming `self`.
pub fn position_modifier_ctor_3(c: &mut Cpu, this_full: u64, stream_full: u64) -> R<u64> {
    let this = this_full as u32;
    let stream = stream_full as u32;
    c.release_object(this);
    c.bus.write32(this, POSITION_MODIFIER_VTABLE);
    let vt = c.lw(stream) as u32;
    let (delta, target) = slot(c, vt, STREAM_WRITE_SLOT);
    let receiver = sx(stream.wrapping_add(delta));
    let dst = sx(this.wrapping_add(POSITION_COPY_SRC));
    call_full(
        c,
        target,
        [receiver, dst, STREAM_WRITE_SIZE as u64, 0, 0, 0, 0, 0],
    )?;
    // The stream wrote the box (`+0x10`): typed from here on (none for a null `self`).
    if this != 0 {
        adopt_box(c, this.wrapping_add(MODIFIER_BOX_AT));
    }
    let mut quads = [0u128; 4];
    for (i, q) in quads.iter_mut().enumerate() {
        *q = c.bus.read128(IDENTITY_MATRIX.wrapping_add(0x10 * i as u32));
    }
    for (i, q) in quads.into_iter().enumerate() {
        c.bus.write128(
            this.wrapping_add(POSITION_MATRIX)
                .wrapping_add(0x10 * i as u32),
            q,
        );
        publish_vf_quad(c, 1 + i, q);
    }
    c.with_view(this, |m: &mut PositionModifier| m.changed = 1);
    Ok(this_full)
}

// --- AvaSplineModifier_ctor_2 (0x00357798). ----------------------------------------------------

/// `AvaSplineModifier* AvaSplineModifier_ctor_2(self, stream)` (0x00357798): install the
/// avalanche-spline vtable, call the stream getter (slot 3: delta `+0x18`, fn `+0x1c`) and store
/// its low word at `self+0x80`, reload the stream vtable and have slot 2 fill 0x30 bytes at
/// `self+0x10` (the box and the radius), adopt the box (`+0x10`, a `BoundBox`), then call `World_GetAvalancheMatrix(*(self+0x80), self+0x40)`; returns the whole
/// incoming `self`.
pub fn ava_spline_modifier_ctor_2_2(c: &mut Cpu, this_full: u64, stream_full: u64) -> R<u64> {
    let this = this_full as u32;
    let stream = stream_full as u32;
    let data = sx(this.wrapping_add(POSITION_COPY_SRC));
    c.release_object(this);
    c.bus.write32(this, AVA_SPLINE_MODIFIER_VTABLE);
    let vt = c.lw(stream) as u32;
    let (delta, target) = slot(c, vt, STREAM_GETTER_SLOT);
    let receiver = sx(stream.wrapping_add(delta));
    let instance = call_full(c, target, [receiver, 0, 0, 0, 0, 0, 0, 0])?;
    c.with_view(this, |m: &mut AvaSplineModifier| {
        m.instance = instance as u32
    });
    let vt = c.lw(stream) as u32;
    let (delta, target) = slot(c, vt, STREAM_WRITE_SLOT);
    let receiver = sx(stream.wrapping_add(delta));
    call_full(
        c,
        target,
        [receiver, data, AVA_WRITE_SIZE as u64, 0, 0, 0, 0, 0],
    )?;
    // The stream wrote the box (`+0x10`): typed from here on (none for a null `self`).
    if this != 0 {
        adopt_box(c, this.wrapping_add(MODIFIER_BOX_AT));
    }
    let instance = c.read_object(this, |m: &AvaSplineModifier| sx(m.instance));
    let out = sx(this.wrapping_add(AVA_DATA_FIELD));
    call_full(
        c,
        WORLD_GET_AVALANCHE_MATRIX,
        [instance, out, 0, 0, 0, 0, 0, 0],
    )?;
    Ok(this_full)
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

fn a_mod_obj_v05(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = mod_obj_v05(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_void(c, ra, r);
}

fn a_magnet_modifier_v21(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = magnet_modifier_v21(
        c,
        arg64(c, 0),
        arg64(c, 1),
        arg64(c, 2),
        arg64(c, 3),
        arg64(c, 4),
    );
    done_u64(c, ra, r);
}

fn a_mod_obj_add_multi_spline_modifier(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = mod_obj_add_multi_spline_modifier(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_multi_particle_man_add_instance(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = multi_particle_man_add_instance(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_void(c, ra, r);
}

fn a_multi_particle_man_remove_instance(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = multi_particle_man_remove_instance(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_void(c, ra, r);
}

fn a_mod_obj_set_field24_from_arg(c: &mut Cpu) {
    mod_obj_set_field24_from_arg(c, arg64(c, 0), arg64(c, 1));
    ret(c);
}

fn a_mod_obj_call_v41_with_arg(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = mod_obj_call_v41_with_arg(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_position_modifier_ctor_3(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = position_modifier_ctor_3(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_ava_spline_modifier_ctor_2_2(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ava_spline_modifier_ctor_2_2(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0035_6608, a_mod_obj_v05, "ModObj_v05"),
    (0x0035_7538, a_magnet_modifier_v21, "MagnetModifier_v21"),
    (
        0x0035_5b30,
        a_mod_obj_add_multi_spline_modifier,
        "ModObj_AddMultiSplineModifier",
    ),
    (
        0x0035_7ae8,
        a_multi_particle_man_add_instance,
        "MultiParticleMan_AddInstance",
    ),
    (
        0x0035_7b10,
        a_multi_particle_man_remove_instance,
        "MultiParticleMan_RemoveInstance",
    ),
    (
        0x0035_5878,
        a_mod_obj_set_field24_from_arg,
        "ModObj_SetField24FromArg",
    ),
    (
        0x0035_5888,
        a_mod_obj_call_v41_with_arg,
        "ModObj_CallV41WithArg",
    ),
    (
        0x0035_6f68,
        a_position_modifier_ctor_3,
        "PositionModifier_ctor_3",
    ),
    (
        0x0035_7798,
        a_ava_spline_modifier_ctor_2_2,
        "AvaSplineModifier_ctor_2",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, Map, fall_back, hook, prev_cell};
    use crate::difftest::hold_live;
    use crate::difftest::{DATA, GAME_GP, Rng, adopt_stale, fill};
    use crate::difftest::{maybe_stale, store32};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, GP, RA, T0, T1, T2, V0};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_game_base::world::World;
    use ssx3_game_intersect::mod_state::ModifierBlock;

    const OBJ_VIS_GROUP: u32 = 0x7d;
    const OBJ_VIS_SLOT: u32 = 0x7e;
    const CACHE_GROUP_LAYER_MODE: u32 = 0x24;
    const CACHE_PASS_MODE: u32 = 0x3f0;
    const WORLD_GP: u32 = 0x16c8;

    /// The typed words as the guest lays them out.
    const OBJ_MODIFIERS: u32 = 0x1c;
    const MOD_ROT_UV: u32 = 0x04;
    const MOD_LIGHT: u32 = 0x08;
    const POSITION_FLAG: u32 = 0x44;
    const AVA_INSTANCE: u32 = 0x80;
    const MAGNET_INSTANCE: u32 = 0xa0;

    /// This module's gate word and magic (`target/gate/native/n22/gates.tsv` row `movenode_4`).
    const GATE: u32 = DATA + 0x2cf0;
    const MAGIC: u32 = 0x5e22_0020;

    // This module's fixture range: DATA + 0x5c_0000 .. DATA + 0x5d_0000.
    const F: u32 = DATA + 0x5c_0000;
    const CFG: u32 = F;
    const RESULT: u32 = F + 0x100;
    const VUOUT: u32 = F + 0x200;
    const JOURNAL: u32 = F + 0x1000;

    // Config words.
    const CFG_ALLOC_RET: u32 = 0x08;
    const CFG_CTOR_RET: u32 = 0x10;
    const CFG_SET_TRANS_RET: u32 = 0x18;
    const CFG_MP_ADD_RET: u32 = 0x20;
    const CFG_MP_REMOVE_RET: u32 = 0x28;
    const CFG_AVA_MATRIX_RET: u32 = 0x30;
    const CFG_MAGNET_RET: u32 = 0x38;
    const CFG_STREAM_RET: u32 = 0x40;
    const CFG_AVA_GET_RET: u32 = 0x48;
    const CFG_V41_RET: u32 = 0x50;
    const CFG_DRAW_RET: u32 = 0x58;
    const CFG_MUT1_ADDR: u32 = 0x60;
    const CFG_MUT1_VAL: u32 = 0x64;
    const CFG_MUT2_ADDR: u32 = 0x68;
    const CFG_MUT2_VAL: u32 = 0x6c;
    const CFG_UNWIND: u32 = 0x70;

    const STREAM_OBJ_FIELD: u32 = 0x00;

    // Fixture objects.
    const SELF: u32 = F + 0x3000;
    const OTHER: u32 = F + 0x3400;
    const OBJ: u32 = F + 0x3800;
    const MODS: u32 = F + 0x3c00;
    const WORLD: u32 = F + 0x4000;
    const CACHE: u32 = F + 0x4400;
    const UVMOD: u32 = F + 0x4c00;
    const LIGHT: u32 = F + 0x5000;
    const STREAM: u32 = F + 0x5400;
    const STREAM_VT: u32 = F + 0x5800;
    const STREAM_VT2: u32 = F + 0x5900;
    const SUB: u32 = F + 0x5c00;
    const MAGNET_OBJ: u32 = F + 0x6000;
    const MAGNET_VT: u32 = F + 0x6400;
    const MP_SLOTS: u32 = F + 0x6800;
    const CONTACTS: u32 = F + 0x7000;
    const DESC: u32 = F + 0x7800;
    const GRMAN: u32 = F + 0x8000;
    const GRMAN_VT: u32 = F + 0x8400;

    // Synthetic miss targets (in the fixture data range; not game functions).
    const T_STREAM: u32 = F + 0x9000;
    const T_AVA_GET: u32 = F + 0x9010;
    const T_AVA_WRITE: u32 = F + 0x9020;
    const T_MAGNET: u32 = F + 0x9030;
    const T_V41: u32 = F + 0x9040;
    const T_DRAW: u32 = F + 0x9050;

    // Journal slots (0x40 bytes each) and extra regions.
    const J_ALLOC: u32 = 0;
    const J_CTOR: u32 = 1;
    const J_SET_TRANS: u32 = 2;
    const J_MP_ADD: u32 = 3;
    const J_MP_REMOVE: u32 = 4;
    const J_AVA_MATRIX: u32 = 5;
    const J_STREAM: u32 = 6;
    const J_AVA_GET: u32 = 7;
    const J_AVA_WRITE: u32 = 8;
    const J_MAGNET: u32 = 9;
    const J_DRAW: u32 = 10;
    const J_MAGNET_VEC1: u32 = JOURNAL + 0x400;
    const J_MAGNET_VEC2: u32 = JOURNAL + 0x410;
    const J_DRAW_MATRIX: u32 = JOURNAL + 0x500;

    const UNWIND_STREAM: u32 = 1 << 0;
    const UNWIND_AVA_GET: u32 = 1 << 1;
    const UNWIND_AVA_WRITE: u32 = 1 << 2;
    const UNWIND_MAGNET: u32 = 1 << 3;
    const UNWIND_V41: u32 = 1 << 4;
    const UNWIND_DRAW: u32 = 1 << 5;
    const UNWIND_ALLOC: u32 = 1 << 6;
    const UNWIND_CTOR: u32 = 1 << 7;
    const UNWIND_SET_TRANS: u32 = 1 << 8;
    const UNWIND_MP_ADD: u32 = 1 << 9;
    const UNWIND_MP_REMOVE: u32 = 1 << 10;
    const UNWIND_AVA_MATRIX: u32 = 1 << 11;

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

    fn delta_i16(seed: u32, r: &mut Rng) -> i16 {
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
        put16(c, vt.wrapping_add(off), delta as u16);
        put32(c, vt.wrapping_add(off + 4), target);
    }

    fn journal(c: &mut Cpu, slot: u32, idx: u32, v: u64) {
        c.bus.write64(JOURNAL + slot * 0x40 + idx * 8, v);
    }

    fn copy_bytes(c: &mut Cpu, dst: u32, src: u32, len: u32) {
        for i in 0..len {
            let b = c.bus.read8(src.wrapping_add(i));
            c.bus.write8(dst.wrapping_add(i), b);
        }
    }

    fn mutate(c: &mut Cpu, addr_off: u32, val_off: u32) {
        let addr = c.bus.read32(CFG + addr_off);
        if addr != 0 {
            let val = c.bus.read32(CFG + val_off);
            store32(c, addr, val);
        }
    }

    fn store_vf(c: &mut Cpu) {
        for r in 1..=4u32 {
            let v = c.bus.plat.vf(r as usize);
            for l in 0..4u32 {
                put32(c, VUOUT + 0x10 * r + 4 * l, v[l as usize]);
            }
        }
    }

    fn finish_hook(c: &mut Cpu, ret_off: u32, unwind: bool) {
        if unwind {
            c.pc = 0xdead_0000;
        } else {
            c.g[V0][0] = c.bus.read64(CFG + ret_off);
            c.pc = c.g[RA][0] as u32;
        }
    }

    fn fake_return(c: &mut Cpu, ret_off: u32, unwind_bit: u32) {
        if c.bus.read32(CFG + CFG_UNWIND) & unwind_bit != 0 {
            c.pc = 0xdead_0000;
        } else {
            c.g[V0][0] = c.bus.read64(CFG + ret_off);
            c.pc = c.g[RA][0] as u32;
        }
    }

    /// The block of the modifier is the stream's from the first call on: no part of it may be live.
    fn block_is_released(c: &mut Cpu) {
        assert!(
            c.live_object::<PositionModifier>(SELF).is_none()
                && c.live_object::<AvaSplineModifier>(SELF).is_none(),
            "the block belongs to the stream now"
        );
    }

    /// The stream writes `a2` bytes to `a1`.
    fn stream_fills(c: &mut Cpu) {
        let (to, len) = (c.g[A1][0] as u32, c.g[A2][0] as u32);
        for off in (0..len).step_by(4) {
            put32(c, to + off, 0x5eed_0000 + off);
        }
    }

    // --- Virtual miss dispatcher. -------------------------------------------------------------

    fn miss_dispatch(c: &mut Cpu, target: u32) {
        if matches!(target, T_STREAM | T_AVA_GET | T_AVA_WRITE) {
            block_is_released(c);
        }
        if matches!(target, T_STREAM | T_AVA_WRITE) {
            stream_fills(c);
        }
        fakes::fake_call(c, target);
        let unwind = c.bus.read32(CFG + CFG_UNWIND);
        match target {
            T_STREAM => {
                journal(c, J_STREAM, 0, c.g[A0][0]);
                journal(c, J_STREAM, 1, c.g[A1][0]);
                journal(c, J_STREAM, 2, c.g[A2][0]);
                mutate(c, CFG_MUT1_ADDR, CFG_MUT1_VAL);
                finish_hook(c, CFG_STREAM_RET, unwind & UNWIND_STREAM != 0);
            }
            T_AVA_GET => {
                journal(c, J_AVA_GET, 0, c.g[A0][0]);
                mutate(c, CFG_MUT1_ADDR, CFG_MUT1_VAL);
                finish_hook(c, CFG_AVA_GET_RET, unwind & UNWIND_AVA_GET != 0);
            }
            T_AVA_WRITE => {
                journal(c, J_AVA_WRITE, 0, c.g[A0][0]);
                journal(c, J_AVA_WRITE, 1, c.g[A1][0]);
                journal(c, J_AVA_WRITE, 2, c.g[A2][0]);
                mutate(c, CFG_MUT2_ADDR, CFG_MUT2_VAL);
                finish_hook(c, CFG_STREAM_RET, unwind & UNWIND_AVA_WRITE != 0);
            }
            T_MAGNET => {
                journal(c, J_MAGNET, 0, c.g[T0][0]);
                journal(c, J_MAGNET, 1, c.g[A3][0]);
                copy_bytes(c, J_MAGNET_VEC1, c.g[A1][0] as u32, 0x0c);
                copy_bytes(c, J_MAGNET_VEC2, c.g[A2][0] as u32, 0x0c);
                mutate(c, CFG_MUT1_ADDR, CFG_MUT1_VAL);
                finish_hook(c, CFG_MAGNET_RET, unwind & UNWIND_MAGNET != 0);
            }
            T_V41 => {
                mutate(c, CFG_MUT1_ADDR, CFG_MUT1_VAL);
                finish_hook(c, CFG_V41_RET, unwind & UNWIND_V41 != 0);
            }
            T_DRAW => {
                let t0 = c.g[T0][0];
                let t1 = c.g[T1][0];
                let t2 = c.g[T2][0];
                journal(c, J_DRAW, 0, t0);
                journal(c, J_DRAW, 1, t1);
                journal(c, J_DRAW, 2, t2);
                if t1 != 0 {
                    copy_bytes(c, J_DRAW_MATRIX, t1 as u32, 0x40);
                }
                mutate(c, CFG_MUT1_ADDR, CFG_MUT1_VAL);
                finish_hook(c, CFG_DRAW_RET, unwind & UNWIND_DRAW != 0);
            }
            _ => {}
        }
    }

    // --- Gated fake callees. ------------------------------------------------------------------

    macro_rules! gated_fake {
        ($name:ident $shard:ident $slot:ident $gen:ident |$c:ident| $body:block) => {
            fn $name($c: &mut Cpu) {
                if $c.bus.read32(GATE) != MAGIC {
                    return fall_back($c, prev_cell($name), ssx3_ee::$shard::$gen);
                }
                $body
            }
        };
    }

    gated_fake!(fake_alloc s10 OVERRIDE_00317D70 f_00317d70__generated |c| {
        journal(c, J_ALLOC, 0, c.g[A0][0]);
        journal(c, J_ALLOC, 1, c.g[A1][0]);
        journal(c, J_ALLOC, 2, c.g[A2][0]);
        journal(c, J_ALLOC, 3, c.g[A3][0]);
        fake_return(c, CFG_ALLOC_RET, UNWIND_ALLOC);
    });

    gated_fake!(fake_multispline_ctor s11 OVERRIDE_00359F88 f_00359f88__generated |c| {
        journal(c, J_CTOR, 0, c.g[A0][0]);
        journal(c, J_CTOR, 1, c.g[A1][0]);
        journal(c, J_CTOR, 2, c.g[A2][0]);
        fake_return(c, CFG_CTOR_RET, UNWIND_CTOR);
    });

    gated_fake!(fake_set_transform s11 OVERRIDE_003554B0 f_003554b0__generated |c| {
        journal(c, J_SET_TRANS, 0, c.g[A0][0]);
        journal(c, J_SET_TRANS, 1, c.g[A1][0]);
        fake_return(c, CFG_SET_TRANS_RET, UNWIND_SET_TRANS);
    });

    gated_fake!(fake_mp_add s11 OVERRIDE_003581B8 f_003581b8__generated |c| {
        journal(c, J_MP_ADD, 0, c.g[A0][0]);
        journal(c, J_MP_ADD, 1, c.g[A1][0]);
        fake_return(c, CFG_MP_ADD_RET, UNWIND_MP_ADD);
    });

    gated_fake!(fake_mp_remove s11 OVERRIDE_003581F0 f_003581f0__generated |c| {
        journal(c, J_MP_REMOVE, 0, c.g[A0][0]);
        journal(c, J_MP_REMOVE, 1, c.g[A1][0]);
        fake_return(c, CFG_MP_REMOVE_RET, UNWIND_MP_REMOVE);
    });

    gated_fake!(fake_ava_matrix s09 OVERRIDE_002D1CF0 f_002d1cf0__generated |c| {
        journal(c, J_AVA_MATRIX, 0, c.g[A0][0]);
        journal(c, J_AVA_MATRIX, 1, c.g[A1][0]);
        fake_return(c, CFG_AVA_MATRIX_RET, UNWIND_AVA_MATRIX);
    });

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317D70),
                fake_alloc,
                prev_cell(fake_alloc),
            );
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s11::OVERRIDE_00359F88),
                fake_multispline_ctor,
                prev_cell(fake_multispline_ctor),
            );
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s11::OVERRIDE_003554B0),
                fake_set_transform,
                prev_cell(fake_set_transform),
            );
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s11::OVERRIDE_003581B8),
                fake_mp_add,
                prev_cell(fake_mp_add),
            );
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s11::OVERRIDE_003581F0),
                fake_mp_remove,
                prev_cell(fake_mp_remove),
            );
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s09::OVERRIDE_002D1CF0),
                fake_ava_matrix,
                prev_cell(fake_ava_matrix),
            );
        });
        c.bus.write32(GATE, MAGIC);
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[GP][0] = GAME_GP as u64;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.hooks.miss = miss_dispatch;
        for i in 0..0x40u32 {
            put32(c, CFG + 4 * i, 0);
        }
        for i in 0..0x100u32 {
            put32(c, VUOUT + 4 * i, 0);
        }
        for i in 0..0x400u32 {
            put32(c, JOURNAL + 4 * i, 0);
        }
        put64(c, RESULT, 0);
        arm(c);
        r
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

    macro_rules! pair_u64 {
        ($old:ident, $new:ident, $oldf:expr, $adm:ident) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
            fn $new(c: &mut Cpu) {
                $adm(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
        };
    }

    // --- ModObj_v05 (0x00356608). -------------------------------------------------------------
    // Branches: visibility group 0xff; non-0xff layer mode != 6; mode 6 + slot mode != 3;
    // mode 6 + slot mode 3 (pass values 0,1,2,-1); visible with no modifier block (own light),
    // block without rotation/light (own light), rotation present with angle zero / nonzero and
    // light modifier / no light (own light). Unreachable branches kept in the typed body: the
    // duplicate rotation check (`has_rot` true then false) and the duplicate light non-zero read
    // turning zero cannot change between the checks without a call. Old internal
    // `UVScrollModifier_GetMatrix`/`Math_SinCos` trace records are dropped in the map; the draw
    // call journals its t0-t2 and the 0x40-byte matrix into fixture RAM.

    fn drop_uv_and_sincos(c: &mut Cpu, r: &[u64; 7]) -> Map {
        match r[0] as u32 {
            0x0035_fc20 | 0x0031_be50 => Map::Drop(0),
            _ => fakes::kernel_map(c, r),
        }
    }

    fn old_mod_obj_v05(c: &mut Cpu) {
        ssx3_ee::s11::f_00356608__generated(c);
    }

    fn new_mod_obj_v05(c: &mut Cpu) {
        a_mod_obj_v05(c);
    }

    #[test]
    fn mod_obj_v05_boundary() {
        fakes::boundary_mapped(
            old_mod_obj_v05,
            new_mod_obj_v05,
            96,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x00356608);
                put32(c, GAME_GP + WORLD_GP, WORLD);
                put32(c, GAME_GP + GRMAN_GP, GRMAN);
                // Constants read by the generated Math_SinCos of the old UV-scroll callee.
                put32(c, GAME_GP.wrapping_sub(0x2ec0), 0x3f22_f983);
                put32(c, GAME_GP.wrapping_sub(0x2ebc), 0x3fc9_0fdb);
                put32(c, GAME_GP.wrapping_sub(0x2eb8), 0x3638_ef1f);
                put32(c, GAME_GP.wrapping_sub(0x2eb4), 0xb950_0d03);
                put32(c, GAME_GP.wrapping_sub(0x2eb0), 0x3c08_8889);
                put32(c, GAME_GP.wrapping_sub(0x2eac), 0xbe2a_aaab);
                let ident = [
                    0x3f80_0000u32,
                    0,
                    0,
                    0,
                    0,
                    0x3f80_0000,
                    0,
                    0,
                    0,
                    0,
                    0x3f80_0000,
                    0,
                    0,
                    0,
                    0,
                    0x3f80_0000,
                ];
                for (i, w) in ident.iter().enumerate() {
                    put32(c, IDENTITY_MATRIX.wrapping_add(4 * i as u32), *w);
                }
                fill(c, &mut r, SELF, 0x100 / 4);
                fill(c, &mut r, OBJ, 0x100 / 4);
                fill(c, &mut r, MODS, 0x40 / 4);
                fill(c, &mut r, GRMAN, 0x40 / 4);
                fill(c, &mut r, GRMAN_VT, 0x400 / 4);
                fill(c, &mut r, WORLD, 0x40 / 4);
                fill(c, &mut r, CACHE, 0x800 / 4);
                fill(c, &mut r, UVMOD, 0x40 / 4);
                fill(c, &mut r, LIGHT, 0x40 / 4);
                put32(c, SELF + OBJ_INSTANCE, OBJ);
                let vis_case = seed % 4;
                let mod_case = (seed / 4) % 6;
                put32(
                    c,
                    SELF + OBJ_MODIFIERS,
                    if mod_case == 0 { 0 } else { MODS },
                );
                put32(c, MODS + MOD_ROT_UV, if mod_case >= 3 { UVMOD } else { 0 });
                put32(
                    c,
                    MODS + MOD_LIGHT,
                    if matches!(mod_case, 2 | 3 | 4) {
                        LIGHT
                    } else {
                        0
                    },
                );
                let group = if vis_case == 0 {
                    0xffu32
                } else {
                    1 + (seed / 7) % 3
                };
                c.bus.write8(OBJ + OBJ_VIS_GROUP, group as u8);
                let pass: i32 = if vis_case == 3 {
                    match seed % 4 {
                        0 => 0,
                        1 => 1,
                        2 => 2,
                        _ => -1,
                    }
                } else {
                    1
                };
                put16(c, OBJ + OBJ_VIS_SLOT, pass as i16 as u16);
                if group != 0xff {
                    let group_mode = if matches!(vis_case, 2 | 3) { 6u32 } else { 7 };
                    put32(
                        c,
                        CACHE
                            .wrapping_add(group.wrapping_mul(8))
                            .wrapping_add(CACHE_GROUP_LAYER_MODE),
                        group_mode,
                    );
                    let pass_off = pass.wrapping_mul(0x18) as u32;
                    let slot_addr = CACHE.wrapping_add(pass_off);
                    let pass_mode = if vis_case == 3 { 3u32 } else { 9 };
                    put32(c, slot_addr.wrapping_add(CACHE_PASS_MODE), pass_mode);
                }
                put32(c, WORLD, CACHE);
                hold_live::<World>(c, WORLD);
                put32(c, GRMAN + GFX_CAMERA_VT, GRMAN_VT);
                set_slot(c, GRMAN_VT, GFX_DRAW_SLOT, delta_i16(seed, &mut r), T_DRAW);
                let angle = match seed % 5 {
                    0 => 0,
                    1 => 0x8000_0000,
                    2 => r.f32(6.3),
                    3 => r.f32(1.0),
                    _ => r.edge_f32(),
                };
                put32(c, UVMOD + 0x10, angle);
                for off in [0x20u32, 0x24, 0x28, 0x30, 0x34] {
                    let v = if seed % 3 == 0 {
                        r.edge_f32()
                    } else {
                        r.f32(2.0)
                    };
                    put32(c, UVMOD + off, v);
                }
                put64(c, CFG + CFG_DRAW_RET, full64(&mut r));
                if seed % 13 == 12 {
                    put32(c, CFG + CFG_UNWIND, UNWIND_DRAW);
                }
                c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
                maybe_stale::<ModPart>(c, &mut r, SELF);
                maybe_stale::<ModifierBlock>(c, &mut r, MODS);
            },
            drop_uv_and_sincos,
            &[],
        );
    }

    // --- MagnetModifier_v21 (0x00357538). ----------------------------------------------------
    // Branches: flags bit0 clear (no call, returns 0); flags odd with call returning 0, negative
    // whole 64-bit counts (i64::MIN and -1) and positive counts 1..3; virtual unwind; signed
    // halfword delta; noncanonical high lanes; the six copied vector words are journaled from the
    // stack scratch.

    pair_u64!(
        old_magnet,
        new_magnet,
        ssx3_ee::s11::f_00357538__generated,
        a_magnet_modifier_v21
    );

    #[test]
    fn magnet_modifier_v21_boundary() {
        fakes::boundary(old_magnet, new_magnet, 96, &|c, seed| {
            let mut r = prepare(c, seed, 0x00357538);
            fill(c, &mut r, SELF, 0x100 / 4);
            fill(c, &mut r, MAGNET_OBJ, 0x100 / 4);
            fill(c, &mut r, MAGNET_VT, 0x40 / 4);
            fill(c, &mut r, CONTACTS, 0x400 / 4);
            put32(c, MAGNET_OBJ + MAGNET_OBJ_VTABLE, MAGNET_VT);
            set_slot(
                c,
                MAGNET_VT,
                COLLISION_SLOT,
                delta_i16(seed, &mut r),
                T_MAGNET,
            );
            let flags = match seed % 8 {
                0 => 0xdead_beef_0000_0000u64 | 0x20,
                1 => full64(&mut r) & !1,
                _ => full64(&mut r) | 1,
            };
            let count = match seed % 5 {
                0 => 0u64,
                1 => 0x8000_0000_0000_0000u64,
                2 => 0xffff_ffff_ffff_ffffu64,
                3 => 1u64,
                _ => 1 + (seed % 3) as u64,
            };
            put64(c, CFG + CFG_MAGNET_RET, count);
            if seed % 11 == 10 {
                put32(c, CFG + CFG_UNWIND, UNWIND_MAGNET);
            }
            c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 2) | MAGNET_OBJ as u64;
            c.g[A2][0] = high_bits(&mut r, seed / 3) | CONTACTS as u64;
            c.g[A3][0] = full64(&mut r);
            c.g[T0][0] = flags;
            c.g[T1][0] = full64(&mut r);
            if seed % 3 == 1 {
                put32(c, CFG + CFG_MUT1_ADDR, SELF + MAGNET_INSTANCE);
                put32(c, CFG + CFG_MUT1_VAL, 0x8000_1234);
            }
            maybe_stale::<MagnetModifier>(c, &mut r, SELF);
            // The typed box: adopted on half the seeds.
            if seed % 2 == 1 {
                crate::difftest::adopt_stale::<ssx3_game_base::obj_node::BoundBox>(
                    c,
                    SELF + MAGNET_BOX_AT,
                );
            }
        });
    }

    // --- ModObj_AddMultiSplineModifier (0x00355b30). -----------------------------------------
    // Branches: alloc -> ctor -> set-transform straight line, with unwinds at each of the three
    // calls; whole 64-bit allocation/constructor/descriptor lanes; the instance pointer is loaded
    // from self+0x18 after the alloc call.

    pair_void!(
        old_add_multispline,
        new_add_multispline,
        ssx3_ee::s11::f_00355b30__generated,
        a_mod_obj_add_multi_spline_modifier
    );

    #[test]
    fn mod_obj_add_multi_spline_modifier_boundary() {
        fakes::boundary(old_add_multispline, new_add_multispline, 48, &|c, seed| {
            let mut r = prepare(c, seed, 0x00355b30);
            fill(c, &mut r, SELF, 0x40 / 4);
            put32(c, SELF + OBJ_INSTANCE, OTHER);
            put64(c, CFG + CFG_ALLOC_RET, full64(&mut r));
            put64(c, CFG + CFG_CTOR_RET, full64(&mut r));
            put64(c, CFG + CFG_SET_TRANS_RET, full64(&mut r));
            match seed % 8 {
                0 => put32(c, CFG + CFG_UNWIND, UNWIND_ALLOC),
                1 => put32(c, CFG + CFG_UNWIND, UNWIND_CTOR),
                2 => put32(c, CFG + CFG_UNWIND, UNWIND_SET_TRANS),
                _ => {}
            }
            c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 2) | DESC as u64;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- MultiParticleMan_AddInstance (0x00357ae8). ------------------------------------------
    // Branches: slots 0..3, also from ids whose top two bits the scaling by 4 drops, under varied
    // high lanes; loaded slot word sign-extended into a0; whole arg lane forwarded; virtual target
    // unwind. Ids past the slots halt (below). The manager is live and its block stale.

    const SLOT_IDS: [u64; 10] = [
        0,
        1,
        2,
        3,
        0x0000_0001_0000_0001,
        0xffff_ffff_0000_0002,
        0x8000_0000,
        0x4000_0001,
        0xffff_ffff_c000_0002,
        0x8000_0003,
    ];

    pair_void!(
        old_mp_add_instance,
        new_mp_add_instance,
        |c: &mut Cpu| {
            c.release_object(MP_SLOTS);
            ssx3_ee::s11::f_00357ae8__generated(c)
        },
        a_multi_particle_man_add_instance
    );

    #[test]
    fn multi_particle_man_add_instance_boundary() {
        fakes::boundary(old_mp_add_instance, new_mp_add_instance, 64, &|c, seed| {
            let mut r = prepare(c, seed, 0x00357ae8);
            fill(c, &mut r, MP_SLOTS - 0x40, 0x180 / 4);
            adopt_stale::<MultiParticleMan>(c, MP_SLOTS);
            put64(c, CFG + CFG_MP_ADD_RET, full64(&mut r));
            if seed % 9 == 8 {
                put32(c, CFG + CFG_UNWIND, UNWIND_MP_ADD);
            }
            c.g[A0][0] = high_bits(&mut r, seed) | MP_SLOTS as u64;
            c.g[A1][0] = SLOT_IDS[(seed as usize) % SLOT_IDS.len()];
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- MultiParticleMan_RemoveInstance (0x00357b10). ---------------------------------------
    // Branches: same index scaling and slot load as AddInstance; whole 64-bit key forwarded as
    // the callee's second argument; unwind at the target.

    pair_void!(
        old_mp_remove_instance,
        new_mp_remove_instance,
        |c: &mut Cpu| {
            c.release_object(MP_SLOTS);
            ssx3_ee::s11::f_00357b10__generated(c)
        },
        a_multi_particle_man_remove_instance
    );

    #[test]
    fn multi_particle_man_remove_instance_boundary() {
        fakes::boundary(
            old_mp_remove_instance,
            new_mp_remove_instance,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x00357b10);
                fill(c, &mut r, MP_SLOTS - 0x40, 0x180 / 4);
                adopt_stale::<MultiParticleMan>(c, MP_SLOTS);
                put64(c, CFG + CFG_MP_REMOVE_RET, full64(&mut r));
                if seed % 9 == 8 {
                    put32(c, CFG + CFG_UNWIND, UNWIND_MP_REMOVE);
                }
                c.g[A0][0] = high_bits(&mut r, seed) | MP_SLOTS as u64;
                c.g[A1][0] = SLOT_IDS[(seed as usize) % SLOT_IDS.len()];
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
        );
    }

    /// Adding to or removing from a slot the manager does not have halts before any call.
    #[test]
    fn multi_particle_man_instance_ids_past_the_slots_halt() {
        thread_local! {
            static HALT: std::cell::RefCell<Option<(u32, String)>> = const { std::cell::RefCell::new(None) };
        }
        fn halting(_: &mut Cpu, pc: u32, msg: &str) {
            HALT.with(|h| *h.borrow_mut() = Some((pc, msg.to_string())));
        }
        for id in [4u64, 0x3fff_ffff, 0x4000_0004, 0xffff_ffff_ffff_ffff] {
            for (function, body) in [
                (
                    0x0035_7ae8,
                    multi_particle_man_add_instance as fn(&mut Cpu, u64, u64, u64) -> R<()>,
                ),
                (0x0035_7b10, multi_particle_man_remove_instance),
            ] {
                let mut c = crate::difftest::fresh();
                prepare(&mut c, 0, function);
                c.hooks.fatal = halting;
                assert!(body(&mut c, MP_SLOTS as u64, id, 0).is_err(), "id {id:#x}");
                let (pc, msg) = HALT.with(|h| h.borrow_mut().take()).expect("halted");
                assert_eq!(pc, function);
                assert!(msg.contains(&format!("{:#x}", id as u32)), "{msg}");
            }
        }
    }

    // --- ModObj_SetField24FromArg (0x00355878). ----------------------------------------------
    // Leaf (boundary_mapped with the kernel map, no skipped ranges). Branches: none; distinct
    // source, exact alias of the destination, and adjacent-word source.

    pair_void!(
        old_set_field24,
        new_set_field24,
        ssx3_ee::s11::f_00355878__generated,
        a_mod_obj_set_field24_from_arg
    );

    #[test]
    fn mod_obj_set_field24_from_arg_boundary() {
        fakes::boundary_mapped(
            old_set_field24,
            new_set_field24,
            24,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x00355878);
                fill(c, &mut r, SELF, 0x40 / 4);
                fill(c, &mut r, OTHER, 0x40 / 4);
                let src = match seed % 3 {
                    0 => OTHER,
                    1 => OTHER + 0x20,
                    _ => OTHER + 0x24,
                };
                c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | src as u64;
                maybe_stale::<ModPart>(c, &mut r, SELF);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- ModObj_CallV41WithArg (0x00355888). ------------------------------------------------
    // Branches: virtual slot 41 call with signed halfword delta and whole-word `f12` from `v+4`;
    // virtual unwind.

    pair_void!(
        old_call_v41,
        new_call_v41,
        ssx3_ee::s11::f_00355888__generated,
        a_mod_obj_call_v41_with_arg
    );

    #[test]
    fn mod_obj_call_v41_with_arg_boundary() {
        fakes::boundary(old_call_v41, new_call_v41, 48, &|c, seed| {
            let mut r = prepare(c, seed, 0x00355888);
            fill(c, &mut r, SELF, 0x40 / 4);
            fill(c, &mut r, SUB, 0x160 / 4);
            fill(c, &mut r, OTHER, 0x40 / 4);
            put32(c, SELF + OBJ_VTABLE, SUB);
            set_slot(c, SUB, OBJ_V41_SLOT, delta_i16(seed, &mut r), T_V41);
            put32(c, OTHER + 4, r.edge_f32());
            put64(c, CFG + CFG_V41_RET, full64(&mut r));
            if seed % 7 == 6 {
                put32(c, CFG + CFG_UNWIND, UNWIND_V41);
            }
            c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 2) | OTHER as u64;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- PositionModifier_ctor_3 (0x00356f68). ----------------------------------------------
    // Branches: straight line vtable store, stream slot-2 call (which may mutate the flag or the
    // identity destination), identity 0x40-byte copy with VF1..VF4 published, flag 1; unwind at
    // the stream call; whole self returned.

    fn old_position_ctor_3(c: &mut Cpu) {
        ssx3_ee::s11::f_00356f68__generated(c);
        store_vf(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn new_position_ctor_3(c: &mut Cpu) {
        a_position_modifier_ctor_3(c);
        store_vf(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    #[test]
    fn position_modifier_ctor_3_boundary() {
        fakes::boundary(old_position_ctor_3, new_position_ctor_3, 48, &|c, seed| {
            let mut r = prepare(c, seed, 0x00356f68);
            fill(c, &mut r, SELF, 0x120 / 4);
            fill(c, &mut r, STREAM, 0x40 / 4);
            fill(c, &mut r, STREAM_VT, 0x40 / 4);
            put32(c, STREAM + STREAM_OBJ_FIELD, STREAM_VT);
            set_slot(
                c,
                STREAM_VT,
                STREAM_WRITE_SLOT,
                delta_i16(seed, &mut r),
                T_STREAM,
            );
            let ident = [
                0x3f80_0000u32,
                0,
                0,
                0,
                0,
                0x3f80_0000,
                0,
                0,
                0,
                0,
                0x3f80_0000,
                0,
                0,
                0,
                0,
                0x3f80_0000,
            ];
            for (i, w) in ident.iter().enumerate() {
                put32(c, IDENTITY_MATRIX.wrapping_add(4 * i as u32), *w);
            }
            put64(c, CFG + CFG_STREAM_RET, full64(&mut r));
            if seed % 8 == 0 {
                put32(c, CFG + CFG_UNWIND, UNWIND_STREAM);
            }
            match seed % 5 {
                3 => {
                    put32(c, CFG + CFG_MUT1_ADDR, SELF + POSITION_MATRIX);
                    put32(c, CFG + CFG_MUT1_VAL, 0x1111_1111);
                }
                4 => {
                    put32(c, CFG + CFG_MUT1_ADDR, SELF + POSITION_FLAG);
                    put32(c, CFG + CFG_MUT1_VAL, 0xdead_beef);
                }
                _ => {}
            }
            c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 2) | STREAM as u64;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
            maybe_stale::<PositionModifier>(c, &mut r, SELF);
        });
    }

    /// Allocations that failed: the stream constructors make no object at address zero.
    #[test]
    fn a_null_modifier_is_not_adopted() {
        let mut c = crate::difftest::fresh();
        prepare(&mut c, 0, 0x00356f68);
        put32(&mut c, STREAM + STREAM_OBJ_FIELD, STREAM_VT);
        set_slot(&mut c, STREAM_VT, STREAM_GETTER_SLOT, 0, T_AVA_GET);
        set_slot(&mut c, STREAM_VT, STREAM_WRITE_SLOT, 0, T_AVA_WRITE);
        put64(&mut c, CFG + CFG_AVA_GET_RET, 0x1234);
        position_modifier_ctor_3(&mut c, 0, STREAM as u64).unwrap();
        assert_eq!(c.bus.read32(POSITION_FLAG), 1);
        ava_spline_modifier_ctor_2_2(&mut c, 0, STREAM as u64).unwrap();
        assert_eq!(c.bus.read32(AVA_INSTANCE), 0x1234);
        assert!(c.live_object::<PositionModifier>(0).is_none());
        assert!(c.live_object::<AvaSplineModifier>(0).is_none());
    }

    // --- AvaSplineModifier_ctor_2 (0x00357798). ----------------------------------------------
    // Branches: getter slot 3 (return low word stored at +0x80), stream vtable reload after an
    // optional getter mutation, writer slot 2 (0x30 bytes from self+0x10), reload of `*(self+0x80)`
    // after an optional writer mutation, final World_GetAvalancheMatrix call; unwinds at each of
    // the three calls; whole self returned.

    pair_u64!(
        old_ava_ctor_2,
        new_ava_ctor_2,
        ssx3_ee::s11::f_00357798__generated,
        a_ava_spline_modifier_ctor_2_2
    );

    #[test]
    fn ava_spline_modifier_ctor_2_boundary() {
        fakes::boundary(old_ava_ctor_2, new_ava_ctor_2, 60, &|c, seed| {
            let mut r = prepare(c, seed, 0x00357798);
            fill(c, &mut r, SELF, 0x120 / 4);
            fill(c, &mut r, STREAM, 0x40 / 4);
            fill(c, &mut r, STREAM_VT, 0x40 / 4);
            fill(c, &mut r, STREAM_VT2, 0x40 / 4);
            put32(c, STREAM + STREAM_OBJ_FIELD, STREAM_VT);
            set_slot(
                c,
                STREAM_VT,
                STREAM_GETTER_SLOT,
                delta_i16(seed, &mut r),
                T_AVA_GET,
            );
            set_slot(
                c,
                STREAM_VT,
                STREAM_WRITE_SLOT,
                delta_i16(seed + 1, &mut r),
                T_AVA_WRITE,
            );
            set_slot(
                c,
                STREAM_VT2,
                STREAM_GETTER_SLOT,
                delta_i16(seed + 2, &mut r),
                T_AVA_GET,
            );
            set_slot(
                c,
                STREAM_VT2,
                STREAM_WRITE_SLOT,
                delta_i16(seed + 3, &mut r),
                T_AVA_WRITE,
            );
            put64(
                c,
                CFG + CFG_AVA_GET_RET,
                full64(&mut r) | 0x0000_0001_0000_0000u64,
            );
            put64(c, CFG + CFG_STREAM_RET, full64(&mut r));
            put64(c, CFG + CFG_AVA_MATRIX_RET, full64(&mut r));
            if seed % 4 == 1 {
                put32(c, CFG + CFG_MUT1_ADDR, STREAM + STREAM_OBJ_FIELD);
                put32(c, CFG + CFG_MUT1_VAL, STREAM_VT2);
            }
            if seed % 4 == 2 {
                put32(c, CFG + CFG_MUT2_ADDR, SELF + AVA_INSTANCE);
                put32(c, CFG + CFG_MUT2_VAL, 0x8000_1234);
            }
            match seed % 12 {
                0 => put32(c, CFG + CFG_UNWIND, UNWIND_AVA_GET),
                1 => put32(c, CFG + CFG_UNWIND, UNWIND_AVA_WRITE),
                2 => put32(c, CFG + CFG_UNWIND, UNWIND_AVA_MATRIX),
                _ => {}
            }
            c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 2) | STREAM as u64;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
            maybe_stale::<AvaSplineModifier>(c, &mut r, SELF);
        });
    }
}
