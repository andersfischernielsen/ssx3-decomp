//! `modifierblock` (object system), native (`docs/plans/single-loop.md`, cluster n22, list
//! `list-n22-object-modifierblock-1`): the world camera/getters, the modifier block's
//! constructors/destructors and child forwarding, the sky box and the bridge spring setup.
//!
//! The four modifier words of a modifier block are typed (`mod_state`), and so are the links of
//! its two list heads and of every effect and rail modifier on them (`obj_node::ModLink`, keyed
//! at the link): `ModifierBlock_ctor` adopts the block and both heads. The sky box's bucket links
//! are `obj_node::NodeLinks` (adopted later by `ProcessList_Add`), and the view manager is read
//! through `view_man`'s helpers. The link and node vtables, the modifier objects' other words, the
//! sky box, the bridge spring and the renderer's draw-state stack stay in guest RAM at their real
//! layout and are reached through the named offsets below. Calls into code that is still
//! register-level stay `call_full` calls by address with whole 64-bit argument lanes (same-unit
//! calls included), so the call logs match the generated bodies'.
//!
//! Accepted Rule 4 bridges: `ModifierBlock_Save` builds its `0x34`-byte header in Rust and copies
//! it into a `0x40`-byte scratch frame for its single `stream->Write` call (the old frame's space
//! below saved `ra`); `SkyBox_Render` builds the view matrix in a `0x50`-byte scratch frame and
//! lends it to its single `DrawModel` call.
//!
//! Floats: `FlexBridge_SpringsInit` performs the two PS2 float operations (`mul.s`, `div.s` with
//! `cvt.s.w` of the node count minus one) through [`FpuF32`]; all other functions only copy raw
//! float bits. `SkyBox_Render` leaves `1.0f` (`0x3f80_0000`) in `f12` for `DrawModel`.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers (apart from
//! the two scratch buffers above), event back-edge delivery in the list walks (dropped: native
//! code charges no cycles), stale incoming argument
//! registers for callees that ignore them, and incidental `v0` leftovers on void paths. Kernel
//! services: none.

use crate::abi::{arg, arg64, ret, set_ret};
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::obj_node::{
    BLOCK_EFFECTS, BLOCK_RAILS, adopt_mod_link, mod_link_next, with_links, with_mod_link,
};
use ssx3_game_base::race::{GameCamera, GameModule};
use ssx3_game_base::section_cache::instance_count;
use ssx3_game_base::view_man::{current_view, view_camera};
use ssx3_game_base::world::{Resource, section_resource, world_cache};
use ssx3_game_intersect::mod_state::{
    ModifierBlock, boost_of, tex_flip_of, transform_of, uv_scroll_of,
};

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const WORLD_GET_INSTANCE: u32 = 0x002d_1bd8;
const WORLD_GET_VIEW_INDEX: u32 = 0x002d_1c58;
const WORLD_GET_CAMERA_EYE: u32 = 0x002d_1c20;
const FLEX_BRIDGE_ALLOC_SPRING_NODES: u32 = 0x0035_3f00;
const UA_SAVE: u32 = 0x0035_fd98;
const RAIL_SAVE: u32 = 0x0035_f688;
const FREE_TRANSFORM: u32 = 0x0035_30d0;
const FREE_UV_SCROLL: u32 = 0x0035_3118;
const FREE_TEX_FLIP: u32 = 0x0035_3150;
const FREE_BOOST: u32 = 0x0035_3188;
const FREE_PARTICLES: u32 = 0x0035_31d0;
const FREE_RAIL_MODIFIERS: u32 = 0x0035_3300;
const RAIL_LIST_UNLINK: u32 = 0x0035_b6d0;
const MODIFIER_LIST_UNLINK: u32 = 0x0034_5760;
const MODIFIER_LIST_PUSH_BACK: u32 = 0x0034_5720;
const SKY_BOX_CLEAR: u32 = 0x0035_3d98;
const GAME_PROCESS_DTOR: u32 = 0x0035_46c8;
const EA_MEM_FREE: u32 = 0x0031_7e98;
const OPERATOR_DELETE: u32 = 0x0031_7e50;

// --- Guest layouts and constants. --------------------------------------------------------------

const GP_SSX_APP: u32 = 0x848; // gp - 0x848
const APP_GAME: u32 = 0x84;
#[cfg(test)]
const GAME_VIEW_MAN: u32 = 0x84;
const CAMERA_POSE: u32 = 0x20;

const GP_SKY_DISABLE: u32 = 0x143c;
const GP_RENDERER: u32 = 0x2a90;
const GP_TORQUE_SCALE: u32 = 0x2a88; // gp - 0x2a88
const VIEW_MATRIX: u32 = 0x004f_f1a0;

// The two list heads of a modifier block (`tModifierBlock::Effect`, `::Rail`): their links are
// `ModLink`s at `BLOCK_EFFECTS`/`BLOCK_RAILS`, their vtables stay guest.
const EFFECT_HEAD_VTABLE: u32 = BLOCK_EFFECTS + LINK_VTABLE;
const RAIL_HEAD_VTABLE: u32 = BLOCK_RAILS + LINK_VTABLE;
const EFFECT_LINK_VTABLE: u32 = 0x0049_1340;
const RAIL_LINK_VTABLE: u32 = 0x0049_1200;

// Modifier block header (`tModifierBlockInfo`, 0x34 bytes).
const HDR_FLAGS: u32 = 0x00;
const HDR_TRANSFORM_TYPE: u32 = 0x04;
const HDR_PHYSICS_TYPE: u32 = 0x08;
const HDR_EFFECT_COUNT: u32 = 0x0c;
const HDR_RAIL_COUNT: u32 = 0x10;
const HDR_EFFECT_TYPES: u32 = 0x14;
const HDR_EFFECT_TYPES_LEN: u32 = 32;
const HDR_BYTES: u32 = 0x34;
const HDR_SCRATCH: u32 = 0x40;

// Modifier layouts and vtable slots. The link words (`+0x00`, `+0x04`) are `ModLink`s.
/// `cEffectLink`/`cRailLink`'s vptr (stays guest).
const LINK_VTABLE: u32 = 0x08;
/// `cRailModifier::SplineId`.
const RAIL_SPLINE_ID: u32 = 0x30;
/// `cPhysicsModifier`'s vptr (after its only member, `Active`).
const PHYSICS_VTABLE: u32 = 0x04;
/// `cObjNode`'s vptr.
const NODE_VTABLE: u32 = 0x0c;
const SLOT_DTOR: u32 = 0x08;
const SLOT_FADE: u32 = 0x18;
const SLOT_GET_TYPE: u32 = 0x10;
const SLOT_SAVE_EFFECT: u32 = 0x20;
const SLOT_GET_TRANSFORM_TYPE: u32 = 0xd0;
const SLOT_SAVE_TRANSFORM: u32 = 0xd8;
const SLOT_GET_PHYSICS_TYPE: u32 = 0x28;
const SLOT_SAVE_PHYSICS: u32 = 0x30;
const SLOT_SET_RADIUS: u32 = 0x78;
const SLOT_GET_RADIUS: u32 = 0x70;
const SLOT_CLEAR_COMPLETE: u32 = 0x38;
const SLOT_IS_DIRTY: u32 = 0x88;
const SLOT_IS_COMPLETE: u32 = 0x30;
const SLOT_UPDATE_ROOT: u32 = 0x18;
const SLOT_GET_PARENT: u32 = 0xc8;
const SLOT_APPLY_FORCE: u32 = 0x158;
const SLOT_V02: u32 = 0xb0;

// Sky box fields (its links at `+0x04`/`+0x08` are `NodeLinks`).
const SB_VTABLE: u32 = 0x0c;
const SB_SECTION: u32 = 0x10;
const SB_INSTANCE: u32 = 0x14;
const SKY_BOX_VTABLE: u32 = 0x0048_f008;
const SKY_BOX_CLEAR_VTABLE: u32 = 0x0048_f008;
const SPRING_NODES_FIELD: u32 = 0x24;

// Bridge spring fields.
const SPR_N: u32 = 0x00;
const SPR_LSPRING: u32 = 0x04;
const SPR_LDAMP: u32 = 0x08;
const SPR_ASPRING: u32 = 0x0c;
const SPR_ADAMP: u32 = 0x10;
const SPR_FORCE: u32 = 0x14;
const SPR_TORQUE: u32 = 0x18;
const SPR_LENGTH: u32 = 0x1c;
const SPR_SEG: u32 = 0x20;
const SPR_NODES: u32 = 0x24;
const SPRING_NODE_BYTES: u32 = 0x50;

const DESC_N: u32 = 0x1c;
const DESC_F0: u32 = 0x00;
const DESC_F4: u32 = 0x04;
const DESC_F8: u32 = 0x08;
const DESC_FC: u32 = 0x0c;
const DESC_F10: u32 = 0x10;
const DESC_F14: u32 = 0x14;
const DESC_F18: u32 = 0x18;

// Render state and draw model.
const RS_TOP: u32 = 0xe84;
const RENDERER_VT: u32 = 0x10d8;
const SLOT_DRAW_MODEL: u32 = 0x2f8;
const RS_SIZE: u32 = 0x14;
const RS_LAYER_WORD: u32 = 0x08;
const LAYER_KEEP: u32 = 0xffff_fc1f;
const ONE_F32_BITS: u32 = 0x3f80_0000;
const DRAW_MODEL_FLAGS: u64 = 0x5420;
const INSTANCE_FLAGS: u32 = 0x08;
const INSTANCE_MODEL: u32 = 0x80;
const MODEL_MATERIAL: u32 = 0x0c;
const MATRIX_SCRATCH: u32 = 0x50;

// The section file, for the fixtures of `cSkyBox::setSection`.
#[cfg(test)]
const WORLD_TABLE: u32 = 0x00;
#[cfg(test)]
const TABLE_ENTRIES: u32 = 0x14;
#[cfg(test)]
const ENTRY_SIZE: u32 = 0x58;
#[cfg(test)]
const ENTRY_COUNT: u32 = 0x26;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

#[inline]
fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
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

/// Run `f` in a scratch frame of `bytes` bytes below `sp`; restored when `f` completes normally.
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

/// Load vtable slot `off` `{ i16 delta; i16; u32 fn }` from the table at `vt` as `(delta, fn)`.
#[inline]
fn vtable_slot(c: &mut Cpu, vt: u32, off: u32) -> (u32, u32) {
    let delta = c.lh(vt.wrapping_add(off)) as u32;
    let func = rd32(c, vt.wrapping_add(off + 4));
    (delta, func)
}

// --- World camera getters (0x2d1c20, 0x2d1c58). ------------------------------------------------

/// `Vec4* World_GetCameraEye(int view)` (0x2d1c20): `SSXApp->Game->ViewMan->PlayerCamera[view]->Pose.P`.
/// A view past the two cameras reads the view manager's neighbouring word, as the raw load did.
pub fn world_get_camera_eye(c: &mut Cpu, view: u32) -> u32 {
    let vm = view_man(c);
    view_camera(c, vm, view).wrapping_add(CAMERA_POSE)
}

/// `int World_GetCurrentViewIndex(void)` (0x2d1c58):
/// `SSXApp->Game->ViewMan->m_uiCurrentView`.
pub fn world_get_current_view_index(c: &mut Cpu) -> u32 {
    let vm = view_man(c);
    current_view(c, vm)
}

/// `SSXApp->Game->ViewMan`.
fn view_man(c: &mut Cpu) -> u32 {
    let gp = c.g[GP][0] as u32;
    let app = rd32(c, gp.wrapping_sub(GP_SSX_APP));
    let game = rd32(c, app.wrapping_add(APP_GAME));
    c.read_object::<GameModule, _>(game, |g| g.view_man)
}

// --- Constructors. -----------------------------------------------------------------------------

/// `ModifierBlock* ModifierBlock_ctor(ModifierBlock* b)` (0x352aa8): install the two embedded
/// link vtables, adopt the block (its four modifier words) and its two list heads, clear them and
/// return the whole incoming pointer. A failed allocation (`b == 0`) adopts nothing: the words
/// land at address zero as before.
pub fn modifier_block_ctor(c: &mut Cpu, this_full: u64) -> u64 {
    let b = this_full as u32;
    c.sw(
        b.wrapping_add(EFFECT_HEAD_VTABLE),
        EFFECT_LINK_VTABLE as u64,
    );
    c.sw(b.wrapping_add(RAIL_HEAD_VTABLE), RAIL_LINK_VTABLE as u64);
    if b != 0 {
        c.object::<ModifierBlock>(b);
        adopt_mod_link(c, b.wrapping_add(BLOCK_EFFECTS));
        adopt_mod_link(c, b.wrapping_add(BLOCK_RAILS));
    }
    for head in [BLOCK_EFFECTS, BLOCK_RAILS] {
        with_mod_link(c, b.wrapping_add(head), |l| {
            l.next = 0;
            l.prev = 0;
        });
    }
    c.with_view(b, ModifierBlock::clear);
    this_full
}

/// `SkyBox* SkyBox_ctor(SkyBox* s)` (0x353ac0): install the `cSkyBox` vtable, set the section to
/// -1 and clear links and sky instance, returning the whole incoming pointer. The links are a
/// view until `ProcessList_Add` adopts them.
pub fn sky_box_ctor(c: &mut Cpu, this_full: u64) -> u64 {
    let s = this_full as u32;
    c.sw(s.wrapping_add(SB_SECTION), 0xffff_ffff);
    c.sw(s.wrapping_add(SB_VTABLE), SKY_BOX_VTABLE as u64);
    with_links(c, s, |l| {
        l.next = 0;
        l.prev = 0;
    });
    c.sw(s.wrapping_add(SB_INSTANCE), 0);
    this_full
}

/// `FlexBridge_Springs* FlexBridge_SpringsCtor(FlexBridge_Springs* s)` (0x353da8): clear the node
/// pointer at `+0x24` and return the whole incoming pointer.
pub fn flex_bridge_springs_ctor(c: &mut Cpu, this_full: u64) -> u64 {
    let s = this_full as u32;
    c.sw(s.wrapping_add(SPRING_NODES_FIELD), 0);
    this_full
}

// --- ModifierBlock leaf/virtual helpers. -------------------------------------------------------

/// `bool ModifierBlock_HasTransformChanged(ModifierBlock* b)` (0x352e50): false without a node,
/// else the node's slot 17 answer normalised to 0/1.
pub fn modifier_block_has_transform_changed(c: &mut Cpu, this_full: u64) -> R<u64> {
    let block = this_full as u32;
    let node_full = transform_of(c, block);
    if node_full == 0 {
        return Ok(0);
    }
    let node = node_full as u32;
    let vt = rd32(c, node);
    let (delta, target) = vtable_slot(c, vt, SLOT_IS_DIRTY);
    let a0 = sx(node.wrapping_add(delta));
    let answer = call_full(c, target, [a0, node_full, 0, 0, 0, 0, 0, 0])?;
    Ok(if answer != 0 { 1 } else { 0 })
}

/// `int ModifierBlock_IsTransformFinished(ModifierBlock* b)` (0x352ed0): false without a node,
/// else the node's slot 6 answer returned whole.
pub fn modifier_block_is_transform_finished(c: &mut Cpu, this_full: u64) -> R<u64> {
    let block = this_full as u32;
    let node_full = transform_of(c, block);
    if node_full == 0 {
        return Ok(0);
    }
    let node = node_full as u32;
    let vt = rd32(c, node);
    let (delta, target) = vtable_slot(c, vt, SLOT_IS_COMPLETE);
    let a0 = sx(node.wrapping_add(delta));
    call_full(c, target, [a0, node_full, 0, 0, 0, 0, 0, 0])
}

/// `float ModifierBlock_GetTransformRadius(ModifierBlock* mb)` (0x352bf8): the node's slot 14
/// result (f0), or 0.0f without a node.
pub fn modifier_block_get_transform_radius(c: &mut Cpu, this_full: u64) -> R<FpuF32> {
    let block = this_full as u32;
    let node_full = transform_of(c, block);
    if node_full == 0 {
        return Ok(FpuF32(0));
    }
    let node = node_full as u32;
    let vt = rd32(c, node);
    let (delta, target) = vtable_slot(c, vt, SLOT_GET_RADIUS);
    let a0 = sx(node.wrapping_add(delta));
    call_full(c, target, [a0, node_full, 0, 0, 0, 0, 0, 0])?;
    Ok(FpuF32(c.f[0]))
}

/// `void ModifierBlock_ForwardV43(ModifierBlock* b, int a1, int a2)` (0x353020): ask the node's
/// getParent (slot 25), then forward `(a1, a2)` to the parent object's applyForce (slot 43).
pub fn modifier_block_forward_v43(c: &mut Cpu, this_full: u64, a1: u64, a2: u64) -> R<()> {
    let block = this_full as u32;
    let node_full = transform_of(c, block);
    let obj_full = if node_full != 0 {
        let node = node_full as u32;
        let vt = rd32(c, node);
        let (delta, target) = vtable_slot(c, vt, SLOT_GET_PARENT);
        let a0 = sx(node.wrapping_add(delta));
        call_full(c, target, [a0, a1, a2, node_full, 0, 0, 0, 0])?
    } else {
        0
    };
    if obj_full != 0 {
        let obj = obj_full as u32;
        let vt = rd32(c, obj.wrapping_add(NODE_VTABLE));
        let (delta, target) = vtable_slot(c, vt, SLOT_APPLY_FORCE);
        let a0 = sx(obj.wrapping_add(delta));
        call_full(c, target, [a0, a1, a2, obj_full, 0, 0, 0, 0])?;
    }
    Ok(())
}

/// `void ModifierBlock_ForwardV42(ModifierBlock* b, int arg)` (0x353098): forward `arg` to the
/// node's slot 22 method.
pub fn modifier_block_forward_v42(c: &mut Cpu, this_full: u64, arg_full: u64) -> R<()> {
    let block = this_full as u32;
    let node_full = transform_of(c, block);
    if node_full != 0 {
        let node = node_full as u32;
        let vt = rd32(c, node);
        let (delta, target) = vtable_slot(c, vt, SLOT_V02);
        let a0 = sx(node.wrapping_add(delta));
        call_full(c, target, [a0, arg_full, node_full, 0, 0, 0, 0, 0])?;
    }
    Ok(())
}

/// `void ModifierBlock_ResetParticles(ModifierBlock* self)` (0x353228): call slot 3 of every
/// link in the block's effect list (`+0x10`).
pub fn modifier_block_reset_particles(c: &mut Cpu, this_full: u64) -> R<()> {
    let block = this_full as u32;
    let mut node = mod_link_next(c, block.wrapping_add(BLOCK_EFFECTS));
    while node != 0 {
        let vt = rd32(c, node.wrapping_add(LINK_VTABLE));
        let next = mod_link_next(c, node);
        let (delta, target) = vtable_slot(c, vt, SLOT_FADE);
        let a0 = sx(node.wrapping_add(delta));
        call_full(c, target, [a0, sx(node), 0, 0, 0, 0, 0, 0])?;
        node = next;
    }
    Ok(())
}

/// `void ModifierBlock_RemoveDeadParticles(ModifierBlock* self)` (0x353278): walk the effect
/// list; for each link whose slot 2 answer is 3, call slot 1 with flags 3.
pub fn modifier_block_remove_dead_particles(c: &mut Cpu, this_full: u64) -> R<()> {
    let block = this_full as u32;
    let mut node = mod_link_next(c, block.wrapping_add(BLOCK_EFFECTS));
    while node != 0 {
        let vt = rd32(c, node.wrapping_add(LINK_VTABLE));
        let next = mod_link_next(c, node);
        let (delta, target) = vtable_slot(c, vt, SLOT_GET_TYPE);
        let a0 = sx(node.wrapping_add(delta));
        let state = call_full(c, target, [a0, 0, 0, 0, 0, 0, 0, 0])?;
        if state == 3 {
            // The type query may have changed the vtable: the delete reads it again.
            let vt = rd32(c, node.wrapping_add(LINK_VTABLE));
            let (delta, target) = vtable_slot(c, vt, SLOT_DTOR);
            let a0 = sx(node.wrapping_add(delta));
            call_full(c, target, [a0, 3, 0, 0, 0, 0, 0, 0])?;
        }
        node = next;
    }
    Ok(())
}

/// `bool ModifierBlock_HasRailModifier(ModifierBlock* block, int id)` (0x353418): walk the rail
/// list (`+0x1c`) comparing each node's spline id (`+0x30`) as a whole 64-bit value.
pub fn modifier_block_has_rail_modifier(c: &mut Cpu, this_full: u64, id_full: u64) -> u32 {
    let block = this_full as u32;
    let mut node = mod_link_next(c, block.wrapping_add(BLOCK_RAILS));
    while node != 0 {
        // The id word sign-extended (`lw`), compared with the whole 64-bit argument.
        if c.lw(node.wrapping_add(RAIL_SPLINE_ID)) == id_full {
            return 1;
        }
        node = mod_link_next(c, node);
    }
    0
}

// --- Destructors / save. -----------------------------------------------------------------------

/// `void FlexBridge_SpringsDtor(FlexBridge* self, int flags)` (0x353db8): free the node array
/// (`+0x24`) with `EA_MemFree`, then `operator delete(self)` when `flags & 1`.
pub fn flex_bridge_springs_dtor(c: &mut Cpu, this_full: u64, flags_full: u64) -> R<()> {
    let this = this_full as u32;
    let nodes = c.lw(this.wrapping_add(SPRING_NODES_FIELD));
    if nodes != 0 {
        call_full(c, EA_MEM_FREE, [nodes, flags_full, 0, 0, 0, 0, 0, 0])?;
    }
    if (flags_full & 1) != 0 {
        call_full(c, OPERATOR_DELETE, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
    }
    Ok(())
}

/// `void FlexBridge_SpringsInit(self, desc)` (0x353e08): copy the spring parameters, scale
/// `TorqueScale` by the gp constant, compute `SegLen = len / (float)(n - 1)` and allocate the
/// spring nodes.
pub fn flex_bridge_springs_init(c: &mut Cpu, this_full: u64, desc_full: u64) -> R<()> {
    let this = this_full as u32;
    let desc = desc_full as u32;
    let gp = c.g[GP][0] as u32;
    let scale = FpuF32(rd32(c, gp.wrapping_sub(GP_TORQUE_SCALE)));
    let n_word = c.lw(desc.wrapping_add(DESC_N)) as u32;
    c.sw(this.wrapping_add(SPR_N), n_word as u64);
    let denom = FpuF32::from_i32(n_word.wrapping_sub(1) as i32);

    let ls = FpuF32(rd32(c, desc.wrapping_add(DESC_F0)));
    wr32(c, this.wrapping_add(SPR_LSPRING), ls.0);

    let seg = FpuF32(c.f[12]).div(denom);

    let ld = FpuF32(rd32(c, desc.wrapping_add(DESC_F4)));
    wr32(c, this.wrapping_add(SPR_LDAMP), ld.0);
    let asp = FpuF32(rd32(c, desc.wrapping_add(DESC_F8)));
    wr32(c, this.wrapping_add(SPR_ASPRING), asp.0);
    let ad = FpuF32(rd32(c, desc.wrapping_add(DESC_FC)));
    wr32(c, this.wrapping_add(SPR_ADAMP), ad.0);
    let force = FpuF32(rd32(c, desc.wrapping_add(DESC_F10)));
    wr32(c, this.wrapping_add(SPR_FORCE), force.0);
    let torque = FpuF32(rd32(c, desc.wrapping_add(DESC_F14))) * scale;
    wr32(c, this.wrapping_add(SPR_TORQUE), torque.0);
    let length = FpuF32(rd32(c, desc.wrapping_add(DESC_F18)));
    c.f[12] = seg.0;
    wr32(c, this.wrapping_add(SPR_SEG), seg.0);
    wr32(c, this.wrapping_add(SPR_LENGTH), length.0);

    call_full(
        c,
        FLEX_BRIDGE_ALLOC_SPRING_NODES,
        [this_full, 0, 0, 0, 0, 0, 0, 0],
    )?;
    Ok(())
}

/// `void* FlexBridge_SpringsLoad(self, stream)` (0x353e80): read the 0x24-byte spring header
/// through stream slot 2, allocate nodes, then read `n * 0x50` bytes into the node array.
/// Returns the whole incoming `self`.
pub fn flex_bridge_springs_load(c: &mut Cpu, this_full: u64, stream_full: u64) -> R<u64> {
    let this = this_full as u32;
    let stream = stream_full as u32;
    let vt = rd32(c, stream);
    let (delta, target) = vtable_slot(c, vt, SLOT_GET_TYPE);
    let a0 = sx(stream.wrapping_add(delta));
    call_full(c, target, [a0, this_full, 0x24, 0, 0, 0, 0, 0])?;

    call_full(
        c,
        FLEX_BRIDGE_ALLOC_SPRING_NODES,
        [this_full, 0, 0, 0, 0, 0, 0, 0],
    )?;

    let count = rd32(c, this.wrapping_add(SPR_N));
    let nodes_full = c.lw(this.wrapping_add(SPR_NODES));
    let vt = rd32(c, stream);
    let (delta, target) = vtable_slot(c, vt, SLOT_GET_TYPE);
    let a0 = sx(stream.wrapping_add(delta));
    let bytes = sx(count.wrapping_mul(SPRING_NODE_BYTES));
    call_full(c, target, [a0, nodes_full, bytes, 0, 0, 0, 0, 0])?;
    Ok(this_full)
}

/// `void ModifierBlock_Save(ModifierBlock* block, Stream* stream)` (0x353448): fill the
/// `tModifierBlockInfo` header, let every present modifier and link save itself, and write the
/// header through `stream->Write`.
pub fn modifier_block_save(c: &mut Cpu, block_full: u64, stream_full: u64) -> R<()> {
    let block = block_full as u32;
    let stream = stream_full as u32;
    let mut h = ModifierBlockHeader::default();

    let primary_full = transform_of(c, block);
    if primary_full != 0 {
        h.flags |= 1;
        let primary = primary_full as u32;
        let vt = rd32(c, primary);
        let (delta, target) = vtable_slot(c, vt, SLOT_GET_TRANSFORM_TYPE);
        let a0 = sx(primary.wrapping_add(delta));
        let answer = call_full(c, target, [a0, primary_full, 0, 0, 0, 0, 0, 0])?;
        h.transform_type = answer as u32;
    }

    if uv_scroll_of(c, block) != 0 {
        h.flags |= 2;
    }
    if tex_flip_of(c, block) != 0 {
        h.flags |= 4;
    }

    let physics_full = boost_of(c, block);
    if physics_full != 0 {
        h.flags |= 8;
        let physics = physics_full as u32;
        let vt = rd32(c, physics.wrapping_add(PHYSICS_VTABLE));
        let (delta, target) = vtable_slot(c, vt, SLOT_GET_PHYSICS_TYPE);
        let a0 = sx(physics.wrapping_add(delta));
        let answer = call_full(c, target, [a0, physics_full, 0, 0, 0, 0, 0, 0])?;
        h.physics_type = answer as u32;
    }

    let mut node = mod_link_next(c, block.wrapping_add(BLOCK_EFFECTS));
    while node != 0 {
        let vt = rd32(c, node.wrapping_add(LINK_VTABLE));
        let (delta, target) = vtable_slot(c, vt, SLOT_GET_TYPE);
        let a0 = sx(node.wrapping_add(delta));
        let answer = call_full(c, target, [a0, 0, 0, 0, 0, 0, 0, 0])?;
        let count = h.effect_count as usize;
        if count >= HDR_EFFECT_TYPES_LEN as usize {
            (c.hooks.fatal)(c, 0x0035_3448, "more than 32 modifier effects");
            return Ok(());
        }
        h.effect_types[count] = answer as u8;
        h.effect_count = h.effect_count.wrapping_add(1);
        node = mod_link_next(c, node);
    }
    if (h.effect_count as i32) > 0 {
        h.flags |= 0x10;
    }

    let mut rail = mod_link_next(c, block.wrapping_add(BLOCK_RAILS));
    while rail != 0 {
        h.rail_count = h.rail_count.wrapping_add(1);
        rail = mod_link_next(c, rail);
    }
    if (h.rail_count as i32) > 0 {
        h.flags |= 0x20;
    }

    // stream->Write(&h, 0x34).
    with_frame(c, HDR_SCRATCH, |c, frame| -> R<()> {
        write_header(c, frame, &h);
        let vt = rd32(c, stream);
        let (delta, target) = vtable_slot(c, vt, SLOT_DTOR);
        let a0 = sx(stream.wrapping_add(delta));
        call_full(c, target, [a0, sx(frame), HDR_BYTES as u64, 0, 0, 0, 0, 0])?;
        Ok(())
    })?;

    let primary_full = transform_of(c, block);
    if primary_full != 0 {
        let primary = primary_full as u32;
        let vt = rd32(c, primary);
        let (delta, target) = vtable_slot(c, vt, SLOT_SAVE_TRANSFORM);
        let a0 = sx(primary.wrapping_add(delta));
        call_full(c, target, [a0, stream_full, primary_full, 0, 0, 0, 0, 0])?;
    }

    let uv_full = uv_scroll_of(c, block);
    if uv_full != 0 {
        call_full(c, UA_SAVE, [uv_full, stream_full, 0, 0, 0, 0, 0, 0])?;
    }
    let rail_full = tex_flip_of(c, block);
    if rail_full != 0 {
        call_full(c, RAIL_SAVE, [rail_full, stream_full, 0, 0, 0, 0, 0, 0])?;
    }
    let physics_full = boost_of(c, block);
    if physics_full != 0 {
        let physics = physics_full as u32;
        let vt = rd32(c, physics.wrapping_add(PHYSICS_VTABLE));
        let (delta, target) = vtable_slot(c, vt, SLOT_SAVE_PHYSICS);
        let a0 = sx(physics.wrapping_add(delta));
        call_full(c, target, [a0, stream_full, physics_full, 0, 0, 0, 0, 0])?;
    }

    if (h.effect_count as i32) > 0 {
        let mut node = mod_link_next(c, block.wrapping_add(BLOCK_EFFECTS));
        while node != 0 {
            let vt = rd32(c, node.wrapping_add(LINK_VTABLE));
            let (delta, target) = vtable_slot(c, vt, SLOT_SAVE_EFFECT);
            let a0 = sx(node.wrapping_add(delta));
            call_full(c, target, [a0, stream_full, 0, 0, 0, 0, 0, 0])?;
            node = mod_link_next(c, node);
        }
    }

    if (h.rail_count as i32) > 0 {
        let mut node = mod_link_next(c, block.wrapping_add(BLOCK_RAILS));
        while node != 0 {
            let vt = rd32(c, node.wrapping_add(LINK_VTABLE));
            let (delta, target) = vtable_slot(c, vt, SLOT_GET_TYPE);
            let a0 = sx(node.wrapping_add(delta));
            call_full(c, target, [a0, stream_full, 0, 0, 0, 0, 0, 0])?;
            node = mod_link_next(c, node);
        }
    }

    Ok(())
}

#[derive(Default)]
struct ModifierBlockHeader {
    flags: u32,
    transform_type: u32,
    physics_type: u32,
    effect_count: u32,
    rail_count: u32,
    effect_types: [u8; HDR_EFFECT_TYPES_LEN as usize],
}

fn write_header(c: &mut Cpu, at: u32, h: &ModifierBlockHeader) {
    c.sw(at.wrapping_add(HDR_FLAGS), h.flags as u64);
    c.sw(at.wrapping_add(HDR_TRANSFORM_TYPE), h.transform_type as u64);
    c.sw(at.wrapping_add(HDR_PHYSICS_TYPE), h.physics_type as u64);
    c.sw(at.wrapping_add(HDR_EFFECT_COUNT), h.effect_count as u64);
    c.sw(at.wrapping_add(HDR_RAIL_COUNT), h.rail_count as u64);
    for (i, b) in h.effect_types.iter().enumerate() {
        c.sb(at.wrapping_add(HDR_EFFECT_TYPES + i as u32), *b as u64);
    }
}

// --- SkyBox_Render (0x353b10). ------------------------------------------------------------------

/// `void SkyBox_Render(SkyBox* sky)` (0x353b10): unless the debug toggle disables the sky or
/// there is no sky instance, push the renderer's draw state, draw the sky instance with the
/// view matrix moved to the current camera eye and flags `0x5420`, then pop and restore the old
/// layer.
pub fn skybox_render(c: &mut Cpu, this_full: u64) -> R<()> {
    let sky = this_full as u32;
    let gp = c.g[GP][0] as u32;
    if rd32(c, gp.wrapping_add(GP_SKY_DISABLE)) != 0 {
        return Ok(());
    }
    let inst0 = c.lw(sky.wrapping_add(SB_INSTANCE));
    if inst0 == 0 {
        return Ok(());
    }
    let rend = rd32(c, gp.wrapping_add(GP_RENDERER));

    with_frame(c, MATRIX_SCRATCH, |c, frame| -> R<()> {
        // Copy the view matrix into the scratch frame.
        for row in 0..4u32 {
            let v = c.bus.read128(VIEW_MATRIX.wrapping_add(0x10 * row));
            c.bus.write128(frame.wrapping_add(0x10 * row), v);
        }
        let view_index = call_full(c, WORLD_GET_VIEW_INDEX, [0; 8])?;
        let eye_ptr = call_full(c, WORLD_GET_CAMERA_EYE, [view_index, 0, 0, 0, 0, 0, 0, 0])?;
        let [e0, e1, e2, e3] =
            c.read_object::<GameCamera, _>((eye_ptr as u32).wrapping_sub(CAMERA_POSE), |g| g.eye);
        let eye = e0 as u128 | (e1 as u128) << 32 | (e2 as u128) << 64 | (e3 as u128) << 96;
        c.bus.write128(frame.wrapping_add(0x30), eye);

        // Push: copy the top 0x14-byte record over the next one (bytewise: the record stride
        // is not 8-byte aligned and the old body used the ldl/ldr/sdl/sdr pairs).
        let top = rd32(c, rend.wrapping_add(RS_TOP));
        for i in 0..RS_SIZE {
            let b = c.bus.read8(top.wrapping_add(i));
            c.bus.write8(top.wrapping_add(RS_SIZE).wrapping_add(i), b);
        }
        let top = rd32(c, rend.wrapping_add(RS_TOP));
        let next_top = top.wrapping_add(RS_SIZE);
        c.sw(rend.wrapping_add(RS_TOP), next_top as u64);

        // Layer 0, remembering the old layer.
        let layer_word = rd32(c, top.wrapping_add(RS_SIZE + RS_LAYER_WORD));
        c.sw(
            top.wrapping_add(RS_SIZE + RS_LAYER_WORD),
            (layer_word & LAYER_KEEP) as u64,
        );
        let old_layer = (layer_word & 0x3e0) >> 5;

        // New record word 0: bit fields cleared/set as the old body does.
        let new_top = rd32(c, rend.wrapping_add(RS_TOP));
        let w0 = rd32(c, new_top);
        wr32(c, new_top, w0 | 0x0c);

        let new_top = rd32(c, rend.wrapping_add(RS_TOP));
        let w1 = rd32(c, new_top.wrapping_add(4));
        wr32(
            c,
            new_top.wrapping_add(4),
            (w1 & !0x0040_0000) | 0x0040_0000,
        );
        let new_top = rd32(c, rend.wrapping_add(RS_TOP));
        let w1 = rd32(c, new_top.wrapping_add(4));
        wr32(
            c,
            new_top.wrapping_add(4),
            (w1 & !0x0180_0000) | 0x0100_0000,
        );
        let new_top = rd32(c, rend.wrapping_add(RS_TOP));
        let w1 = rd32(c, new_top.wrapping_add(4));
        wr32(c, new_top.wrapping_add(4), w1 & !0x0030_0000);
        let new_top = rd32(c, rend.wrapping_add(RS_TOP));
        let w1 = rd32(c, new_top.wrapping_add(4));
        wr32(
            c,
            new_top.wrapping_add(4),
            (w1 & !0x000f_f000) | 0x0001_4000,
        );

        let inst_full = c.lw(sky.wrapping_add(SB_INSTANCE));
        if inst_full != 0 {
            let inst = inst_full as u32;
            let flags = rd32(c, inst.wrapping_add(INSTANCE_FLAGS));
            wr32(c, inst.wrapping_add(INSTANCE_FLAGS), (flags & !2) | 4);

            let inst_full = c.lw(sky.wrapping_add(SB_INSTANCE));
            let model_full = c.lw((inst_full as u32).wrapping_add(INSTANCE_MODEL));
            let material_full = c.lw((model_full as u32).wrapping_add(MODEL_MATERIAL));
            let vt = rd32(c, rend.wrapping_add(RENDERER_VT));
            let (delta, target) = vtable_slot(c, vt, SLOT_DRAW_MODEL);
            let a0 = sx(rend.wrapping_add(delta));
            c.f[12] = ONE_F32_BITS;
            call_full(
                c,
                target,
                [
                    a0,
                    inst_full,
                    material_full,
                    sx(frame),
                    0,
                    0,
                    DRAW_MODEL_FLAGS,
                    model_full,
                ],
            )?;
        }

        // Pop and restore the old layer.
        let current_top = rd32(c, rend.wrapping_add(RS_TOP));
        let prev_top = current_top.wrapping_sub(RS_SIZE);
        c.sw(rend.wrapping_add(RS_TOP), prev_top as u64);
        let word_addr = current_top.wrapping_sub(RS_SIZE - RS_LAYER_WORD);
        let w = rd32(c, word_addr);
        wr32(c, word_addr, (w & LAYER_KEEP) | (old_layer << 5));
        Ok(())
    })
}

// --- ModifierBlock_dtor (0x352ae8). -------------------------------------------------------------

/// `ModifierBlock* ModifierBlock_dtor(ModifierBlock* self, int flags)` (0x352ae8): release the
/// five modifiers and every rail modifier, reinstall the two embedded link vtables and unlink
/// the lists, then delete when `flags & 1`.
pub fn modifier_block_dtor(c: &mut Cpu, this_full: u64, flags_full: u64) -> R<()> {
    let this = this_full as u32;
    call_full(c, FREE_TRANSFORM, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
    call_full(c, FREE_UV_SCROLL, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
    call_full(c, FREE_TEX_FLIP, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
    call_full(c, FREE_BOOST, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
    call_full(c, FREE_PARTICLES, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
    call_full(
        c,
        FREE_RAIL_MODIFIERS,
        [this_full, u64::MAX, 0, 0, 0, 0, 0, 0],
    )?;

    c.sw(this.wrapping_add(RAIL_HEAD_VTABLE), RAIL_LINK_VTABLE as u64);
    call_full(
        c,
        RAIL_LIST_UNLINK,
        [sx(this.wrapping_add(BLOCK_RAILS)), 0, 0, 0, 0, 0, 0, 0],
    )?;
    c.sw(
        this.wrapping_add(EFFECT_HEAD_VTABLE),
        EFFECT_LINK_VTABLE as u64,
    );
    call_full(
        c,
        MODIFIER_LIST_UNLINK,
        [sx(this.wrapping_add(BLOCK_EFFECTS)), 0, 0, 0, 0, 0, 0, 0],
    )?;

    if (flags_full & 1) != 0 {
        call_full(c, OPERATOR_DELETE, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
    }
    Ok(())
}

// --- Small modifier-block wrappers. ------------------------------------------------------------

/// `void ModifierBlock_SetTransformRadius(ModifierBlock* self, float radius)` (0x352c38): call
/// the node's slot 15, leaving the float argument in `f12`.
pub fn modifier_block_set_transform_radius(c: &mut Cpu, this_full: u64) -> R<()> {
    let block = this_full as u32;
    let node_full = transform_of(c, block);
    if node_full != 0 {
        let node = node_full as u32;
        let vt = rd32(c, node);
        let (delta, target) = vtable_slot(c, vt, SLOT_SET_RADIUS);
        let a0 = sx(node.wrapping_add(delta));
        call_full(c, target, [a0, node_full, 0, 0, 0, 0, 0, 0])?;
    }
    Ok(())
}

/// `void ModifierBlock_ClearTransformFinished(ModifierBlock* b)` (0x352f08): call the node's
/// slot 7.
pub fn modifier_block_clear_transform_finished(c: &mut Cpu, this_full: u64) -> R<()> {
    let block = this_full as u32;
    let node_full = transform_of(c, block);
    if node_full != 0 {
        let node = node_full as u32;
        let vt = rd32(c, node);
        let (delta, target) = vtable_slot(c, vt, SLOT_CLEAR_COMPLETE);
        let a0 = sx(node.wrapping_add(delta));
        call_full(c, target, [a0, node_full, 0, 0, 0, 0, 0, 0])?;
    }
    Ok(())
}

/// `void ModifierBlock_TakeParticleList(ModifierBlock* self, List* list)` (0x353398): for each
/// source link call its slot 3, append it to the block's effect list (`self + 0x10`), then clear
/// the source list's tail and head.
pub fn modifier_block_take_particle_list(c: &mut Cpu, this_full: u64, list_full: u64) -> R<()> {
    let block = this_full as u32;
    let list = list_full as u32;
    let mut node = mod_link_next(c, list);
    while node != 0 {
        // The next link is read before PushBack rewrites it.
        let next = mod_link_next(c, node);
        let vt = rd32(c, node.wrapping_add(LINK_VTABLE));
        let (delta, target) = vtable_slot(c, vt, SLOT_FADE);
        let a0 = sx(node.wrapping_add(delta));
        call_full(c, target, [a0, 0, 0, 0, 0, 0, 0, 0])?;
        let dest = sx(block.wrapping_add(BLOCK_EFFECTS));
        call_full(
            c,
            MODIFIER_LIST_PUSH_BACK,
            [dest, sx(node), 0, 0, 0, 0, 0, 0],
        )?;
        node = next;
    }
    with_mod_link(c, list, |l| {
        l.prev = 0;
        l.next = 0;
    });
    Ok(())
}

/// `void SkyBox_SetSection(SkyBox* self, int id)` (0x353cf0): store the section; negative ids
/// reset the box, otherwise look up the section's first model-set reference into `+0x14`.
pub fn sky_box_set_section(c: &mut Cpu, this_full: u64, id_full: u64) -> R<()> {
    let sky = this_full as u32;
    let id = id_full as u32;
    c.sw(sky.wrapping_add(SB_SECTION), id as u64);
    if (id_full as i64) < 0 {
        call_full(c, SKY_BOX_CLEAR, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
        return Ok(());
    }
    let world = call_full(c, WORLD_GET_INSTANCE, [0; 8])? as u32;
    let cache = world_cache(c, world);
    if instance_count(c, cache, id) > 0 {
        let first = section_resource(c, cache, Resource::Instance, id & 0xff, 0);
        c.sw(sky.wrapping_add(SB_INSTANCE), u64::from(first));
    }
    Ok(())
}

/// `void ModifierBlock_UpdateTransform(ModifierBlock* self)` (0x352e98): call the node's
/// slot 3.
pub fn modifier_block_update_transform(c: &mut Cpu, this_full: u64) -> R<()> {
    let block = this_full as u32;
    let node_full = transform_of(c, block);
    if node_full != 0 {
        let node = node_full as u32;
        let vt = rd32(c, node);
        let (delta, target) = vtable_slot(c, vt, SLOT_UPDATE_ROOT);
        let a0 = sx(node.wrapping_add(delta));
        call_full(c, target, [a0, node_full, 0, 0, 0, 0, 0, 0])?;
    }
    Ok(())
}

/// `void SkyBox_dtor(SkyBox* self, int flags)` (0x353ae8): install the `cSkyBox` vtable and run
/// `GameProcess_dtor(self, flags)`.
pub fn sky_box_dtor(c: &mut Cpu, this_full: u64, flags_full: u64) -> R<()> {
    let this = this_full as u32;
    c.sw(this.wrapping_add(SB_VTABLE), SKY_BOX_CLEAR_VTABLE as u64);
    call_full(
        c,
        GAME_PROCESS_DTOR,
        [this_full, flags_full, 0, 0, 0, 0, 0, 0],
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

fn done_f0(c: &mut Cpu, ra: u64, r: R<FpuF32>) {
    if let Ok(v) = r {
        c.f[0] = v.0;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_world_get_camera_eye(c: &mut Cpu) {
    let v = world_get_camera_eye(c, arg(c, 0));
    set_ret(c, v);
    ret(c);
}

fn a_world_get_current_view_index(c: &mut Cpu) {
    let v = world_get_current_view_index(c);
    set_ret(c, v);
    ret(c);
}

fn a_modifier_block_ctor(c: &mut Cpu) {
    let v = modifier_block_ctor(c, arg64(c, 0));
    c.g[V0][0] = v;
    ret(c);
}

fn a_modifier_block_get_transform_radius(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = modifier_block_get_transform_radius(c, arg64(c, 0));
    done_f0(c, ra, r);
}

fn a_modifier_block_has_transform_changed(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = modifier_block_has_transform_changed(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_modifier_block_is_transform_finished(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = modifier_block_is_transform_finished(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_modifier_block_forward_v43(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = modifier_block_forward_v43(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_void(c, ra, r);
}

fn a_modifier_block_forward_v42(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = modifier_block_forward_v42(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_modifier_block_reset_particles(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = modifier_block_reset_particles(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_modifier_block_remove_dead_particles(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = modifier_block_remove_dead_particles(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_modifier_block_has_rail_modifier(c: &mut Cpu) {
    let v = modifier_block_has_rail_modifier(c, arg64(c, 0), arg64(c, 1));
    set_ret(c, v);
    ret(c);
}

fn a_sky_box_ctor(c: &mut Cpu) {
    let v = sky_box_ctor(c, arg64(c, 0));
    c.g[V0][0] = v;
    ret(c);
}

fn a_flex_bridge_springs_ctor(c: &mut Cpu) {
    let v = flex_bridge_springs_ctor(c, arg64(c, 0));
    c.g[V0][0] = v;
    ret(c);
}

fn a_flex_bridge_springs_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = flex_bridge_springs_dtor(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_flex_bridge_springs_init(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = flex_bridge_springs_init(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_flex_bridge_springs_load(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = flex_bridge_springs_load(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_modifier_block_save(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = modifier_block_save(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_skybox_render(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = skybox_render(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_modifier_block_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = modifier_block_dtor(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_modifier_block_set_transform_radius(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = modifier_block_set_transform_radius(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_modifier_block_take_particle_list(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = modifier_block_take_particle_list(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_modifier_block_clear_transform_finished(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = modifier_block_clear_transform_finished(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_sky_box_set_section(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = sky_box_set_section(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_modifier_block_update_transform(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = modifier_block_update_transform(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_sky_box_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = sky_box_dtor(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x002d_1c20, a_world_get_camera_eye, "World_GetCameraEye"),
    (
        0x002d_1c58,
        a_world_get_current_view_index,
        "World_GetCurrentViewIndex",
    ),
    (0x0035_2aa8, a_modifier_block_ctor, "ModifierBlock_ctor"),
    (
        0x0035_2bf8,
        a_modifier_block_get_transform_radius,
        "ModifierBlock_GetTransformRadius",
    ),
    (
        0x0035_2e50,
        a_modifier_block_has_transform_changed,
        "ModifierBlock_HasTransformChanged",
    ),
    (
        0x0035_2ed0,
        a_modifier_block_is_transform_finished,
        "ModifierBlock_IsTransformFinished",
    ),
    (
        0x0035_3020,
        a_modifier_block_forward_v43,
        "ModifierBlock_ForwardV43",
    ),
    (
        0x0035_3098,
        a_modifier_block_forward_v42,
        "ModifierBlock_ForwardV42",
    ),
    (
        0x0035_3228,
        a_modifier_block_reset_particles,
        "ModifierBlock_ResetParticles",
    ),
    (
        0x0035_3278,
        a_modifier_block_remove_dead_particles,
        "ModifierBlock_RemoveDeadParticles",
    ),
    (
        0x0035_3418,
        a_modifier_block_has_rail_modifier,
        "ModifierBlock_HasRailModifier",
    ),
    (0x0035_3ac0, a_sky_box_ctor, "SkyBox_ctor"),
    (
        0x0035_3da8,
        a_flex_bridge_springs_ctor,
        "FlexBridge_SpringsCtor",
    ),
    (
        0x0035_3db8,
        a_flex_bridge_springs_dtor,
        "FlexBridge_SpringsDtor",
    ),
    (
        0x0035_3e08,
        a_flex_bridge_springs_init,
        "FlexBridge_SpringsInit",
    ),
    (
        0x0035_3e80,
        a_flex_bridge_springs_load,
        "FlexBridge_SpringsLoad",
    ),
    (0x0035_3448, a_modifier_block_save, "ModifierBlock_Save"),
    (0x0035_3b10, a_skybox_render, "SkyBox_Render"),
    (0x0035_2ae8, a_modifier_block_dtor, "ModifierBlock_dtor"),
    (
        0x0035_2c38,
        a_modifier_block_set_transform_radius,
        "ModifierBlock_SetTransformRadius",
    ),
    (
        0x0035_3398,
        a_modifier_block_take_particle_list,
        "ModifierBlock_TakeParticleList",
    ),
    (
        0x0035_2f08,
        a_modifier_block_clear_transform_finished,
        "ModifierBlock_ClearTransformFinished",
    ),
    (0x0035_3cf0, a_sky_box_set_section, "SkyBox_SetSection"),
    (
        0x0035_2e98,
        a_modifier_block_update_transform,
        "ModifierBlock_UpdateTransform",
    ),
    (0x0035_3ae8, a_sky_box_dtor, "SkyBox_dtor"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, FAKE, fall_back, hook, prev_cell};
    use crate::difftest::hold_live;
    use crate::difftest::maybe_stale;
    use crate::difftest::{DATA, GAME_GP, Rng, adopt_stale, fill};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, GP, RA, T0, T1, T2, T3, V0, V1};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_game_base::obj_node::{ModLink, NodeLinks};
    use ssx3_game_base::view_man::{CAMERAS, CURRENT_VIEW, GameViewMan};
    use ssx3_game_base::world::World;

    const WORLD_SETS: u32 = 0x08;
    const MODEL_SET_REFS: u32 = 0x1c;

    /// The typed words as the guest lays them out.
    const MB_TRANSFORM: u32 = 0x00;
    const MB_UV_SCROLL: u32 = 0x04;
    const MB_TEX_FLIP: u32 = 0x08;
    const MB_PHYSICS: u32 = 0x0c;

    /// This module's gate word and magic (`target/gate/native/n22/gates.tsv` row `modifierblock`).
    const GATE: u32 = DATA + 0x2cb0;
    const MAGIC: u32 = 0x5e22_001c;

    // Fixture words: DATA + 0x60000 ...
    const GP_WORLD_CELL: u32 = 0x16c8; // `World_GetInstance` reads gp + 0x16c8
    const RESULT: u32 = DATA + 0x60000;
    const CFG: u32 = DATA + 0x60100;
    const CFG_ALLOC_RET: u32 = 0x00;
    const CFG_ALLOC_NODES: u32 = 0x08;
    const CFG_UNWIND: u32 = 0x0c;
    const CFG_RET: u32 = 0x10;
    const JOURNAL_HDR: u32 = DATA + 0x60200;
    const JOURNAL_MAT: u32 = DATA + 0x60300;

    // Synthetic miss targets (not game functions).
    const RET_ZERO: u32 = DATA + 0x35000;
    const RET_THREE: u32 = DATA + 0x35010;
    const RET_VALUE: u32 = DATA + 0x35020;
    const CAPTURE_HDR: u32 = DATA + 0x35030;
    const CAPTURE_MATRIX: u32 = DATA + 0x35040;
    const UNWIND_TARGET: u32 = DATA + 0x35050;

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

    fn delta_for(seed: u32, r: &mut Rng) -> u16 {
        match seed % 6 {
            0 => 0,
            1 => 4,
            2 => (-4i16) as u16,
            3 => 0x7ffc,
            4 => 0x8000,
            _ => (r.next_u32() as u16) & !3,
        }
    }

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put16(c: &mut Cpu, a: u32, v: u16) {
        c.bus.write16(a, v);
    }

    fn put64(c: &mut Cpu, a: u32, v: u64) {
        c.bus.write64(a, v);
    }

    fn put_slot(c: &mut Cpu, vt: u32, off: u32, delta: u16, target: u32) {
        put16(c, vt + off, delta);
        put32(c, vt + off + 4, target);
    }

    /// About half the seeds adopt the links of a list (its heads and every node on it: all or
    /// none), after every raw write, with their bytes inverted so a raw access goes wrong.
    fn maybe_adopt_links(c: &mut Cpu, r: &mut Rng, links: &[u32]) {
        if r.next_u32() % 2 == 0 {
            for &link in links {
                adopt_stale::<ModLink>(c, link);
            }
        }
    }

    // --- Gated fake callees. -------------------------------------------------------------------

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident |$c:ident| $body:expr;)*) => {
            $(
                fn $name($c: &mut Cpu) {
                    if $c.bus.read32(GATE) != MAGIC {
                        return fall_back($c, prev_cell($name), ssx3_ee::$shard::$gen);
                    }
                    if $c.bus.read32(CFG + CFG_UNWIND) != 0 {
                        $c.pc = 0xdead_0000;
                        return;
                    }
                    $body;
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
        fake_ea_mem_free s10 OVERRIDE_00317E98 f_00317e98__generated |c| {
            c.g[V0][0] = 0;
            c.pc = c.g[RA][0] as u32;
        };
        fake_operator_delete s10 OVERRIDE_00317E50 f_00317e50__generated |c| {
            c.g[V0][0] = 0;
            c.pc = c.g[RA][0] as u32;
        };
        fake_alloc_spring_nodes s11 OVERRIDE_00353F00 f_00353f00__generated |c| {
            let this = c.g[A0][0] as u32;
            let nodes = c.bus.read32(CFG + CFG_ALLOC_NODES);
            c.bus.write32(this.wrapping_add(0x24), nodes);
            c.g[V0][0] = c.bus.read64(CFG + CFG_ALLOC_RET);
            c.pc = c.g[RA][0] as u32;
        };
        fake_uv_save s12 OVERRIDE_0035FD98 f_0035fd98__generated |c| {
            c.g[V0][0] = 0;
            c.pc = c.g[RA][0] as u32;
        };
        fake_rail_save s12 OVERRIDE_0035F688 f_0035f688__generated |c| {
            c.g[V0][0] = 0;
            c.pc = c.g[RA][0] as u32;
        };
        fake_free_transform s11 OVERRIDE_003530D0 f_003530d0__generated |c| {
            c.g[V0][0] = 0;
            c.pc = c.g[RA][0] as u32;
        };
        fake_free_uv s11 OVERRIDE_00353118 f_00353118__generated |c| {
            c.g[V0][0] = 0;
            c.pc = c.g[RA][0] as u32;
        };
        fake_free_tex s11 OVERRIDE_00353150 f_00353150__generated |c| {
            c.g[V0][0] = 0;
            c.pc = c.g[RA][0] as u32;
        };
        fake_free_boost s11 OVERRIDE_00353188 f_00353188__generated |c| {
            c.g[V0][0] = 0;
            c.pc = c.g[RA][0] as u32;
        };
        fake_free_particles s11 OVERRIDE_003531D0 f_003531d0__generated |c| {
            c.g[V0][0] = 0;
            c.pc = c.g[RA][0] as u32;
        };
        fake_free_rails s11 OVERRIDE_00353300 f_00353300__generated |c| {
            c.g[V0][0] = 0;
            c.pc = c.g[RA][0] as u32;
        };
        fake_rail_unlink s11 OVERRIDE_0035B6D0 f_0035b6d0__generated |c| {
            c.g[V0][0] = 0;
            c.pc = c.g[RA][0] as u32;
        };
        fake_mod_list_unlink s11 OVERRIDE_00345760 f_00345760__generated |c| {
            c.g[V0][0] = 0;
            c.pc = c.g[RA][0] as u32;
        };
        fake_sky_clear s11 OVERRIDE_00353D98 f_00353d98__generated |c| {
            c.g[V0][0] = 0;
            c.pc = c.g[RA][0] as u32;
        };
        fake_game_process_dtor s11 OVERRIDE_003546C8 f_003546c8__generated |c| {
            c.g[V0][0] = 0;
            c.pc = c.g[RA][0] as u32;
        };
    }

    // --- Miss dispatcher for virtual calls. ---------------------------------------------------

    fn miss_dispatch(c: &mut Cpu, target: u32) {
        let a1 = c.g[A1][0] as u32;
        let a3 = c.g[A3][0] as u32;
        fakes::fake_call(c, target);
        match target {
            RET_ZERO => {
                c.g[V0][0] = 0;
            }
            RET_THREE => {
                c.g[V0][0] = 3;
            }
            RET_VALUE => {
                c.g[V0][0] = c.bus.read64(CFG + CFG_RET);
            }
            CAPTURE_HDR => {
                for i in 0..HDR_BYTES {
                    let b = c.bus.read8(a1.wrapping_add(i));
                    c.bus.write8(JOURNAL_HDR + i, b);
                }
                c.g[V0][0] = 0;
            }
            CAPTURE_MATRIX => {
                for i in 0..0x40u32 {
                    let b = c.bus.read8(a3.wrapping_add(i));
                    c.bus.write8(JOURNAL_MAT + i, b);
                }
                c.g[V0][0] = 0;
            }
            UNWIND_TARGET => {
                c.pc = 0xdead_0000;
                return;
            }
            _ => {}
        }
        c.f[0] = fakes::mix(target as u64) as u32;
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.hooks.miss = miss_dispatch;
        c.bus.write64(RESULT, 0);
        for i in 0..0x40u32 {
            c.bus.write32(CFG + 4 * i, 0);
        }
        arm(c);
        r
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

    macro_rules! pair_f0 {
        ($old:ident, $new:ident, $oldf:expr, $adm:ident) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
                let v = c.f[0];
                c.bus.write32(RESULT, v);
            }
            fn $new(c: &mut Cpu) {
                $adm(c);
                let v = c.f[0];
                c.bus.write32(RESULT, v);
            }
        };
    }

    // --- World_GetCameraEye. ------------------------------------------------------------------
    // Branches: straight-line leaf (world/viewer/table chain, view index shifted by 2 and added
    // to the table, camera pointer loaded at +4 and eye offset +0x20, sign-extended return).

    pair_u64!(
        old_camera_eye,
        new_camera_eye,
        ssx3_ee::s09::f_002d1c20__generated,
        a_world_get_camera_eye
    );

    #[test]
    fn world_get_camera_eye_boundary() {
        fakes::boundary_mapped(
            old_camera_eye,
            new_camera_eye,
            40,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x002d_1c20);
                c.g[GP][0] = GAME_GP as u64;
                let app = DATA + 0x62000;
                let game = DATA + 0x62100;
                let table = DATA + 0x62200;
                put32(c, GAME_GP.wrapping_sub(GP_SSX_APP), app);
                put32(c, app + APP_GAME, game);
                put32(c, game + GAME_VIEW_MAN, table);
                fill(c, &mut r, table, 32);
                let view = (seed % 8) as u64 | high_bits(&mut r, seed);
                c.g[A0][0] = view;
                maybe_stale::<GameViewMan>(c, &mut r, table);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- World_GetCurrentViewIndex. -----------------------------------------------------------
    // Branches: straight-line leaf (three pointer loads, signed word at +0x14).

    pair_u64!(
        old_view_index,
        new_view_index,
        ssx3_ee::s09::f_002d1c58__generated,
        a_world_get_current_view_index
    );

    #[test]
    fn world_get_current_view_index_boundary() {
        fakes::boundary_mapped(
            old_view_index,
            new_view_index,
            40,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x002d_1c58);
                c.g[GP][0] = GAME_GP as u64;
                let app = DATA + 0x62000;
                let game = DATA + 0x62100;
                let viewman = DATA + 0x62200;
                put32(c, GAME_GP.wrapping_sub(GP_SSX_APP), app);
                put32(c, app + APP_GAME, game);
                put32(c, game + GAME_VIEW_MAN, viewman);
                let v = match seed % 4 {
                    0 => 0xffff_ffff,
                    1 => 0x8000_0001,
                    _ => r.next_u32(),
                };
                put32(c, viewman + CURRENT_VIEW, v);
                maybe_stale::<GameViewMan>(c, &mut r, viewman);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- ModifierBlock_ctor. ------------------------------------------------------------------
    // Branches: straight-line (two vtable stores, eight zeroed words, whole incoming pointer
    // returned).

    pair_u64!(
        old_mb_ctor,
        new_mb_ctor,
        ssx3_ee::s11::f_00352aa8__generated,
        a_modifier_block_ctor
    );

    #[test]
    fn modifier_block_ctor_boundary() {
        fakes::boundary_mapped(
            old_mb_ctor,
            new_mb_ctor,
            40,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0035_2aa8);
                let obj = DATA + 0x62000;
                fill(c, &mut r, obj, 0x40 / 4);
                c.g[A0][0] = high_bits(&mut r, seed) | obj as u64;
                maybe_stale::<ModifierBlock>(c, &mut r, obj);
                maybe_stale::<ModLink>(c, &mut r, obj + BLOCK_EFFECTS);
                maybe_stale::<ModLink>(c, &mut r, obj + BLOCK_RAILS);
            },
            fakes::kernel_map,
            &[],
        );
    }

    /// An allocation that failed: the words land at address zero as before, and no object does.
    #[test]
    fn a_null_modifier_block_is_not_adopted() {
        let mut c = crate::difftest::fresh();
        for at in [0, 4, 8, 0xc] {
            put32(&mut c, at, 5);
        }
        modifier_block_ctor(&mut c, 0);
        assert_eq!([0, 4, 8, 0xc].map(|at| c.bus.read32(at)), [0; 4]);
        assert!(c.live_object::<ModifierBlock>(0).is_none());
        assert!(c.live_object::<ModLink>(BLOCK_EFFECTS).is_none());
        assert!(c.live_object::<ModLink>(BLOCK_RAILS).is_none());
    }

    // --- ModifierBlock_GetTransformRadius. ----------------------------------------------------
    // Branches: no node (f0 = 0), node present with slot 14 deltas 0/4/-4/0x7ffc/0x8000, fake
    // returning a deterministic f0, and a virtual call that unwinds early.

    pair_f0!(
        old_get_radius,
        new_get_radius,
        ssx3_ee::s11::f_00352bf8__generated,
        a_modifier_block_get_transform_radius
    );

    #[test]
    fn modifier_block_get_transform_radius_boundary() {
        fakes::boundary(old_get_radius, new_get_radius, 60, &|c, seed| {
            let mut r = prepare(c, seed, 0x0035_2bf8);
            let block = DATA + 0x62000;
            let node = DATA + 0x62100;
            let vt = DATA + 0x62200;
            fill(c, &mut r, node, 0x20 / 4);
            fill(c, &mut r, vt, 0x80 / 4);
            if seed % 2 == 0 {
                put32(c, block, 0);
            } else {
                put32(c, block, node);
                put32(c, node, vt);
                let target = if seed % 7 == 0 { UNWIND_TARGET } else { FAKE };
                put_slot(c, vt, SLOT_GET_RADIUS, delta_for(seed, &mut r), target);
            }
            c.g[A0][0] = high_bits(&mut r, seed) | block as u64;
            maybe_stale::<ModifierBlock>(c, &mut r, block);
        });
    }

    // --- ModifierBlock_HasTransformChanged. ---------------------------------------------------
    // Branches: no node -> 0; node slot 17 returns zero -> 0, nonzero -> 1; unwind early.

    pair_u64!(
        old_has_changed,
        new_has_changed,
        ssx3_ee::s11::f_00352e50__generated,
        a_modifier_block_has_transform_changed
    );

    #[test]
    fn modifier_block_has_transform_changed_boundary() {
        fakes::boundary(old_has_changed, new_has_changed, 60, &|c, seed| {
            let mut r = prepare(c, seed, 0x0035_2e50);
            let block = DATA + 0x62000;
            let node = DATA + 0x62100;
            let vt = DATA + 0x62200;
            fill(c, &mut r, node, 0x20 / 4);
            fill(c, &mut r, vt, 0x90 / 4);
            if seed % 5 == 0 {
                put32(c, block, 0);
            } else {
                put32(c, block, node);
                put32(c, node, vt);
                let target = if seed % 7 == 0 {
                    UNWIND_TARGET
                } else if seed % 3 == 0 {
                    RET_ZERO
                } else {
                    RET_THREE
                };
                put_slot(c, vt, SLOT_IS_DIRTY, delta_for(seed, &mut r), target);
            }
            c.g[A0][0] = high_bits(&mut r, seed) | block as u64;
            maybe_stale::<ModifierBlock>(c, &mut r, block);
        });
    }

    // --- ModifierBlock_IsTransformFinished. ---------------------------------------------------
    // Branches: no node -> 0; node slot 6 returns a whole 64-bit value (0, 3, or noncanonical
    // high bits) passed through unchanged; unwind early.

    pair_u64!(
        old_is_finished,
        new_is_finished,
        ssx3_ee::s11::f_00352ed0__generated,
        a_modifier_block_is_transform_finished
    );

    #[test]
    fn modifier_block_is_transform_finished_boundary() {
        fakes::boundary(old_is_finished, new_is_finished, 60, &|c, seed| {
            let mut r = prepare(c, seed, 0x0035_2ed0);
            let block = DATA + 0x62000;
            let node = DATA + 0x62100;
            let vt = DATA + 0x62200;
            fill(c, &mut r, node, 0x20 / 4);
            fill(c, &mut r, vt, 0x40 / 4);
            put64(
                c,
                CFG + CFG_RET,
                match seed % 4 {
                    0 => 0,
                    1 => 3,
                    2 => 0x0000_0001_0000_0000,
                    _ => full64(&mut r),
                },
            );
            if seed % 5 == 0 {
                put32(c, block, 0);
            } else {
                put32(c, block, node);
                put32(c, node, vt);
                let target = if seed % 9 == 0 {
                    UNWIND_TARGET
                } else if seed % 3 == 0 {
                    RET_ZERO
                } else {
                    RET_VALUE
                };
                put_slot(c, vt, SLOT_IS_COMPLETE, delta_for(seed, &mut r), target);
            }
            c.g[A0][0] = high_bits(&mut r, seed) | block as u64;
            maybe_stale::<ModifierBlock>(c, &mut r, block);
        });
    }

    // --- ModifierBlock_ForwardV43. ------------------------------------------------------------
    // Branches: no node (no calls); node getParent returns 0 (one call); returns an object
    // (second call with a1/a2 forwarded); getParent unwinds; second call unwinds.

    pair_void!(
        old_forward_v43,
        new_forward_v43,
        ssx3_ee::s11::f_00353020__generated,
        a_modifier_block_forward_v43
    );

    #[test]
    fn modifier_block_forward_v43_boundary() {
        fakes::boundary(old_forward_v43, new_forward_v43, 96, &|c, seed| {
            let mut r = prepare(c, seed, 0x0035_3020);
            let block = DATA + 0x62000;
            let node = DATA + 0x62100;
            let vt = DATA + 0x62200;
            fill(c, &mut r, node, 0x20 / 4);
            fill(c, &mut r, vt, 0x1c0 / 4);
            let p = DATA + (fakes::mix(FAKE as u64) & 0x3fff0) as u32;
            let vt2 = DATA + 0x62400;
            put_slot(
                c,
                vt2,
                SLOT_APPLY_FORCE,
                delta_for(seed / 2, &mut r),
                if seed % 8 == 6 { UNWIND_TARGET } else { FAKE },
            );
            put32(c, p.wrapping_add(0xc), vt2);
            let first_target = match seed % 4 {
                0 => 0,
                1 => RET_ZERO,
                3 => UNWIND_TARGET,
                _ => FAKE,
            };
            if first_target == 0 {
                put32(c, block, 0);
            } else {
                put32(c, block, node);
                put32(c, node, vt);
                put_slot(
                    c,
                    vt,
                    SLOT_GET_PARENT,
                    delta_for(seed, &mut r),
                    first_target,
                );
            }
            c.g[A0][0] = high_bits(&mut r, seed) | block as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            maybe_stale::<ModifierBlock>(c, &mut r, block);
        });
    }

    // --- ModifierBlock_ForwardV42. ------------------------------------------------------------
    // Branches: no node (no call); node present with slot 22 target fake/zero/unwind; a1
    // forwarded whole.

    pair_void!(
        old_forward_v42,
        new_forward_v42,
        ssx3_ee::s11::f_00353098__generated,
        a_modifier_block_forward_v42
    );

    #[test]
    fn modifier_block_forward_v42_boundary() {
        fakes::boundary(old_forward_v42, new_forward_v42, 60, &|c, seed| {
            let mut r = prepare(c, seed, 0x0035_3098);
            let block = DATA + 0x62000;
            let node = DATA + 0x62100;
            let vt = DATA + 0x62200;
            fill(c, &mut r, node, 0x20 / 4);
            fill(c, &mut r, vt, 0xc0 / 4);
            if seed % 4 == 0 {
                put32(c, block, 0);
            } else {
                put32(c, block, node);
                put32(c, node, vt);
                let target = if seed % 7 == 0 {
                    UNWIND_TARGET
                } else if seed % 3 == 0 {
                    RET_ZERO
                } else {
                    FAKE
                };
                put_slot(c, vt, SLOT_V02, delta_for(seed, &mut r), target);
            }
            c.g[A0][0] = high_bits(&mut r, seed) | block as u64;
            c.g[A1][0] = full64(&mut r);
            maybe_stale::<ModifierBlock>(c, &mut r, block);
        });
    }

    // --- ModifierBlock_ResetParticles. --------------------------------------------------------
    // Branches: empty list; 1-3 links with per-node vtables and deltas; a call that unwinds.

    pair_void!(
        old_reset_particles,
        new_reset_particles,
        ssx3_ee::s11::f_00353228__generated,
        a_modifier_block_reset_particles
    );

    #[test]
    fn modifier_block_reset_particles_boundary() {
        fakes::boundary(old_reset_particles, new_reset_particles, 80, &|c, seed| {
            let mut r = prepare(c, seed, 0x0035_3228);
            let block = DATA + 0x62000;
            let nodes = DATA + 0x64000;
            let n = if seed % 5 == 0 { 0 } else { 1 + (seed / 5) % 3 };
            let mut head = 0u32;
            let mut links = vec![block + BLOCK_EFFECTS];
            for i in (0..n).rev() {
                let node = nodes + 0x100 * i;
                let vt = DATA + 0x63000 + 0x100 * i;
                links.push(node);
                put32(c, node, head);
                put32(c, node + LINK_VTABLE, vt);
                put_slot(
                    c,
                    vt,
                    SLOT_FADE,
                    delta_for(seed + i, &mut r),
                    if seed % 7 == 0 && i == n - 1 {
                        UNWIND_TARGET
                    } else {
                        FAKE
                    },
                );
                head = node;
            }
            put32(c, block + BLOCK_EFFECTS, head);
            c.g[A0][0] = high_bits(&mut r, seed) | block as u64;
            maybe_adopt_links(c, &mut r, &links);
        });
    }

    // --- ModifierBlock_RemoveDeadParticles. ---------------------------------------------------
    // Branches: empty list; 1-3 links; state call returning 3 (delete with flags 3) or nonzero
    // other (no delete); all combinations of dead/live; a call that unwinds.

    pair_void!(
        old_remove_dead,
        new_remove_dead,
        ssx3_ee::s11::f_00353278__generated,
        a_modifier_block_remove_dead_particles
    );

    #[test]
    fn modifier_block_remove_dead_particles_boundary() {
        fakes::boundary(old_remove_dead, new_remove_dead, 120, &|c, seed| {
            let mut r = prepare(c, seed, 0x0035_3278);
            let block = DATA + 0x62000;
            let nodes = DATA + 0x64000;
            let pat = seed % 12;
            let (n, dead_bits): (u32, u32) = match pat {
                0 => (0, 0),
                1 => (1, 0b1),
                2 => (1, 0b0),
                3 => (2, 0b11),
                4 => (2, 0b01),
                5 => (2, 0b10),
                6 => (2, 0b00),
                7 => (3, 0b111),
                8 => (3, 0b101),
                9 => (3, 0b010),
                _ => (3, (seed >> 4) & 7),
            };
            let mut head = 0u32;
            let mut links = vec![block + BLOCK_EFFECTS];
            for i in (0..n).rev() {
                let node = nodes + 0x100 * i;
                let vt = DATA + 0x63000 + 0x100 * i;
                links.push(node);
                put32(c, node, head);
                put32(c, node + LINK_VTABLE, vt);
                let dead = (dead_bits >> i) & 1 != 0;
                let state_target = if seed % 17 == 0 && i == n - 1 {
                    UNWIND_TARGET
                } else if dead {
                    RET_THREE
                } else {
                    RET_ZERO
                };
                put_slot(
                    c,
                    vt,
                    SLOT_GET_TYPE,
                    delta_for(seed + i, &mut r),
                    state_target,
                );
                put_slot(c, vt, SLOT_DTOR, delta_for(seed + 2 * i + 1, &mut r), FAKE);
                head = node;
            }
            put32(c, block + BLOCK_EFFECTS, head);
            c.g[A0][0] = high_bits(&mut r, seed) | block as u64;
            c.g[A1][0] = full64(&mut r);
            maybe_adopt_links(c, &mut r, &links);
        });
    }

    // --- ModifierBlock_HasRailModifier. -------------------------------------------------------
    // Branches: empty rail list; 1-3 links; id matched or not; whole 64-bit id comparison
    // including high-half mismatches and negative ids.

    pair_u64!(
        old_has_rail,
        new_has_rail,
        ssx3_ee::s11::f_00353418__generated,
        a_modifier_block_has_rail_modifier
    );

    #[test]
    fn modifier_block_has_rail_modifier_boundary() {
        fakes::boundary_mapped(
            old_has_rail,
            new_has_rail,
            60,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0035_3418);
                let block = DATA + 0x62000;
                let nodes = DATA + 0x62100;
                let n = if seed % 6 == 0 { 0 } else { 1 + (seed / 6) % 3 };
                let mut head = 0u32;
                let mut links = vec![block + BLOCK_RAILS];
                for i in (0..n).rev() {
                    let node = nodes + 0x40 * i;
                    links.push(node);
                    put32(c, node, head);
                    let id_word = match i {
                        0 => 0x21u32,
                        1 => 0x8000_0022,
                        _ => r.next_u32(),
                    };
                    put32(c, node + RAIL_SPLINE_ID, id_word);
                    head = node;
                }
                put32(c, block + BLOCK_RAILS, head);
                let id_full = match seed % 7 {
                    0 => 0x21,
                    1 => 0x22,
                    2 => 0x0000_0001_0000_0021,
                    3 => 0xffff_ffff_8000_0022,
                    4 => 0x8000_0022,
                    5 => full64(&mut r),
                    _ => r.next_u32() as u64,
                };
                c.g[A0][0] = high_bits(&mut r, seed) | block as u64;
                c.g[A1][0] = id_full;
                maybe_adopt_links(c, &mut r, &links);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- SkyBox_ctor / FlexBridge_SpringsCtor. ------------------------------------------------
    // Both straight-line leaves (vtable/fields stores and whole incoming pointer returned).

    pair_u64!(
        old_skybox_ctor,
        new_skybox_ctor,
        ssx3_ee::s11::f_00353ac0__generated,
        a_sky_box_ctor
    );

    #[test]
    fn sky_box_ctor_boundary() {
        fakes::boundary_mapped(
            old_skybox_ctor,
            new_skybox_ctor,
            40,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0035_3ac0);
                let obj = DATA + 0x62000;
                fill(c, &mut r, obj, 0x40 / 4);
                c.g[A0][0] = high_bits(&mut r, seed) | obj as u64;
                maybe_stale::<NodeLinks>(c, &mut r, obj);
            },
            fakes::kernel_map,
            &[],
        );
    }

    pair_u64!(
        old_springs_ctor,
        new_springs_ctor,
        ssx3_ee::s11::f_00353da8__generated,
        a_flex_bridge_springs_ctor
    );

    #[test]
    fn flex_bridge_springs_ctor_boundary() {
        fakes::boundary_mapped(
            old_springs_ctor,
            new_springs_ctor,
            40,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0035_3da8);
                let obj = DATA + 0x62000;
                fill(c, &mut r, obj, 0x40 / 4);
                c.g[A0][0] = high_bits(&mut r, seed) | obj as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- FlexBridge_SpringsDtor. --------------------------------------------------------------
    // Branches: nodes null/present (EA_MemFree with flags lane), flags bit 0 clear/set
    // (operator delete), direct call unwinding early.

    pair_void!(
        old_springs_dtor,
        new_springs_dtor,
        ssx3_ee::s11::f_00353db8__generated,
        a_flex_bridge_springs_dtor
    );

    #[test]
    fn flex_bridge_springs_dtor_boundary() {
        fakes::boundary(old_springs_dtor, new_springs_dtor, 80, &|c, seed| {
            let mut r = prepare(c, seed, 0x0035_3db8);
            let obj = DATA + 0x62000;
            let nodes = DATA + 0x62100;
            fill(c, &mut r, obj, 0x40 / 4);
            put32(
                c,
                obj + SPRING_NODES_FIELD,
                if seed % 2 == 0 { 0 } else { nodes },
            );
            put32(c, CFG + CFG_UNWIND, (seed % 7 == 0) as u32);
            let flags = match seed % 4 {
                0 => 0u64,
                1 => 1,
                2 => full64(&mut r),
                _ => full64(&mut r) | 1,
            };
            c.g[A0][0] = high_bits(&mut r, seed) | obj as u64;
            c.g[A1][0] = flags;
        });
    }

    // --- FlexBridge_SpringsInit. --------------------------------------------------------------
    // Branches: straight-line (n values including 0, 1, negative; PS2 mul/div/cvt arithmetic;
    // all header copies; allocation call with f12 segment length; high garbage in this/desc;
    // allocation call unwinding early).

    pair_void!(
        old_springs_init,
        new_springs_init,
        ssx3_ee::s11::f_00353e08__generated,
        a_flex_bridge_springs_init
    );

    #[test]
    fn flex_bridge_springs_init_boundary() {
        fakes::boundary(old_springs_init, new_springs_init, 80, &|c, seed| {
            let mut r = prepare(c, seed, 0x0035_3e08);
            let this = DATA + 0x62000;
            let desc = DATA + 0x62100;
            let nodes = DATA + 0x63000;
            c.g[GP][0] = GAME_GP as u64;
            put32(
                c,
                GAME_GP.wrapping_sub(GP_TORQUE_SCALE),
                if seed % 3 == 0 {
                    r.edge_f32()
                } else {
                    0x3586_37bd
                },
            );
            fill(c, &mut r, this, 0x28 / 4);
            fill(c, &mut r, desc, 0x20 / 4);
            for i in 0..7u32 {
                put32(c, desc + 4 * i, r.edge_f32());
            }
            let n: i32 = match seed % 8 {
                0 => 0,
                1 => 1,
                2 => 2,
                3 => 5,
                4 => -1,
                5 => i32::MIN,
                6 => i32::MAX,
                _ => r.next_u32() as i32,
            };
            put32(c, desc + DESC_N, n as u32);
            put32(c, CFG + CFG_ALLOC_NODES, nodes);
            put64(c, CFG + CFG_ALLOC_RET, full64(&mut r));
            put32(c, CFG + CFG_UNWIND, (seed % 9 == 0) as u32);
            c.f[12] = r.edge_f32();
            c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 2) | desc as u64;
        });
    }

    // --- FlexBridge_SpringsLoad. --------------------------------------------------------------
    // Branches: first stream read call target fake/zero/unwind; allocation call writes the node
    // pointer; second stream read reloads stream vtable and self->nodes and forwards count*0x50
    // sign-extended; allocator unwinding early; whole self returned.

    pair_u64!(
        old_springs_load,
        new_springs_load,
        ssx3_ee::s11::f_00353e80__generated,
        a_flex_bridge_springs_load
    );

    #[test]
    fn flex_bridge_springs_load_boundary() {
        fakes::boundary(old_springs_load, new_springs_load, 64, &|c, seed| {
            let mut r = prepare(c, seed, 0x0035_3e80);
            let this = DATA + 0x62000;
            let stream = DATA + 0x62100;
            let vt = DATA + 0x62200;
            let nodes = DATA + 0x63000;
            fill(c, &mut r, this, 0x40 / 4);
            fill(c, &mut r, stream, 0x20 / 4);
            fill(c, &mut r, vt, 0x40 / 4);
            let count: i32 = match seed % 6 {
                0 => 0,
                1 => 1,
                2 => 3,
                3 => -1,
                4 => 0x2000_0000,
                _ => r.next_u32() as i32,
            };
            put32(c, this + SPR_N, count as u32);
            put32(c, this + SPR_NODES, r.next_u32());
            put32(c, stream, vt);
            put_slot(
                c,
                vt,
                SLOT_GET_TYPE,
                delta_for(seed, &mut r),
                if seed % 7 == 0 { UNWIND_TARGET } else { FAKE },
            );
            put32(c, CFG + CFG_ALLOC_NODES, nodes);
            put64(c, CFG + CFG_ALLOC_RET, full64(&mut r));
            put32(c, CFG + CFG_UNWIND, (seed % 11 == 0) as u32);
            c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 2) | stream as u64;
        });
    }

    // --- ModifierBlock_Save. ------------------------------------------------------------------
    // Branches: every subset of primary/UV/rail/secondary presence; effect list of 0-4 links
    // (type values, save calls), rail list of 0-4 links (count, save calls); header flags bits
    // 0/1/2/4/8/0x10/0x20; header journal copied to RAM verifies all 0x34 bytes; direct UV/rail
    // callees and virtual calls unwinding early.

    pair_void!(
        old_save,
        new_save,
        ssx3_ee::s11::f_00353448__generated,
        a_modifier_block_save
    );

    #[test]
    fn modifier_block_save_boundary() {
        fakes::boundary(old_save, new_save, 200, &|c, seed| {
            let mut r = prepare(c, seed, 0x0035_3448);
            let block = DATA + 0x62000;
            let stream = DATA + 0x62100;
            let stream_vt = DATA + 0x62200;
            let primary = DATA + 0x62300;
            let primary_vt = DATA + 0x62400;
            let uv = DATA + 0x62500;
            let rail = DATA + 0x62600;
            let secondary = DATA + 0x62700;
            let secondary_vt = DATA + 0x62800;
            let id_nodes = DATA + 0x64000;
            let extra_nodes = DATA + 0x65000;

            fill(c, &mut r, block, 0x40 / 4);
            fill(c, &mut r, primary, 0x20 / 4);
            fill(c, &mut r, uv, 0x20 / 4);
            fill(c, &mut r, rail, 0x20 / 4);
            fill(c, &mut r, secondary, 0x20 / 4);
            fill(c, &mut r, primary_vt, 0x100 / 4);
            fill(c, &mut r, secondary_vt, 0x40 / 4);

            put32(c, primary, primary_vt);
            put32(c, secondary + 4, secondary_vt);
            put_slot(
                c,
                primary_vt,
                SLOT_GET_TRANSFORM_TYPE,
                delta_for(seed, &mut r),
                if seed % 23 == 0 {
                    UNWIND_TARGET
                } else {
                    RET_VALUE
                },
            );
            put_slot(
                c,
                primary_vt,
                SLOT_SAVE_TRANSFORM,
                delta_for(seed + 1, &mut r),
                FAKE,
            );
            put_slot(
                c,
                secondary_vt,
                SLOT_GET_PHYSICS_TYPE,
                delta_for(seed + 2, &mut r),
                if seed % 29 == 0 {
                    UNWIND_TARGET
                } else {
                    RET_VALUE
                },
            );
            put_slot(
                c,
                secondary_vt,
                SLOT_SAVE_PHYSICS,
                delta_for(seed + 3, &mut r),
                FAKE,
            );

            put32(c, stream, stream_vt);
            fill(c, &mut r, stream_vt, 0x40 / 4);
            put_slot(
                c,
                stream_vt,
                SLOT_DTOR,
                delta_for(seed + 4, &mut r),
                if seed % 37 == 0 {
                    UNWIND_TARGET
                } else {
                    CAPTURE_HDR
                },
            );

            let bits = r.next_u32();
            let present = |i: u32| seed % 11 == 0 || (bits >> i) & 1 != 0;
            let primary_ptr = if present(0) { primary } else { 0 };
            let uv_ptr = if present(1) { uv } else { 0 };
            let rail_ptr = if present(2) { rail } else { 0 };
            let secondary_ptr = if present(3) { secondary } else { 0 };

            let mut links = vec![block + BLOCK_EFFECTS, block + BLOCK_RAILS];
            let n_id = (seed / 3) % 5;
            let mut id_head = 0u32;
            for i in (0..n_id).rev() {
                let node = id_nodes + 0x20 * i;
                let vt = DATA + 0x66000 + 0x100 * i;
                links.push(node);
                put32(c, node, id_head);
                put32(c, node + LINK_VTABLE, vt);
                let get_target = if seed % 31 == 0 && i == 0 {
                    UNWIND_TARGET
                } else if i % 3 == 0 {
                    RET_THREE
                } else if i % 3 == 1 {
                    RET_ZERO
                } else {
                    RET_VALUE
                };
                put_slot(
                    c,
                    vt,
                    SLOT_GET_TYPE,
                    delta_for(seed + i, &mut r),
                    get_target,
                );
                put_slot(
                    c,
                    vt,
                    SLOT_SAVE_EFFECT,
                    delta_for(seed + i + 5, &mut r),
                    FAKE,
                );
                id_head = node;
            }

            let n_extra = (seed / 7) % 5;
            let mut extra_head = 0u32;
            for i in (0..n_extra).rev() {
                let node = extra_nodes + 0x20 * i;
                let vt = DATA + 0x67000 + 0x100 * i;
                links.push(node);
                put32(c, node, extra_head);
                put32(c, node + LINK_VTABLE, vt);
                put_slot(c, vt, SLOT_GET_TYPE, delta_for(seed + i + 9, &mut r), FAKE);
                extra_head = node;
            }

            put32(c, block + MB_TRANSFORM, primary_ptr);
            put32(c, block + MB_UV_SCROLL, uv_ptr);
            put32(c, block + MB_TEX_FLIP, rail_ptr);
            put32(c, block + MB_PHYSICS, secondary_ptr);
            put32(c, block + BLOCK_EFFECTS, id_head);
            put32(c, block + BLOCK_RAILS, extra_head);

            put64(c, CFG + CFG_RET, full64(&mut r));
            put32(c, CFG + CFG_UNWIND, (seed % 41 == 0) as u32);
            c.g[A0][0] = high_bits(&mut r, seed) | block as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 2) | stream as u64;
            maybe_stale::<ModifierBlock>(c, &mut r, block);
            maybe_adopt_links(c, &mut r, &links);
        });
    }

    // --- SkyBox_Render. -----------------------------------------------------------------------
    // Branches: disabled toggle, no instance at entry, normal draw with matrix journal, render
    // state push/pop and word1 bitfield updates, draw call unwinding; the inner instance-null
    // guard is not separately reachable because nothing between the two reads writes +0x14.

    pair_void!(
        old_skybox_render,
        new_skybox_render,
        ssx3_ee::s11::f_00353b10__generated,
        a_skybox_render
    );

    #[test]
    fn skybox_render_boundary() {
        fakes::boundary(old_skybox_render, new_skybox_render, 120, &|c, seed| {
            let mut r = prepare(c, seed, 0x0035_3b10);
            const SKY: u32 = DATA + 0x62000;
            const MODEL: u32 = DATA + 0x62100;
            const INST: u32 = DATA + 0x62200;
            const APP: u32 = DATA + 0x62500;
            const GAME: u32 = DATA + 0x62600;
            const VIEWMAN: u32 = DATA + 0x62700;
            const REND_VT: u32 = DATA + 0x62800;
            const REND: u32 = DATA + 0x64000;
            const RS: u32 = DATA + 0x66000;
            const CAMS: u32 = DATA + 0x67000;

            c.g[GP][0] = GAME_GP as u64;
            put32(c, GAME_GP + GP_SKY_DISABLE, (seed % 9 == 4) as u32);
            put32(c, GAME_GP + GP_RENDERER, REND);
            fill(c, &mut r, SKY, 0x40 / 4);
            fill(c, &mut r, REND, 0x1100 / 4);
            fill(c, &mut r, MODEL, 0x40 / 4);
            fill(c, &mut r, INST, 0x100 / 4);
            fill(c, &mut r, RS, 0x200 / 4);
            put32(c, REND + RENDERER_VT, REND_VT);
            fill(c, &mut r, REND_VT, 0x310 / 4);
            put_slot(
                c,
                REND_VT,
                SLOT_DRAW_MODEL,
                delta_for(seed, &mut r),
                if seed % 23 == 0 {
                    UNWIND_TARGET
                } else {
                    CAPTURE_MATRIX
                },
            );
            let top = RS + 0x20 + RS_SIZE * (seed % 4) as u32;
            put32(c, REND + RS_TOP, top);
            put32(c, MODEL + MODEL_MATERIAL, r.next_u32());
            put32(c, INST + INSTANCE_FLAGS, r.next_u32());
            put32(c, INST + INSTANCE_MODEL, MODEL);
            if seed % 9 == 7 {
                put32(c, SKY + SB_INSTANCE, 0);
            } else {
                put32(c, SKY + SB_INSTANCE, INST);
            }

            for i in 0..16u32 {
                put32(c, VIEW_MATRIX + 4 * i, r.next_u32());
            }
            put32(c, GAME_GP.wrapping_sub(GP_SSX_APP), APP);
            put32(c, APP + APP_GAME, GAME);
            put32(c, GAME + GAME_VIEW_MAN, VIEWMAN);
            fill(c, &mut r, VIEWMAN, 32);
            put32(c, VIEWMAN + CURRENT_VIEW, r.next_u32() % 4);
            for v in 0..4u32 {
                let cam = CAMS + 0x100 * v;
                put32(c, VIEWMAN + CAMERAS + 4 * v, cam);
                fill(c, &mut r, cam + CAMERA_POSE, 4);
            }
            c.g[A0][0] = high_bits(&mut r, seed) | SKY as u64;
        });
    }

    // --- ModifierBlock_dtor. ------------------------------------------------------------------
    // Branches: flags bit 0 clear/set; five free calls, free-rail (-1), vtable stores and two
    // unlink calls; first free call unwinding early.

    pair_void!(
        old_mb_dtor,
        new_mb_dtor,
        ssx3_ee::s11::f_00352ae8__generated,
        a_modifier_block_dtor
    );

    #[test]
    fn modifier_block_dtor_boundary() {
        fakes::boundary(old_mb_dtor, new_mb_dtor, 100, &|c, seed| {
            let mut r = prepare(c, seed, 0x0035_2ae8);
            let obj = DATA + 0x62000;
            fill(c, &mut r, obj, 0x40 / 4);
            put32(c, CFG + CFG_UNWIND, (seed % 11 == 0) as u32);
            let flags = match seed % 3 {
                0 => 0u64,
                1 => 1,
                _ => full64(&mut r) | 1,
            };
            c.g[A0][0] = high_bits(&mut r, seed) | obj as u64;
            c.g[A1][0] = flags;
            maybe_adopt_links(c, &mut r, &[obj + BLOCK_EFFECTS, obj + BLOCK_RAILS]);
        });
    }

    // --- ModifierBlock_SetTransformRadius. ----------------------------------------------------
    // Branches: no node (no call); node present with slot 15 deltas/fake/zero/unwind; f12 radius
    // left untouched and compared by the oracle.

    pair_void!(
        old_set_radius,
        new_set_radius,
        ssx3_ee::s11::f_00352c38__generated,
        a_modifier_block_set_transform_radius
    );

    #[test]
    fn modifier_block_set_transform_radius_boundary() {
        fakes::boundary(old_set_radius, new_set_radius, 60, &|c, seed| {
            let mut r = prepare(c, seed, 0x0035_2c38);
            let block = DATA + 0x62000;
            let node = DATA + 0x62100;
            let vt = DATA + 0x62200;
            fill(c, &mut r, node, 0x20 / 4);
            fill(c, &mut r, vt, 0xc0 / 4);
            if seed % 4 == 0 {
                put32(c, block, 0);
            } else {
                put32(c, block, node);
                put32(c, node, vt);
                let target = if seed % 7 == 0 {
                    UNWIND_TARGET
                } else if seed % 3 == 0 {
                    RET_ZERO
                } else {
                    FAKE
                };
                put_slot(c, vt, SLOT_SET_RADIUS, delta_for(seed, &mut r), target);
            }
            c.f[12] = r.edge_f32();
            c.f[13] = r.edge_f32();
            c.g[A0][0] = high_bits(&mut r, seed) | block as u64;
            c.g[A1][0] = full64(&mut r);
            maybe_stale::<ModifierBlock>(c, &mut r, block);
        });
    }

    // --- ModifierBlock_TakeParticleList. ------------------------------------------------------
    // Branches: empty source list; 1-3 source links (slot 3 fade call, real PushBack into the
    // block list, next saved before PushBack overwrites it); destination list empty/pre-filled;
    // fade call unwinding.

    pair_void!(
        old_take_particles,
        new_take_particles,
        ssx3_ee::s11::f_00353398__generated,
        a_modifier_block_take_particle_list
    );

    #[test]
    fn modifier_block_take_particle_list_boundary() {
        fakes::boundary(old_take_particles, new_take_particles, 100, &|c, seed| {
            let mut r = prepare(c, seed, 0x0035_3398);
            let block = DATA + 0x62000;
            let list = DATA + 0x62100;
            let src_nodes = DATA + 0x64000;
            fill(c, &mut r, block, 0x40 / 4);
            let mut links = vec![block + BLOCK_EFFECTS, list];
            if seed % 3 == 0 {
                put32(c, block + BLOCK_EFFECTS, 0);
            } else {
                let existing = DATA + 0x64500;
                links.push(existing);
                put32(c, existing, 0);
                put32(c, existing + 4, r.next_u32());
                put32(c, block + BLOCK_EFFECTS, existing);
            }
            let n = if seed % 5 == 0 { 0 } else { 1 + (seed / 5) % 3 };
            let mut head = 0u32;
            for i in (0..n).rev() {
                let node = src_nodes + 0x100 * i;
                let vt = DATA + 0x65000 + 0x100 * i;
                links.push(node);
                put32(c, node, head);
                put32(c, node + LINK_VTABLE, vt);
                put_slot(
                    c,
                    vt,
                    SLOT_FADE,
                    delta_for(seed + i, &mut r),
                    if seed % 13 == 0 && i == n - 1 {
                        UNWIND_TARGET
                    } else {
                        FAKE
                    },
                );
                head = node;
            }
            put32(c, list, head);
            put32(c, list + 4, r.next_u32());
            c.g[A0][0] = high_bits(&mut r, seed) | block as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 2) | list as u64;
            maybe_adopt_links(c, &mut r, &links);
        });
    }

    // --- ModifierBlock_ClearTransformFinished. ------------------------------------------------
    // Branches: no node (no call); node present with slot 7 fake/zero/unwind.

    pair_void!(
        old_clear_finished,
        new_clear_finished,
        ssx3_ee::s11::f_00352f08__generated,
        a_modifier_block_clear_transform_finished
    );

    #[test]
    fn modifier_block_clear_transform_finished_boundary() {
        fakes::boundary(old_clear_finished, new_clear_finished, 60, &|c, seed| {
            let mut r = prepare(c, seed, 0x0035_2f08);
            let block = DATA + 0x62000;
            let node = DATA + 0x62100;
            let vt = DATA + 0x62200;
            fill(c, &mut r, node, 0x20 / 4);
            fill(c, &mut r, vt, 0x40 / 4);
            if seed % 4 == 0 {
                put32(c, block, 0);
            } else {
                put32(c, block, node);
                put32(c, node, vt);
                let target = if seed % 7 == 0 {
                    UNWIND_TARGET
                } else if seed % 3 == 0 {
                    RET_ZERO
                } else {
                    FAKE
                };
                put_slot(c, vt, SLOT_CLEAR_COMPLETE, delta_for(seed, &mut r), target);
            }
            c.g[A0][0] = high_bits(&mut r, seed) | block as u64;
            maybe_stale::<ModifierBlock>(c, &mut r, block);
        });
    }

    // --- SkyBox_SetSection. -------------------------------------------------------------------
    // Branches: negative signed 64-bit id (SkyBox_Clear with whole self, no model store);
    // non-negative id (World_GetInstance, entry count <=0 vs >0, set ptr null/non-null, ref
    // word <256 vs shifted non-zero), id low byte and high-half sign checks.

    pair_void!(
        old_set_section,
        new_set_section,
        ssx3_ee::s11::f_00353cf0__generated,
        a_sky_box_set_section
    );

    #[test]
    fn sky_box_set_section_boundary() {
        fakes::boundary(old_set_section, new_set_section, 120, &|c, seed| {
            let mut r = prepare(c, seed, 0x0035_3cf0);
            const SKY: u32 = DATA + 0x62000;
            const CELL: u32 = DATA + 0x62100;
            const WORLD: u32 = DATA + 0x62200;
            const TABLE: u32 = DATA + 0x62300;
            const SETS: u32 = DATA + 0x63000;
            const ENTRIES: u32 = DATA + 0x64000;
            const SET: u32 = DATA + 0x6f000;
            const REFS: u32 = DATA + 0x6f100;

            c.g[GP][0] = GAME_GP as u64;
            fill(c, &mut r, SKY, 0x40 / 4);
            put32(c, GAME_GP + GP_WORLD_CELL, CELL);
            put32(c, CELL, WORLD);
            hold_live::<World>(c, CELL);
            put32(c, WORLD + WORLD_TABLE, TABLE);
            put32(c, WORLD + WORLD_SETS, SETS);
            put32(c, TABLE + TABLE_ENTRIES, ENTRIES);
            fill(c, &mut r, SETS, 0x400 / 4);
            fill(c, &mut r, ENTRIES, 0x5900 / 4);

            let id_full = match seed % 9 {
                0 => (-1i64) as u64,
                1 => 0x8000_0000_0000_0000,
                2 => 0,
                3 => 1,
                4 => 3,
                5 => 0xff,
                6 => 0x100,
                7 => 0x0000_0001_0000_0002,
                _ => (r.next_u32() % 4) as u64,
            };
            let id = id_full as u32;
            if (id_full as i64) >= 0 {
                let entry = ENTRIES.wrapping_add(id.wrapping_mul(ENTRY_SIZE));
                let positive = match seed % 5 {
                    0 => false,
                    1 => true,
                    2 => true,
                    _ => r.next_u32() & 1 == 0,
                };
                let count: i16 = if positive {
                    1 + (seed % 5) as i16
                } else {
                    (seed % 3) as i16 - 3
                };
                put16(c, entry + ENTRY_COUNT, count as u16);
                if positive {
                    let idx = (id & 0xff) as u32;
                    if seed % 4 == 0 {
                        put32(c, SETS + 4 * idx, 0);
                    } else {
                        put32(c, SETS + 4 * idx, SET);
                        put32(c, SET + MODEL_SET_REFS, REFS);
                        let word = match seed % 4 {
                            1 => 0,
                            2 => 0x0000_00ff,
                            _ => r.next_u32(),
                        };
                        put32(c, REFS, word);
                    }
                }
            }
            put32(c, CFG + CFG_UNWIND, (seed % 13 == 0) as u32);
            c.g[A0][0] = high_bits(&mut r, seed) | SKY as u64;
            c.g[A1][0] = id_full;
        });
    }

    // --- ModifierBlock_UpdateTransform. -------------------------------------------------------
    // Branches: no node (no call); node present with slot 3 fake/zero/unwind.

    pair_void!(
        old_update_transform,
        new_update_transform,
        ssx3_ee::s11::f_00352e98__generated,
        a_modifier_block_update_transform
    );

    #[test]
    fn modifier_block_update_transform_boundary() {
        fakes::boundary(
            old_update_transform,
            new_update_transform,
            80,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0035_2e98);
                let block = DATA + 0x62000;
                let node = DATA + 0x62100;
                let vt = DATA + 0x62200;
                fill(c, &mut r, node, 0x20 / 4);
                fill(c, &mut r, vt, 0x40 / 4);
                if seed % 4 == 0 {
                    put32(c, block, 0);
                } else {
                    put32(c, block, node);
                    put32(c, node, vt);
                    let target = if seed % 7 == 0 {
                        UNWIND_TARGET
                    } else if seed % 3 == 0 {
                        RET_ZERO
                    } else {
                        FAKE
                    };
                    put_slot(c, vt, SLOT_UPDATE_ROOT, delta_for(seed, &mut r), target);
                }
                c.g[A0][0] = high_bits(&mut r, seed) | block as u64;
                maybe_stale::<ModifierBlock>(c, &mut r, block);
            },
        );
    }

    // --- SkyBox_dtor. -------------------------------------------------------------------------
    // Branches: vtable store at +0xc and GameProcess_dtor call forwarding whole self and both
    // flags values; gated dtor fake unwinding early.

    pair_void!(
        old_skybox_dtor,
        new_skybox_dtor,
        ssx3_ee::s11::f_00353ae8__generated,
        a_sky_box_dtor
    );

    #[test]
    fn sky_box_dtor_boundary() {
        fakes::boundary(old_skybox_dtor, new_skybox_dtor, 60, &|c, seed| {
            let mut r = prepare(c, seed, 0x0035_3ae8);
            let obj = DATA + 0x62000;
            fill(c, &mut r, obj, 0x40 / 4);
            put32(c, CFG + CFG_UNWIND, (seed % 9 == 0) as u32);
            let flags = match seed % 4 {
                0 => 0u64,
                1 => 1,
                2 => u64::MAX,
                _ => full64(&mut r),
            };
            c.g[A0][0] = high_bits(&mut r, seed) | obj as u64;
            c.g[A1][0] = flags;
        });
    }

    /// The cell of the world of [`sky_box_set_section_unwinds`].
    const UNWIND_WORLD_CELL: u32 = DATA + 0x4_0400;

    fakes::child_callees! {
        section_callees:
        (0x002d_1bd8, s09, OVERRIDE_002D1BD8, f_002d1bd8 => |c| {
            let ra = c.g[RA][0] as u32;
            fakes::fake_call(c, WORLD_GET_INSTANCE);
            if c.pc == ra {
                c.g[V0][0] = UNWIND_WORLD_CELL as u64;
            }
        }),
        (0x0035_3d98, s11, OVERRIDE_00353D98, f_00353d98),
    }

    /// A section with no meshes, with no table entry, with a zero or another size word;
    /// `World_GetInstance` unwinds.
    #[test]
    fn sky_box_set_section_unwinds() {
        fakes::in_child(module_path!(), "sky_box_set_section_unwinds", || {
            fakes::boundary_unwinding(old_set_section, new_set_section, 200, &|c, seed| {
                c.pc = 0x0035_3cf0;
                let mut r = fakes::machine(c, seed, 0x35_3cf0, 2);
                section_callees();
                const BASE: u32 = DATA + 0x4_0000;
                let (sky, world, entries, table, sets) = (
                    BASE + 0x100,
                    BASE + 0x500,
                    BASE + 0x600,
                    BASE + 0x1000,
                    BASE + 0x700,
                );
                c.g[A0][0] = sky as u64;
                let section = [0xffff_ffffu32, 0xffff_fffb, 0, 1, 2, 3, 0x102][seed as usize % 7];
                c.g[A1][0] = section as u64;
                put32(c, UNWIND_WORLD_CELL, world);
                put32(c, world + WORLD_TABLE, entries);
                put32(c, entries + TABLE_ENTRIES, table);
                put32(c, world + WORLD_SETS, sets);
                for i in 0..4u32 {
                    // Mesh counts: some zero or negative.
                    let count = [3u16, 0, 0xfffe, 1][((seed + i) % 4) as usize];
                    put16(c, table + ENTRY_SIZE * i + ENTRY_COUNT, count);
                    let set = BASE + 0x800 + 0x20 * i;
                    put32(c, sets + 4 * i, if (seed + i) % 5 == 1 { 0 } else { set });
                    let words = BASE + 0xa00 + 0x10 * i;
                    put32(c, set + MODEL_SET_REFS, words);
                    let word = if (seed + i) % 3 == 0 {
                        0xff
                    } else {
                        r.next_u32()
                    };
                    put32(c, words, word);
                }
            });
        });
    }
}
